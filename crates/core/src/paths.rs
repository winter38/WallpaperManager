//! Where the program data lives and how to pass long paths to Win32.

use std::io;
use std::path::{Path, PathBuf};

/// Where the data ended up and why: for the log, which is not open yet when the folder is chosen.
#[derive(Debug, Clone)]
pub struct DataDirInfo {
    pub dir: PathBuf,
    /// The folder next to the exe is not writable, so the fallback in `%LOCALAPPDATA%` is used.
    pub fallback: bool,
    /// Where the data of an earlier version was copied from, if it was.
    pub migrated_from: Option<PathBuf>,
}

static DATA_DIR: std::sync::OnceLock<DataDirInfo> = std::sync::OnceLock::new();

/// The former data location: `%LOCALAPPDATA%\WallpaperManager`.
fn legacy_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("WallpaperManager")
}

/// Data lives next to the program, in the `data` folder (section 5). All writes then go to the drive
/// the program was installed on, and the folder can be moved as a whole. If it is not writable
/// (for example, the program is in `Program Files`), `%LOCALAPPDATA%\WallpaperManager` is used.
pub fn data_dir_info() -> &'static DataDirInfo {
    DATA_DIR.get_or_init(|| {
        if cfg!(test) {
            // Tests must not see the data of the installed program
            let dir = std::env::temp_dir().join(format!("wpm-data-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&dir);
            return DataDirInfo { dir, fallback: false, migrated_from: None };
        }
        let portable = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|p| p.join("data")));
        if let Some(dir) = portable.filter(|d| writable(d)) {
            let migrated_from = migrate_legacy(&dir);
            return DataDirInfo { dir, fallback: false, migrated_from };
        }
        let dir = legacy_dir();
        let _ = std::fs::create_dir_all(&dir);
        DataDirInfo { dir, fallback: true, migrated_from: None }
    })
}

pub fn data_dir() -> PathBuf {
    data_dir_info().dir.clone()
}

/// Whether the folder can be created and a file written to it.
fn writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// First run with data next to the exe: copies settings, state and index from the former folder, so
/// that sources need not be added again. Rendered pictures and logs are not copied.
/// The former folder is not deleted: the program itself may be installed there.
fn migrate_legacy(dir: &Path) -> Option<PathBuf> {
    let old = legacy_dir();
    if dir.join("settings.json").exists() || !old.join("settings.json").exists() || old == *dir {
        return None;
    }
    for name in ["settings.json", "state.json", "index.bin", "favorites.txt", "blacklist.txt"] {
        let from = old.join(name);
        if from.exists() {
            let _ = std::fs::copy(&from, dir.join(name));
        }
    }
    Some(old)
}

pub fn render_dir() -> PathBuf {
    let dir = data_dir().join("render");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn logs_dir() -> PathBuf {
    let dir = data_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// The path in UTF-16 with a trailing zero. Absolute paths get the `\\?\` prefix, so they work even
/// beyond `MAX_PATH`. The prefix turns off normalization, so slashes are replaced here.
pub fn wide_long(path: &Path) -> Vec<u16> {
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str())
        .map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c })
        .collect();
    let mut out = if starts_with(&wide, r"\\?\") || starts_with(&wide, r"\\.\") {
        wide
    } else if starts_with(&wide, r"\\") {
        let mut v: Vec<u16> = r"\\?\UNC".encode_utf16().collect();
        v.extend_from_slice(&wide[1..]);
        v
    } else if wide.len() >= 3 && wide[1] == b':' as u16 && wide[2] == b'\\' as u16 {
        let mut v: Vec<u16> = r"\\?\".encode_utf16().collect();
        v.extend_from_slice(&wide);
        v
    } else {
        wide
    };
    out.push(0);
    out
}

fn starts_with(wide: &[u16], prefix: &str) -> bool {
    let p: Vec<u16> = prefix.encode_utf16().collect();
    wide.len() >= p.len() && wide[..p.len()] == p[..]
}

/// Writes a whole file: to a temporary one first, then flush and replace (MoveFileExW with replace).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
    ));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}
