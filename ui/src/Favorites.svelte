<script lang="ts">
    import { invoke } from '@tauri-apps/api/core';
    import { num } from './format';
    import { i18n } from './i18n.svelte';
    import type { FieldErrors, Lists, PatchFn, Settings, Status } from './types';

    interface Props {
        settings: Settings;
        status: Status;
        errors: FieldErrors;
        patch: PatchFn;
    }
    let { settings, status, errors, patch }: Props = $props();

    let t = $derived(i18n.t);

    const PAGE = 100;
    let lists = $state.raw<Lists>({ favorites: [], blacklist: [] });
    let query = $state('');
    let shown = $state<'favorites' | 'blacklist'>('favorites');
    let limit = $state(PAGE);

    // The lists are reloaded when their length changes in the status: a like may come from a hotkey or the tray
    let sizes = $derived(`${status.favorites}/${status.blacklisted}`);
    $effect(() => {
        void sizes;
        invoke<Lists>('get_lists').then((l) => (lists = l));
    });

    let found = $derived.by(() => {
        const q = query.trim().toLowerCase();
        return q ? lists[shown].filter((p) => p.toLowerCase().includes(q)) : lists[shown];
    });

    function open(which: 'favorites' | 'blacklist') {
        shown = which;
        limit = PAGE;
    }

    const remove = (path: string) => invoke(shown === 'favorites' ? 'remove_favorite' : 'remove_blacklist', { path });

    function saveShare(e: Event & { currentTarget: HTMLInputElement }) {
        patch({ favorites_share: Math.round(Number(e.currentTarget.value)) });
    }
</script>

<section class="card">
    <h2>{t.favHow}</h2>
    <label class="check">
        <input type="checkbox" checked={settings.favorites_only} onchange={(e) => patch({ favorites_only: e.currentTarget.checked })} />
        {t.favOnly}
    </label>
    {#if settings.favorites_only}
        <p class="muted small">
            {status.favorites ? t.favOnlyNote : t.favEmpty}
        </p>
    {:else}
        <div class="row share">
            <label for="share">{t.favShare}</label>
            <input id="share" type="range" min="0" max="100" step="5" value={settings.favorites_share} onchange={saveShare} />
            <span class="num pct">{settings.favorites_share}%</span>
        </div>
        <p class="muted small">
            {settings.favorites_share
                ? t.favShareNote(settings.favorites_share)
                : t.favShareZero}
        </p>
    {/if}
    {#if errors.favorites_share}<span class="err">{errors.favorites_share}</span>{/if}
</section>

<section class="card">
    <div class="row head">
        <div class="row">
            <button class:active={shown === 'favorites'} onclick={() => open('favorites')}>{t.tabFavorites} ({num(status.favorites)})</button>
            <button class:active={shown === 'blacklist'} onclick={() => open('blacklist')}>{t.blacklist} ({num(status.blacklisted)})</button>
        </div>
        <input type="search" placeholder={t.search} aria-label={t.search} bind:value={query} />
    </div>
    {#if !lists[shown].length}
        <p class="muted">
            {shown === 'favorites'
                ? t.favNone
                : t.blacklistNone}
        </p>
    {:else if !found.length}
        <p class="muted">{t.nothingFound}</p>
    {:else}
        <ul>
            {#each found.slice(0, limit) as path (path)}
                <li>
                    <span class="mono path" title={path}>{path}</span>
                    <button class="link" onclick={() => remove(path)}>{shown === 'favorites' ? t.remove : t.restore}</button>
                </li>
            {/each}
        </ul>
        {#if found.length > limit}
            <button onclick={() => (limit += PAGE)}>{t.showMore(num(found.length - limit))}</button>
        {/if}
    {/if}
</section>

<style>
    .head { justify-content: space-between; margin-bottom: 8px; }
    .active { border-color: var(--accent); color: var(--accent); }
    .share { margin-top: 10px; }
    .share input { width: 240px; padding: 0; accent-color: var(--accent); }
    .pct { width: 44px; }
    .small { font-size: 12.5px; margin: 6px 0 0; }
    ul { list-style: none; margin: 0 0 10px; padding: 0; }
    li { display: flex; justify-content: space-between; align-items: center; gap: 12px; padding: 5px 0; border-bottom: 1px solid var(--line); }
    .path { word-break: break-all; }
</style>
