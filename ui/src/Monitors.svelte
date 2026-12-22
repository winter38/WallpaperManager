<script lang="ts">
    import { untrack } from 'svelte';
    import { invoke, convertFileSrc } from '@tauri-apps/api/core';
    import { fileName, countdown, hm } from './format';
    import type { FieldErrors, FitMode, PatchFn, Settings, Status } from './types';
    import FitPicker from './FitPicker.svelte';

    interface Props {
        settings: Settings;
        status: Status;
        errors: FieldErrors;
        patch: PatchFn;
        now: number;
        stamp: number;
    }
    let { settings, status, errors, patch, now, stamp }: Props = $props();

    // Monitor layout: rectangles scaled from desktop coordinates
    let box = $derived.by(() => {
        const ms = status.monitors;
        if (!ms.length) return null;
        const x0 = Math.min(...ms.map((m) => m.x));
        const y0 = Math.min(...ms.map((m) => m.y));
        const x1 = Math.max(...ms.map((m) => m.x + m.width));
        const y1 = Math.max(...ms.map((m) => m.y + m.height));
        return { x0, y0, w: x1 - x0, h: y1 - y0 };
    });

    interface Unit {
        key: 's' | 'm' | 'h';
        label: string;
        mul: number;
    }
    const UNITS: Unit[] = [
        { key: 's', label: 'сек', mul: 1 },
        { key: 'm', label: 'мин', mul: 60 },
        { key: 'h', label: 'ч', mul: 3600 },
    ];

    function bestUnit(sec: number): Unit {
        if (sec % 3600 === 0) return UNITS[2];
        if (sec % 60 === 0) return UNITS[1];
        return UNITS[0];
    }

    // The unit comes from the initial value; after that the user picks it
    let unit = $state(untrack(() => bestUnit(settings.interval_sec)));
    let amount = $derived(settings.interval_sec / unit.mul);

    function saveInterval(value: string, u: Unit = unit) {
        unit = u;
        const sec = Math.round(Number(value) * u.mul);
        patch({ interval_sec: Number.isFinite(sec) ? sec : -1 });
    }

    function saveDelay(e: Event & { currentTarget: HTMLInputElement }) {
        const v = Math.round(Number(e.currentTarget.value));
        patch({ change_delay_sec: Number.isFinite(v) ? v : -1 });
    }

    function saveQuality(e: Event & { currentTarget: HTMLInputElement }) {
        const v = Math.round(Number(e.currentTarget.value));
        patch({ jpeg_quality: Number.isFinite(v) ? v : -1 });
    }


    const nextOn = (id: string) => invoke('next', { monitor: id });
    const prevOn = (id: string) => invoke('prev', { monitor: id });
    const like = (id: string) => invoke('favorite', { monitor: id });
    const hide = (id: string) => invoke('blacklist', { monitor: id });

    // Render files a and b alternate, so the status timestamp is added to the address
    const previewSrc = (path: string) => `${convertFileSrc(path)}?v=${stamp}`;
</script>

