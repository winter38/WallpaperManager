// No console window in the release build
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    wallpaper_manager_lib::run()
}
