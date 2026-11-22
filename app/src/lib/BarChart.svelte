<script lang="ts">
  // One series of vertical bars with an optional goal line. Tap or hover a
  // bar to read it; the line under the chart says what it is.
  import { birr } from './money'

  let {
    bars,
    goal = null,
    height = 150,
    label,
    hint = 'Tap a bar to see it.',
  }: {
    bars: { label: string; value: number; detail: string; faded?: boolean }[]
    goal?: { value: number; label: string } | null
    height?: number
    /** What the chart shows, for screen readers. */
    label: string
    hint?: string
  } = $props()

  let width = $state(320)
  let active = $state<number | null>(null)

  const TOP = 16
  const BOTTOM = 20
  const plot = $derived(height - TOP - BOTTOM)
  const max = $derived(Math.max(1, goal?.value ?? 0, ...bars.map((b) => b.value)))
  const slot = $derived(width / Math.max(1, bars.length))
  const barW = $derived(Math.max(4, Math.min(36, slot - 6)))
  const y = (v: number) => TOP + plot - (v / max) * plot
  /** Rounded top, square base on the baseline. */
  function bar(x: number, v: number): string {
    const top = y(v)
    const h = TOP + plot - top
    if (h <= 0) return ''
    const r = Math.min(4, h, barW / 2)
    return `M${x},${TOP + plot}V${top + r}Q${x},${top} ${x + r},${top}H${x + barW - r}Q${x + barW},${top} ${x + barW},${top + r}V${TOP + plot}Z`
  }
  // Every label when they fit, else every other one.
  const every = $derived(slot < 34 ? 2 : 1)
</script>

<div class="chart" bind:clientWidth={width}>
  <svg {width} {height} role="img" aria-label={label}>
    <line class="base" x1="0" x2={width} y1={TOP + plot} y2={TOP + plot} />
    {#each bars as b, i (i)}
      {@const x = i * slot + (slot - barW) / 2}
      <path d={bar(x, b.value)} class="bar" class:faded={b.faded} class:active={active === i} />
      {#if i % every === 0 || active === i}
        <text class="tick" x={x + barW / 2} y={height - 5} text-anchor="middle">{b.label}</text>
      {/if}
      <!-- Hit area: the whole column, wider than the bar. -->
      <rect
        x={i * slot}
        y="0"
        width={slot}
        height={TOP + plot}
        fill="transparent"
        role="button"
        tabindex="0"
        aria-label="{b.label}: {b.detail}"
        onpointerenter={() => (active = i)}
        onclick={() => (active = active === i ? null : i)}
        onfocus={() => (active = i)}
        onkeydown={(e) => e.key === 'Escape' && (active = null)}
      />
    {/each}
    {#if goal}
      <line class="goal" x1="0" x2={width} y1={y(goal.value)} y2={y(goal.value)} />
      <text class="goal-label" x={width - 2} y={y(goal.value) - 4} text-anchor="end">{goal.label} {birr(goal.value, true)}</text>
    {/if}
  </svg>
  <p class="readout small" aria-live="polite">
    {#if active !== null && bars[active]}<strong>{bars[active].label}</strong> · {bars[active].detail}{:else}<span class="muted">{hint}</span>{/if}
  </p>
</div>

<style>
  .chart {
    width: 100%;
    min-width: 0;
  }
  svg {
    display: block;
    overflow: visible;
  }
  .base {
    stroke: var(--border);
  }
  .bar {
    fill: var(--accent);
  }
  .bar.faded {
    fill: var(--bar);
  }
  .bar.active {
    fill: var(--text);
  }
  .tick {
    font-size: 10px;
    fill: var(--muted);
  }
  .goal {
    stroke: var(--warn);
    stroke-width: 1.5;
    stroke-dasharray: 4 3;
  }
  .goal-label {
    font-size: 10px;
    fill: var(--muted);
  }
  rect:focus-visible {
    outline: 2px solid var(--accent);
  }
  .readout {
    margin: 0.3rem 0 0;
    min-height: 1.3em;
  }
</style>
