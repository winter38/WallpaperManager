# WallpaperManager: specification

Version 0.1, 5 December 2026.

## 1. Goal

WallpaperManager changes the Windows desktop wallpaper, picking random pictures from large collections: up to 5 TB and around a million files. The program runs in the tray all the time, so the main requirements are: it uses almost no resources when idle, a picture changes instantly, and the time it takes does not depend on the size of the collection.

What the program does not do:

- live and animated wallpapers;
- downloading pictures from the internet (the program never uses the network);
- editing or sorting the collection.

## 2. Platform

- Windows 11 and Windows 10 22H2, x64 only.
- Picture sources: local and external drives with NTFS, exFAT and FAT32. Network folders (SMB) work, but their performance is not guaranteed (see section 15).
- Monitors: any number, with different resolutions and DPI scales.

## 3. Stack

| Part | Technology |
|---|---|
| Core | Rust stable, the `windows` crate (Win32, COM, WIC) |
| Parallel scanning | `rayon` |
| Index | `memmap2`, own binary format |
| App, tray, window | Tauri 2 and the plugins `tray-icon`, `global-shortcut`, `autostart`, `single-instance` |
| Interface | TypeScript, Svelte 5, Vite |
| Serialization | `serde`, `serde_json` |
| Logs | `tracing`, `tracing-appender` |
| Checksums | `crc32fast` |

Native Windows functions are called directly through `windows`, without wrappers from third-party crates. Tauri plugins are the exception.

## 4. Architecture

### 4.1. Crates

Cargo workspace:

- `core`: a library with no dependency on Tauri, holds all the logic. It can be tested and benchmarked without the interface.
- `app`: the Tauri binary. Responsible for the tray, hotkeys, autostart, window commands and the window life cycle.
- `bench`: a console tool that generates test collections and runs benchmarks (section 13).
- `ui/`: the settings window frontend.

`core` modules:

| Module | Responsible for |
|---|---|
| `scanner` | full scan and rescan of the sources |
| `index` | index format, loading, writing, lookup |
| `picker` | random choice without repeats, filters |
| `meta` | reading the size and EXIF orientation from the file header |
| `render` | decoding, scaling, cropping and encoding through WIC |
| `wallpaper` | `IDesktopWallpaper`, the monitor list and its changes |
| `scheduler` | timers, pause conditions |
| `settings` | settings, value validation, version migrations |
| `state` | current pictures, history, favorites, blacklist, cycle position |
| `watcher` | `ReadDirectoryChangesW` as a hint for rescans |
| `engine` | the thread that owns the state, the command queue |

### 4.2. Threads

- **Main thread.** The Tauri event loop, tray, window.
- **`engine` thread.** Owns all the state and receives commands through a channel (`std::sync::mpsc`). Other threads hold no locks on the state, they only send messages.
- **`wallpaper` thread.** COM in STA mode, `IDesktopWallpaper` calls, a hidden message window for `WM_DISPLAYCHANGE`, `WM_POWERBROADCAST` and session notifications.
- **`rayon` pool for scanning.** At most 4 threads. They are switched to background mode with `SetThreadPriority(THREAD_MODE_BACKGROUND_BEGIN)`, which also lowers I/O priority.
- **`render` thread.** Also in background mode. Renders the next pictures in advance.

With no activity, no thread wakes up more often than the nearest timer requires. Polling the state in a loop is forbidden.

### 4.3. Window life cycle

The settings window is created when opened and destroyed when closed, not hidden. This ends the WebView2 process and frees its memory. Only the core and the tray icon stay in the background.

## 5. Data storage

Everything is stored next to the program, in the `data` folder beside the exe. All writes of the program then go to the drive it was installed on, and the program folder can be moved as a whole. The installer asks for the installation folder.

