<script lang="ts">
    import { onMount } from 'svelte';
    import { invoke } from '@tauri-apps/api/core';
    import type { FieldErrors, Hotkeys, PatchFn, Settings } from './types';

    interface Props {
        settings: Settings;
        errors: FieldErrors;
        patch: PatchFn;
    }
    let { settings, errors, patch }: Props = $props();

    type HotkeyKey = 'next' | 'prev' | 'favorite' | 'blacklist';
    const HOTKEYS: { key: HotkeyKey; name: string }[] = [
        { key: 'next', name: 'Следующая' },
        { key: 'prev', name: 'Предыдущая' },
        { key: 'favorite', name: 'В избранное или убрать' },
        { key: 'blacklist', name: 'Больше не показывать' },
    ];

    // The field where a shortcut is being typed now
    let editing = $state<HotkeyKey | null>(null);
    let failed = $state<Partial<Record<keyof Hotkeys, string>>>({});

    const loadFailed = async () => (failed = await invoke<typeof failed>('hotkey_errors'));
    onMount(() => void loadFailed());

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

    /** «Ctrl+Alt+ArrowRight» → «Ctrl + Alt + →» */
    function pretty(text: string): string {
        const names: Record<string, string> = { ArrowRight: '→', Right: '→', ArrowLeft: '←', Left: '←', ArrowUp: '↑', ArrowDown: '↓', Super: 'Win' };
        return text
            .split('+')
            .map((p) => names[p] ?? p.replace(/^(Key|Digit)(?=.$)/, ''))
            .join(' + ');
    }
</script>

<section class="card">
    <h2>Запуск</h2>
    <label class="check">
        <input type="checkbox" checked={settings.autostart} onchange={(e) => patch({ autostart: e.currentTarget.checked })} />
        Запускать вместе с Windows
    </label>
    <span class="muted small">
        Программа стартует сразу в трей, без окна. То же переключается в меню иконки в трее.
    </span>
    {#if errors.autostart}<div class="err">{errors.autostart}</div>{/if}
</section>

<section class="card">
    <h2>Горячие клавиши</h2>
    <p class="muted note">Действуют на тот монитор, где сейчас курсор мыши. Чтобы сменить сочетание, щёлкните по полю и нажмите новое.</p>
    {#each HOTKEYS as h (h.key)}
        <div class="row hotkey">
            <label for="hk-{h.key}">{h.name}</label>
            <input id="hk-{h.key}" readonly class:bad={failed[h.key] && editing !== h.key}
                value={editing === h.key ? 'Нажмите сочетание…' : pretty(settings.hotkeys[h.key]) || 'выключено'}
                onfocus={() => startEdit(h.key)} onblur={stopEdit} onkeydown={(e) => onKey(h.key, e)} />
            <button class="link" disabled={!settings.hotkeys[h.key]} onclick={() => setHotkey(h.key, '').then(loadFailed)}>выключить</button>
            {#if failed[h.key] && editing !== h.key}<span class="err">{failed[h.key]}</span>{/if}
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
