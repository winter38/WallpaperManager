//! Full scan of the sources (section 7.1). Each folder is read with one `FindFirstFileExW` using
//! `FIND_FIRST_EX_LARGE_FETCH`; subfolders are walked in parallel by a `rayon` pool of 4 background threads.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rayon::prelude::*;
use serde::Serialize;
use windows::Win32::Foundation::ERROR_NO_MORE_FILES;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    GetFileExInfoStandard, GetFileAttributesExW, GetVolumeInformationW, WIN32_FILE_ATTRIBUTE_DATA, WIN32_FIND_DATAW,
};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
use windows::core::PCWSTR;

use crate::index::{FileRec, FolderRec, IndexBuilder, SourceRec, source_flags};
use crate::paths::wide_long;
use crate::wtf8;

#[derive(Clone, Debug)]
pub struct SourceSpec {
    pub path: PathBuf,
    pub recursive: bool,
}

#[derive(Clone, Debug)]
pub struct ScanConfig {
    pub sources: Vec<SourceSpec>,
    pub skip_hidden: bool,
    pub follow_reparse_points: bool,
    pub min_file_bytes: u64,
    /// Lowercase extension and format. Only formats that have a WIC decoder.
    pub extensions: HashMap<String, u8>,
    /// Paths (full, lowercase, without a trailing `\`) and name patterns with `*` and `?`.
    pub exclude_paths: Vec<String>,
    pub exclude_names: Vec<String>,
    pub threads: usize,
}

/// Scan progress, shared by the scanning threads and whoever displays it.
#[derive(Default)]
pub struct Progress {
    pub dirs: AtomicU64,
    pub files: AtomicU64,
    pub cancel: AtomicBool,
    current: Mutex<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ProgressSnapshot {
    pub dirs: u64,
    pub files: u64,
    pub current: String,
}

impl Progress {
    pub fn snapshot(&self) -> ProgressSnapshot {
        ProgressSnapshot {
            dirs: self.dirs.load(Ordering::Relaxed),
            files: self.files.load(Ordering::Relaxed),
            current: self.current.lock().map(|s| s.clone()).unwrap_or_default(),
        }
    }
}

#[derive(Debug)]
pub struct ScanResult {
    pub builder: IndexBuilder,
    pub elapsed: Duration,
    pub dirs: u64,
    pub files: u64,
    /// Sources whose root did not open.
    pub unavailable: Vec<PathBuf>,
}

struct FileEntry {
    name: Vec<u8>,
    size: u64,
    mtime: u64,
    format: u8,
}

struct DirNode {
    name: Vec<u8>,
    mtime: u64,
    files: Vec<FileEntry>,
    children: Vec<DirNode>,
}

pub fn scan(cfg: &ScanConfig, progress: &Progress) -> ScanResult {
    let start = Instant::now();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(cfg.threads.max(1))
        .thread_name(|i| format!("wpm-scan-{i}"))
        // Background mode lowers CPU and I/O priority: the scan does not get in the user's way
        .start_handler(|_| unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        })
        .build()
        .expect("scan thread pool");

    let sources = dedupe_sources(&cfg.sources);
    let mut builder = IndexBuilder::default();
    let mut unavailable = Vec::new();
    for src in &sources {
        if progress.cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(root_mtime) = dir_mtime(&src.path) else {
            tracing::warn!("source unavailable: {}", src.path.display());
            unavailable.push(src.path.clone());
            continue;
        };
        let root_bytes = wtf8::from_path(&src.path);
        let node = pool.install(|| scan_dir(cfg, progress, &src.path, root_bytes.clone(), root_mtime, src.recursive));

        let mut flags = if src.recursive { source_flags::RECURSIVE } else { 0 };
        if fs_is_ntfs(&src.path) {
            flags |= source_flags::DIR_MTIME_RELIABLE;
        }
        let (root_off, root_len) = builder.add_string(&root_bytes);
        let first_folder = builder.folders.len() as u32;
        flatten(&mut builder, node, u32::MAX, Some((root_off, root_len)));
        let folder_count = builder.folders.len() as u32 - first_folder;
        builder.sources.push(SourceRec { root_off, root_len, first_folder, folder_count, flags });
    }
    ScanResult {
        builder,
        elapsed: start.elapsed(),
        dirs: progress.dirs.load(Ordering::Relaxed),
        files: progress.files.load(Ordering::Relaxed),
        unavailable,
    }
}