If the program folder is not writable (for example, it was installed in `Program Files`), the data lives in the fallback folder `%LOCALAPPDATA%\WallpaperManager\`, and the program logs this. On the first run with a `data` folder, the settings, state, index, favorites and blacklist are copied from `%LOCALAPPDATA%\WallpaperManager\` if they are there.

When the program is uninstalled, the uninstaller removes `data` only if the "Delete the application data" checkbox is ticked.

Contents of the data folder:

| File | Contents | When written |
|---|---|---|
| `settings.json` | settings (section 11) | when settings are saved |
| `state.json` | current pictures by monitor, cycle position, history | at most once a minute and on exit |
| `favorites.txt` | favorites, one path per line, UTF-8 | on change |
| `blacklist.txt` | blacklist, same format | on change |
| `index.bin` | file index (section 6) | after a scan |
| `render\` | pictures rendered for the monitors | on every change |
| `logs\` | logs, rotation of 5 files of 1 MB | on events |

All files except logs and `render\` are written atomically: first to a temporary `*.tmp`, then `FlushFileBuffers` and `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`.

**Disk write budget.** The program exists because of SSD wear, so writes are limited. A picture change writes at most one file per monitor (about 1 MB at 1920×1080). `state.json` is written at most once a minute. The index is rewritten as a whole only after a scan that found changes. The exception: picture sizes are written into the index in place (section 6.4).

## 6. Index

### 6.1. Purpose

The index holds the list of all pictures from the sources. It lets the program pick a random file in O(1) without touching the drive with the collection. The index is opened as a memory-mapped file and is not loaded into memory as a whole.

### 6.2. `index.bin` format

All numbers are little-endian. Strings are stored in WTF-8: UTF-8 that allows unpaired surrogates. Such surrogates occur in Windows file names and must not be lost.

Header, 64 bytes:

| Offset | Type | Field |
|---|---|---|
| 0 | `[u8; 8]` | magic string `WPMIDX\0\0` |
| 8 | `u32` | format version, currently 1 |
| 12 | `u32` | number of folders |
| 16 | `u32` | number of files |
| 20 | `u32` | number of sources |
| 24 | `u64` | offset of the source table |
| 32 | `u64` | offset of the folder table |
| 40 | `u64` | offset of the file table |
| 48 | `u64` | offset of the string pool |
| 56 | `u32` | CRC32 of everything after the header |
| 60 | `u32` | reserved |

Source, 24 bytes: offset and length of the root path in the string pool (`u32`, `u32`), index of the first folder and number of folders in the source (`u32`, `u32`), flags (`u32`: include subfolders, the file system supports rescans by folder modification time), reserved (`u32`).

Folder, 32 bytes: parent folder (`u32`, `u32::MAX` for a root), offset and length of the name (`u32`, `u16`), flags (`u16`), modification time (`u64`, FILETIME), index of the first file and number of files (`u32`, `u32`). Files of one folder are stored contiguously.

File, 36 bytes: folder (`u32`), offset and length of the name (`u32`, `u16`), format (`u8`, the enumeration from section 6.3), flags (`u8`: broken file, file too large, EXIF orientation swaps width and height), size (`u64`), modification time (`u64`), width and height (`u32`, `u32`, zero means "not read yet").

Size estimate: a million files in 50,000 folders take about 36 MB of tables plus 30–60 MB of names, depending on their length and alphabet.

### 6.3. Which files get into the index

Extensions: `jpg`, `jpeg`, `jfif`, `png`, `bmp`, `gif` (the first frame is used), `tif`, `tiff`, `webp`, `heic`, `heif`, `avif`, `jxr`, `jxl`. At startup the program lists WIC decoders through `IWICImagingFactory::CreateComponentEnumerator`. Extensions without an installed decoder do not get into the index; the settings window shows them in gray with a hint about the codec they need.

Skipped by default:

- hidden and system files and folders;
- reparse points (junctions, symbolic links), so that the scan does not loop;
- files smaller than 10 KB.

Each of these can be turned off in the settings.

### 6.4. Writing sizes in place

The program reads picture width and height lazily: when a file is picked or by background filling (section 8.3). The values are written to the index at once through a mutable memory mapping, without rewriting the file. File flags are set in place the same way. The CRC is not recalculated after such a write: width, height and flags are excluded from the checksum and count as zeros in it.

### 6.5. Corruption and versions

If the magic string, version or CRC does not match on load, the index is deleted and the program starts a full scan. The reason is logged.

## 7. Scanning the sources

### 7.1. Full scan

- Each folder is read with `FindFirstFileExW` using `FindExInfoBasic` and `FIND_FIRST_EX_LARGE_FETCH`. One call returns the name, attributes, size and modification time, so no separate request per file is needed.
- Folders are processed in parallel by a `rayon` pool with work stealing: every subfolder found becomes a separate task.
- Paths longer than `MAX_PATH` are opened with the `\\?\` prefix.
- Progress is sent to the window at most 4 times a second: how many folders and files have been found and which folder is being processed.

### 7.2. Rescan

NTFS updates a folder's modification time when a file or subfolder is created, deleted or renamed in it. The rescan relies on this:

1. For each folder in the index, the program requests the modification time through `GetFileAttributesExW`.
2. If the time matches, the file list is taken from the old index without reading the folder.
3. If the time differs, the folder is read again. Picture sizes are carried over from the old index for files with the same name, size and modification time.
4. New subfolders are scanned in full, missing ones are removed from the index.

This does not detect a file whose contents were replaced under the same name. Such a file is read again if its size or modification time does not match when it is picked.

FAT32 and exFAT do not update folder modification times reliably, so a rescan there always runs as a full one. The file system type is determined through `GetVolumeInformationW`.

### 7.3. When a scan starts

- A rescan runs 60 seconds after the program starts. If there is no index yet, a full scan starts at once.
- On a schedule, once every 24 hours by default.
- On a hint from `watcher`: in the changed folder, 30 seconds after the last event.
- Manually, with the "Rescan" button and the "Full rescan" button.

At most one scan runs at a time. A request that arrives during a scan is queued and runs once after the scan ends.

### 7.4. Watching for changes

`watcher` subscribes to source roots through `ReadDirectoryChangesW` with the recursive flag. Its events are only a hint about which folder to read again. If the event buffer overflows, the program rescans the source. By default watching is on for local fixed drives and off for removable and network ones.

### 7.5. Unavailable source

If a source root is unavailable, for example because an external drive is disconnected:

- its records stay in the index and are not deleted;
- the source is marked as disconnected, and picking skips it;
- the settings window shows the "not connected" status next to the source;
- when the drive comes back (`WM_DEVICECHANGE`), the program rescans that source.

## 8. Picking a picture

### 8.1. Order without repeats

The program goes through all N files of the index in random order and shows each exactly once per cycle. The permutation is not stored as an array. It is a bijection built on a Feistel network (4 rounds, 64-bit key) on the domain `[0, 2^k)`, where `2^k` ≥ N. Values outside N are skipped (cycle walking). Only the key and the position are kept in memory.

- The key and position are saved to `state.json`, so after a restart the cycle continues from the same place.
- When the cycle ends, or N changes after a scan, a new key is generated and the position is reset to zero.
- All monitors take pictures from the same cycle, so one picture does not appear on two monitors at the same time.

### 8.2. Filters

A file is rejected if:

- it belongs to a disconnected source or is in the blacklist;
- it is marked as broken;
- its format is turned off in the settings;
- its file size is below the minimum;
- its resolution is below the minimum;
- its orientation does not suit the monitor (only in "match orientation" mode);
- its aspect ratio differs from the monitor's by more than allowed (only in limited cropping mode, see section 11).

Fields already in the index are checked first. Picture sizes are read from the header only for files that passed the other checks. If 10,000 files in a row are rejected in one attempt, the program stops searching, keeps the current wallpaper and shows the warning "Too few pictures match the filters" in the tray and the window.

### 8.3. Reading sizes

Sizes are read through WIC with `WICDecodeMetadataCacheOnDemand`: a decoder is created but pixels are not decoded. The orientation comes from EXIF (tag 274). If it rotates the picture by 90°, width and height are swapped.

Background filling of sizes for all files is turned on in the settings. It runs in background I/O mode, no faster than the given number of files per second (200 by default), and stops while the user is in a full-screen application.

### 8.4. History, favorites, blacklist

- **History** keeps the paths of the last 500 pictures shown on each monitor. The "Previous" button goes back through it; "Next" then goes forward through the history until it ends, and only after that continues the cycle. A timer change always takes a new picture. Any manual change restarts the interval countdown.
- **Favorites** keep paths with no limit on their number. There is a "favorites only" mode and a "favorites share" setting (0 to 100%): the probability that a picture comes from favorites instead of the common cycle. Favorites come in random order and do not repeat until all have been shown. They do not depend on the sources: a picture is shown even if its folder was removed from the list. If "favorites only" is on and the list is empty, the wallpaper does not change and a warning is shown.
- **Blacklist** keeps paths. A picture in it is not shown any more. When the current picture is added to the blacklist, the next one is put up on that monitor at once.

Both lists are built by hand and stay short, so the full paths are kept in memory. Letter case in paths is ignored. If the action came from a hotkey or the tray, the program confirms it with a Windows notification.

## 9. Rendering and setting the wallpaper

### 9.1. Rendering a picture

The program renders a file at the exact monitor resolution itself, so that Windows does not have to process large originals.

1. A WIC decoder is created with `WICDecodeMetadataCacheOnDemand`.
2. If the decoder supports `IWICBitmapSourceTransform` (JPEG), the picture is decoded straight at a reduced scale of 1/2, 1/4 or 1/8, the smallest one that is not below the required size.
3. EXIF orientation is applied through `IWICBitmapFlipRotator`. If the picture was not reduced while decoding, it is loaded into memory first: rotating straight from the decoder takes minutes.
4. The picture is cropped or fitted according to the fit mode (section 9.2), then scaled to the exact size through `IWICBitmapScaler` with `WICBitmapInterpolationModeHighQualityCubic`.
5. The result is encoded as JPEG with the quality from the settings (95 by default) and written to `render\<monitor>-a.jpg` or `render\<monitor>-b.jpg`. The files alternate, so Windows never reads a file the program is writing at that moment.

Pictures that cannot be reduced while decoding (not JPEG) and whose area is over the limit (200 megapixels by default) are skipped and marked as too large. This prevents a single picture from taking gigabytes of memory.

If decoding fails, the file is marked as broken in the index, the reason is logged, and the program takes the next picture. A file that Windows could not open (in use, no access, network lost) is not marked as broken.

### 9.2. Fit modes

- **Fill** (default): the picture covers the whole screen, the excess is cropped evenly around the center.
- **Fit**: the whole picture is visible, free space is filled with the color from the settings.
- **Stretch**: proportions are not kept.
- **Center**: no scaling.
- **Span, one picture across all monitors**: the picture is scaled to the common rectangle of all monitors according to their layout, and each monitor gets its own part. Monitors with different resolutions and DPI are handled correctly because each part is rendered separately.

### 9.3. Preloading

Right after a change, the `render` thread renders the next picture for each monitor. When the timer fires, only the call to set it remains. A preloaded picture is dropped if settings that affect the result have changed: fit mode, quality, filters, monitor resolution.

### 9.4. Setting

- Wallpapers are set through `IDesktopWallpaper::SetWallpaper(monitorId, path)` for each monitor separately. The position is `DWPOS_FILL`: the file already has the exact size, and this value suits every mode.
- The monitor list comes from `GetMonitorDevicePathAt` and `GetMonitorRECT`. The process uses Per-Monitor v2 DPI awareness, so sizes come in physical pixels.
- On `WM_DISPLAYCHANGE` and `WM_DPICHANGED` the program reads the monitor list again, renders pictures for the new sizes and sets them again.
- The `IDesktopWallpaper` object lives in the Explorer process. If Explorer was restarted, the program creates the object again before the next change.

### 9.5. Built-in Windows slideshow

If the Windows slideshow is on at startup (`IDesktopWallpaper::GetStatus`), the program shows a window with an explanation and a "Turn off the Windows slideshow" button. Without the user's consent the program does not turn it off and does not change wallpapers.

### 9.6. Wallpaper changed by another program

Before every change the program compares the monitor's current wallpaper (`GetWallpaper`) with the one it set itself. If they differ, the user or another program changed it. The behavior is set in the settings: "continue on schedule" (default) or "pause until resumed manually".

## 10. Schedule and pauses

- The interval is common or separate for each monitor. The minimum is 10 seconds, the maximum 24 hours, the default 15 minutes.
- With a common interval, the `change_order` setting defines the order of changes:
  - "all at once" (`together`): the timer changes all monitors. A delay between monitors can be set (`change_delay_sec`); they then change in turn with this delay: the first, the second after N seconds, and so on. With zero all change simultaneously. If the monitors cannot all change within the interval with this delay, it is shortened to the interval divided by the number of monitors;
  - "one by one" (`one_by_one`): each timer tick changes only one monitor, the next in the circle. Each monitor then changes once every N × interval, where N is the number of monitors.
- The "Next" button in the tray and at the top of the window always changes all monitors, regardless of `change_order`.
- The timer schedules the next change for an absolute time. Changes missed during sleep or hibernation are not caught up: one change happens and the countdown restarts.

Pause conditions, each turned on separately:

| Condition | How it is detected | Default |
|---|---|---|
| Full-screen application on a monitor | the foreground window covers the whole monitor, or `SHQueryUserNotificationState` returns `QUNS_RUNNING_D3D_FULL_SCREEN` or `QUNS_BUSY` | on, pauses only that monitor |
| Screen is locked | `WTSRegisterSessionNotification` | on |
| Running on battery | `RegisterPowerSettingNotification` | on |
| Manual pause | tray menu: for 1 hour, until restart, resume | none |

When a pause condition ends, the next change follows the schedule instead of happening at once.

## 11. Settings

Stored in `settings.json`. The `version` field is used for migrations. An invalid value is replaced with the default, and this is logged. If the file cannot be read at all, the program renames it to `settings.json.bad` and starts with the default settings.

| Key | Type | Default | Range |
|---|---|---|---|
| `sources[]` | list: path, subfolders, enabled | empty | |
| `exclude[]` | list of paths and name patterns | empty | |
| `skip_hidden` | bool | true | |
| `follow_reparse_points` | bool | false | |
| `min_file_kb` | u32 | 10 | 0–100,000 |
| `formats` | set of formats | all that have a decoder | |
| `interval_mode` | `common` / `per_monitor` | `common` | |
| `interval_sec` | u32 | 900 | 10–86,400 |
| `monitors.<id>.interval_sec` | u32 | same as common | 10–86,400 |
| `change_order` | `together` / `one_by_one` | `together` | |
| `change_delay_sec` | u32 | 0 | 0–60 |
| `fit` | `fill` / `fit` / `stretch` / `center` / `span` | `fill` | |
| `fit_background` | color `#RRGGBB` | `#000000` | |
| `min_width`, `min_height` | u32 | 1280, 720 | 0–100,000 |
| `match_orientation` | bool | true | |
| `max_aspect_deviation` | f32, fraction | 0 (off) | 0–1 |
| `max_megapixels` | u32 | 200 | 10–2000 |
| `jpeg_quality` | u8 | 95 | 70–100 |
| `favorites_share` | u8, % | 0 | 0–100 |
| `favorites_only` | bool | false | |
| `pause_fullscreen` | bool | true | |
| `pause_locked` | bool | true | |
| `pause_battery` | bool | true | |
| `on_external_change` | `continue` / `pause` | `continue` | |
| `rescan_hours` | u32 | 24 | 0 (off)–720 |
| `watch_changes` | `auto` / `on` / `off` | `auto` | |
| `background_meta` | bool | false | |
| `background_meta_rate` | u32, files/s | 200 | 10–5,000 |
| `hotkeys.*` | shortcut string or empty | section 12.2 | |
| `autostart` | bool | false | |
| `tray_click` | `next` / `settings` | `settings` | |
| `language` | `en` / `ru` | `en` | |

