// Formatting of numbers, times and paths for the settings window

const nf = new Intl.NumberFormat('ru-RU');

export const num = (n: number | null | undefined): string => nf.format(n ?? 0);

export function hm(ms: number): string {
    return new Date(ms).toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' });
}

export function dateTime(ms: number): string {
    return new Date(ms).toLocaleString('ru-RU', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
}

/** Duration from ms, in Russian: `850 мс`, `12,4 с`, `3 мин 05 с`. */
export function dur(ms: number): string {
    if (ms < 1000) return `${Math.round(ms)} мс`;
    const s = ms / 1000;
    if (s < 60) return `${s.toFixed(1).replace('.', ',')} с`;
    const m = Math.floor(s / 60);
    const r = Math.round(s % 60);
    return m < 60 ? `${m} мин ${String(r).padStart(2, '0')} с` : `${Math.floor(m / 60)} ч ${m % 60} мин`;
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
