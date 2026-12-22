//! Hotkeys (section 12.2). They act on the monitor under the mouse cursor.

use std::collections::BTreeMap;
use std::sync::Mutex;

use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_global_shortcut::{Builder, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use wpm_core::i18n::tr;
use wpm_core::settings::Hotkeys;
use wpm_core::{Command, Target};

use crate::AppState;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Next,
    Prev,
    Favorite,
    Blacklist,
}

#[derive(Default)]
pub struct HotkeyState {
    active: Mutex<Vec<(Shortcut, Action)>>,
    /// Which shortcuts failed to register and why: settings key, text.
    errors: Mutex<BTreeMap<String, String>>,
}

impl HotkeyState {
    pub fn errors(&self) -> BTreeMap<String, String> {
        self.errors.lock().unwrap().clone()
    }
}

pub fn plugin() -> tauri::plugin::TauriPlugin<Wry> {
    Builder::new()
        .with_handler(|app, shortcut, ev| {
            if ev.state != ShortcutState::Pressed {
                return;
            }
            let Some(state) = app.try_state::<HotkeyState>() else { return };
            let action = state.active.lock().unwrap().iter().find(|(s, _)| s == shortcut).map(|(_, a)| *a);
            let Some(action) = action else { return };
            app.state::<AppState>().engine.send(match action {
                Action::Next => Command::Next(Target::Cursor),
                Action::Prev => Command::Prev(Target::Cursor),
                Action::Favorite => Command::Favorite { target: Target::Cursor, notify: true },
                Action::Blacklist => Command::Blacklist { target: Target::Cursor, notify: true },
            });
        })
        .build()
}

/// Parses a shortcut. Without Ctrl, Alt or Win the key would stop working in every program.
fn parse(text: &str) -> Result<Shortcut, String> {
    let s: Shortcut = text.parse().map_err(|_| tr("сочетание не распознано", "shortcut not recognized").to_string())?;
    if !s.mods.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER) {
        return Err(tr("нужна клавиша Ctrl, Alt или Win", "Ctrl, Alt or Win is needed").into());
    }
    Ok(s)
}

/// Unregisters the old shortcuts and registers those from the settings. An empty string turns an action off.
pub fn apply(app: &AppHandle, keys: &Hotkeys) {
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();
    let state = app.state::<HotkeyState>();
    let mut active: Vec<(Shortcut, Action)> = Vec::new();
    let mut errors = BTreeMap::new();
    let wanted = [
        ("next", &keys.next, Action::Next),
        ("prev", &keys.prev, Action::Prev),
        ("favorite", &keys.favorite, Action::Favorite),
        ("blacklist", &keys.blacklist, Action::Blacklist),
    ];
    for (key, text, action) in wanted {
        if text.trim().is_empty() {
            continue;
        }
        let result = parse(text).and_then(|s| {
            if active.iter().any(|(a, _)| *a == s) {
                return Err(tr("уже выбрано для другого действия", "already used for another action").into());
            }
            shortcuts.register(s).map(|()| s).map_err(|e| {
                tracing::warn!("hotkey {text} was not registered: {e}");
                tr("занято другой программой", "used by another program").to_string()
            })
        });
        match result {
            Ok(s) => active.push((s, action)),
            Err(e) => {
                errors.insert(key.to_string(), e);
            }
        }
    }
    *state.active.lock().unwrap() = active;
    *state.errors.lock().unwrap() = errors;
}

/// While a new shortcut is being typed in the window: otherwise the key press would act as a command.
pub fn suspend(app: &AppHandle) {
    let _ = app.global_shortcut().unregister_all();
    app.state::<HotkeyState>().active.lock().unwrap().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_parse_and_bare_keys_are_rejected() {
        let k = Hotkeys::default();
        for text in [&k.next, &k.prev, &k.favorite, &k.blacklist] {
            assert!(parse(text).is_ok(), "{text}");
        }
        assert!(parse("F").is_err());
        assert!(parse("Shift+F").is_err());
        assert!(parse("Ctrl+Абв").is_err());
        assert!(parse("Super+Shift+F5").is_ok());
        // This is how the window records a shortcut: with the browser's key code
        assert!(parse("Ctrl+Alt+KeyF").is_ok() && parse("Ctrl+ArrowLeft").is_ok() && parse("Alt+Digit1").is_ok());
    }
}