## 12. Interface

### 12.1. Tray

A left click performs the action from `tray_click`. The right-click menu:

- Next (all monitors)
- Monitor N ▸ next, previous, in favorites (check mark), do not show again; later: open, show in Explorer
- Pause ▸ for 1 hour, until restart, resume
- Rescan
- Start with Windows (an item with a check mark, same as `autostart`)
- Settings…
- Exit

Autostart adds the program to `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; administrator rights are not needed. When started with Windows, the program goes to the tray without a window. On every start the registry entry is brought in line with the setting, so after the program is moved to another folder the startup path updates by itself.

The icon tooltip shows the state: "Running", "Paused until 15:30", "Scanning: 412,000 files".

### 12.2. Hotkeys

They act on the monitor under the mouse cursor. Every shortcut can be changed or turned off.

| Action | Default |
|---|---|
| Next | `Ctrl+Alt+→` |
| Previous | `Ctrl+Alt+←` |
| Add to favorites or remove | `Ctrl+Alt+F` |
| Do not show again | `Ctrl+Alt+B` |
| Show in Explorer | `Ctrl+Alt+E` |
| Pause and resume | `Ctrl+Alt+P` |

If another program already uses a shortcut, the settings window says so next to the field.

### 12.3. Settings window

Tabs:

1. **Overview.** Thumbnails of the current wallpapers by monitor with the buttons "next", "previous", "add to favorites", "do not show again". State: running or paused, time of the next change.
2. **Sources.** A list of folders with the number of files, status (connected, not connected, scanning) and time of the last scan. Exclusions. Scan buttons. Live scan progress.
3. **Monitors and schedule.** Monitor layout, fit mode, intervals, simultaneous change.
4. **Filters.** Formats, minimum sizes, orientation, aspect ratio, megapixel limit. The number of matching pictures is shown next to the filters. It is counted over files whose sizes have been read and is marked as an estimate if they make up less than 100%.
5. **Behavior.** Language, pauses, reaction to outside wallpaper changes, hotkeys, autostart, icon click action.
6. **Favorites and blacklist.** Lists loaded in pages of 100 entries, with path search, removal and a "show now" button.
7. **Statistics.** Index size, number of files and folders, time of a full scan and a rescan, how much the program wrote to disk per day, path to the logs.

Changes apply at once, without a "Save" button. An invalid value is highlighted and not saved.

### 12.4. Commands between the window and the core

`invoke` calls from the window:

- `get_settings`, `update_settings(patch)`: returns the new settings or a list of errors by field;
- `get_status`: monitors, current pictures, pause, scan state, statistics;
- `next(monitor?)`, `prev(monitor?)`, `pause(duration)`, `resume()`;
- `rescan(kind)`, where `kind` is `incremental` or `full`;
- `favorite(monitor)`, `blacklist(monitor)`, `reveal(monitor)`;
- `get_lists()`: favorites and blacklist; `remove_favorite(path)`, `remove_blacklist(path)`, `show_now(path, monitor)`;
- `hotkey_errors()`: shortcuts that failed to register; `suspend_hotkeys(on)`: turns hotkeys off while a new shortcut is being typed;
- `count_matching(filters)`: an estimate of the number of matching pictures.

Events from the core to the window: `status_changed`, `scan_progress` (at most 4 times a second), `warning`, `settings_changed`.

While the window is closed, no events are sent to it.

### 12.5. Language

The interface is in English (default) and Russian. The `language` setting switches the window, tray menu, tooltip, notifications and warnings at once, without a restart. Window texts are in `ui/src/i18n.svelte.ts`. Tray, notification and error texts are in Rust, next to their use. Logs are always in English.

## 13. Performance requirements

The goals are checked with the `bench` tool on the development machine: an NVMe Samsung 990 PRO and a 20 TB WD HDD. The CPU and memory size are recorded in the `bench` report.

| Metric | Goal |
|---|---|
| Idle memory, window closed (private working set) | ≤ 20 MB |
| Idle CPU | 0%, wakes up only on timers |
| Loading an index of 1 million files at startup | ≤ 200 ms |
| Picking a picture without reading the header | ≤ 1 ms |
| Changing the wallpaper with a preloaded picture, from the timer to the return from `SetWallpaper` | ≤ 100 ms |
| Rendering a picture: a 24 MP JPEG to 1920×1080 | ≤ 300 ms |
| Full scan: 1 million files, 50,000 folders, NVMe, cold cache | ≤ 30 s |
| Full scan of the same set on an HDD, cold cache | ≤ 5 min |
| Rescan without changes, NVMe | ≤ 5 s |
| Opening the settings window | ≤ 1 s |
| Disk writes per change | ≤ 1.5 MB per 1920×1080 monitor |

What `bench` can do:

- `gen --files N --dirs M --out <folder>`: creates a test collection of small valid JPEGs in a folder tree of the given depth;
- `scan`, `rescan`, `pick`, `render`: measures each operation separately and prints the median and 95th percentile over 10 runs;
- `--cold`: flushes the volume's file cache before measuring (administrator rights required).

## 14. Edge cases

| Situation | Behavior |
|---|---|
| A file was deleted between picking and rendering | the next one is taken, the folder is queued for a rescan |
| A file is broken or its format is not supported | marked in the index, the next one is taken |
| Rendering took more than 10 s | the result is used, a warning with the path and time is logged |
| A file changed after the scan: its size or modification time did not match on opening | width and height are read from the header again and updated in place, the folder is queued for a rescan to update the size and modification time |
| A source drive is disconnected | section 7.5 |
| A monitor was connected, disconnected, or changed resolution or DPI | section 9.4 |
| The index is damaged or of another version | full scan, section 6.5 |
| A second copy of the program was started | it activates the window of the first one and exits |
| The computer woke up from sleep | one change, the countdown restarts |
| No matching pictures are left | the current wallpaper stays, a warning is shown |
| All sources are disconnected | a pause with a hint in the tray, lifted when a source is connected |
| The sources contain overlapping folders | each file gets into the index once |
| A path is longer than 260 characters | works through the `\\?\` prefix |

## 15. Open questions

1. **Does Windows recompress a file that already matches the monitor resolution?** If it does, JPEG quality drops to the `JPEGImportQuality` value (about 85 by default). To be checked in stage 2. If confirmed, offer the user to raise this value to 100 in the settings, and do it only with their consent: it is a system setting.
2. **Network folders.** Whether they are needed and what speed is required.
3. **Running out of memory while rendering large PNG and TIFF files.** WIC processes a picture in strips, but the real memory use has to be measured and the `max_megapixels` limit adjusted if necessary.
4. **Reading the MFT and the USN journal.** This would make scanning NTFS several times faster but requires administrator rights. Return to this question only if scan benchmarks miss the goals.

## 16. Stages and completion criteria

### Stage 1. Minimal version

Full scan, index, picking without repeats, rendering in "fill" mode, a separate picture for each monitor, a common timer, the tray (next, pause, exit), a window with the "Sources" and "Monitors and schedule" tabs, the `bench` tool with the commands `gen`, `scan`, `pick`, `render`.

Done when:
- on a test collection of a million files the goals for index loading, picking, a full scan on NVMe and idle memory are met;
- after a restart the cycle continues from the same position;
- no picture repeated in 1000 changes in a row.

### Stage 2. Convenience

Preloading, all fit modes, filters and reading sizes, history, favorites, blacklist, hotkeys, the "Overview", "Filters", "Behavior" and "Favorites and blacklist" tabs. A decision on open question 1.

Done when the goals for changing with a preloaded picture and for rendering are met, and every tray menu action is available as a hotkey.

### Stage 3. Large collections and resilience

Rescan, `watcher`, disconnectable sources, pause conditions, connecting and disconnecting monitors, the built-in Windows slideshow, outside wallpaper changes, background filling of sizes, the "Statistics" tab, all edge cases from section 14.

Done when all goals of section 13 are met and each edge case has been checked by hand against the list.

### Stage 4. Release

Autostart, the installer (Tauri bundler, NSIS), icons, log rotation, error messages in plain language, README.
