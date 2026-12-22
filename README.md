# WallpaperManager

A Windows tray app that changes the desktop wallpaper, picking random pictures from very large collections.

![Monitors and schedule tab](docs/monitors.png)

The interface is in English and Russian. Switch the language on the Behavior tab.

## Why

I wanted a wallpaper changer for a collection of more than a million pictures that keeps writes to the SSD low. WallpaperManager scans the folders once, keeps a compact index on disk and picks pictures from it, so a change does not depend on the size of the collection.

## Features

- **No repeats.** Every picture is shown once, in random order, before any of them comes up again. The position survives a restart.
- **A separate picture for each monitor.** Change all monitors at once, with a delay between them, or one at a time.
- **Smooth change**, with the same fade as the Windows slideshow.
- **Favorites.** Like the picture on screen, then choose how often favorites come up (0 to 100%) or show only them.
- **Previous, next and "do not show again"** for a single monitor.
- **Fit modes:** fill, fit, stretch and center.
- **Few disk writes.** One JPEG of about 1 MB per Full HD monitor for each change.
- **Formats:** JPEG, PNG, BMP, GIF (first frame) and TIFF, plus WebP, HEIC, AVIF and JPEG XL if Windows has the codec.
- **Offline.** The app does not use the network and never changes your pictures.

![Favorites tab](docs/favorites.png)

## Hotkeys

They act on the monitor under the mouse cursor. You can change them or turn them off on the Behavior tab.

| Shortcut | Action |
|---|---|
| `Ctrl+Alt+→` | Next picture |
| `Ctrl+Alt+←` | Previous picture |
| `Ctrl+Alt+F` | Add to favorites or remove |
| `Ctrl+Alt+B` | Do not show again |

## Where the data is

Settings, the index, rendered pictures and logs are in the `data` folder next to the exe. If that folder is not writable, the app uses `%LOCALAPPDATA%\WallpaperManager`.

## Build

You need 64-bit Windows 10 22H2 or Windows 11, [Rust](https://rustup.rs) 1.94 or newer with the MSVC build tools, and [Node.js](https://nodejs.org).

```powershell
npm install
npm run desktop:build
```

The exe is written to `target\release\wallpaper-manager.exe`, the installer to `target\release\bundle\nsis`. The exe is not signed, so SmartScreen or an antivirus may warn about it.

To work on the settings window in a browser with sample data, run `npm run dev`. To run the tests:

```powershell
cargo test --workspace
```

## How it works

The core (`crates/core`) is a Rust library: folder scanning, a memory-mapped index, picture selection and rendering through Windows Imaging Component. The app (`src-tauri`) adds the tray, hotkeys and a settings window built with Tauri 2 and Svelte 5. The window exists only while it is open.

[SPEC.md](SPEC.md) describes the design in detail, including parts that are not built yet: fast rescans, folder watching, size and orientation filters, and pauses for full-screen apps.

## License

[MIT](LICENSE)
