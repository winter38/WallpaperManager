//! The app: tray, settings window and its commands (sections 4.1, 12). The logic is in `wpm-core`.

mod hotkeys;
mod logging;

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use serde_json::{Value, json};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, Wry};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_notification::NotificationExt;
use wpm_core::engine::{Command, Event, Lists, MonitorStatus, PauseKind, Status};
use wpm_core::i18n::{self, Lang, tr};
use wpm_core::scanner::ProgressSnapshot;
use wpm_core::settings::FieldError;
use wpm_core::{Engine, Settings, Target};

use crate::hotkeys::HotkeyState;

const WINDOW: &str = "main";
const TRAY: &str = "main";
/// Windows cuts the icon tooltip to 127 characters.
const TOOLTIP_MAX: usize = 120;

struct AppState {
    engine: Engine,
    settings: Mutex<Settings>,
}

/// Tray menu items with check marks, and the monitors this menu was built for.
struct TrayItems {
    autostart: CheckMenuItem<Wry>,
    /// Monitor and its "In favorites" item.
    favorites: HashMap<String, CheckMenuItem<Wry>>,
    /// Monitor and its size: when the set changes, the menu is rebuilt.
    monitors: Vec<(String, u32, u32)>,
    lang: Lang,
}

type Tray = Mutex<TrayItems>;

#[tauri::command]
fn get_settings(app: State<'_, AppState>) -> Settings {
    app.settings.lock().unwrap().clone()
}

/// An invalid value is not saved: the window gets errors by field.
#[tauri::command]
fn update_settings(app: AppHandle, patch: Value) -> Result<Settings, Vec<FieldError>> {
    change_settings(&app, &patch)
}

/// The common path for settings changes from the window and the tray: validation, writing the file,
/// autostart, handing over to the core. The window gets `settings_changed` in case it was not the source.
fn change_settings(app: &AppHandle, patch: &Value) -> Result<Settings, Vec<FieldError>> {
    let st = app.state::<AppState>();
    let mut current = st.settings.lock().unwrap();
    let next = current.patched(patch)?;
    // Reasons for failed hotkeys are stored as text, so a new language needs them registered again
    let hotkeys_changed = next.hotkeys != current.hotkeys || next.language != current.language;
    if next.autostart != current.autostart {
        apply_autostart(app, next.autostart)
            .map_err(|e| vec![FieldError { field: "autostart".into(), message: format!("{}: {e}", tr("Windows не дала изменить автозапуск", "Windows did not allow changing autostart")) }])?;
    }
    if let Err(e) = next.save() {
        tracing::error!("settings.json was not written: {e}");
        return Err(vec![FieldError { field: String::new(), message: format!("{}: {e}", tr("не удалось сохранить настройки", "settings could not be saved")) }]);
    }
    *current = next.clone();
    drop(current);
    i18n::set(&next.language);
    st.engine.send(Command::Settings(next.clone()));
    if hotkeys_changed {
        hotkeys::apply(app, &next.hotkeys);
    }
    if let Some(tray) = app.try_state::<Tray>() {
        let _ = tray.lock().unwrap().autostart.set_checked(next.autostart);
    }
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.emit("settings_changed", &next);
    }
    Ok(next)
}

/// Adds the program to Windows startup (`HKCU\…\Run`) or removes it.
fn apply_autostart(app: &AppHandle, on: bool) -> Result<(), String> {
    let al = app.autolaunch();
    let result = if on { al.enable() } else { al.disable() };
    match result {
        Ok(()) => {
            tracing::info!("autostart {}", if on { "on" } else { "off" });
            Ok(())
        }
        Err(e) => {
            tracing::error!("autostart did not change: {e}");
            Err(e.to_string())
        }
    }
}

/// Waits for the core in a thread pool, not on the main thread, so the window and tray do not freeze.
#[tauri::command]
async fn get_status(app: State<'_, AppState>) -> Result<Status, String> {
    let engine = app.engine.clone();
    tauri::async_runtime::spawn_blocking(move || engine.status())
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| tr("ядро не отвечает", "the core is not responding").to_string())
}

#[tauri::command]
fn next(app: State<'_, AppState>, monitor: Option<String>) {
    app.engine.send(Command::Next(monitor.map_or(Target::All, Target::Monitor)));
}

#[tauri::command]
fn prev(app: State<'_, AppState>, monitor: Option<String>) {
    app.engine.send(Command::Prev(monitor.map_or(Target::All, Target::Monitor)));
}

