//! The picture index `index.bin` (spec section 6). It is opened as a memory-mapped file and is never
//! read into memory as a whole. File width, height and flags are written straight into the mapping.
//!
//! Layout: a 64-byte header, tables of sources (24 bytes per record), folders (32) and files (36),
//! and a WTF-8 string pool. All numbers are little-endian, tables are aligned to 8 bytes.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use memmap2::MmapMut;

use crate::wtf8;

pub const MAGIC: &[u8; 8] = b"WPMIDX\0\0";
pub const VERSION: u32 = 1;
const HEADER: usize = 64;
const SOURCE_SIZE: usize = 24;
const FOLDER_SIZE: usize = 32;
const FILE_SIZE: usize = 36;

/// File flags (byte 11 of a file record).
pub mod file_flags {
    /// Cannot be decoded.
    pub const BROKEN: u8 = 1;
    /// Too large to render without downscaling during decoding.
    pub const TOO_LARGE: u8 = 2;
    /// EXIF orientation swaps width and height.
    pub const SWAP_WH: u8 = 4;
}

/// Source flags.
pub mod source_flags {
    pub const RECURSIVE: u32 = 1;
    /// The file system updates folder modification times, so a rescan can rely on them (NTFS).
    pub const DIR_MTIME_RELIABLE: u32 = 2;
}

/// File formats (byte 10 of a file record).
pub mod format {
    pub const JPEG: u8 = 1;
    pub const PNG: u8 = 2;
    pub const BMP: u8 = 3;
    pub const GIF: u8 = 4;
    pub const TIFF: u8 = 5;
    pub const WEBP: u8 = 6;
    pub const HEIF: u8 = 7;
    pub const AVIF: u8 = 8;
    pub const JXR: u8 = 9;
    pub const JXL: u8 = 10;

