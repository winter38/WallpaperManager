//! Interface language (section 12.5). Texts are written in both languages where they are used:
//! `tr("Пауза", "Pause")`. Logs are always in English.

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
}

static RUSSIAN: AtomicBool = AtomicBool::new(false);

/// Switches the language of all texts created from now on. `setting` is the `language` setting.
pub fn set(setting: &str) {
    RUSSIAN.store(setting == "ru", Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if RUSSIAN.load(Ordering::Relaxed) { Lang::Ru } else { Lang::En }
}

/// Picks the text for the current language.
pub fn tr(ru: &'static str, en: &'static str) -> &'static str {
    match lang() {
        Lang::Ru => ru,
        Lang::En => en,
    }
}