/// Adds the monitor's current picture to favorites or removes it.
#[tauri::command]
fn favorite(app: State<'_, AppState>, monitor: String) {
    app.engine.send(Command::Favorite { target: Target::Monitor(monitor), notify: false });
}

#[tauri::command]
fn blacklist(app: State<'_, AppState>, monitor: String) {
    app.engine.send(Command::Blacklist { target: Target::Monitor(monitor), notify: false });
}

#[tauri::command]
async fn get_lists(app: State<'_, AppState>) -> Result<Lists, String> {
    let engine = app.engine.clone();
    tauri::async_runtime::spawn_blocking(move || engine.lists())
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| tr("ядро не отвечает", "the core is not responding").to_string())
}

#[tauri::command]
fn remove_favorite(app: State<'_, AppState>, path: String) {
    app.engine.send(Command::RemoveFavorite(path));
}

#[tauri::command]
fn remove_blacklist(app: State<'_, AppState>, path: String) {
    app.engine.send(Command::RemoveBlacklisted(path));
}

/// Shortcuts that failed to register: key and reason.
#[tauri::command]
fn hotkey_errors(state: State<'_, HotkeyState>) -> BTreeMap<String, String> {
    state.errors()
}

/// Turns hotkeys off while a new shortcut is typed in the window, and back on.
#[tauri::command]
fn suspend_hotkeys(app: AppHandle, on: bool) {
    if on {
        hotkeys::suspend(&app);
    } else {
        resume_hotkeys(&app);
    }
}

fn resume_hotkeys(app: &AppHandle) {
    let keys = app.state::<AppState>().settings.lock().unwrap().hotkeys.clone();
    hotkeys::apply(app, &keys);
}

/// `duration`: `hour` or `restart`.
#[tauri::command]
fn pause(app: State<'_, AppState>, duration: String) -> Result<(), String> {
    let kind = match duration.as_str() {
        "hour" => PauseKind::Hour,
        "restart" => PauseKind::UntilRestart,
        other => return Err(format!("unknown pause: {other}")),
    };
    app.engine.send(Command::Pause(kind));
    Ok(())
}

#[tauri::command]
fn resume(app: State<'_, AppState>) {
    app.engine.send(Command::Resume);
}

/// In stage 1 every scan is full, so `kind` is ignored for now.
#[tauri::command]
fn rescan(app: State<'_, AppState>, kind: Option<String>) {
    let _ = kind;
    app.engine.send(Command::Rescan);
}

fn open_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(WINDOW) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let built = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("index.html".into()))
        .title("WallpaperManager")
        .inner_size(960.0, 680.0)
        .min_inner_size(720.0, 480.0)
        .center()
        .build();
    if let Err(e) = built {
        tracing::error!("settings window did not open: {e}");
    }
}

fn local_hm(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().map_or_else(String::new, |t| t.format("%H:%M").to_string())
}

fn tooltip_for_status(s: &Status) -> String {
    let state = if let Some(p) = &s.scanning {
        scanning_text(p)
    } else if s.paused {
        match s.paused_until_ms {
            Some(t) => format!("{} {}", tr("Пауза до", "Paused until"), local_hm(t)),
            None => tr("Пауза до перезапуска", "Paused until restart").into(),
        }
    } else if s.files == 0 {
        tr("Нет картинок: добавьте папку в настройках", "No pictures: add a folder in the settings").into()
    } else {
        tr("Работает", "Running").into()
    };
    let mut text = format!("WallpaperManager: {state}");
    if let Some(w) = &s.warning {
        text.push('\n');
        text.push_str(w);
    }
    text
}

fn scanning_text(p: &ProgressSnapshot) -> String {
    let n = group_digits(p.files);
    match i18n::lang() {
        Lang::Ru => format!("Сканирование: {n} файлов"),
        Lang::En => format!("Scanning: {n} files"),
    }
}

fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(if i18n::lang() == Lang::Ru { '\u{a0}' } else { ',' });
        }
        out.push(c);
    }
    out
}

fn set_tooltip(app: &AppHandle, text: &str) {
    let text: String = text.chars().take(TOOLTIP_MAX).collect();
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some(text));
    }
}

