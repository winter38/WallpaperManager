<script lang="ts">
    import type { FitMode } from './types';

    // Fit mode picker: each icon shows how a 4:3 photo would sit on a 16:9 screen
    interface Props {
        value: FitMode;
        onpick: (key: FitMode) => void;
    }
    let { value, onpick }: Props = $props();

    interface Fit {
        key: FitMode;
        name: string;
        text: string;
        later?: boolean;
    }
    interface Rect {
        x: number;
        y: number;
        w: number;
        h: number;
    }

    const FITS: Fit[] = [
        { key: 'fill', name: 'Заполнить', text: 'Покрывает экран целиком, лишнее обрезается по центру.' },
        { key: 'fit', name: 'По размеру', text: 'Картинка видна целиком и не выходит за экран, по краям поля цвета фона.' },
        { key: 'stretch', name: 'Растянуть', text: 'Растягивается до размера экрана, пропорции не сохраняются.' },
        { key: 'center', name: 'По центру', text: 'Исходный размер в центре экрана. Крупная картинка обрезается по краям.' },
        { key: 'span', name: 'Расширение', text: 'Одна картинка на все мониторы.', later: true },
    ];

    // A 64×36 screen in an 80×58 frame: room above and below for the part cropped by "fill"
    const S = { x: 8, y: 10, w: 64, h: 36 };
    function place(key: FitMode): Rect {
        const cx = S.x + S.w / 2;
        const cy = S.y + S.h / 2;
        switch (key) {
            case 'fill':
                return { x: S.x, y: cy - 24, w: S.w, h: 48 };
            case 'fit':
                return { x: cx - 24, y: S.y, w: 48, h: S.h };
            case 'stretch':
                return { x: S.x, y: S.y, w: S.w, h: S.h };
            case 'center':
                return { x: cx - 12, y: cy - 9, w: 24, h: 18 };
            default:
                // Span: one picture across two screens
                return { x: S.x, y: S.y - 6, w: S.w, h: 48 };
        }
    }

    let selected = $derived(FITS.find((f) => f.key === value) ?? FITS[0]);
    const uid = Math.random().toString(36).slice(2, 8);
</script>

{#snippet icon(key: FitMode)}
    {@const p = place(key)}
    <svg viewBox="0 0 80 58" width="96" height="70" aria-hidden="true" class="icon">
        <defs>
            <clipPath id="scr-{uid}"><rect x={S.x} y={S.y} width={S.w} height={S.h} rx="1.5" /></clipPath>
        </defs>
        <rect x={S.x} y={S.y} width={S.w} height={S.h} rx="1.5" class="empty" />
        {#if key === 'fill'}
            <!-- the part that is cropped -->
            <rect x={p.x} y={p.y} width={p.w} height={p.h} class="ghost" />
        {/if}
        <g clip-path="url(#scr-{uid})">
            <svg x={p.x} y={p.y} width={p.w} height={p.h} viewBox="0 0 100 100" preserveAspectRatio="none">
                <rect width="100" height="100" class="pic" />
                <circle cx="70" cy="30" r="12" class="mark" />
                <path d="M0 80 L30 45 L50 66 L64 52 L100 82 L100 100 L0 100 Z" class="mark" />
            </svg>
        </g>
        {#if key === 'span'}
            <line x1="40" y1={S.y} x2="40" y2={S.y + S.h} class="split" />
        {/if}
        <rect x={S.x} y={S.y} width={S.w} height={S.h} rx="1.5" class="frame" />
        <path d="M34 55 h12" class="stand" />
    </svg>
{/snippet}

<div class="grid" role="radiogroup" aria-label="Способ заполнения">
    {#each FITS as f (f.key)}
        <button
            type="button"
            role="radio"
            aria-checked={value === f.key}
            class="tile"
            class:on={value === f.key}
            disabled={f.later}
            title={f.text}
            onclick={() => onpick(f.key)}
        >
            {@render icon(f.key)}
            <span class="name">{f.name}</span>
            {#if f.later}<span class="muted tiny">позже</span>{/if}
        </button>
    {/each}
</div>
<span class="muted small">{selected.text}</span>

<style>
    .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(112px, 1fr)); gap: 8px; margin-bottom: 6px; }
    .tile {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: 4px;
        padding: 10px 6px 8px;
        border-radius: 8px;
    }
    .tile.on { border-color: var(--accent); box-shadow: inset 0 0 0 1px var(--accent); }
    .tile.on .name { color: var(--accent); font-weight: 600; }
    .tile:disabled { opacity: 0.45; }
    .name { font-size: 13px; }
    .tiny { font-size: 11px; margin-top: -3px; }
    .small { font-size: 12.5px; }

    .icon { display: block; overflow: visible; }
    .empty { fill: var(--bg); }
    .frame { fill: none; stroke: var(--muted); stroke-width: 1.4; }
    .tile.on .frame { stroke: var(--accent); }
    .stand { stroke: var(--muted); stroke-width: 1.4; stroke-linecap: round; }
    .split { stroke: var(--panel); stroke-width: 1.6; }
    .pic { fill: color-mix(in srgb, var(--accent) 22%, var(--panel)); }
    .mark { fill: color-mix(in srgb, var(--accent) 60%, var(--panel)); }
    .ghost { fill: none; stroke: var(--accent); stroke-width: 1; stroke-dasharray: 2 2; opacity: 0.7; }
</style>
