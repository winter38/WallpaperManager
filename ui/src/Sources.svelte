<script lang="ts">
    import { invoke } from '@tauri-apps/api/core';
    import { open } from '@tauri-apps/plugin-dialog';
    import { num, dur, dateTime, normPath } from './format';
    import { i18n } from './i18n.svelte';
    import type { FieldErrors, PatchFn, Settings, Source, Status } from './types';

    interface Props {
        settings: Settings;
        status: Status;
        errors: FieldErrors;
        patch: PatchFn;
    }
    let { settings, status, errors, patch }: Props = $props();

    let t = $derived(i18n.t);

    let excludeText = $derived(settings.exclude.join('\n'));

    function sourceFiles(path: string): number | undefined {
        const key = normPath(path);
        return status.sources.find((s) => normPath(s.path) === key)?.files;
    }

    function isUnavailable(path: string): boolean {
        const key = normPath(path);
        return (status.last_scan?.unavailable ?? []).some((p) => normPath(p) === key);
    }

    function sourceState(src: Source): 'off' | 'scanning' | 'offline' | 'online' {
        if (!src.enabled) return 'off';
        if (status.scanning) return 'scanning';
        if (isUnavailable(src.path)) return 'offline';
        return 'online';
    }

    async function addFolders() {
        const picked = await open({ directory: true, multiple: true, title: t.pickFolders });
        if (!picked) return;
        const list = Array.isArray(picked) ? picked : [picked];
        const have = new Set(settings.sources.map((s) => normPath(s.path)));
        const added: Source[] = list.filter((p) => !have.has(normPath(p))).map((path) => ({ path, recursive: true, enabled: true }));
        // The core starts a scan by itself when the folder list changes
        if (added.length) patch({ sources: [...settings.sources, ...added] });
    }

    function updateSource(i: number, change: Partial<Source>) {
        patch({ sources: settings.sources.map((s, j) => (j === i ? { ...s, ...change } : s)) });
    }

    function removeSource(i: number) {
        patch({ sources: settings.sources.filter((_, j) => j !== i) });
    }

    function saveExclude(e: Event & { currentTarget: HTMLTextAreaElement }) {
        const lines = e.currentTarget.value
            .split(/\r?\n/)
            .map((l) => l.trim())
            .filter(Boolean);
        patch({ exclude: lines });
    }

    function saveNumber(key: 'min_file_kb', e: Event & { currentTarget: HTMLInputElement }) {
        const v = Number(e.currentTarget.value);
        patch({ [key]: Number.isFinite(v) ? Math.round(v) : -1 });
    }

    const rescan = () => invoke('rescan', { kind: 'full' });
</script>