/// Called from the core thread. While the window is closed, only the tray gets events (section 12.4).
fn on_event(app: &AppHandle, ev: Event) {
    match &ev {
        Event::Status(s) => {
            set_tooltip(app, &tooltip_for_status(s));
            refresh_tray(app, s);
        }
        Event::ScanProgress(p) => set_tooltip(app, &format!("WallpaperManager: {}", scanning_text(p))),
        Event::Warning(m) => tracing::warn!("{m}"),
        Event::Notice(m) => {
            if let Err(e) = app.notification().builder().title("WallpaperManager").body(m).show() {
                tracing::warn!("notification was not shown: {e}");
            }
            return;
        }
    }
    let Some(w) = app.get_webview_window(WINDOW) else { return };
    let sent = match &ev {
        Event::Status(s) => w.emit("status_changed", s),
        Event::ScanProgress(p) => w.emit("scan_progress", p),
        Event::Warning(m) | Event::Notice(m) => w.emit("warning", m),
    };
    if let Err(e) = sent {
        tracing::debug!("event was not sent to the window: {e}");
    }
}

/// Builds the tray menu. Each monitor has a submenu, numbered as in the settings window.
fn build_menu(app: &AppHandle, autostart_on: bool, monitors: &[MonitorStatus]) -> tauri::Result<(Menu<Wry>, TrayItems)> {
    let autostart = CheckMenuItem::with_id(app, "autostart", tr("Запускать вместе с Windows", "Start with Windows"), true, autostart_on, None::<&str>)?;
    let mut favorites = HashMap::new();
    let mut submenus = Vec::new();
    for (i, m) in monitors.iter().enumerate() {
        let id = &m.monitor.id;
        let item = |action: &str, text: &str| MenuItem::with_id(app, format!("{action}|{id}"), text, true, None::<&str>);
        let liked = CheckMenuItem::with_id(app, format!("favorite|{id}"), tr("В избранном", "In favorites"), true, m.favorite, None::<&str>)?;
        submenus.push(Submenu::with_items(
            app,
            format!("{} {} ({}×{})", tr("Монитор", "Monitor"), i + 1, m.monitor.width, m.monitor.height),
            true,
            &[
                &item("next", tr("Следующая", "Next"))?,
                &item("prev", tr("Предыдущая", "Previous"))?,
                &liked,
                &item("blacklist", tr("Больше не показывать", "Do not show again"))?,
            ],
        )?);
        favorites.insert(id.clone(), liked);
    }
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "next", tr("Следующая", "Next"), true, None::<&str>)?,
            &Submenu::with_items(
                app,
                tr("Пауза", "Pause"),
                true,
                &[
                    &MenuItem::with_id(app, "pause_hour", tr("На 1 час", "For 1 hour"), true, None::<&str>)?,
                    &MenuItem::with_id(app, "pause_restart", tr("До перезапуска", "Until restart"), true, None::<&str>)?,
                    &MenuItem::with_id(app, "resume", tr("Снять паузу", "Resume"), true, None::<&str>)?,
                ],
            )?,
            &MenuItem::with_id(app, "rescan", tr("Пересканировать", "Rescan"), true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &autostart,
            &MenuItem::with_id(app, "settings", tr("Настройки…", "Settings…"), true, None::<&str>)?,
            &MenuItem::with_id(app, "quit", tr("Выход", "Exit"), true, None::<&str>)?,
        ],
    )?;
    for (i, s) in submenus.iter().enumerate() {
        // Right after the "Next" item
        menu.insert(s, i + 1)?;
    }
    let shape = monitors.iter().map(|m| (m.monitor.id.clone(), m.monitor.width, m.monitor.height)).collect();
    Ok((menu, TrayItems { autostart, favorites, monitors: shape, lang: i18n::lang() }))
}

/// Brings the tray menu in line with the core. Called from the core thread, but the main thread
/// changes the menu: it must not be waited for here, because on exit it waits for the core itself.
fn refresh_tray(app: &AppHandle, s: &Status) {
    let monitors = s.monitors.clone();
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let (Some(tray), Some(state)) = (handle.try_state::<Tray>(), handle.try_state::<AppState>()) else { return };
        let mut items = tray.lock().unwrap();
        let same = items.lang == i18n::lang()
            && items.monitors.len() == monitors.len()
            && items.monitors.iter().zip(&monitors).all(|(a, m)| (&a.0, a.1, a.2) == (&m.monitor.id, m.monitor.width, m.monitor.height));
        if same {
            for m in &monitors {
                if let Some(item) = items.favorites.get(&m.monitor.id) {
                    let _ = item.set_checked(m.favorite);
                }
            }
            return;
        }
        let autostart_on = state.settings.lock().unwrap().autostart;
        match build_menu(&handle, autostart_on, &monitors) {
            Ok((menu, new_items)) => {
                if let Some(icon) = handle.tray_by_id(TRAY) {
                    let _ = icon.set_menu(Some(menu));
                }
                *items = new_items;
            }
            Err(e) => tracing::error!("tray menu was not built: {e}"),
        }
    });
}

