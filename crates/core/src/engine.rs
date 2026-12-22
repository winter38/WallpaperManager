//! The `engine` thread (section 4.2): owns the index, cycle, state and timer, and receives
//! commands through a channel. Without commands it sleeps until the nearest timer: a wallpaper change,
//! the end of a pause or a delayed `state.json` write. During a scan it wakes 4 times a second for progress.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::i18n::tr;
use crate::index::{Index, IndexBuilder, IndexError, file_flags, source_flags};
use crate::lists::{Deck, PathList};
use crate::picker::{Cycle, random_key};
use crate::render::{Fit, RenderError, RenderInfo, RenderOptions, Wic, parse_color};
use crate::scanner::{self, Progress, ProgressSnapshot, ScanConfig, SourceSpec};
use crate::settings::Settings;
use crate::state::State;
#[cfg(test)]
use self::tests::FakeDesktop as Desktop;
#[cfg(not(test))]
use crate::wallpaper::Desktop;
use crate::wallpaper::Monitor;

/// How many files in a row one pick attempt may skip because of their flags (section 8.2).
const MAX_SKIPPED: u32 = 10_000;
/// How many failed renders in a row are allowed before giving up.
const MAX_RENDER_FAILURES: u32 = 20;
const STATE_SAVE_EVERY: Duration = Duration::from_secs(60);
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

pub enum PauseKind {
    Hour,
    UntilRestart,
}

/// Which monitor a command applies to.
#[derive(Clone, Debug)]
pub enum Target {
    All,
    Monitor(String),
    /// The monitor under the mouse cursor: this is how hotkeys work.
    Cursor,
}

/// Favorites and blacklist, newest entries first.
#[derive(Clone, Debug, Serialize, Default)]
pub struct Lists {
    pub favorites: Vec<String>,
    pub blacklist: Vec<String>,
}

pub enum Command {
    Next(Target),
    Prev(Target),
    /// Add the current picture to favorites or remove it. `notify`: send `Event::Notice`.
    Favorite { target: Target, notify: bool },
    /// Stop showing the current picture and put up another one right away.
    Blacklist { target: Target, notify: bool },
    Lists(Sender<Lists>),
    /// Send `Event::Status` again.
    Refresh,
    RemoveFavorite(String),
    RemoveBlacklisted(String),
    Pause(PauseKind),
    Resume,
    Rescan,
    Settings(Settings),
    Status(Sender<Status>),
    /// Save the state and stop the thread. The reply comes once everything is written.
    Quit(Sender<()>),
}

/// What the core tells the app. The app decides who gets to see it.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Event {
    Status(Status),
    ScanProgress(ProgressSnapshot),
    Warning(String),
    /// A short reply to an action made outside the window: with a hotkey or from the tray.
    Notice(String),
}