<section class="card">
    <h2>Мониторы</h2>
    {#if !box}
        <p class="muted">Windows не сообщила о мониторах.</p>
    {:else}
        <div class="scheme" style="aspect-ratio: {box.w} / {box.h}; width: min(100%, 560px, {Math.round((240 * box.w) / box.h)}px)">
            {#each status.monitors as m, i (m.id)}
                <div
                    class="mon"
                    style="left:{((m.x - box.x0) / box.w) * 100}%; top:{((m.y - box.y0) / box.h) * 100}%; width:{(m.width / box.w) * 100}%; height:{(m.height / box.h) * 100}%"
                >
                    {#if m.image}
                        <img src={previewSrc(m.image)} alt="" draggable="false" />
                    {/if}
                    <span class="n">{i + 1}</span>
                    {#if !m.image}<span class="muted res">{m.width}×{m.height}</span>{/if}
                </div>
            {/each}
        </div>

        <table>
            <tbody>
                {#each status.monitors as m, i (m.id)}
                    <tr>
                        <td class="n-cell">{i + 1}</td>
                        <td class="num">{m.width}×{m.height}</td>
                        <td class="mono cur" title={m.current ?? ''}>{m.current ? fileName(m.current) : '—'}</td>
                        <td class="actions">
                            <button class="heart" class:on={m.favorite} aria-pressed={m.favorite} disabled={!m.current}
                                title={m.favorite ? 'Убрать из избранного' : 'В избранное'} aria-label="В избранном" onclick={() => like(m.id)}>
                                <svg viewBox="0 0 24 24" width="17" height="17" aria-hidden="true"><path d="M12 20.5 4.6 13.2a4.8 4.8 0 0 1 6.8-6.8l.6.6.6-.6a4.8 4.8 0 0 1 6.8 6.8Z" /></svg>
                            </button>
                            <button onclick={() => prevOn(m.id)} disabled={!m.has_prev}>Предыдущая</button>
                            <button onclick={() => nextOn(m.id)} disabled={!status.files && !status.favorites}>Следующая</button>
                            <button class="link" title="Картинка попадёт в чёрный список, файл на диске останется" onclick={() => hide(m.id)} disabled={!m.current}>не показывать</button>
                        </td>
                    </tr>
                {/each}
            </tbody>
        </table>
    {/if}
</section>

<section class="card">
    <h2>Расписание</h2>
    <div class="field">
        <label for="interval">Менять обои каждые</label>
        <div class="row">
            <input id="interval" type="number" min="1" value={amount} class:bad={errors.interval_sec}
                onchange={(e) => saveInterval(e.currentTarget.value)} />
            <select value={unit.key} onchange={(e) => (unit = UNITS.find((u) => u.key === e.currentTarget.value) ?? unit)}>
                {#each UNITS as u (u.key)}<option value={u.key}>{u.label}</option>{/each}
            </select>
        </div>
        {#if errors.interval_sec}
            <span class="err">Интервал: от 10 секунд до 24 часов</span>
        {:else}
            <span class="muted small">
                {#if status.paused}
                    Сейчас пауза{status.paused_until_ms ? ` до ${hm(status.paused_until_ms)}` : ' до перезапуска'}.
                {:else if status.next_change_ms}
                    Следующая смена через {countdown(status.next_change_ms, now)}.
                {/if}
            </span>
        {/if}
    </div>

    <div class="field">
        <span class="label">Порядок смены</span>
        <label class="check">
            <input type="radio" name="order" checked={settings.change_order === 'together'} onchange={() => patch({ change_order: 'together' })} />
            Все мониторы сразу
        </label>
        {#if settings.change_order === 'together'}
            <div class="row sub">
                <label for="delay">Задержка между мониторами, с</label>
                <input id="delay" type="number" min="0" max="60" value={settings.change_delay_sec} class:bad={errors.change_delay_sec}
                    onchange={saveDelay} />
                <span class="muted small">0 — одновременно, иначе по очереди: первый, через эту паузу второй. Если за интервал не успеть, пауза сокращается</span>
            </div>
            {#if errors.change_delay_sec}<span class="err sub">{errors.change_delay_sec}</span>{/if}
        {/if}
        <label class="check">
            <input type="radio" name="order" checked={settings.change_order === 'one_by_one'} onchange={() => patch({ change_order: 'one_by_one' })} />
            По одному: каждый раз меняется один монитор, следующий по кругу
        </label>
        {#if settings.change_order === 'one_by_one' && status.monitors.length > 1}
            <span class="muted small sub">
                Мониторов {status.monitors.length}, поэтому каждый меняется в {status.monitors.length} раза реже интервала.
            </span>
        {/if}
        <span class="muted small">Кнопка «Следующая» всегда меняет все мониторы сразу.</span>
    </div>
</section>

<section class="card">
    <h2>Подготовка картинки</h2>
    <div class="field">
        <span class="label">Способ заполнения</span>
        <FitPicker value={settings.fit} onpick={(key: FitMode) => patch({ fit: key })} />
        <span class="muted small">Текущие обои подготовятся заново сразу после выбора.</span>
    </div>
    {#if settings.fit === 'fit' || settings.fit === 'center'}
        <div class="field inline">
            <label for="bg">Цвет полей</label>
            <input id="bg" type="color" value={settings.fit_background} onchange={(e) => patch({ fit_background: e.currentTarget.value })} />
            <span class="muted small">заполняет экран вокруг картинки</span>
        </div>
    {/if}
    <div class="field">
        <label for="q">Качество JPEG</label>
        <div class="row">
            <input id="q" type="number" min="70" max="100" value={settings.jpeg_quality} class:bad={errors.jpeg_quality} onchange={saveQuality} />
            <span class="muted small">от 70 до 100. Картинка под монитор 1920×1080 при 95 весит около 1 МБ.</span>
        </div>
        {#if errors.jpeg_quality}<span class="err">{errors.jpeg_quality}</span>{/if}
    </div>
</section>

<style>
    .scheme {
        position: relative;
        margin: 4px auto 16px;
    }
    .mon {
        position: absolute;
        border: 2px solid var(--accent);
        border-radius: 4px;
        background: var(--monitor);
        display: flex;
        flex-direction: column;
        align-items: center;
        justify-content: center;
        overflow: hidden;
        /* Gap between neighbouring monitors */
        transform: scale(0.97);
    }
    .mon img { position: absolute; inset: 0; width: 100%; height: 100%; object-fit: cover; }
    .n { font-size: 22px; font-weight: 600; position: relative; }
    .mon:has(img) .n { color: #fff; font-size: 15px; position: absolute; left: 7px; top: 3px; text-shadow: 0 1px 3px rgba(0, 0, 0, 0.9); }
    .label { font-weight: 500; }
    .sub { margin-left: 24px; }
    #delay { width: 70px; }
    .field.inline { flex-direction: row; align-items: center; gap: 8px; }
    input[type='color'] { width: 44px; height: 28px; padding: 2px; }
    .res { font-size: 12px; }
    table { width: 100%; border-collapse: collapse; }
    td { padding: 6px 8px; border-top: 1px solid var(--line); }
    .n-cell { font-weight: 600; width: 24px; }
    .cur { max-width: 0; width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .actions { text-align: right; white-space: nowrap; }
    .heart { padding: 5px 8px; vertical-align: middle; color: var(--muted); line-height: 0; }
    .heart path { fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linejoin: round; }
    .heart.on { color: var(--danger); }
    .heart.on path { fill: currentColor; }
    .small { font-size: 12.5px; }
    input[type='number'] { width: 100px; }
</style>