/// Sources without ones nested in each other: each file gets into the index once (section 14).
fn dedupe_sources(sources: &[SourceSpec]) -> Vec<SourceSpec> {
    let key = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let mut out: Vec<SourceSpec> = Vec::new();
    for s in sources {
        let k = key(&s.path);
        let covered = sources.iter().any(|o| {
            let ok = key(&o.path);
            o.recursive && ok != k && k.starts_with(&ok) && k[ok.len()..].starts_with('\\')
        });
        let dup = out.iter().any(|o| key(&o.path) == k);
        if !covered && !dup {
            out.push(s.clone());
        }
    }
    out
}

fn scan_dir(cfg: &ScanConfig, progress: &Progress, path: &Path, name: Vec<u8>, mtime: u64, recursive: bool) -> DirNode {
    if progress.cancel.load(Ordering::Relaxed) {
        return DirNode { name, mtime, files: Vec::new(), children: Vec::new() };
    }
    let dirs_done = progress.dirs.fetch_add(1, Ordering::Relaxed);
    if dirs_done % 64 == 0 {
        if let Ok(mut cur) = progress.current.lock() {
            *cur = path.to_string_lossy().into_owned();
        }
    }

    let mut files = Vec::new();
    let mut subdirs: Vec<(Vec<u16>, u64)> = Vec::new();
    let mut pattern = wide_long(path);
    pattern.pop();
    pattern.extend(r"\*".encode_utf16());
    pattern.push(0);

    let mut data = WIN32_FIND_DATAW::default();
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut _,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if let Ok(handle) = handle {
        loop {
            visit_entry(cfg, &data, path, &mut files, &mut subdirs);
            if let Err(e) = unsafe { FindNextFileW(handle, &mut data) } {
                if e.code() != ERROR_NO_MORE_FILES.to_hresult() {
                    tracing::debug!("folder read interrupted: {}: {e}", path.display());
                }
                break;
            }
        }
        unsafe {
            let _ = FindClose(handle);
        }
    } else if let Err(e) = handle {
        tracing::debug!("folder did not open: {}: {e}", path.display());
    }
    progress.files.fetch_add(files.len() as u64, Ordering::Relaxed);

    let children = if recursive {
        subdirs
            .into_par_iter()
            .map(|(wide_name, child_mtime)| {
                // join does not add a second `\` when the source is a drive root (`D:\`).
                // With the `\\?\` prefix Windows does not open a path like `D:\\Folder`.
                let child_path = path.join(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&wide_name));
                let mut bytes = Vec::with_capacity(wide_name.len());
                wtf8::encode_wide(&wide_name, &mut bytes);
                scan_dir(cfg, progress, &child_path, bytes, child_mtime, true)
            })
            .collect()
    } else {
        Vec::new()
    };
    DirNode { name, mtime, files, children }
}

fn visit_entry(
    cfg: &ScanConfig,
    d: &WIN32_FIND_DATAW,
    parent: &Path,
    files: &mut Vec<FileEntry>,
    subdirs: &mut Vec<(Vec<u16>, u64)>,
) {
    let len = d.cFileName.iter().position(|&c| c == 0).unwrap_or(d.cFileName.len());
    let name = &d.cFileName[..len];
    if name == [b'.' as u16] || name == [b'.' as u16, b'.' as u16] {
        return;
    }
    let attrs = d.dwFileAttributes;
    if cfg.skip_hidden && (attrs & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0)) != 0 {
        return;
    }
    if !cfg.follow_reparse_points && (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
        return;
    }
    let mtime = ((d.ftLastWriteTime.dwHighDateTime as u64) << 32) | d.ftLastWriteTime.dwLowDateTime as u64;
    let name_str = String::from_utf16_lossy(name);
    if is_excluded(cfg, parent, &name_str) {
        return;
    }
    if attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
        subdirs.push((name.to_vec(), mtime));
        return;
    }
    let size = ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64;
    if size < cfg.min_file_bytes {
        return;
    }
    let Some(dot) = name_str.rfind('.') else { return };
    let Some(&format) = cfg.extensions.get(&name_str[dot + 1..].to_ascii_lowercase()) else { return };
    let mut bytes = Vec::with_capacity(name.len());
    wtf8::encode_wide(name, &mut bytes);
    files.push(FileEntry { name: bytes, size, mtime, format });
}