    /// Extensions from section 6.3 and their formats.
    pub const EXTENSIONS: &[(&str, u8)] = &[
        ("jpg", JPEG),
        ("jpeg", JPEG),
        ("jfif", JPEG),
        ("png", PNG),
        ("bmp", BMP),
        ("gif", GIF),
        ("tif", TIFF),
        ("tiff", TIFF),
        ("webp", WEBP),
        ("heic", HEIF),
        ("heif", HEIF),
        ("avif", AVIF),
        ("jxr", JXR),
        ("jxl", JXL),
    ];
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SourceRec {
    pub root_off: u32,
    pub root_len: u32,
    pub first_folder: u32,
    pub folder_count: u32,
    pub flags: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FolderRec {
    /// Parent folder, `u32::MAX` for a source root. The root's name holds the full source path.
    pub parent: u32,
    pub name_off: u32,
    pub name_len: u16,
    pub flags: u16,
    pub mtime: u64,
    pub first_file: u32,
    pub file_count: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FileRec {
    pub folder: u32,
    pub name_off: u32,
    pub name_len: u16,
    pub format: u8,
    pub flags: u8,
    pub size: u64,
    pub mtime: u64,
    pub width: u32,
    pub height: u32,
}

/// Builds the index in memory and writes it to disk.
#[derive(Default, Debug)]
pub struct IndexBuilder {
    pub sources: Vec<SourceRec>,
    pub folders: Vec<FolderRec>,
    pub files: Vec<FileRec>,
    pub strings: Vec<u8>,
}

impl IndexBuilder {
    pub fn add_string(&mut self, s: &[u8]) -> (u32, u32) {
        let off = self.strings.len() as u32;
        self.strings.extend_from_slice(s);
        (off, s.len() as u32)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let align = |n: usize| (n + 7) & !7;
        let sources_off = HEADER;
        let folders_off = align(sources_off + self.sources.len() * SOURCE_SIZE);
        let files_off = align(folders_off + self.folders.len() * FOLDER_SIZE);
        let strings_off = align(files_off + self.files.len() * FILE_SIZE);
        let total = strings_off + self.strings.len();
        let mut b = vec![0u8; total];

        b[0..8].copy_from_slice(MAGIC);
        put32(&mut b, 8, VERSION);
        put32(&mut b, 12, self.folders.len() as u32);
        put32(&mut b, 16, self.files.len() as u32);
        put32(&mut b, 20, self.sources.len() as u32);
        put64(&mut b, 24, sources_off as u64);
        put64(&mut b, 32, folders_off as u64);
        put64(&mut b, 40, files_off as u64);
        put64(&mut b, 48, strings_off as u64);

        for (i, s) in self.sources.iter().enumerate() {
            let o = sources_off + i * SOURCE_SIZE;
            put32(&mut b, o, s.root_off);
            put32(&mut b, o + 4, s.root_len);
            put32(&mut b, o + 8, s.first_folder);
            put32(&mut b, o + 12, s.folder_count);
            put32(&mut b, o + 16, s.flags);
        }
        for (i, f) in self.folders.iter().enumerate() {
            let o = folders_off + i * FOLDER_SIZE;
            put32(&mut b, o, f.parent);
            put32(&mut b, o + 4, f.name_off);
            put16(&mut b, o + 8, f.name_len);
            put16(&mut b, o + 10, f.flags);
            put64(&mut b, o + 12, f.mtime);
            put32(&mut b, o + 20, f.first_file);
            put32(&mut b, o + 24, f.file_count);
        }
        for (i, f) in self.files.iter().enumerate() {
            let o = files_off + i * FILE_SIZE;
            write_file_rec(&mut b[o..o + FILE_SIZE], f);
        }
        b[strings_off..].copy_from_slice(&self.strings);

        let crc = body_crc(&b, files_off, self.files.len());
        put32(&mut b, 56, crc);
        b
    }

    /// Writes the index to a temporary file next to `path` and returns its path.
    /// It can replace `index.bin` only after the old index is closed.
    pub fn write_tmp(&self, path: &Path) -> io::Result<PathBuf> {
        use std::io::Write;
        let tmp = path.with_extension("bin.tmp");
        let bytes = self.to_bytes();
        let mut f = File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        Ok(tmp)
    }
}

fn write_file_rec(b: &mut [u8], f: &FileRec) {
    put32(b, 0, f.folder);
    put32(b, 4, f.name_off);
    put16(b, 8, f.name_len);
    b[10] = f.format;
    b[11] = f.flags;
    put64(b, 12, f.size);
    put64(b, 20, f.mtime);
    put32(b, 28, f.width);
    put32(b, 32, f.height);
}

/// CRC32 of everything after the header. File flags, width and height are written in place after the
/// index is created, so they count as zeros here (section 6.4).
fn body_crc(b: &[u8], files_off: usize, files: usize) -> u32 {
    let mut h = crc32fast::Hasher::new();
    h.update(&b[HEADER..files_off]);
    let files_end = files_off + files * FILE_SIZE;
    let mut buf = vec![0u8; 4096 * FILE_SIZE];
    let mut o = files_off;
    while o < files_end {
        let n = (files_end - o).min(buf.len());
        let chunk = &mut buf[..n];
        chunk.copy_from_slice(&b[o..o + n]);
        for rec in chunk.chunks_exact_mut(FILE_SIZE) {
            rec[11] = 0;
            rec[28..36].fill(0);
        }
        h.update(chunk);
        o += n;
    }
    h.update(&b[files_end..]);
    h.finalize()
}

#[derive(Debug)]
pub enum IndexError {
    Missing,
    Io(io::Error),
    /// Wrong magic string, version, table sizes or CRC.
    Invalid(String),
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IndexError::Missing => write!(f, "индекса нет"),
            IndexError::Io(e) => write!(f, "ошибка чтения индекса: {e}"),
            IndexError::Invalid(why) => write!(f, "индекс повреждён: {why}"),
        }
    }
}

/// An open index.
pub struct Index {
    map: MmapMut,
    _file: File,
    folders: u32,
    files: u32,
    sources: u32,
    sources_off: usize,
    folders_off: usize,
    files_off: usize,
    strings_off: usize,
    dirty: bool,
}

impl Index {
    pub fn open(path: &Path) -> Result<Index, IndexError> {
        let file = match OpenOptions::new().read(true).write(true).open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(IndexError::Missing),
            Err(e) => return Err(IndexError::Io(e)),
        };
        let len = file.metadata().map_err(IndexError::Io)?.len() as usize;
        if len < HEADER {
            return Err(IndexError::Invalid("файл короче заголовка".into()));
        }
        // SAFETY: only this process opens the file for reading and writing; no outside changes are expected.
        let map = unsafe { MmapMut::map_mut(&file) }.map_err(IndexError::Io)?;
        if &map[0..8] != MAGIC {
            return Err(IndexError::Invalid("не та магическая строка".into()));
        }
        let version = get32(&map, 8);
        if version != VERSION {
            return Err(IndexError::Invalid(format!("версия {version}, ожидается {VERSION}")));
        }
        let folders = get32(&map, 12);
        let files = get32(&map, 16);
        let sources = get32(&map, 20);
        let sources_off = get64(&map, 24) as usize;
        let folders_off = get64(&map, 32) as usize;
        let files_off = get64(&map, 40) as usize;
        let strings_off = get64(&map, 48) as usize;
        let ok = sources_off >= HEADER
            && sources_off + sources as usize * SOURCE_SIZE <= folders_off
            && folders_off + folders as usize * FOLDER_SIZE <= files_off
            && files_off + files as usize * FILE_SIZE <= strings_off
            && strings_off <= len;
        if !ok {
            return Err(IndexError::Invalid("таблицы не помещаются в файл".into()));
        }
        let crc = body_crc(&map, files_off, files as usize);
        if crc != get32(&map, 56) {
            return Err(IndexError::Invalid("не совпала контрольная сумма".into()));
        }
        Ok(Index { map, _file: file, folders, files, sources, sources_off, folders_off, files_off, strings_off, dirty: false })
    }

