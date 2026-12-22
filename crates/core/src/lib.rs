//! The WallpaperManager core: scanning sources, the index, picking a picture, rendering through WIC,
//! setting wallpapers, and the `engine` thread that runs it all. Does not depend on Tauri.

pub mod engine;
pub mod i18n;
pub mod index;
pub mod lists;
pub mod paths;
pub mod picker;
pub mod render;
pub mod scanner;
pub mod settings;
pub mod state;
pub mod wallpaper;
pub mod wtf8;

pub use engine::{Command, Engine, Event, Status, Target};
pub use settings::Settings;
