// Formatting of numbers, times and paths for the settings window

import { i18n } from './i18n.svelte';

const formats = { en: new Intl.NumberFormat('en-GB'), ru: new Intl.NumberFormat('ru-RU') };
// en-GB: 24-hour time, as in the tray
const locale = () => (i18n.lang === 'ru' ? 'ru-RU' : 'en-GB');

export const num = (n: number | null | undefined): string => formats[i18n.lang].format(n ?? 0);

export function hm(ms: number): string {
    return new Date(ms).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });
}

export function dateTime(ms: number): string {
    return new Date(ms).toLocaleString(locale(), { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
}

/** Duration from ms: `850 ms`, `12.4 s`, `3 min 05 s`. */
export function dur(ms: number): string {
    const u = i18n.t.units;
    if (ms < 1000) return `${Math.round(ms)} ${u.ms}`;
    const s = ms / 1000;
    if (s < 60) return `${s.toFixed(1).replace('.', u.point)} ${u.s}`;
    const m = Math.floor(s / 60);
    const r = Math.round(s % 60);
    return m < 60 ? `${m} ${u.min} ${String(r).padStart(2, '0')} ${u.s}` : `${Math.floor(m / 60)} ${u.h} ${m % 60} ${u.min}`;
}

/** Countdown to a time in ms: "4:32" or "1:02:10". */
export function countdown(targetMs: number, nowMs: number): string {
    let s = Math.max(0, Math.round((targetMs - nowMs) / 1000));
    const h = Math.floor(s / 3600);
    s %= 3600;
    const m = Math.floor(s / 60);
    const ss = String(s % 60).padStart(2, '0');
    return h ? `${h}:${String(m).padStart(2, '0')}:${ss}` : `${m}:${ss}`;
}

export function fileName(path: string | null | undefined): string {
    if (!path) return '';
    const i = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'));
    return path.slice(i + 1);
}

/** Normalized path for comparison: no \\?\, no trailing slash, case-insensitive. */
export function normPath(p: string | null | undefined): string {
    return (p || '').replace(/^\\\\\?\\/, '').replace(/[\\/]+$/, '').toLowerCase();
}