#[derive(Clone, Debug, Serialize)]
pub struct MonitorStatus {
    #[serde(flatten)]
    pub monitor: Monitor,
    pub current: Option<String>,
    /// The rendered file that is on screen now: the window uses it for the preview.
    pub image: Option<String>,
    /// The current picture is in favorites.
    pub favorite: bool,
    /// Whether the "Previous" button has anywhere to go back to.
    pub has_prev: bool,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct SourceStatus {
    pub path: String,
    pub files: u64,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct LastScan {
    pub elapsed_ms: u64,
    pub files: u64,
    pub dirs: u64,
    pub finished_ms: i64,
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Status {
    pub monitors: Vec<MonitorStatus>,
    pub paused: bool,
    /// End of the pause (Unix ms). A pause without an end lasts until the program restarts.
    pub paused_until_ms: Option<i64>,
    pub next_change_ms: Option<i64>,
    pub scanning: Option<ProgressSnapshot>,
    pub files: u64,
    pub folders: u64,
    pub sources: Vec<SourceStatus>,
    pub cycle_shown: u64,
    pub last_scan: Option<LastScan>,
    pub warning: Option<String>,
    pub extensions: Vec<String>,
    pub favorites: u64,
    pub blacklisted: u64,
}

/// What the user has to know. The text is made when it is shown, so it follows a language change.
#[derive(Clone, Debug, PartialEq)]
enum Warning {
    Slideshow,
    NoPictures,
    NoExplorer,
    NotOurs,
    ListNotSaved(String),
    WallpaperRejected(String),
    RenderNotSaved(String),
    FavoritesEmpty,
    FavoritesUnavailable,
    SourcesOffline,
    RenderFailures,
    TooFewMatches,
}

impl Warning {
    fn text(&self) -> String {
        let (ru, en, detail) = match self {
            Warning::Slideshow => (
                "Включено слайд-шоу Windows. Пока оно включено, программа обои не меняет.",
                "The Windows slideshow is on. While it is on, the program does not change wallpapers.",
                None,
            ),
            Warning::NoPictures => ("В источниках не найдено ни одной картинки.", "No pictures were found in the sources.", None),
            Warning::NoExplorer => (
                "Проводник Windows не отвечает, обои не меняются.",
                "Windows Explorer is not responding, so wallpapers do not change.",
                None,
            ),
            Warning::NotOurs => (
                "На этом мониторе обои поставила не программа",
                "The wallpaper on this monitor was not set by the program",
                None,
            ),
            Warning::ListNotSaved(e) => ("Не удалось записать список на диск", "The list could not be saved to disk", Some(e)),
            Warning::WallpaperRejected(e) => ("Windows не приняла обои", "Windows rejected the wallpaper", Some(e)),
            Warning::RenderNotSaved(e) => ("Не удалось сохранить готовую картинку", "The rendered picture could not be saved", Some(e)),
            Warning::FavoritesEmpty => (
                "В избранном пока пусто, поэтому обои не меняются.",
                "Favorites are empty, so wallpapers do not change.",
                None,
            ),
            Warning::FavoritesUnavailable => (
                "Картинки из избранного не открываются. Проверьте, подключены ли диски.",
                "Favorite pictures cannot be opened. Check that the drives are connected.",
                None,
            ),
            Warning::SourcesOffline => (
                "Папки-источники не подключены, обои не меняются.",
                "The source folders are not connected, so wallpapers do not change.",
                None,
            ),
            Warning::RenderFailures => (
                "Не открылись 20 картинок подряд. Проверьте, подключены ли папки-источники.",
                "20 pictures in a row could not be opened. Check that the source folders are connected.",
                None,
            ),
            Warning::TooFewMatches => ("Фильтрам подходит слишком мало картинок", "Too few pictures match the filters", None),
        };
        match detail {
            Some(d) => format!("{}: {d}", tr(ru, en)),
            None => tr(ru, en).into(),
        }
    }
}

#[derive(Debug)]
enum ShowError {
    Render(RenderError),
    Set(windows::core::Error),
}

/// The monitor that contains the given desktop point.
fn monitor_at(monitors: &[Monitor], x: i32, y: i32) -> Option<&Monitor> {
    monitors.iter().find(|m| x >= m.x && y >= m.y && x < m.x + m.width as i32 && y < m.y + m.height as i32)
}

/// Normalized form of a source path, for comparison.
fn source_key(p: &str) -> String {
    p.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// A delay between monitors that lets all `monitors` change within one interval.
/// Otherwise the next timer change would cancel the delayed ones, and the far monitors would never change.
fn fitting_delay(delay: Duration, interval: Duration, monitors: usize) -> Duration {
    delay.min(interval / monitors.max(1) as u32)
}

/// Copies unavailable sources from the old index into the new one (section 7.5): the drive is
/// disconnected, but its pictures must stay so that it need not be scanned again once it is back.
fn keep_unavailable(builder: &mut IndexBuilder, unavailable: &[PathBuf]) {
    if unavailable.is_empty() {
        return;
    }
    // A second mapping of the same file: the core holds its own meanwhile. Closed before the file is replaced
    let Ok(old) = Index::open(&index_path()) else { return };
    let keys: Vec<String> = unavailable.iter().map(|p| source_key(&p.to_string_lossy())).collect();
    let before = builder.files.len();
    old.copy_sources(builder, |i| keys.contains(&source_key(&old.source_root(i).to_string_lossy())));
    tracing::info!("sources unavailable, their pictures stay in the index: {}", builder.files.len() - before);
}

/// Rendered file for a monitor: `render\<id hash>-<a|b>.jpg`.
fn render_file(monitor_id: &str, slot: char) -> PathBuf {
    crate::paths::render_dir().join(format!("{:016x}-{slot}.jpg", fnv(monitor_id)))
}

enum Msg {
    Cmd(Command),
    ScanDone { tmp: Option<PathBuf>, cancelled: bool, stats: LastScan },
}

/// Handle for sending commands to the `engine` thread.
#[derive(Clone)]
pub struct Engine {
    tx: Sender<Msg>,
}

impl Engine {
    /// Starts the thread. It calls `notify` on every event.
    pub fn start(settings: Settings, notify: Box<dyn Fn(Event) + Send>) -> Engine {
        let (tx, rx) = mpsc::channel();
        let tx2 = tx.clone();
        thread::Builder::new()
            .name("wpm-engine".into())
            .spawn(move || run(settings, notify, tx2, rx))
            .expect("engine thread");
        Engine { tx }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(Msg::Cmd(cmd));
    }

    pub fn status(&self) -> Option<Status> {
        let (tx, rx) = mpsc::channel();
        self.send(Command::Status(tx));
        rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    pub fn lists(&self) -> Option<Lists> {
        let (tx, rx) = mpsc::channel();
        self.send(Command::Lists(tx));
        rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    /// Saves the state and waits for the thread to finish (5 seconds at most).
    pub fn quit(&self) {
        let (tx, rx) = mpsc::channel();
        self.send(Command::Quit(tx));
        let _ = rx.recv_timeout(Duration::from_secs(5));
    }
}

/// Result of trying to put up a picture from a known path.
enum Shown {
    Yes,
    /// The picture did not open; another one may be tried.
    Skip,
    /// Windows rejected the wallpaper or the result was not written: other pictures will not help.
    Abort,
}

enum Pause {
    None,
    Until(SystemTime),
    Forever,
}

struct Core {
    settings: Settings,
    notify: Box<dyn Fn(Event) + Send>,
    tx: Sender<Msg>,
    wic: Option<Wic>,
    desktop: Option<Desktop>,
    extensions: HashMap<String, u8>,
    index: Option<Index>,
    source_status: Vec<SourceStatus>,
    cycle: Cycle,
    state: State,
    favorites: PathList,
    blacklist: PathList,
    deck: Deck,
    state_dirty: bool,
    last_save: Instant,
    monitors: Vec<Monitor>,
    pause: Pause,
    next_change: SystemTime,
    /// Delayed changes of single monitors: "all at once" mode with a delay between monitors.
    delayed: Vec<(SystemTime, String)>,
    /// Which monitor is next in "one by one" mode.
    turn: usize,
    scanning: Option<Arc<Progress>>,
    scan_queued: bool,
    last_progress: Instant,
    last_scan: Option<LastScan>,
    warning: Option<Warning>,
}

fn index_path() -> PathBuf {
    crate::paths::data_dir().join("index.bin")
}

fn run(settings: Settings, notify: Box<dyn Fn(Event) + Send>, tx: Sender<Msg>, rx: Receiver<Msg>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        // Monitor sizes are needed in physical pixels
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let mut core = Core::new(settings, notify, tx);
    core.startup();

    loop {
        let timeout = core.next_wake().saturating_duration_since(Instant::now());
        match rx.recv_timeout(timeout) {
            Ok(Msg::Cmd(Command::Quit(done))) => {
                core.shutdown();
                let _ = done.send(());
                break;
            }
            Ok(msg) => core.handle(msg),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                core.shutdown();
                break;
            }
        }
        core.tick();
    }
    drop(core);
    unsafe { CoUninitialize() };
}

impl Core {
    fn new(settings: Settings, notify: Box<dyn Fn(Event) + Send>, tx: Sender<Msg>) -> Core {
        let interval = Duration::from_secs(settings.interval_sec as u64);
        Core {
            settings,
            notify,
            tx,
            wic: None,
            desktop: None,
            extensions: HashMap::new(),
            index: None,
            source_status: Vec::new(),
            cycle: Cycle::new(0),
            state: State::default(),
            favorites: PathList::default(),
            blacklist: PathList::default(),
            deck: Deck::default(),
            state_dirty: false,
            last_save: Instant::now(),
            monitors: Vec::new(),
            pause: Pause::None,
            next_change: SystemTime::now() + interval,
            delayed: Vec::new(),
            turn: 0,
            scanning: None,
            scan_queued: false,
            last_progress: Instant::now(),
            last_scan: None,
            warning: None,
        }
    }

    fn startup(&mut self) {
        match Wic::new() {
            Ok(w) => {
                self.extensions = w.supported_extensions().into_iter().collect();
                self.wic = Some(w);
            }
            Err(e) => tracing::error!("WIC was not created: {e}"),
        }
        match Desktop::new() {
            Ok(d) => {
                self.monitors = d.monitors();
                if d.slideshow_enabled() {
                    self.warning = Some(Warning::Slideshow);
                }
                self.desktop = Some(d);
            }
            Err(e) => tracing::error!("IDesktopWallpaper was not created: {e}"),
        }
        self.state = State::load();
        self.favorites = PathList::load(crate::paths::data_dir().join("favorites.txt"));
        self.blacklist = PathList::load(crate::paths::data_dir().join("blacklist.txt"));
        match Index::open(&index_path()) {
            Ok(idx) => self.set_index(idx),
            Err(IndexError::Missing) => {
                if !self.settings.sources.is_empty() {
                    self.start_scan();
                }
            }
            Err(e) => {
                tracing::warn!("{e}; starting a full scan");
                let _ = std::fs::remove_file(index_path());
                self.start_scan();
            }
        }
        self.emit_status();
    }

    fn shutdown(&mut self) {
        if let Some(p) = &self.scanning {
            p.cancel.store(true, Ordering::Relaxed);
        }
        self.save_state(true);
        if let Some(idx) = &mut self.index {
            idx.flush();
        }
    }

    fn set_index(&mut self, idx: Index) {
        let n = idx.file_count() as u64;
        self.source_status = (0..idx.source_count())
            .map(|i| SourceStatus { path: idx.source_root(i).to_string_lossy().into_owned(), files: idx.source_file_count(i) })
            .collect();
        // The cycle continues from the same position if the file count has not changed (section 8.1)
        self.cycle = match self.state.cycle.take() {
            Some(c) if c.n == n => c,
            _ => Cycle::new(n),
        };
        self.state.cycle = Some(self.cycle.clone());
        self.state_dirty = true;
        self.index = Some(idx);
        if n == 0 && !self.settings.sources.is_empty() && self.scanning.is_none() {
            self.warning = Some(Warning::NoPictures);
        } else if self.warning == Some(Warning::NoPictures) {
            self.warning = None;
        }
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(self.settings.interval_sec.max(10) as u64)
    }

    fn next_wake(&self) -> Instant {
        let now_sys = SystemTime::now();
        let now = Instant::now();
        let until = |t: SystemTime| now + t.duration_since(now_sys).unwrap_or(Duration::ZERO);
        let mut wake = now + Duration::from_secs(3600);
        match self.pause {
            Pause::None => {
                wake = wake.min(until(self.next_change));
                if let Some(t) = self.delayed.iter().map(|(t, _)| *t).min() {
                    wake = wake.min(until(t));
                }
            }
            Pause::Until(t) => wake = wake.min(until(t)),
            Pause::Forever => {}
        }
        if self.state_dirty {
            wake = wake.min(self.last_save + STATE_SAVE_EVERY);
        }
        if self.scanning.is_some() {
            wake = wake.min(self.last_progress + PROGRESS_EVERY);
        }
        wake
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Cmd(Command::Next(target)) => {
                if matches!(target, Target::All) {
                    self.manual_change(None, |core, _| core.change(None, true));
                } else if let Some(id) = self.resolve(&target) {
                    self.manual_change(Some(&id), |core, id| core.change(id, true));
                }
            }
            Msg::Cmd(Command::Prev(target)) => {
                let only = if matches!(target, Target::All) { None } else { self.resolve(&target) };
                if only.is_some() || matches!(target, Target::All) {
                    self.manual_change(only.as_deref(), |core, id| {
                        for m in core.ready_monitors(id) {
                            core.step_history(&m, true);
                        }
                    });
                }
            }
            Msg::Cmd(Command::Favorite { target, notify }) => {
                if let Some((_, path)) = self.current_picture(&target, notify) {
                    let liked = self.favorites.contains(&path);
                    let saved = if liked { self.favorites.remove(&path) } else { self.favorites.add(&path) };
                    self.list_saved(saved, if liked { tr("Убрано из избранного", "Removed from favorites") } else { tr("В избранном", "Added to favorites") }, &path, notify);
                }
            }
            Msg::Cmd(Command::Blacklist { target, notify }) => {
                if let Some((id, path)) = self.current_picture(&target, notify) {
                    let saved = self.blacklist.add(&path).and_then(|_| self.favorites.remove(&path));
                    self.list_saved(saved, tr("Больше не показывается", "Will not be shown again"), &path, notify);
                    self.manual_change(Some(&id), |core, id| core.change(id, false));
                }
            }
            Msg::Cmd(Command::Refresh) => self.emit_status(),
            Msg::Cmd(Command::Lists(reply)) => {
                let rev = |l: &PathList| l.items().iter().rev().cloned().collect();
                let _ = reply.send(Lists { favorites: rev(&self.favorites), blacklist: rev(&self.blacklist) });
            }
            Msg::Cmd(Command::RemoveFavorite(path)) => {
                let saved = self.favorites.remove(&path);
                self.list_saved(saved, "", &path, false);
            }
            Msg::Cmd(Command::RemoveBlacklisted(path)) => {
                let saved = self.blacklist.remove(&path);
                self.list_saved(saved, "", &path, false);
            }
            Msg::Cmd(Command::Pause(kind)) => {
                self.delayed.clear();
                self.pause = match kind {
                    PauseKind::Hour => Pause::Until(SystemTime::now() + Duration::from_secs(3600)),
                    PauseKind::UntilRestart => Pause::Forever,
                };
                self.emit_status();
            }
            Msg::Cmd(Command::Resume) => {
                self.resume();
                self.emit_status();
            }
            Msg::Cmd(Command::Rescan) => {
                self.start_scan();
                self.emit_status();
            }
            Msg::Cmd(Command::Settings(s)) => self.apply_settings(s),
            Msg::Cmd(Command::Status(reply)) => {
                let _ = reply.send(self.status());
            }
            Msg::Cmd(Command::Quit(_)) => {}
            Msg::ScanDone { tmp, cancelled, stats } => self.finish_scan(tmp, cancelled, stats),
        }
    }

    /// Scheduled work: timer change, end of a pause, state saving, scan progress.
    fn tick(&mut self) {
        let now = SystemTime::now();
        if let Pause::Until(t) = self.pause {
            if now >= t {
                self.resume();
                self.emit_status();
            }
        }
        if matches!(self.pause, Pause::None) && now >= self.next_change {
            self.scheduled_change();
            // Changes missed during sleep or hibernation are not caught up: the countdown restarts from now
            self.next_change = SystemTime::now() + self.interval();
            self.emit_status();
        }
        if matches!(self.pause, Pause::None) && self.delayed.iter().any(|(t, _)| *t <= now) {
            let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.delayed).into_iter().partition(|(t, _)| *t <= now);
            self.delayed = rest;
            for (_, id) in due {
                self.change(Some(&id), false);
            }
            self.emit_status();
        }
        if self.state_dirty && self.last_save.elapsed() >= STATE_SAVE_EVERY {
            self.save_state(false);
        }
        if let Some(p) = &self.scanning {
            if self.last_progress.elapsed() >= PROGRESS_EVERY {
                self.last_progress = Instant::now();
                (self.notify)(Event::ScanProgress(p.snapshot()));
            }
        }
    }

    fn resume(&mut self) {
        self.pause = Pause::None;
        // After a pause the next change follows the schedule instead of happening at once
        if self.next_change <= SystemTime::now() {
            self.next_change = SystemTime::now() + self.interval();
        }
    }

    fn apply_settings(&mut self, s: Settings) {
        let filters_changed = s.exclude != self.settings.exclude
            || s.skip_hidden != self.settings.skip_hidden
            || s.follow_reparse_points != self.settings.follow_reparse_points
            || s.min_file_kb != self.settings.min_file_kb
            || s.formats != self.settings.formats;
        let scan_changed = filters_changed || s.sources != self.settings.sources;
        let interval_changed = s.interval_sec != self.settings.interval_sec;
        if s.change_order != self.settings.change_order || s.change_delay_sec != self.settings.change_delay_sec {
            self.delayed.clear();
        }
        let look_changed = s.fit != self.settings.fit || s.fit_background != self.settings.fit_background || s.jpeg_quality != self.settings.jpeg_quality;
        self.settings = s;
        if look_changed {
            self.rerender_current();
        }
        if interval_changed {
            self.next_change = SystemTime::now() + self.interval();
        }
        // If folders were only removed or turned off, no scan is needed: they are cut out of the index
        if scan_changed && (filters_changed || !self.drop_sources_from_index()) {
            if let Some(p) = &self.scanning {
                p.cancel.store(true, Ordering::Relaxed);
            }
            self.start_scan();
        }
        self.emit_status();
    }

    /// Keeps only the enabled sources from the settings in the index, without touching the disk. Returns
    /// false if a scan is unavoidable: one is already running, there is no index, or the settings have
    /// a source the index lacks (new, enabled again, or with a different subfolder flag).
    fn drop_sources_from_index(&mut self) -> bool {
        if self.scanning.is_some() {
            return false;
        }
        let Some(idx) = &self.index else { return false };
        let mut keep = Vec::new();
        for src in self.settings.sources.iter().filter(|s| s.enabled) {
            let k = source_key(&src.path);
            let found = (0..idx.source_count()).find(|&i| {
                source_key(&idx.source_root(i).to_string_lossy()) == k && (idx.source(i).flags & source_flags::RECURSIVE != 0) == src.recursive
            });
            match found {
                Some(i) => keep.push(i),
                None => return false,
            }
        }
        if keep.len() as u32 == idx.source_count() {
            return true;
        }
        let builder = idx.retain_sources(|i| keep.contains(&i));
        let removed = idx.source_count() as usize - keep.len();
        match builder.write_tmp(&index_path()) {
            Ok(tmp) => {
                tracing::info!("sources removed from the index: {removed}, files left: {}", builder.files.len());
                self.replace_index(tmp);
                true
            }
            Err(e) => {
                tracing::error!("index without the removed sources was not written: {e}");
                false
            }
        }
    }

    // ---------- changing wallpapers ----------

    /// Recreates `Desktop` if Explorer was restarted or was not ready at startup.
    fn ensure_desktop(&mut self) -> bool {
        if self.desktop.as_ref().is_some_and(|d| d.alive()) {
            return true;
        }
        match Desktop::new() {
            Ok(d) if d.alive() => {
                tracing::info!("reconnected to Explorer");
                self.desktop = Some(d);
                true
            }
            other => {
                if let Err(e) = other {
                    tracing::error!("IDesktopWallpaper was not created: {e}");
                }
                self.desktop = None;
                self.warn(Warning::NoExplorer);
                false
            }
        }
    }

    /// Timer change that follows the configured order (section 10): all monitors at once, all in turn
    /// with a delay, or a single monitor, the next one in the circle.
    fn scheduled_change(&mut self) {
        let one_by_one = self.settings.change_order == "one_by_one";
        let delay = Duration::from_secs(self.settings.change_delay_sec as u64);
        if !one_by_one && delay.is_zero() {
            self.change(None, false);
            return;
        }
        if !self.ensure_desktop() {
            return;
        }
        if let Some(d) = &self.desktop {
            self.monitors = d.monitors();
        }
        let ids: Vec<String> = self.monitors.iter().map(|m| m.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        if one_by_one {
            let id = ids[self.turn % ids.len()].clone();
            self.turn = (self.turn + 1) % ids.len();
            self.change(Some(&id), false);
        } else {
            let delay = fitting_delay(delay, self.interval(), ids.len());
            let now = SystemTime::now();
            self.delayed.clear();
            for (k, id) in ids.iter().enumerate().skip(1) {
                self.delayed.push((now + delay * k as u32, id.clone()));
            }
            self.change(Some(&ids[0]), false);
        }
    }

    /// A change requested by the user: delayed changes of these monitors are cancelled and the timer
    /// countdown restarts, so that the chosen picture does not vanish right away.
    fn manual_change(&mut self, only: Option<&str>, act: impl FnOnce(&mut Core, Option<&str>)) {
        self.delayed.retain(|(_, id)| only.is_some_and(|o| o != id));
        act(self, only);
        self.next_change = SystemTime::now() + self.interval();
        self.emit_status();
    }

    /// The monitor a command applies to.
    fn resolve(&mut self, target: &Target) -> Option<String> {
        match target {
            Target::All => None,
            Target::Monitor(id) => Some(id.clone()),
            Target::Cursor => {
                if !self.ensure_desktop() {
                    return None;
                }
                self.monitors = self.desktop.as_ref()?.monitors();
                let mut p = POINT::default();
                unsafe { GetCursorPos(&mut p) }.ok()?;
                monitor_at(&self.monitors, p.x, p.y).map(|m| m.id.clone())
            }
        }
    }

    /// The monitor and the picture the program put on it. If the wallpaper was changed in Windows since
    /// then, the screen shows another picture, and the remembered one must not be marked.
    fn current_picture(&mut self, target: &Target, notify: bool) -> Option<(String, String)> {
        let id = self.resolve(target)?;
        if !self.ensure_desktop() {
            return None;
        }
        let ours = self.state.slot.get(&id).is_some_and(|slot| {
            let name = render_file(&id, *slot).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            self.desktop.as_ref().and_then(|d| d.get(&id)).is_some_and(|p| p.to_lowercase().ends_with(&name))
        });
        match self.state.current.get(&id) {
            Some(path) if ours => Some((id, path.clone())),
            _ => {
                if notify {
                    (self.notify)(Event::Notice(Warning::NotOurs.text()));
                } else {
                    self.warn(Warning::NotOurs);
                    self.emit_status();
                }
                None
            }
        }
    }

    /// Finishes a list change: reports a write error or success.
    fn list_saved(&mut self, saved: std::io::Result<()>, text: &str, path: &str, notify: bool) {
        match saved {
            Ok(()) if notify => {
                let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                (self.notify)(Event::Notice(format!("{text}: {name}")));
            }
            Ok(()) => {}
            Err(e) => {
                tracing::error!("list was not written: {e}");
                self.warn(Warning::ListNotSaved(e.to_string()));
            }
        }
        self.emit_status();
    }

    /// Checks that wallpapers may be changed and returns the connected monitors: all or one.
    fn ready_monitors(&mut self, only: Option<&str>) -> Vec<Monitor> {
        if !self.ensure_desktop() {
            return Vec::new();
        }
        if self.desktop.as_ref().is_some_and(|d| d.slideshow_enabled()) {
            self.warn(Warning::Slideshow);
            return Vec::new();
        }
        if self.warning == Some(Warning::Slideshow) {
            self.warning = None;
        }
        let Some(desktop) = &self.desktop else { return Vec::new() };
        if desktop.fix_span() {
            tracing::info!("wallpaper position changed from span to fill: span does not allow a separate picture per monitor");
        }
        self.monitors = desktop.monitors();
        self.monitors.iter().filter(|m| only.is_none_or(|id| m.id == id)).cloned().collect()
    }

    /// `forward`: after "Previous", go forward through the history first, as the "Next" button expects.
    fn change(&mut self, only: Option<&str>, forward: bool) {
        for m in self.ready_monitors(only) {
            if !(forward && self.step_history(&m, false)) {
                self.change_monitor(&m);
            }
        }
    }

    /// Puts up a picture by path. Does not add it to the history.
    fn show_path(&mut self, m: &Monitor, path: &str) -> Shown {
        match self.render_and_set(m, Path::new(path)) {
            Ok(_) => {
                self.warning = None;
                Shown::Yes
            }
            Err(ShowError::Set(e)) => {
                tracing::error!("SetWallpaper failed: {e}");
                self.warning = Some(Warning::WallpaperRejected(e.message()));
                Shown::Abort
            }
            Err(ShowError::Render(RenderError::Output(e))) => {
                tracing::error!("result not written: {e}");
                self.warning = Some(Warning::RenderNotSaved(e));
                Shown::Abort
            }
            Err(ShowError::Render(e)) => {
                tracing::info!("{e}: {path}");
                Shown::Skip
            }
        }
    }

    /// One step back or forward through the monitor history. Pictures that did not open or are
    /// blacklisted are skipped. Returns false if there is nothing to show in that direction.
    fn step_history(&mut self, m: &Monitor, backward: bool) -> bool {
        let mut pos = self.state.history.get(&m.id).map_or(0, |h| h.back);
        let mut failures = 0;
        while failures < MAX_RENDER_FAILURES {
            if !backward && pos == 0 {
                return false;
            }
            pos = if backward { pos + 1 } else { pos - 1 };
            let Some(path) = self.state.history.get(&m.id).and_then(|h| h.at(pos)).cloned() else { return false };
            if self.blacklist.contains(&path) {
                continue;
            }
            match self.show_path(m, &path) {
                Shown::Yes => {
                    if let Some(h) = self.state.history.get_mut(&m.id) {
                        h.back = pos;
                    }
                    return true;
                }
                Shown::Skip => failures += 1,
                Shown::Abort => return true,
            }
        }
        false
    }

    /// Adds a new picture to the monitor history. `before` is what was on screen earlier: the history
    /// starts with it if the program was updated from a version that had no history.
    fn remember(&mut self, id: &str, before: Option<String>, path: &str) {
        let h = self.state.history.entry(id.to_string()).or_default();
        if let (true, Some(b)) = (h.is_empty(), before) {
            h.push(b);
        }
        h.push(path.to_string());
    }

    /// Puts up a favorite if it is the favorites' turn (section 8.4). Returns true if a picture from
    /// the common cycle is no longer needed.
    fn change_from_favorites(&mut self, m: &Monitor) -> bool {
        let only = self.settings.favorites_only;
        if !only && (self.favorites.items().is_empty() || random_key() % 100 >= self.settings.favorites_share as u64) {
            return false;
        }
        let before = self.state.current.get(&m.id).cloned();
        let on_screen: Vec<String> = self.monitors.iter().filter_map(|m| self.state.current.get(&m.id)).map(|p| p.to_lowercase()).collect();
        let here = before.as_ref().map(|p| p.to_lowercase());
        let mut failed: Vec<String> = Vec::new();
        // First choice is a picture that is on none of the monitors. If "favorites only" mode has none
        // left, the one on the neighbouring monitor will do
        for allow_neighbour in [false, true] {
            if allow_neighbour && !only {
                break;
            }
            while (failed.len() as u32) < MAX_RENDER_FAILURES {
                let blacklist = &self.blacklist;
                let next = self.deck.draw(&self.favorites, |p| {
                    let k = p.to_lowercase();
                    failed.contains(&k) || blacklist.contains(p) || if allow_neighbour { here.as_ref() == Some(&k) } else { on_screen.contains(&k) }
                });
                let Some(path) = next else { break };
                match self.show_path(m, &path) {
                    Shown::Yes => {
                        self.remember(&m.id, before, &path);
                        return true;
                    }
                    Shown::Skip => failed.push(path.to_lowercase()),
                    Shown::Abort => return true,
                }
            }
        }
        if only {
            if self.favorites.items().is_empty() {
                self.warn(Warning::FavoritesEmpty);
            } else if !failed.is_empty() {
                self.warn(Warning::FavoritesUnavailable);
            }
        }
        only
    }

    fn render_options(&self) -> RenderOptions {
        RenderOptions {
            fit: Fit::from_setting(&self.settings.fit),
            background: parse_color(&self.settings.fit_background),
            quality: self.settings.jpeg_quality,
            max_megapixels: self.settings.max_megapixels,
        }
    }

    /// Renders a picture for the monitor into the free render file and puts it up.
    /// Files `a` and `b` alternate, so the one on screen is never overwritten.
    fn render_and_set(&mut self, m: &Monitor, path: &Path) -> Result<RenderInfo, ShowError> {
        let (Some(wic), Some(desktop)) = (&self.wic, &self.desktop) else {
            return Err(ShowError::Render(RenderError::Output("WIC or IDesktopWallpaper is unavailable".into())));
        };
        let slot = match self.state.slot.get(&m.id) {
            Some('a') => 'b',
            _ => 'a',
        };
        let out = render_file(&m.id, slot);
        let started = Instant::now();
        let info = wic.render(path, m.width, m.height, &out, &self.render_options()).map_err(ShowError::Render)?;
        let took = started.elapsed();
        if took > Duration::from_secs(10) {
            tracing::warn!("rendering took {:.1} s: {}", took.as_secs_f64(), path.display());
        }
        desktop.set(&m.id, &out).map_err(ShowError::Set)?;
        tracing::info!("{} {}×{} ← {} ({} ms)", m.id, m.width, m.height, path.display(), took.as_millis());
        self.state.current.insert(m.id.clone(), path.to_string_lossy().into_owned());
        self.state.slot.insert(m.id.clone(), slot);
        self.state_dirty = true;
        Ok(info)
    }

    fn change_monitor(&mut self, m: &Monitor) {
        if self.change_from_favorites(m) {
            return;
        }
        let before = self.state.current.get(&m.id).cloned();
        let mut skipped = 0u32;
        let mut failures = 0u32;
        // Sources whose root cannot be opened now: their files are skipped without trying to open them
        let mut offline: Vec<u32> = Vec::new();
        let cycle_start = self.cycle.clone();
        while skipped < MAX_SKIPPED && failures < MAX_RENDER_FAILURES {
            let Some(index) = &self.index else { return };
            if index.file_count() == 0 {
                return;
            }
            let Some((i, _restarted)) = self.cycle.next() else { return };
            let i = i as u32;
            let flags = index.file_flags(i);
            if flags & (file_flags::BROKEN | file_flags::TOO_LARGE) != 0 {
                skipped += 1;
                continue;
            }
            let source = index.file_source(i);
            if source.is_some_and(|s| offline.contains(&s)) {
                skipped += 1;
                continue;
            }
            let path = index.file_path(i);
            if self.blacklist.contains(&path.to_string_lossy()) {
                skipped += 1;
                continue;
            }
            let result = self.render_and_set(m, &path);
            let Some(index) = &mut self.index else { return };
            match result {
                Ok(info) => {
                    index.set_file_dims(i, info.width, info.height);
                    if info.swapped {
                        index.set_file_flags(i, flags | file_flags::SWAP_WH);
                    }
                    self.state.cycle = Some(self.cycle.clone());
                    // The picture is up, so the cause of any earlier warning is gone
                    self.warning = None;
                    self.remember(&m.id, before, &path.to_string_lossy());
                    return;
                }
                Err(ShowError::Set(e)) => {
                    tracing::error!("SetWallpaper failed: {e}");
                    self.warning = Some(Warning::WallpaperRejected(e.message()));
                    return;
                }
                Err(ShowError::Render(e @ (RenderError::Missing | RenderError::Unavailable(_)))) => {
                    match source {
                        Some(s) if std::fs::metadata(index.source_root(s)).is_err() => {
                            tracing::info!("source not connected: {}", index.source_root(s).to_string_lossy());
                            offline.push(s);
                            skipped += 1;
                        }
                        _ => {
                            tracing::info!("{e}: {}", path.display());
                            failures += 1;
                        }
                    }
                }
                Err(ShowError::Render(RenderError::Broken(e))) => {
                    tracing::warn!("broken file {}: {e}", path.display());
                    index.set_file_flags(i, flags | file_flags::BROKEN);
                    failures += 1;
                }
                Err(ShowError::Render(RenderError::TooLarge { width, height })) => {
                    tracing::info!("too large {width}×{height}: {}", path.display());
                    index.set_file_flags(i, flags | file_flags::TOO_LARGE);
                    skipped += 1;
                }
                Err(ShowError::Render(RenderError::Output(e))) => {
                    tracing::error!("result not written: {e}");
                    self.warning = Some(Warning::RenderNotSaved(e));
                    return;
                }
            }
        }
        if !offline.is_empty() {
            // Pictures of a disconnected source were not shown, so the cycle must not count them as shown
            self.cycle = cycle_start;
            self.warn(Warning::SourcesOffline);
        } else if failures >= MAX_RENDER_FAILURES {
            self.warn(Warning::RenderFailures);
        } else {
            self.warn(Warning::TooFewMatches);
        }
    }

    /// Renders the pictures on screen again after the fit mode, border color or quality has changed.
    /// The cycle does not advance.
    fn rerender_current(&mut self) {
        if !self.ensure_desktop() {
            return;
        }
        if self.desktop.as_ref().is_none_or(|d| d.slideshow_enabled()) {
            return;
        }
        for m in self.monitors.clone() {
            let Some(path) = self.state.current.get(&m.id).cloned() else { continue };
            if let Err(e) = self.render_and_set(&m, Path::new(&path)) {
                tracing::warn!("could not render again {path}: {e:?}");
            }
        }
    }

    fn warn(&mut self, w: Warning) {
        if self.warning.as_ref() != Some(&w) {
            (self.notify)(Event::Warning(w.text()));
            self.warning = Some(w);
        }
    }

    // ---------- scanning ----------

    fn scan_config(&self) -> ScanConfig {
        let s = &self.settings;
        let mut extensions = self.extensions.clone();
        if let Some(allowed) = &s.formats {
            extensions.retain(|e, _| allowed.iter().any(|a| a.eq_ignore_ascii_case(e)));
        }
        let (mut exclude_paths, mut exclude_names) = (Vec::new(), Vec::new());
        for e in &s.exclude {
            let e = e.trim().replace('/', "\\");
            if e.is_empty() {
                continue;
            }
            if e.contains('\\') {
                exclude_paths.push(e.trim_end_matches('\\').to_lowercase());
            } else {
                exclude_names.push(e.to_lowercase());
            }
        }
        ScanConfig {
            sources: s.sources.iter().filter(|x| x.enabled).map(|x| SourceSpec { path: PathBuf::from(&x.path), recursive: x.recursive }).collect(),
            skip_hidden: s.skip_hidden,
            follow_reparse_points: s.follow_reparse_points,
            min_file_bytes: s.min_file_kb as u64 * 1024,
            extensions,
            exclude_paths,
            exclude_names,
            threads: 4,
        }
    }

    fn start_scan(&mut self) {
        if self.scanning.is_some() {
            self.scan_queued = true;
            return;
        }
        let cfg = self.scan_config();
        let progress = Arc::new(Progress::default());
        self.scanning = Some(progress.clone());
        self.last_progress = Instant::now();
        let tx = self.tx.clone();
        thread::Builder::new()
            .name("wpm-scan".into())
            .spawn(move || {
                tracing::info!("scan: {} sources", cfg.sources.len());
                let mut result = scanner::scan(&cfg, &progress);
                let cancelled = progress.cancel.load(Ordering::Relaxed);
                let stats = LastScan {
                    elapsed_ms: result.elapsed.as_millis() as u64,
                    files: result.files,
                    dirs: result.dirs,
                    finished_ms: unix_ms(SystemTime::now()),
                    unavailable: result.unavailable.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
                };
                let tmp = if cancelled {
                    None
                } else {
                    keep_unavailable(&mut result.builder, &result.unavailable);
                    match result.builder.write_tmp(&index_path()) {
                        Ok(p) => Some(p),
                        Err(e) => {
                            tracing::error!("index was not written: {e}");
                            None
                        }
                    }
                };
                tracing::info!("scan took {} ms: {} folders, {} files{}", stats.elapsed_ms, stats.dirs, stats.files, if cancelled { ", cancelled" } else { "" });
                let _ = tx.send(Msg::ScanDone { tmp, cancelled, stats });
            })
            .expect("scan thread");
    }

    fn finish_scan(&mut self, tmp: Option<PathBuf>, cancelled: bool, stats: LastScan) {
        self.scanning = None;
        if let Some(tmp) = tmp.filter(|_| !cancelled) {
            self.replace_index(tmp);
            self.last_scan = Some(stats);
        }
        if self.scan_queued {
            self.scan_queued = false;
            self.start_scan();
        }
        self.emit_status();
    }

    /// Replaces `index.bin` with a finished temporary file and opens it.
    fn replace_index(&mut self, tmp: PathBuf) {
        // The old index mapping must be closed, otherwise Windows will not let the file be replaced
        let old_n = self.index.as_ref().map(|i| i.file_count() as u64);
        self.state.cycle = Some(self.cycle.clone());
        self.index = None;
        let path = index_path();
        if let Err(e) = std::fs::rename(&tmp, &path) {
            tracing::error!("index was not replaced: {e}");
        }
        match Index::open(&path) {
            Ok(idx) => {
                if old_n != Some(idx.file_count() as u64) {
                    self.state.cycle = None;
                }
                self.set_index(idx);
            }
            Err(e) => tracing::error!("new index did not open: {e}"),
        }
    }

    // ---------- state ----------

    fn save_state(&mut self, force: bool) {
        if !self.state_dirty && !force {
            return;
        }
        self.state.cycle = Some(self.cycle.clone());
        if let Err(e) = self.state.save() {
            tracing::error!("state.json was not written: {e}");
        }
        self.state_dirty = false;
        self.last_save = Instant::now();
    }

    fn status(&self) -> Status {
        Status {
            monitors: self
                .monitors
                .iter()
                .map(|m| MonitorStatus {
                    monitor: m.clone(),
                    current: self.state.current.get(&m.id).cloned(),
                    image: self.state.slot.get(&m.id).map(|s| render_file(&m.id, *s).to_string_lossy().into_owned()),
                    favorite: self.state.current.get(&m.id).is_some_and(|p| self.favorites.contains(p)),
                    has_prev: self.state.history.get(&m.id).is_some_and(|h| h.at(h.back + 1).is_some()),
                })
                .collect(),
            paused: !matches!(self.pause, Pause::None),
            paused_until_ms: match self.pause {
                Pause::Until(t) => Some(unix_ms(t)),
                _ => None,
            },
            next_change_ms: matches!(self.pause, Pause::None).then(|| unix_ms(self.next_change)),
            scanning: self.scanning.as_ref().map(|p| p.snapshot()),
            files: self.index.as_ref().map_or(0, |i| i.file_count() as u64),
            folders: self.index.as_ref().map_or(0, |i| i.folder_count() as u64),
            sources: self.source_status.clone(),
            cycle_shown: self.cycle.shown(),
            last_scan: self.last_scan.clone(),
            warning: self.warning.as_ref().map(Warning::text),
            extensions: {
                let mut v: Vec<String> = self.extensions.keys().cloned().collect();
                v.sort();
                v
            },
            favorites: self.favorites.items().len() as u64,
            blacklisted: self.blacklist.items().len() as u64,
        }
    }

    fn emit_status(&self) {
        (self.notify)(Event::Status(self.status()));
    }
}

pub fn unix_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A hash that is stable between runs, for the render file name.
fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        /// The monitor and the file "shown" on it.
        static SCREEN: RefCell<HashMap<String, String>> = RefCell::default();
    }

    /// A desktop for tests: two monitors, the real wallpaper is not touched.
    pub struct FakeDesktop;

    impl FakeDesktop {
        pub fn new() -> windows::core::Result<FakeDesktop> {
            Ok(FakeDesktop)
        }
        pub fn alive(&self) -> bool {
            true
        }
        pub fn slideshow_enabled(&self) -> bool {
            false
        }
        pub fn fix_span(&self) -> bool {
            false
        }
        pub fn monitors(&self) -> Vec<Monitor> {
            ["A", "B"].iter().enumerate().map(|(i, id)| Monitor { id: id.to_string(), x: i as i32 * 64, y: 0, width: 64, height: 36 }).collect()
        }
        pub fn set(&self, id: &str, path: &Path) -> windows::core::Result<()> {
            SCREEN.with_borrow_mut(|s| s.insert(id.into(), path.to_string_lossy().into_owned()));
            Ok(())
        }
        pub fn get(&self, id: &str) -> Option<String> {
            SCREEN.with_borrow(|s| s.get(id).cloned())
        }
    }

    fn on(core: &Core, id: &str) -> String {
        core.state.current[id].clone()
    }

    fn send(core: &mut Core, cmd: Command) {
        core.handle(Msg::Cmd(cmd));
    }

    #[test]
    fn favorites_history_and_blacklist() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let pics = crate::paths::data_dir().join("pics");
        std::fs::create_dir_all(&pics).unwrap();
        let wic = Wic::new().unwrap();
        for i in 0..12 {
            wic.encode_bgr_to_file(&[i * 20; 64 * 36 * 3], 64, 36, &pics.join(format!("{i}.jpg")), 90).unwrap();
        }
        let source = crate::settings::Source { path: pics.to_string_lossy().into_owned(), ..Default::default() };
        let settings = Settings { sources: vec![source], min_file_kb: 0, ..Default::default() };
        let (tx, rx) = mpsc::channel();
        let mut core = Core::new(settings, Box::new(|_| {}), tx);
        core.startup();
        core.handle(rx.recv_timeout(Duration::from_secs(20)).unwrap());
        assert_eq!(core.status().files, 12);
        let (a, b) = (|| Target::Monitor("A".into()), || Target::Monitor("B".into()));

        // "Next" on one monitor leaves the other alone
        send(&mut core, Command::Next(Target::All));
        let (a1, b1) = (on(&core, "A"), on(&core, "B"));
        assert_ne!(a1, b1);
        send(&mut core, Command::Next(a()));
        let a2 = on(&core, "A");
        assert_ne!(a1, a2);
        assert_eq!(on(&core, "B"), b1);

        // Back and forward again through the history; there is nothing before its start
        send(&mut core, Command::Prev(a()));
        assert_eq!(on(&core, "A"), a1);
        assert!(!core.status().monitors[0].has_prev);
        send(&mut core, Command::Prev(a()));
        assert_eq!(on(&core, "A"), a1);
        send(&mut core, Command::Next(a()));
        assert_eq!(on(&core, "A"), a2);

        // A like is set and removed, and the list is in the file
        send(&mut core, Command::Favorite { target: a(), notify: false });
        assert!(core.status().monitors[0].favorite);
        assert_eq!(PathList::load(crate::paths::data_dir().join("favorites.txt")).items(), [a2.clone()]);
        send(&mut core, Command::Favorite { target: a(), notify: false });
        assert!(!core.status().monitors[0].favorite);

        // "Favorites only" with an empty list: the wallpaper stays and there is a warning
        core.settings.favorites_only = true;
        core.change(None, false);
        assert_eq!((on(&core, "A"), on(&core, "B")), (a2.clone(), b1.clone()));
        assert_eq!(core.warning, Some(Warning::FavoritesEmpty));
        // One picture goes on both monitors. Three: the screens always differ and show only listed ones
        send(&mut core, Command::Favorite { target: a(), notify: false });
        core.change(None, false);
        assert_eq!((on(&core, "A"), on(&core, "B")), (a2.clone(), a2.clone()));
        let favs = [a2.clone(), a1.clone(), b1.clone()];
        core.favorites.add(&a1).unwrap();
        core.favorites.add(&b1).unwrap();
        for _ in 0..20 {
            core.change(None, false);
            assert!(favs.contains(&on(&core, "A")) && favs.contains(&on(&core, "B")));
            assert_ne!(on(&core, "A"), on(&core, "B"));
        }

        // Share: 100% always takes favorites, 0% uses the common cycle
        core.settings.favorites_only = false;
        core.settings.favorites_share = 100;
        for _ in 0..10 {
            core.change(Some("A"), false);
            assert!(favs.contains(&on(&core, "A")));
        }
        core.settings.favorites_share = 0;
        assert!((0..12).any(|_| {
            core.change(Some("A"), false);
            !favs.contains(&on(&core, "A"))
        }));

        // Blacklist: the picture leaves the screen and favorites and does not come up again
        core.favorites.add(&on(&core, "B")).unwrap();
        let hidden = on(&core, "B");
        send(&mut core, Command::Blacklist { target: b(), notify: false });
        assert!(on(&core, "B") != hidden && !core.favorites.contains(&hidden));
        for _ in 0..30 {
            core.change(None, false);
            assert!(on(&core, "A") != hidden && on(&core, "B") != hidden);
        }
        for _ in 0..80 {
            send(&mut core, Command::Prev(b()));
            assert_ne!(on(&core, "B"), hidden);
        }

        // The wallpaper was changed in Windows: the remembered picture must not be liked
        let before = core.favorites.items().len();
        SCREEN.with_borrow_mut(|s| s.insert("A".into(), r"C:\Windows\Web\img0.jpg".into()));
        send(&mut core, Command::Favorite { target: a(), notify: false });
        assert_eq!(core.favorites.items().len(), before);

        // The history and the lists survive a restart
        core.shutdown();
        let back = State::load().history["A"].back;
        assert_eq!(back, core.state.history["A"].back);
        assert!(!PathList::load(crate::paths::data_dir().join("blacklist.txt")).items().is_empty());
        drop(core);
        let _ = std::fs::remove_dir_all(crate::paths::data_dir());
    }

    #[test]
    fn cursor_picks_monitor() {
        let m = |id: &str, x, y| Monitor { id: id.into(), x, y, width: 1920, height: 1080 };
        let ms = [m("left", -1920, 200), m("main", 0, 0)];
        assert_eq!(monitor_at(&ms, -1, 300).unwrap().id, "left");
        assert_eq!(monitor_at(&ms, 0, 300).unwrap().id, "main");
        assert!(monitor_at(&ms, -1, 100).is_none());
    }

    #[test]
    fn delay_fits_into_interval() {
        let s = Duration::from_secs;
        assert_eq!(fitting_delay(s(5), s(900), 2), s(5));
        // The second monitor changes after 15 s, before the next timer change
        assert_eq!(fitting_delay(s(60), s(30), 2), s(15));
        assert_eq!(fitting_delay(s(60), s(30), 3) * 2, s(20));
        assert_eq!(fitting_delay(s(0), s(30), 2), s(0));
    }
}