fn build_tray(app: &AppHandle, autostart_on: bool) -> tauri::Result<()> {
    let (menu, items) = build_menu(app, autostart_on, &[])?;
    app.manage::<Tray>(Mutex::new(items));
    let mut builder = TrayIconBuilder::with_id(TRAY)
        .tooltip(format!("WallpaperManager: {}", tr("запуск", "starting")))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| {
            let engine = &app.state::<AppState>().engine;
            let id = ev.id().as_ref();
            if let Some((action, monitor)) = id.split_once('|') {
                let target = Target::Monitor(monitor.to_string());
                match action {
                    "next" => engine.send(Command::Next(target)),
                    "prev" => engine.send(Command::Prev(target)),
                    "favorite" => engine.send(Command::Favorite { target, notify: true }),
                    "blacklist" => engine.send(Command::Blacklist { target, notify: true }),
                    _ => {}
                }
                return;
            }
            match id {
                "next" => engine.send(Command::Next(Target::All)),
                "pause_hour" => engine.send(Command::Pause(PauseKind::Hour)),
                "pause_restart" => engine.send(Command::Pause(PauseKind::UntilRestart)),
                "resume" => engine.send(Command::Resume),
                "rescan" => engine.send(Command::Rescan),
                "autostart" => {
                    // Windows has already toggled the menu check mark; the settings are the source of truth
                    let on = !app.state::<AppState>().settings.lock().unwrap().autostart;
                    if change_settings(app, &json!({ "autostart": on })).is_err() {
                        let was = app.state::<AppState>().settings.lock().unwrap().autostart;
                        let _ = app.state::<Tray>().lock().unwrap().autostart.set_checked(was);
                    }
                }
                "settings" => open_window(app),
                // The state is saved in the RunEvent::Exit handler
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                let app = tray.app_handle();
                let st = app.state::<AppState>();
                let action = st.settings.lock().unwrap().tray_click.clone();
                if action == "next" {
                    st.engine.send(Command::Next(Target::All));
                } else {
                    open_window(app);
                }
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

pub fn run() {
    logging::init();
    tracing::info!("start, version {}", env!("CARGO_PKG_VERSION"));

    let app = tauri::Builder::default()
        // A second copy activates the window of the first one and exits (section 14)
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| open_window(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(hotkeys::plugin())
        .invoke_handler(tauri::generate_handler![get_settings, update_settings, get_status, next, prev, favorite, blacklist, get_lists, remove_favorite, remove_blacklist, hotkey_errors, suspend_hotkeys, pause, resume, rescan])
        // The window may have been closed while a shortcut was being typed: turn the hotkeys back on
        .on_window_event(|w, ev| {
            if matches!(ev, tauri::WindowEvent::Destroyed) {
                resume_hotkeys(w.app_handle());
            }
        })
        .setup(|app| {
            // The wallpaper preview in the window reads rendered pictures from the data folder and nowhere else
            app.asset_protocol_scope().allow_directory(wpm_core::paths::render_dir(), false)?;

            let settings = Settings::load();
            i18n::set(&settings.language);
            // Windows startup is brought in line with the setting: the registry path gets updated if the
            // program was moved to another folder
            if settings.autostart || app.autolaunch().is_enabled().unwrap_or(false) {
                let _ = apply_autostart(app.handle(), settings.autostart);
            }
            let handle = app.handle().clone();
            let engine = Engine::start(settings.clone(), Box::new(move |ev| on_event(&handle, ev)));
            let autostart_on = settings.autostart;
            app.manage(AppState { engine, settings: Mutex::new(settings) });
            app.manage(HotkeyState::default());
            resume_hotkeys(app.handle());
            build_tray(app.handle(), autostart_on)?;
            // The first core status may have arrived before the tray existed
            app.state::<AppState>().engine.send(Command::Refresh);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Tauri app was not built");

    app.run(|app, ev| match ev {
        // Closing the window does not end the program: it stays in the tray. Exit is only in the menu.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::Exit => {
            if let Some(st) = app.try_state::<AppState>() {
                st.engine.quit();
            }
            tracing::info!("exit");
        }
        _ => {}
    });
}
