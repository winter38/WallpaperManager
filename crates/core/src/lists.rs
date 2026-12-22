//! Favorites and blacklist (section 8.4): text files, one path per line. The user builds these
//! lists by hand, so they are short and are kept in memory as a whole.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use crate::picker::random_key;

#[derive(Debug, Default)]
pub struct PathList {
    file: PathBuf,
    items: Vec<String>,
    keys: HashSet<String>,
}

impl PathList {
    pub fn load(file: PathBuf) -> PathList {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let mut list = PathList { file, ..Default::default() };
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty()) {
            list.insert(line);
        }
        list
    }

    fn insert(&mut self, path: &str) {
        if self.keys.insert(path.to_lowercase()) {
            self.items.push(path.to_string());
        }
    }

    pub fn add(&mut self, path: &str) -> io::Result<()> {
        self.insert(path);
        self.save()
    }

    pub fn remove(&mut self, path: &str) -> io::Result<()> {
        let key = path.to_lowercase();
        if !self.keys.remove(&key) {
            return Ok(());
        }
        self.items.retain(|p| p.to_lowercase() != key);
        self.save()
    }

    pub fn contains(&self, path: &str) -> bool {
        !self.keys.is_empty() && self.keys.contains(&path.to_lowercase())
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    fn save(&self) -> io::Result<()> {
        let mut text = self.items.join("\n");
        text.push('\n');
        crate::paths::write_atomic(&self.file, text.as_bytes())
    }
}

/// The favorites deck: pictures come in random order and do not repeat until all have been shown.
#[derive(Debug, Default)]
pub struct Deck(Vec<String>);

impl Deck {
    /// The next picture from `list` for which `banned` returned false.
    pub fn draw(&mut self, list: &PathList, banned: impl Fn(&str) -> bool) -> Option<String> {
        self.0.retain(|p| list.contains(p));
        if let Some(i) = self.0.iter().rposition(|p| !banned(p)) {
            return Some(self.0.remove(i));
        }
        let mut fresh = list.items().to_vec();
        for i in (1..fresh.len()).rev() {
            fresh.swap(i, (random_key() % (i as u64 + 1)) as usize);
        }
        let i = fresh.iter().rposition(|p| !banned(p))?;
        self.0 = fresh;
        Some(self.0.remove(i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_survives_reload_and_ignores_case() {
        let file = std::env::temp_dir().join(format!("wpm-list-{}.txt", std::process::id()));
        let mut l = PathList::load(file.clone());
        l.add(r"D:\Фото\А.jpg").unwrap();
        l.add(r"d:\фото\а.JPG").unwrap();
        l.add(r"D:\b.jpg").unwrap();
        let mut l = PathList::load(file.clone());
        assert_eq!(l.items(), [r"D:\Фото\А.jpg", r"D:\b.jpg"]);
        assert!(l.contains(r"D:\ФОТО\а.jpg"));
        l.remove(r"D:\фото\а.jpg").unwrap();
        assert_eq!(PathList::load(file.clone()).items(), [r"D:\b.jpg"]);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn deck_shows_everything_before_repeating() {
        let mut list = PathList::default();
        for i in 0..20 {
            list.insert(&format!("{i}"));
        }
        let mut deck = Deck::default();
        for _ in 0..3 {
            let seen: HashSet<String> = (0..20).map(|_| deck.draw(&list, |_| false).unwrap()).collect();
            assert_eq!(seen.len(), 20);
        }
        assert_eq!(deck.draw(&list, |p| p != "7").as_deref(), Some("7"));
        assert_eq!(deck.draw(&list, |_| true), None);
    }
}