    pub fn file_count(&self) -> u32 {
        self.files
    }
    pub fn folder_count(&self) -> u32 {
        self.folders
    }
    pub fn source_count(&self) -> u32 {
        self.sources
    }

    pub fn source(&self, i: u32) -> SourceRec {
        let o = self.sources_off + i as usize * SOURCE_SIZE;
        let m = &self.map;
        SourceRec {
            root_off: get32(m, o),
            root_len: get32(m, o + 4),
            first_folder: get32(m, o + 8),
            folder_count: get32(m, o + 12),
            flags: get32(m, o + 16),
        }
    }

    pub fn folder(&self, i: u32) -> FolderRec {
        let o = self.folders_off + i as usize * FOLDER_SIZE;
        let m = &self.map;
        FolderRec {
            parent: get32(m, o),
            name_off: get32(m, o + 4),
            name_len: get16(m, o + 8),
            flags: get16(m, o + 10),
            mtime: get64(m, o + 12),
            first_file: get32(m, o + 20),
            file_count: get32(m, o + 24),
        }
    }

    pub fn file(&self, i: u32) -> FileRec {
        let o = self.files_off + i as usize * FILE_SIZE;
        let m = &self.map;
        FileRec {
            folder: get32(m, o),
            name_off: get32(m, o + 4),
            name_len: get16(m, o + 8),
            format: m[o + 10],
            flags: m[o + 11],
            size: get64(m, o + 12),
            mtime: get64(m, o + 20),
            width: get32(m, o + 28),
            height: get32(m, o + 32),
        }
    }

    /// File flags without reading the whole record: the most frequent check when picking.
    pub fn file_flags(&self, i: u32) -> u8 {
        self.map[self.files_off + i as usize * FILE_SIZE + 11]
    }

    fn string(&self, off: u32, len: u32) -> &[u8] {
        let s = self.strings_off + off as usize;
        &self.map[s..s + len as usize]
    }

    pub fn source_root(&self, i: u32) -> OsString {
        let s = self.source(i);
        wtf8::to_os(self.string(s.root_off, s.root_len))
    }

    /// How many files the source has: files of its folders are stored contiguously.
    pub fn source_file_count(&self, i: u32) -> u64 {
        let s = self.source(i);
        if s.folder_count == 0 {
            return 0;
        }
        let first = self.folder(s.first_folder).first_file as u64;
        let last = self.folder(s.first_folder + s.folder_count - 1);
        let end = last.first_file as u64 + last.file_count as u64;
        // Files follow the order of folders, so the last folder ends the range of the source
        let mut max_end = end;
        for f in s.first_folder..s.first_folder + s.folder_count {
            let r = self.folder(f);
            max_end = max_end.max(r.first_file as u64 + r.file_count as u64);
        }
        max_end - first
    }

