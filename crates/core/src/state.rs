//! State kept between runs: cycle position, current pictures by monitor, alternation of render
//! files. Written to `state.json` at most once a minute and on exit (section 5).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::picker::Cycle;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub cycle: Option<Cycle>,
    /// Monitor and the path of the picture the program put up.
    pub current: BTreeMap<String, String>,
    /// Monitor and the letter of its last render file (`a` or `b`).
    pub slot: BTreeMap<String, char>,
    /// Monitor and the pictures shown on it.
    pub history: BTreeMap<String, History>,
}

/// How many shown pictures are remembered per monitor (section 8.4).
const HISTORY_MAX: usize = 500;

/// Monitor history, from old pictures to new ones.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    items: Vec<String>,
    /// How many steps back from the last picture the "Previous" button has gone.
    pub back: usize,
}

impl History {
    /// The picture `back` steps before the last one.
    pub fn at(&self, back: usize) -> Option<&String> {
        self.items.len().checked_sub(back + 1).map(|i| &self.items[i])
    }

    /// A new picture goes to the end, and the position returns to it.
    pub fn push(&mut self, path: String) {
        self.items.push(path);
        if self.items.len() > HISTORY_MAX {
            self.items.remove(0);
        }
        self.back = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl State {
    pub fn path() -> PathBuf {
        crate::paths::data_dir().join("state.json")
    }

    pub fn load() -> State {
        std::fs::read_to_string(State::path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(self).expect("состояние сериализуется");
        crate::paths::write_atomic(&State::path(), text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_walks_back_and_is_limited() {
        let mut h = History::default();
        assert_eq!(h.at(0), None);
        for i in 0..HISTORY_MAX + 10 {
            h.push(i.to_string());
        }
        assert_eq!(h.at(0).unwrap(), "509");
        assert_eq!(h.at(HISTORY_MAX - 1).unwrap(), "10");
        assert_eq!(h.at(HISTORY_MAX), None);
        h.back = 5;
        h.push("новая".into());
        assert_eq!((h.back, h.at(0).unwrap().as_str()), (0, "новая"));
    }
}