<section class="card">
    <div class="row head">
        <h2>{t.folders}</h2>
        <button class="primary" onclick={addFolders}>{t.addFolder}</button>
    </div>

    {#if settings.sources.length === 0}
        <p class="muted">{t.noFolders}</p>
    {:else}
        <table>
            <thead>
                <tr>
                    <th>{t.colPath}</th>
                    <th class="r">{t.colFiles}</th>
                    <th>{t.colState}</th>
                    <th>{t.colSubfolders}</th>
                    <th>{t.colEnabled}</th>
                    <th></th>
                </tr>
            </thead>
            <tbody>
                {#each settings.sources as src, i (src.path)}
                    <tr class:off={!src.enabled}>
                        <td class="mono path" title={src.path}>
                            {src.path}
                            {#if errors[`sources.${i}.path`]}<div class="err">{errors[`sources.${i}.path`]}</div>{/if}
                        </td>
                        <td class="r num">{sourceFiles(src.path) != null ? num(sourceFiles(src.path)) : '—'}</td>
                        <td class:bad-state={sourceState(src) === 'offline'}>{t.sourceStates[sourceState(src)]}</td>
                        <td><input type="checkbox" checked={src.recursive} onchange={(e) => updateSource(i, { recursive: e.currentTarget.checked })} /></td>
                        <td><input type="checkbox" checked={src.enabled} onchange={(e) => updateSource(i, { enabled: e.currentTarget.checked })} /></td>
                        <td><button class="link" title={t.removeFolder} onclick={() => removeSource(i)}>{t.remove}</button></td>
                    </tr>
                {/each}
            </tbody>
        </table>
        <p class="muted small">
            {t.foldersNote}
        </p>
    {/if}
</section>

<section class="card">
    <div class="row head">
        <h2>{t.scan}</h2>
        <button onclick={rescan} disabled={!!status.scanning || settings.sources.length === 0}>{t.rescan}</button>
    </div>

    {#if status.scanning}
        <div class="progress">
            <div class="row"><span class="spinner"></span> {t.found(num(status.scanning.files), num(status.scanning.dirs))}</div>
            <div class="mono muted current" title={status.scanning.current}>{status.scanning.current}</div>
        </div>
    {/if}

    <dl>
        <dt>{t.inIndex}</dt>
        <dd class="num">{t.indexSize(num(status.files), num(status.folders))}</dd>
        {#if status.last_scan}
            <dt>{t.lastScan}</dt>
            <dd class="num">
                {t.lastScanInfo(dateTime(status.last_scan.finished_ms), dur(status.last_scan.elapsed_ms), num(status.last_scan.dirs))}
            </dd>
            {#if status.last_scan.unavailable.length}
                <dt>{t.unavailable}</dt>
                <dd class="mono">{status.last_scan.unavailable.join(', ')}</dd>
            {/if}
        {/if}
        <dt>{t.shownInCycle}</dt>
        <dd class="num">{t.shownOf(num(status.cycle_shown), num(status.files))}</dd>
        {#if status.extensions.length}
            <dt>{t.formats}</dt>
            <dd class="mono">{status.extensions.join(' ')}</dd>
        {/if}
    </dl>
</section>

<section class="card">
    <h2>{t.exclusions}</h2>
    <div class="field">
        <label for="exclude">{t.exclusionsLabel}</label>
        <textarea id="exclude" rows="4" class="mono" class:bad={errors.exclude} value={excludeText} onchange={saveExclude}
            placeholder={t.exclusionsExample}></textarea>
        <span class="muted small">{t.exclusionsNote}</span>
        {#if errors.exclude}<span class="err">{errors.exclude}</span>{/if}
    </div>
    <label class="check">
        <input type="checkbox" checked={settings.skip_hidden} onchange={(e) => patch({ skip_hidden: e.currentTarget.checked })} />
        {t.skipHidden}
    </label>
    <div class="field inline">
        <label for="minkb">{t.minSize}</label>
        <input id="minkb" type="number" min="0" max="100000" value={settings.min_file_kb} class:bad={errors.min_file_kb}
            onchange={(e) => saveNumber('min_file_kb', e)} />
        <span class="muted small">{t.minSizeNote}</span>
        {#if errors.min_file_kb}<span class="err">{errors.min_file_kb}</span>{/if}
    </div>
</section>

<style>
    .head { justify-content: space-between; margin-bottom: 8px; }
    .head h2 { margin: 0; }
    table { width: 100%; border-collapse: collapse; }
    th { text-align: left; font-weight: 500; color: var(--muted); font-size: 12.5px; padding: 4px 8px; border-bottom: 1px solid var(--line); }
    td { padding: 6px 8px; border-bottom: 1px solid var(--line); vertical-align: top; }
    tr:last-child td { border-bottom: none; }
    tr.off td { color: var(--muted); }
    .r { text-align: right; }
    .path { word-break: break-all; }
    .bad-state { color: var(--danger); }
    .small { font-size: 12.5px; }
    dl { display: grid; grid-template-columns: max-content 1fr; gap: 6px 16px; margin: 8px 0 0; }
    dt { color: var(--muted); }
    dd { margin: 0; }
    .progress { margin: 4px 0 12px; }
    .current { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; margin-top: 4px; }
    .spinner {
        width: 12px;
        height: 12px;
        border: 2px solid var(--line);
        border-top-color: var(--accent);
        border-radius: 50%;
        animation: spin 0.8s linear infinite;
    }
    @keyframes spin { to { transform: rotate(360deg); } }
    .field.inline { flex-direction: row; align-items: center; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
    .field.inline input { width: 100px; }
    textarea { resize: vertical; }
</style>