    pub fn folder_path(&self, mut i: u32) -> PathBuf {
        let mut parts: Vec<&[u8]> = Vec::new();
        loop {
            let f = self.folder(i);
            parts.push(self.string(f.name_off, f.name_len as u32));
            if f.parent == u32::MAX {
                break;
            }
            i = f.parent;
        }
        let mut bytes = Vec::new();
        for (n, p) in parts.iter().rev().enumerate() {
            if n > 0 && bytes.last() != Some(&b'\\') {
                bytes.push(b'\\');
            }
            bytes.extend_from_slice(p);
        }
        PathBuf::from(wtf8::to_os(&bytes))
    }

    pub fn file_path(&self, i: u32) -> PathBuf {
        let f = self.file(i);
        let mut p = self.folder_path(f.folder);
        p.push(wtf8::to_os(self.string(f.name_off, f.name_len as u32)));
        p
    }

    pub fn set_file_flags(&mut self, i: u32, flags: u8) {
        let o = self.files_off + i as usize * FILE_SIZE + 11;
        if self.map[o] != flags {
            self.map[o] = flags;
            self.dirty = true;
        }
    }

    pub fn set_file_dims(&mut self, i: u32, width: u32, height: u32) {
        let o = self.files_off + i as usize * FILE_SIZE;
        put32(&mut self.map, o + 28, width);
        put32(&mut self.map, o + 32, height);
        self.dirty = true;
    }

    /// A copy of the index with only the sources for which `keep` returned true. Folders, files, their
    /// sizes and flags are carried over without a scan: this is how a folder leaves the source list.
    pub fn retain_sources(&self, keep: impl Fn(u32) -> bool) -> IndexBuilder {
        let mut b = IndexBuilder::default();
        self.copy_sources(&mut b, keep);
        b
    }

    /// Appends to `b` the sources for which `keep` returned true, with their folders and files.
    pub fn copy_sources(&self, b: &mut IndexBuilder, keep: impl Fn(u32) -> bool) {
        for si in (0..self.sources).filter(|&i| keep(i)) {
            let s = self.source(si);
            let (root_off, root_len) = b.add_string(self.string(s.root_off, s.root_len));
            let new_first = b.folders.len() as u32;
            b.sources.push(SourceRec { root_off, root_len, first_folder: new_first, folder_count: s.folder_count, flags: s.flags });
            for fi in s.first_folder..s.first_folder + s.folder_count {
                let f = self.folder(fi);
                let (name_off, name_len) = b.add_string(self.string(f.name_off, f.name_len as u32));
                let new_folder = b.folders.len() as u32;
                // The parent belongs to the same source, so it shifts by the same amount
                let parent = if f.parent == u32::MAX { u32::MAX } else { f.parent - s.first_folder + new_first };
                b.folders.push(FolderRec { parent, name_off, name_len: name_len as u16, first_file: b.files.len() as u32, ..f });
                for i in f.first_file..f.first_file + f.file_count {
                    let r = self.file(i);
                    let (name_off, name_len) = b.add_string(self.string(r.name_off, r.name_len as u32));
                    b.files.push(FileRec { folder: new_folder, name_off, name_len: name_len as u16, ..r });
                }
            }
        }
    }

    /// The source a file belongs to.
    pub fn file_source(&self, i: u32) -> Option<u32> {
        let folder = get32(&self.map, self.files_off + i as usize * FILE_SIZE);
        (0..self.sources).find(|&s| {
            let r = self.source(s);
            (r.first_folder..r.first_folder + r.folder_count).contains(&folder)
        })
    }

    /// Flushes changed pages to disk. Called rarely: the changes reach the file anyway.
    pub fn flush(&mut self) {
        if self.dirty {
            let _ = self.map.flush_async();
            self.dirty = false;
        }
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        self.flush();
    }
}

