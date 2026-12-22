// A stub of the core commands for working on the window in a browser (`npm run dev`). Not used in Tauri.
import { mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import type { FieldError, Lists, Settings, Status } from './types';

const settings: Settings = {
    version: 1,
    sources: [
        { path: 'D:\\Photos', recursive: true, enabled: true },
        { path: 'E:\\Wallpapers\\4K', recursive: true, enabled: true },
        { path: 'F:\\Архив', recursive: false, enabled: false },
    ],
    exclude: ['thumbs', 'D:\\Photos\\Черновики'],
    skip_hidden: true,
    follow_reparse_points: false,
    min_file_kb: 10,
    formats: null,
    interval_mode: 'common',
    interval_sec: 900,
    monitors: {},
    change_order: 'together',
    change_delay_sec: 0,
    fit: 'fill',
    fit_background: '#000000',
    min_width: 1280,
    min_height: 720,
    match_orientation: true,
    max_aspect_deviation: 0,
    max_megapixels: 200,
    jpeg_quality: 95,
    favorites_share: 0,
    favorites_only: false,
    pause_fullscreen: true,
    pause_locked: true,
    pause_battery: true,
    on_external_change: 'continue',
    rescan_hours: 24,
    watch_changes: 'auto',
    background_meta: false,
    background_meta_rate: 200,
    hotkeys: { next: 'Ctrl+Alt+Right', prev: 'Ctrl+Alt+Left', favorite: 'Ctrl+Alt+F', blacklist: 'Ctrl+Alt+B', reveal: '', pause: '' },
    autostart: false,
    tray_click: 'settings',
};

const now = Date.now();
const status: Status = {
    monitors: [
        { id: 'mon-a', x: 0, y: 0, width: 2560, height: 1440, current: 'D:\\Photos\\2024\\Альпы\\IMG_4821.jpg', image: null, favorite: false, has_prev: true },
        { id: 'mon-b', x: 2560, y: 180, width: 1920, height: 1080, current: 'E:\\Wallpapers\\4K\\aurora-borealis-norway.png', image: null, favorite: true, has_prev: false },
    ],
    paused: false,
    paused_until_ms: null,
    next_change_ms: now + 7 * 60 * 1000,
    scanning: null,
    files: 412318,
    folders: 18240,
    sources: [
        { path: 'D:\\Photos', files: 398110 },
        { path: 'E:\\Wallpapers\\4K', files: 14208 },
    ],
    cycle_shown: 1234,
    last_scan: { elapsed_ms: 14820, files: 412318, dirs: 18240, finished_ms: now - 3 * 3600 * 1000, unavailable: [] },
    warning: null,
    extensions: ['bmp', 'gif', 'heic', 'jpeg', 'jpg', 'png', 'tif', 'tiff', 'webp'],
    favorites: 1,
    blacklisted: 1,
};

const lists: Lists = { favorites: ['E:\\Wallpapers\\4K\\aurora-borealis-norway.png'], blacklist: ['D:\\Photos\\2019\\скан договора.png'] };

function listsChanged() {
    status.favorites = lists.favorites.length;
    status.blacklisted = lists.blacklist.length;
    status.monitors = status.monitors.map((m) => ({ ...m, favorite: lists.favorites.includes(m.current ?? '') }));
    emit('status_changed', structuredClone(status));
}

function validate(s: Settings): FieldError[] {
    const errs: FieldError[] = [];
    if (s.interval_sec < 10 || s.interval_sec > 86400) errs.push({ field: 'interval_sec', message: 'допустимо от 10 до 86400' });
    if (s.jpeg_quality < 70 || s.jpeg_quality > 100) errs.push({ field: 'jpeg_quality', message: 'допустимо от 70 до 100' });
    if (s.change_delay_sec < 0 || s.change_delay_sec > 60) errs.push({ field: 'change_delay_sec', message: 'допустимо от 0 до 60' });
    if (s.min_file_kb < 0 || s.min_file_kb > 100000) errs.push({ field: 'min_file_kb', message: 'допустимо от 0 до 100000' });
    return errs;
}

function startScan() {
    let files = 0;
    const t = setInterval(() => {
        files += 23000;
        status.scanning = { dirs: Math.round(files / 22), files, current: `D:\\Photos\\${2000 + (files % 25)}\\папка ${files % 97}` };
        emit('scan_progress', status.scanning);
        if (files > 400000) {
            clearInterval(t);
            status.scanning = null;
            status.last_scan = status.last_scan && { ...status.last_scan, finished_ms: Date.now() };
            emit('status_changed', { ...status });
        }
    }, 250);
}

mockIPC(
    (cmd, args) => {
        switch (cmd) {
            case 'get_settings':
                return structuredClone(settings);
            case 'get_status':
                return structuredClone(status);
            case 'update_settings': {
                const next: Settings = { ...settings, ...(args as { patch: Partial<Settings> }).patch };
                const errs = validate(next);
                if (errs.length) throw errs;
                Object.assign(settings, next);
                return structuredClone(settings);
            }
            case 'pause':
                status.paused = true;
                status.paused_until_ms = (args as { duration: string }).duration === 'hour' ? Date.now() + 3600 * 1000 : null;
                return null;
            case 'resume':
                status.paused = false;
                status.paused_until_ms = null;
                return null;
            case 'rescan':
                startScan();
                return null;
            case 'favorite': {
                const path = status.monitors.find((m) => m.id === (args as { monitor: string }).monitor)?.current ?? '';
                const had = lists.favorites.includes(path);
                lists.favorites = had ? lists.favorites.filter((p) => p !== path) : [path, ...lists.favorites];
                listsChanged();
                return null;
            }
            case 'get_lists':
                return structuredClone(lists);
            case 'remove_favorite':
            case 'remove_blacklist': {
                const key = cmd === 'remove_favorite' ? 'favorites' : 'blacklist';
                lists[key] = lists[key].filter((p) => p !== (args as { path: string }).path);
                listsChanged();
                return null;
            }
            case 'hotkey_errors':
                return settings.hotkeys.blacklist === 'Ctrl+Alt+B' ? { blacklist: 'занято другой программой' } : {};
            case 'plugin:dialog|open':
                return ['C:\\Users\\Public\\Pictures'];
            default:
                return null;
        }
    },
    { shouldMockEvents: true },
);
