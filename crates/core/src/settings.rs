//! Settings (section 11). Stored in `settings.json`. An invalid value in the file is replaced with the
//! default and logged; a change from the window with an invalid value is not saved.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::i18n::tr;

pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub path: String,
    pub recursive: bool,
    pub enabled: bool,
}

impl Default for Source {
    fn default() -> Self {
        Source { path: String::new(), recursive: true, enabled: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MonitorSettings {
    pub interval_sec: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub next: String,
    pub prev: String,
    pub favorite: String,
    pub blacklist: String,
    pub reveal: String,
    pub pause: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Hotkeys {
            next: "Ctrl+Alt+Right".into(),
            prev: "Ctrl+Alt+Left".into(),
            favorite: "Ctrl+Alt+F".into(),
            blacklist: "Ctrl+Alt+B".into(),
            reveal: "Ctrl+Alt+E".into(),
            pause: "Ctrl+Alt+P".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub sources: Vec<Source>,
    pub exclude: Vec<String>,
    pub skip_hidden: bool,
    pub follow_reparse_points: bool,
    pub min_file_kb: u32,
    /// `None` means every format that has a decoder.
    pub formats: Option<Vec<String>>,
    pub interval_mode: String,
    pub interval_sec: u32,
    pub monitors: BTreeMap<String, MonitorSettings>,
    /// `together`: the timer changes all monitors; `one_by_one`: one, the next in the circle (section 10).
    pub change_order: String,
    /// Delay between monitors in `together` mode, seconds. 0 means simultaneously.
    pub change_delay_sec: u32,
    pub fit: String,
    pub fit_background: String,
    pub min_width: u32,
    pub min_height: u32,
    pub match_orientation: bool,
    pub max_aspect_deviation: f32,
    pub max_megapixels: u32,
    pub jpeg_quality: u8,
    pub favorites_share: u8,
    pub favorites_only: bool,
    pub pause_fullscreen: bool,
    pub pause_locked: bool,
    pub pause_battery: bool,
    pub on_external_change: String,
    pub rescan_hours: u32,
    pub watch_changes: String,
    pub background_meta: bool,
    pub background_meta_rate: u32,
    pub hotkeys: Hotkeys,
    pub autostart: bool,
    pub tray_click: String,
    /// Interface language: `en` or `ru`.
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: VERSION,
            sources: Vec::new(),
            exclude: Vec::new(),
            skip_hidden: true,
            follow_reparse_points: false,
            min_file_kb: 10,
            formats: None,
            interval_mode: "common".into(),
            interval_sec: 900,
            monitors: BTreeMap::new(),
            change_order: "together".into(),
            change_delay_sec: 0,
            fit: "fill".into(),
            fit_background: "#000000".into(),
            min_width: 1280,
            min_height: 720,
            match_orientation: true,
            max_aspect_deviation: 0.0,
            max_megapixels: 200,
            jpeg_quality: 95,
            favorites_share: 0,
            favorites_only: false,
            pause_fullscreen: true,
            pause_locked: true,
            pause_battery: true,
            on_external_change: "continue".into(),
            rescan_hours: 24,
            watch_changes: "auto".into(),
            background_meta: false,
            background_meta_rate: 200,
            hotkeys: Hotkeys::default(),
            autostart: false,
            tray_click: "settings".into(),
            language: "en".into(),
        }
    }
}

/// A field error: the field key and a readable description.
#[derive(Clone, Debug, Serialize)]
pub struct FieldError {
    pub field: String,
    pub message: String,
}

impl Settings {
    pub fn path() -> PathBuf {
        crate::paths::data_dir().join("settings.json")
    }

    /// Reads the settings. A file that cannot be parsed is renamed to `settings.json.bad`.
    pub fn load_from(path: &Path) -> Settings {
        let Ok(text) = std::fs::read_to_string(path) else { return Settings::default() };
        match serde_json::from_str::<Settings>(&text) {
            Ok(mut s) => {
                for e in s.fix() {
                    tracing::warn!("setting {} is invalid ({}), using the default", e.field, e.message);
                }
                s
            }
            Err(e) => {
                tracing::error!("settings.json cannot be read: {e}; renamed to settings.json.bad");
                let _ = std::fs::rename(path, path.with_extension("json.bad"));
                Settings::default()
            }
        }
    }

    pub fn load() -> Settings {
        Settings::load_from(&Settings::path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).expect("settings serialize");
        crate::paths::write_atomic(path, text.as_bytes())
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Settings::path())
    }

    /// Checks the values. Returns errors by field and changes nothing.
    pub fn validate(&self) -> Vec<FieldError> {
        let mut e = Vec::new();
        let mut range = |field: &str, v: u64, lo: u64, hi: u64| {
            if v < lo || v > hi {
                e.push(FieldError { field: field.into(), message: format!("{} {lo}–{hi}", tr("допустимо", "allowed:")) });
            }
        };
        range("min_file_kb", self.min_file_kb as u64, 0, 100_000);
        range("interval_sec", self.interval_sec as u64, 10, 86_400);
        range("min_width", self.min_width as u64, 0, 100_000);
        range("min_height", self.min_height as u64, 0, 100_000);
        range("max_megapixels", self.max_megapixels as u64, 10, 2000);
        range("jpeg_quality", self.jpeg_quality as u64, 70, 100);
        range("favorites_share", self.favorites_share as u64, 0, 100);
        range("change_delay_sec", self.change_delay_sec as u64, 0, 60);
        range("rescan_hours", self.rescan_hours as u64, 0, 720);
        range("background_meta_rate", self.background_meta_rate as u64, 10, 5000);
        for (id, m) in &self.monitors {
            if let Some(v) = m.interval_sec {
                range(&format!("monitors.{id}.interval_sec"), v as u64, 10, 86_400);
            }
        }
        let mut one_of = |field: &str, v: &str, allowed: &[&str]| {
            if !allowed.contains(&v) {
                e.push(FieldError { field: field.into(), message: format!("{} {}", tr("допустимо:", "allowed:"), allowed.join(", ")) });
            }
        };
        one_of("interval_mode", &self.interval_mode, &["common", "per_monitor"]);
        one_of("change_order", &self.change_order, &["together", "one_by_one"]);
        one_of("fit", &self.fit, &["fill", "fit", "stretch", "center", "span"]);
        one_of("on_external_change", &self.on_external_change, &["continue", "pause"]);
        one_of("watch_changes", &self.watch_changes, &["auto", "on", "off"]);
        one_of("tray_click", &self.tray_click, &["next", "settings"]);
        one_of("language", &self.language, &["en", "ru"]);
        if !(0.0..=1.0).contains(&self.max_aspect_deviation) {
            e.push(FieldError { field: "max_aspect_deviation".into(), message: tr("допустимо 0–1", "allowed: 0–1").into() });
        }
        let color_ok = self.fit_background.len() == 7
            && self.fit_background.starts_with('#')
            && self.fit_background[1..].chars().all(|c| c.is_ascii_hexdigit());
        if !color_ok {
            e.push(FieldError { field: "fit_background".into(), message: tr("нужен цвет вида #RRGGBB", "a color like #RRGGBB is needed").into() });
        }
        for (i, s) in self.sources.iter().enumerate() {
            let p = Path::new(&s.path);
            if s.path.trim().is_empty() || !p.is_absolute() {
                e.push(FieldError { field: format!("sources.{i}.path"), message: tr("нужен полный путь к папке", "a full folder path is needed").into() });
            }
        }
        e
    }

    /// Replaces invalid values with defaults. Returns what was fixed.
    fn fix(&mut self) -> Vec<FieldError> {
        let errors = self.validate();
        if errors.is_empty() {
            return errors;
        }
        let d = Settings::default();
        let mut obj = serde_json::to_value(&*self).expect("settings serialize");
        let def = serde_json::to_value(&d).expect("settings serialize");
        for e in &errors {
            let top = e.field.split('.').next().unwrap_or(&e.field);
            if top == "sources" {
                continue;
            }
            if let (Some(o), Some(v)) = (obj.as_object_mut(), def.get(top)) {
                o.insert(top.to_string(), v.clone());
            }
        }
        if let Ok(mut fixed) = serde_json::from_value::<Settings>(obj) {
            fixed.sources.retain(|s| !s.path.trim().is_empty() && Path::new(&s.path).is_absolute());
            *self = fixed;
        }
        errors
    }

    /// Applies changes from the window: top-level keys are replaced as a whole.
    /// An invalid result is not applied; errors by field are returned.
    pub fn patched(&self, patch: &Value) -> Result<Settings, Vec<FieldError>> {
        let mut obj = serde_json::to_value(self).expect("settings serialize");
        let (Some(o), Some(p)) = (obj.as_object_mut(), patch.as_object()) else {
            return Err(vec![FieldError { field: String::new(), message: "an object is expected".into() }]);
        };
        for (k, v) in p {
            if k == "version" {
                continue;
            }
            o.insert(k.clone(), v.clone());
        }
        let next: Settings = serde_json::from_value(obj).map_err(|e| vec![FieldError { field: String::new(), message: e.to_string() }])?;
        let errors = next.validate();
        if errors.is_empty() { Ok(next) } else { Err(errors) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bad_values_are_rejected_on_patch() {
        let s = Settings::default();
        assert!(s.patched(&json!({"interval_sec": 5})).is_err());
        let ok = s.patched(&json!({"interval_sec": 60})).unwrap();
        assert_eq!(ok.interval_sec, 60);
    }

    #[test]
    fn bad_values_in_file_fall_back_to_default() {
        let mut s: Settings = serde_json::from_value(json!({"interval_sec": 1, "jpeg_quality": 99, "sources": [{"path": "rel"}]})).unwrap();
        s.fix();
        assert_eq!(s.interval_sec, 900);
        assert_eq!(s.jpeg_quality, 99);
        assert!(s.sources.is_empty());
    }
}