fn get16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn get32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn get64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn put64(b: &mut [u8], o: usize, v: u64) {
    b[o..o + 8].copy_from_slice(&v.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> IndexBuilder {
        let mut b = IndexBuilder::default();
        let (ro, rl) = b.add_string(br"C:\Pics");
        let (so, sl) = b.add_string(b"sub");
        let (a, al) = b.add_string("а.jpg".as_bytes());
        let (c, cl) = b.add_string(b"b.png");
        b.sources.push(SourceRec { root_off: ro, root_len: rl, first_folder: 0, folder_count: 2, flags: 1 });
        b.folders.push(FolderRec { parent: u32::MAX, name_off: ro, name_len: rl as u16, first_file: 0, file_count: 1, ..Default::default() });
        b.folders.push(FolderRec { parent: 0, name_off: so, name_len: sl as u16, first_file: 1, file_count: 1, ..Default::default() });
        b.files.push(FileRec { folder: 0, name_off: a, name_len: al as u16, format: format::JPEG, size: 100, ..Default::default() });
        b.files.push(FileRec { folder: 1, name_off: c, name_len: cl as u16, format: format::PNG, size: 200, ..Default::default() });
        b
    }

    #[test]
    fn write_open_paths_and_in_place_flags() {
        let dir = std::env::temp_dir().join(format!("wpm-index-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("index.bin");
        std::fs::write(&path, sample().to_bytes()).unwrap();
        {
            let mut idx = Index::open(&path).unwrap();
            assert_eq!(idx.file_count(), 2);
            assert_eq!(idx.file_path(0), PathBuf::from(r"C:\Pics\а.jpg"));
            assert_eq!(idx.file_path(1), PathBuf::from(r"C:\Pics\sub\b.png"));
            assert_eq!(idx.source_file_count(0), 2);
            idx.set_file_flags(1, file_flags::BROKEN);
            idx.set_file_dims(1, 640, 480);
        }
        // Flags and sizes are not part of the CRC, so the index opens again
        let idx = Index::open(&path).unwrap();
        assert_eq!(idx.file_flags(1), file_flags::BROKEN);
        assert_eq!(idx.file(1).width, 640);
        drop(idx);

        // A source is removed without a scan: files, flags and sizes of the others are carried over
        let mut two = sample();
        let (r2, l2) = two.add_string(br"D:\Other");
        let (n2, nl2) = two.add_string(b"c.jpg");
        two.sources.push(SourceRec { root_off: r2, root_len: l2, first_folder: 2, folder_count: 1, flags: 1 });
        two.folders.push(FolderRec { parent: u32::MAX, name_off: r2, name_len: l2 as u16, first_file: 2, file_count: 1, ..Default::default() });
        two.files.push(FileRec { folder: 2, name_off: n2, name_len: nl2 as u16, format: format::JPEG, width: 800, ..Default::default() });
        let two_path = dir.join("two.bin");
        std::fs::write(&two_path, two.to_bytes()).unwrap();
        // The file of an open index is memory-mapped and can be rewritten only after it is closed
        let only_second = Index::open(&two_path).unwrap().retain_sources(|i| i == 1);
        std::fs::write(&two_path, only_second.to_bytes()).unwrap();
        let idx2 = Index::open(&two_path).unwrap();
        assert_eq!((idx2.source_count(), idx2.file_count()), (1, 1));
        assert_eq!(idx2.file_path(0), PathBuf::from(r"D:\Other\c.jpg"));
        assert_eq!(idx2.file(0).width, 800);
        drop(idx2);
        {
            let idx = Index::open(&path).unwrap();
            let same = idx.retain_sources(|_| true);
            assert_eq!(same.files.len(), 2);
            assert_eq!(same.folders[1].parent, 0);

            // An unavailable source is appended after the scanned ones: indices shift
            let mut scanned = only_second;
            idx.copy_sources(&mut scanned, |_| true);
            std::fs::write(&two_path, scanned.to_bytes()).unwrap();
            let merged = Index::open(&two_path).unwrap();
            assert_eq!((merged.source_count(), merged.file_count()), (2, 3));
            assert_eq!(merged.file_path(2), PathBuf::from(r"C:\Pics\sub\b.png"));
            assert_eq!((merged.file_source(0), merged.file_source(2)), (Some(0), Some(1)));
            assert_eq!(merged.file_flags(2), file_flags::BROKEN);
        }

        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        std::fs::write(&path, bytes).unwrap();
        assert!(matches!(Index::open(&path), Err(IndexError::Invalid(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
