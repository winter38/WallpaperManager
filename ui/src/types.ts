// Data the window gets from the core. Mirrors the Rust structs one to one: when fields change
// there, change them here too. Each type names its source.

/** `settings::Source` */
export interface Source {
    path: string;
    recursive: boolean;
    enabled: boolean;
}

/** `settings::MonitorSettings` */
export interface MonitorSettings {
    interval_sec: number | null;
}

/** `settings::Hotkeys` */
export interface Hotkeys {
    next: string;
    prev: string;
    favorite: string;
    blacklist: string;
    reveal: string;
    pause: string;
}

/** Interface language, `settings::Settings::language` */
export type Lang = 'en' | 'ru';

export type FitMode = 'fill' | 'fit' | 'stretch' | 'center' | 'span';

/** `settings::Settings` */
export interface Settings {
    version: number;
    sources: Source[];
    exclude: string[];
    skip_hidden: boolean;
    follow_reparse_points: boolean;
    min_file_kb: number;
    /** `null` means every format that has a decoder. */
    formats: string[] | null;
    interval_mode: 'common' | 'per_monitor';
    interval_sec: number;
    monitors: Record<string, MonitorSettings>;
    /** Order of timer changes: all monitors, or one, the next in the circle. */
    change_order: 'together' | 'one_by_one';
    /** Delay between monitors in `together` mode, seconds (0–60). */
    change_delay_sec: number;
    fit: FitMode;
    /** `#RRGGBB` */
    fit_background: string;
    min_width: number;
    min_height: number;
    match_orientation: boolean;
    max_aspect_deviation: number;
    max_megapixels: number;
    jpeg_quality: number;
    favorites_share: number;
    favorites_only: boolean;
    pause_fullscreen: boolean;
    pause_locked: boolean;
    pause_battery: boolean;
    on_external_change: 'continue' | 'pause';
    rescan_hours: number;
    watch_changes: 'auto' | 'on' | 'off';
    background_meta: boolean;
    background_meta_rate: number;
    hotkeys: Hotkeys;
    autostart: boolean;
    tray_click: 'next' | 'settings';
    language: Lang;
}

/** `settings::FieldError`: an error in a settings field. `field` is empty if it is not about one field. */
export interface FieldError {
    field: string;
    message: string;
}

/** Field key and error text, as the window shows them. */
export type FieldErrors = Record<string, string>;

/** `scanner::ProgressSnapshot` */
export interface ProgressSnapshot {
    dirs: number;
    files: number;
    current: string;
}

/** `engine::MonitorStatus`, with the fields of `wallpaper::Monitor` flattened in. */
export interface MonitorStatus {
    id: string;
    x: number;
    y: number;
    width: number;
    height: number;
    /** The source picture the program put up. */
    current: string | null;
    /** The rendered file that is on screen now. */
    image: string | null;
    /** The current picture is in favorites. */
    favorite: boolean;
    /** Whether the "Previous" button has anywhere to go back to. */
    has_prev: boolean;
}

/** `engine::SourceStatus` */
export interface SourceStatus {
    path: string;
    files: number;
}

/** `engine::LastScan` */
export interface LastScan {
    elapsed_ms: number;
    files: number;
    dirs: number;
    finished_ms: number;
    unavailable: string[];
}

/** `engine::Status` */
export interface Status {
    monitors: MonitorStatus[];
    paused: boolean;
    paused_until_ms: number | null;
    next_change_ms: number | null;
    scanning: ProgressSnapshot | null;
    files: number;
    folders: number;
    sources: SourceStatus[];
    cycle_shown: number;
    last_scan: LastScan | null;
    warning: string | null;
    extensions: string[];
    favorites: number;
    blacklisted: number;
}

/** `engine::Lists`, newest entries first. */
export interface Lists {
    favorites: string[];
    blacklist: string[];
}

/** A settings change from the window: top-level keys are replaced as a whole. */
export type SettingsPatch = Partial<Omit<Settings, 'version'>>;

/** Applies a change. Returns `false` if the core rejected it. */
export type PatchFn = (patch: SettingsPatch) => Promise<boolean>;
