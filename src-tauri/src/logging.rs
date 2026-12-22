//! The log in the `logs` subfolder of the data folder: rotation of 5 files of 1 MB (section 5).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Mutex;

const MAX_BYTES: u64 = 1 << 20;
const KEEP: usize = 5;

struct Rotating {
    dir: PathBuf,
    file: Option<File>,
    size: u64,
}

impl Rotating {
    fn name(&self, n: usize) -> PathBuf {
        if n == 0 { self.dir.join("wpm.log") } else { self.dir.join(format!("wpm.{n}.log")) }
    }

    fn open(&mut self) {
        self.file = OpenOptions::new().create(true).append(true).open(self.name(0)).ok();
        self.size = self.file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
    }

    /// wpm.log becomes wpm.1.log, wpm.1.log becomes wpm.2.log and so on; the oldest one is deleted.
    fn rotate(&mut self) {
        self.file = None;
        let _ = std::fs::remove_file(self.name(KEEP - 1));
        for n in (0..KEEP - 1).rev() {
            let _ = std::fs::rename(self.name(n), self.name(n + 1));
        }
        self.open();
    }
}

impl Write for Rotating {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.size > 0 && self.size + buf.len() as u64 > MAX_BYTES {
            self.rotate();
        }
        match self.file.as_mut() {
            Some(f) => {
                let n = f.write(buf)?;
                self.size += n as u64;
                Ok(n)
            }
            // The log is unavailable: the program carries on without it
            None => Ok(buf.len()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), |f| f.flush())
    }
}

/// Log time is local, not UTC: easier to match with what happened on the computer.
struct LocalTime;

impl tracing_subscriber::fmt::time::FormatTime for LocalTime {
    fn format_time(&self, w: &mut tracing_subscriber::fmt::format::Writer<'_>) -> std::fmt::Result {
        write!(w, "{}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"))
    }
}

pub fn init() {
    let dir = wpm_core::paths::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    let mut w = Rotating { dir, file: None, size: 0 };
    w.open();
    tracing_subscriber::fmt()
        .with_writer(Mutex::new(w))
        .with_ansi(false)
        .with_timer(LocalTime)
        .with_max_level(tracing::Level::INFO)
        .init();
    std::panic::set_hook(Box::new(|info| tracing::error!("паника: {info}")));

    let data = wpm_core::paths::data_dir_info();
    tracing::info!("данные: {}", data.dir.display());
    if data.fallback {
        tracing::warn!("в папку программы писать нельзя, данные лежат в запасной папке");
    }
    if let Some(old) = &data.migrated_from {
        tracing::info!("настройки, состояние и индекс перенесены из {}", old.display());
    }
}