fn is_excluded(cfg: &ScanConfig, parent: &Path, name: &str) -> bool {
    if cfg.exclude_names.is_empty() && cfg.exclude_paths.is_empty() {
        return false;
    }
    let lower = name.to_lowercase();
    if cfg.exclude_names.iter().any(|p| wildcard(p, &lower)) {
        return true;
    }
    if !cfg.exclude_paths.is_empty() {
        let full = format!("{}\\{}", parent.to_string_lossy().trim_end_matches('\\'), lower).to_lowercase();
        return cfg.exclude_paths.iter().any(|p| full == *p);
    }
    false
}

/// Matches against a pattern with `*` and `?`; both arguments are lowercase.
pub fn wildcard(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Lays the tree out into tables: a folder, then its files in a row, then its subfolders.
fn flatten(b: &mut IndexBuilder, node: DirNode, parent: u32, root_name: Option<(u32, u32)>) {
    let (name_off, name_len) = match root_name {
        Some(r) => r,
        None => b.add_string(&node.name),
    };
    let idx = b.folders.len() as u32;
    let first_file = b.files.len() as u32;
    b.folders.push(FolderRec {
        parent,
        name_off,
        name_len: name_len as u16,
        flags: 0,
        mtime: node.mtime,
        first_file,
        file_count: node.files.len() as u32,
    });
    for f in node.files {
        let (off, len) = b.add_string(&f.name);
        b.files.push(FileRec {
            folder: idx,
            name_off: off,
            name_len: len as u16,
            format: f.format,
            flags: 0,
            size: f.size,
            mtime: f.mtime,
            width: 0,
            height: 0,
        });
    }
    for c in node.children {
        flatten(b, c, idx, None);
    }
}

fn dir_mtime(path: &Path) -> Option<u64> {
    let wide = wide_long(path);
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    unsafe { GetFileAttributesExW(PCWSTR(wide.as_ptr()), GetFileExInfoStandard, &mut data as *mut _ as *mut _) }.ok()?;
    if data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
        return None;
    }
    Some(((data.ftLastWriteTime.dwHighDateTime as u64) << 32) | data.ftLastWriteTime.dwLowDateTime as u64)
}

fn fs_is_ntfs(path: &Path) -> bool {
    let s = path.to_string_lossy();
    let root: String = if s.len() >= 3 && s.as_bytes()[1] == b':' { format!("{}\\", &s[..2]) } else { return false };
    let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
    let mut fs = [0u16; 32];
    let ok = unsafe { GetVolumeInformationW(PCWSTR(wide.as_ptr()), None, None, None, None, Some(&mut fs)) }.is_ok();
    ok && String::from_utf16_lossy(&fs[..fs.iter().position(|&c| c == 0).unwrap_or(0)]) == "NTFS"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matches() {
        assert!(wildcard("*.tmp", "a.tmp"));
        assert!(wildcard("thumbs.db", "thumbs.db"));
        assert!(wildcard("img_??.jpg", "img_01.jpg"));
        assert!(!wildcard("*.tmp", "a.jpg"));
        assert!(wildcard("*", ""));
    }

    #[test]
    fn nested_sources_are_merged() {
        let s = |p: &str, r: bool| SourceSpec { path: PathBuf::from(p), recursive: r };
        let out = dedupe_sources(&[s(r"D:\Pics", true), s(r"D:\Pics\Cats", true), s(r"D:\Pics2", true), s(r"d:\pics\", true)]);
        let paths: Vec<_> = out.iter().map(|s| s.path.to_string_lossy().into_owned()).collect();
        assert_eq!(paths, vec![r"D:\Pics", r"D:\Pics2"]);
    }
}
