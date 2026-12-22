<script lang="ts">
    import { onMount } from 'svelte';
    import { invoke } from '@tauri-apps/api/core';
    import { i18n } from './i18n.svelte';
    import type { FieldErrors, Hotkeys, Lang, PatchFn, Settings } from './types';

    interface Props {
        settings: Settings;
        errors: FieldErrors;
        patch: PatchFn;
    }
    let { settings, errors, patch }: Props = $props();

    let t = $derived(i18n.t);

    type HotkeyKey = 'next' | 'prev' | 'favorite' | 'blacklist';
    const HOTKEYS: HotkeyKey[] = ['next', 'prev', 'favorite', 'blacklist'];
    // Each language is named in itself, so it can be found from the other one
    const LANGUAGES: { key: Lang; name: string }[] = [
        { key: 'en', name: 'English' },
        { key: 'ru', name: 'Русский' },
    ];

    // The field where a shortcut is being typed now
    let editing = $state<HotkeyKey | null>(null);
    let failed = $state<Partial<Record<keyof Hotkeys, string>>>({});

    const loadFailed = async () => (failed = await invoke<typeof failed>('hotkey_errors'));
    onMount(() => void loadFailed());

    // The reasons why hotkeys failed are texts from the core, so they are read again in the new language
    const setLanguage = (language: Lang) => patch({ language }).then(loadFailed);

    async function startEdit(key: HotkeyKey) {
        editing = key;
        await invoke('suspend_hotkeys', { on: true });
    }

    async function stopEdit() {
        editing = null;
        await invoke('suspend_hotkeys', { on: false });
        await loadFailed();
    }

    const setHotkey = (key: HotkeyKey, value: string) => patch({ hotkeys: { ...settings.hotkeys, [key]: value } });

    async function onKey(key: HotkeyKey, e: KeyboardEvent & { currentTarget: HTMLInputElement }) {
        if (e.key === 'Tab') return;
        e.preventDefault();
        const field = e.currentTarget;
        if (e.key === 'Escape') return field.blur();
        // Modifiers alone are not a shortcut yet: wait for the main key
        if (['Control', 'Alt', 'Shift', 'Meta', 'AltGraph'].includes(e.key)) return;
        const mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift', e.metaKey && 'Super'].filter(Boolean);
        await setHotkey(key, [...mods, e.code].join('+'));
        field.blur();
    }

    /** `Ctrl+Alt+ArrowRight` becomes `Ctrl + Alt + →` */
    function pretty(text: string): string {
        const names: Record<string, string> = { ArrowRight: '→', Right: '→', ArrowLeft: '←', Left: '←', ArrowUp: '↑', ArrowDown: '↓', Super: 'Win' };
        return text
            .split('+')
            .map((p) => names[p] ?? p.replace(/^(Key|Digit)(?=.$)/, ''))
            .join(' + ');
    }
</script>

<section class="card">
    <h2>{t.language}</h2>
    <select aria-label={t.language} value={settings.language} onchange={(e) => setLanguage(e.currentTarget.value as Lang)}>
        {#each LANGUAGES as l (l.key)}<option value={l.key}>{l.name}</option>{/each}
    </select>
</section>

<section class="card">
    <h2>{t.startup}</h2>
    <label class="check">
        <input type="checkbox" checked={settings.autostart} onchange={(e) => patch({ autostart: e.currentTarget.checked })} />
        {t.autostart}
    </label>
    <span class="muted small">
        {t.autostartNote}
    </span>
    {#if errors.autostart}<div class="err">{errors.autostart}</div>{/if}
</section>

<section class="card">
    <h2>{t.hotkeys}</h2>
    <p class="muted note">{t.hotkeysNote}</p>
    {#each HOTKEYS as key (key)}
        <div class="row hotkey">
            <label for="hk-{key}">{t.hotkeyNames[key]}</label>
            <input id="hk-{key}" readonly class:bad={failed[key] && editing !== key}
                value={editing === key ? t.pressShortcut : pretty(settings.hotkeys[key]) || t.off}
                onfocus={() => startEdit(key)} onblur={stopEdit} onkeydown={(e) => onKey(key, e)} />
            <button class="link" disabled={!settings.hotkeys[key]} onclick={() => setHotkey(key, '').then(loadFailed)}>{t.turnOff}</button>
            {#if failed[key] && editing !== key}<span class="err">{failed[key]}</span>{/if}
        </div>
    {/each}
</section>

<style>
    .note { margin: -6px 0 12px; font-size: 12.5px; }
    .hotkey { margin-bottom: 8px; }
    .hotkey label { width: 190px; }
    .hotkey input { width: 190px; cursor: pointer; }
    .small { font-size: 12.5px; display: block; margin: 4px 0 0 24px; }
</style>
