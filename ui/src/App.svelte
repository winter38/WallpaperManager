<script lang="ts">
    import { onMount } from 'svelte';
    import { invoke } from '@tauri-apps/api/core';
    import { listen } from '@tauri-apps/api/event';
    import Sources from './Sources.svelte';
    import Monitors from './Monitors.svelte';
    import Behavior from './Behavior.svelte';
    import Favorites from './Favorites.svelte';
    import { hm, countdown, num } from './format';
    import { i18n } from './i18n.svelte';
    import type { FieldError, FieldErrors, ProgressSnapshot, Settings, SettingsPatch, Status } from './types';

    let t = $derived(i18n.t);
    let tab = $state<'sources' | 'monitors' | 'favorites' | 'behavior'>('sources');
    let settings = $state<Settings | null>(null);
    let status = $state<Status | null>(null);
    // Errors by field from update_settings: field key, text
    let errors = $state<FieldErrors>({});
    // The warning text hidden with the button. A new one, or the same one after a successful change, shows again
    let hiddenWarning = $state('');
    let loadError = $state('');
    let now = $state(Date.now());
    // Changes with every status: the window uses it to reload wallpaper previews
    let stamp = $state(Date.now());

    function setSettings(s: Settings) {
        settings = s;
        i18n.lang = s.language;
        document.documentElement.lang = s.language;
    }

    function setStatus(s: Status) {
        status = s;
        loadError = '';
        if (!s.warning) hiddenWarning = '';
        stamp = Date.now();
    }

    /** Applies changes at once. An invalid value is highlighted and not saved. */
    async function patch(obj: SettingsPatch): Promise<boolean> {
        const keys = Object.keys(obj);
        try {
            setSettings(await invoke<Settings>('update_settings', { patch: obj }));
            const next = { ...errors };
            for (const k of Object.keys(next)) {
                if (keys.some((key) => k === key || k.startsWith(key + '.'))) delete next[k];
            }
            errors = next;
            return true;
        } catch (list) {
            const next = { ...errors };
            const list_: FieldError[] = Array.isArray(list) ? list : [{ field: '', message: String(list) }];
            for (const e of list_) {
                next[e.field || keys[0]] = e.message;
            }
            errors = next;
            return false;
        }
    }

    async function refresh() {
        try {
            setStatus(await invoke<Status>('get_status'));
        } catch (e) {
            loadError = String(e);
        }
    }

    const nextAll = () => invoke('next', { monitor: null });
    const pause = (duration: 'hour' | 'restart') => invoke('pause', { duration }).then(refresh);
    const resume = () => invoke('resume').then(refresh);

    onMount(() => {
        const offs: (() => void)[] = [];
        (async () => {
            setSettings(await invoke<Settings>('get_settings'));
            await refresh();
            offs.push(await listen<Status>('status_changed', (e) => setStatus(e.payload)));
            offs.push(
                await listen<ProgressSnapshot>('scan_progress', (e) => {
                    if (status) status = { ...status, scanning: e.payload };
                }),
            );
            // Settings changed outside the window, for example autostart from the tray menu
            offs.push(await listen<Settings>('settings_changed', (e) => setSettings(e.payload)));
        })().catch((e) => (loadError = String(e)));
        // The countdown to the next change updates once a second, only while the window is open
        const timer = setInterval(() => (now = Date.now()), 1000);
        return () => {
            clearInterval(timer);
            offs.forEach((off) => off());
        };
    });

    let stateText = $derived.by(() => {
        if (!status) return '';
        if (status.scanning) return t.scanning(num(status.scanning.files));
        if (status.paused) return status.paused_until_ms ? t.pausedUntil(hm(status.paused_until_ms)) : t.pausedUntilRestart;
        if (!status.files) return t.noPictures;
        if (status.next_change_ms) return t.nextChangeIn(countdown(status.next_change_ms, now));
        return t.running;
    });
</script>

<div class="layout">
    <header>
        <div class="title">
            <strong>WallpaperManager</strong>
            <span class="muted">{stateText}</span>
        </div>
        <div class="row">
            <button class="primary" onclick={nextAll} disabled={!status?.files}>{t.next}</button>
            {#if status?.paused}
                <button onclick={resume}>{t.resume}</button>
            {:else}
                <button onclick={() => pause('hour')}>{t.pauseHour}</button>
                <button onclick={() => pause('restart')}>{t.pauseRestart}</button>
            {/if}
        </div>
    </header>

    <nav>
        <button class:active={tab === 'sources'} onclick={() => (tab = 'sources')}>{t.tabSources}</button>
        <button class:active={tab === 'monitors'} onclick={() => (tab = 'monitors')}>{t.tabMonitors}</button>
        <button class:active={tab === 'favorites'} onclick={() => (tab = 'favorites')}>{t.tabFavorites}</button>
        <button class:active={tab === 'behavior'} onclick={() => (tab = 'behavior')}>{t.tabBehavior}</button>
    </nav>

    <main>
        {#if loadError}
            <div class="warn">{t.coreSilent} {loadError}</div>
        {/if}
        {#if status?.warning && status.warning !== hiddenWarning}
            <div class="warn">
                {status.warning}
                <button class="link" onclick={() => (hiddenWarning = status?.warning ?? '')}>{t.hide}</button>
            </div>
        {/if}

        {#if settings && status}
            {#if tab === 'sources'}
                <Sources {settings} {status} {errors} {patch} />
            {:else if tab === 'monitors'}
                <Monitors {settings} {status} {errors} {patch} {now} {stamp} />
            {:else if tab === 'favorites'}
                <Favorites {settings} {status} {errors} {patch} />
            {:else}
                <Behavior {settings} {errors} {patch} />
            {/if}
        {:else if !loadError}
            <p class="muted">{t.loading}</p>
        {/if}
    </main>
</div>

<style>
    .layout { display: flex; flex-direction: column; height: 100vh; }
    header {
        display: flex;
        justify-content: space-between;
        align-items: center;
        gap: 12px;
        padding: 14px 20px;
        border-bottom: 1px solid var(--line);
        background: var(--panel);
    }
    .title { display: flex; flex-direction: column; }
    nav { display: flex; gap: 4px; padding: 10px 20px 0; border-bottom: 1px solid var(--line); }
    nav button {
        border: none;
        border-bottom: 2px solid transparent;
        border-radius: 0;
        background: none;
        padding: 6px 12px 8px;
        color: var(--muted);
    }
    nav button.active { color: var(--text); border-bottom-color: var(--accent); font-weight: 600; }
    main { flex: 1; overflow: auto; padding: 16px 20px 24px; }
    .warn {
        background: var(--warn-bg);
        color: var(--warn-text);
        border-radius: 8px;
        padding: 8px 12px;
        margin-bottom: 14px;
        display: flex;
        justify-content: space-between;
        gap: 8px;
    }
</style>
