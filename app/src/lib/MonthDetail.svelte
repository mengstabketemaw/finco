<script lang="ts">
  // One month from the Savings grid: how the net came about, where the money
  // went against the month before, and the biggest payments.
  import CategoryDetail from './CategoryDetail.svelte'
  import { inPeriod, periodLabel } from './budget'
  import { birr, category, dayLabel, title } from './money'
  import { biggest, net, type MonthRow } from './savings'
  import { data, ui } from './store.svelte'

  let { rows, index, onmove, onclose }: {
    /** Newest first. */
    rows: MonthRow[]
    index: number
    onmove: (index: number) => void
    onclose: () => void
  } = $props()

  const r = $derived(rows[index])
  /** The month before, when it is whole. */
  const before = $derived(rows[index + 1] && !rows[index + 1].partial ? rows[index + 1] : null)
  const cats = $derived([...r.byCategory].sort((a, b) => b[1] - a[1]).filter(([, v]) => v >= 100))
  const max = $derived(Math.max(1, ...cats.map(([, v]) => v)))
  const top = $derived(biggest(data.txns, r.period))
  let showAll = $state(false)
  let detail = $state<string | null>(null)

  const signed = (n: number) => (n < 0 ? '−' : n > 0 ? '+' : '') + birr(Math.abs(n), true)

  /** How a finished month's category moved; small moves aren't worth a line. */
  function change(id: string, v: number): string | null {
    if (!before || r.running) return null
    const d = v - (before.byCategory.get(id) ?? 0)
    return Math.abs(d) >= 10000 ? `${d > 0 ? '▲' : '▼'} ${birr(Math.abs(d), true)}` : null
  }

  function verdict(): string {
    const n = net(r)
    if (r.partial) return 'Your messages start after this salary came in, so there is nothing to compare with.'
    const aside = r.emergency ? ` Without the emergency it would be ${signed(n + r.emergency)}.` : ''
    if (n < 0) return `${birr(-n, true)} more ${r.running ? 'going out, bills included,' : 'went out'} than came in.${aside}`
    if (!r.target) return `You kept ${Math.round((n / Math.max(1, r.income)) * 100)}% of what came in.${aside}`
    return (n >= r.target ? `Past your goal of ${birr(r.target, true)}.` : `${birr(r.target - n, true)} short of your goal of ${birr(r.target, true)}.`) + aside
  }

  function openHome() {
    ui.period = r.index
    ui.tab = 'home'
  }
</script>

<!-- Capture phase, so Esc closes only what is on top. -->
<svelte:window onkeydowncapture={(e) => e.key === 'Escape' && !ui.open && detail === null && onclose()} />

<div class="backdrop" onclick={onclose} role="presentation"></div>
<div class="modal card" role="dialog" aria-modal="true" aria-label="{r.month} {r.year}">
  <header>
    <button class="ghost" onclick={() => onmove(index + 1)} disabled={index >= rows.length - 1} aria-label="Month before">‹</button>
    <div class="name">
      <h3>{r.month} {r.year}</h3>
      <span class="muted small">{periodLabel(r.period)}</span>
    </div>
    <button class="ghost" onclick={() => onmove(index - 1)} disabled={index === 0} aria-label="Month after">›</button>
    <button class="ghost" onclick={onclose} aria-label="Close">✕</button>
  </header>

  <div class="body">
    {#if !r.partial}
      <div class="net" class:good={net(r) > 0} class:over={net(r) < 0}>{signed(net(r))}</div>
    {/if}
    <p class="small muted">{verdict()}</p>

    <dl>
      <dt>Came in</dt><dd>{birr(r.income, true)}</dd>
      <dt>Went out</dt><dd>−{birr(r.spent - r.emergency, true)}</dd>
      {#if r.emergency}<dt>🚨 Emergency</dt><dd>−{birr(r.emergency, true)}</dd>{/if}
      {#if r.unpaidBills}<dt>Bills still due</dt><dd>−{birr(r.unpaidBills, true)}</dd>{/if}
      {#if !r.partial}<dt class="sum">Net</dt><dd class="sum">{signed(net(r))}</dd>{/if}
      {#if r.lentOut}<dt>Lent, not back yet</dt><dd>{birr(r.lentOut, true)}</dd>{/if}
    </dl>

    <h4>Where it went {#if before && !r.running}<span class="muted small">· ▲▼ against {before.month}</span>{/if}</h4>
    <ul>
      {#each showAll ? cats : cats.slice(0, 6) as [id, v] (id)}
        <li>
          <button class="ghost cat" onclick={() => (detail = id)}>
            <span class="row">
              <span>{category(id).emoji} {category(id).label}</span>
              <span class="spacer"></span>
              {#if change(id, v)}<span class="muted small">{change(id, v)}</span>{/if}
              <strong>{birr(v, true)}</strong>
            </span>
            <span class="track"><span class="fill" style:width="{(v / max) * 100}%"></span></span>
          </button>
        </li>
      {/each}
    </ul>
    {#if cats.length > 6}<button class="ghost small link" onclick={() => (showAll = !showAll)}>{showAll ? 'Show less' : `${cats.length - 6} more`}</button>{/if}

    {#if top.length}
      <h4>Biggest payments</h4>
      <ul>
        {#each top as t (t.id)}
          <li>
            <button class="ghost pay" onclick={() => (ui.open = t.id)}>
              <span class="who"><span class="what">{category(t.category).emoji} {t.note?.trim() || title(t)}</span><span class="muted small">{dayLabel(t.occurred_at)} · {category(t.category).label}</span></span>
              <strong>{birr(t.counted, true)}</strong>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
    <button class="ghost small link" onclick={openHome}>Open this month in Home ›</button>
  </div>
</div>

{#if detail}
  <CategoryDetail id={detail} list={data.txns.filter((t) => inPeriod(t, r.period))} period={periodLabel(r.period)} onclose={() => (detail = null)} />
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 0.35);
    z-index: 8;
  }
  .modal {
    position: fixed;
    z-index: 9;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    width: min(480px, calc(100vw - 2rem));
    max-height: calc(100vh - 2rem);
    display: flex;
    flex-direction: column;
    padding: 0;
    box-shadow: 0 10px 40px rgb(0 0 0 / 0.2);
  }
  header {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.7rem 0.8rem;
    border-bottom: 1px solid var(--surface-2);
  }
  .name {
    flex: 1;
    text-align: center;
  }
  h3 {
    margin: 0;
  }
  .body {
    overflow-y: auto;
    padding: 0.9rem 1.1rem calc(1.1rem + env(safe-area-inset-bottom));
  }
  .net {
    font-size: 2.1rem;
    font-weight: 700;
    line-height: 1.15;
  }
  .good {
    color: var(--in);
  }
  .over {
    color: var(--danger);
  }
  p {
    margin: 0.1rem 0 0;
  }
  dl {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 0.3rem 0;
    margin: 0.8rem 0 0;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    text-align: right;
  }
  .sum {
    padding-top: 0.3rem;
    border-top: 1px solid var(--border);
    color: var(--text);
    font-weight: 700;
  }
  h4 {
    margin: 1.1rem 0 0.3rem;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .cat,
  .pay {
    width: 100%;
    padding: 0.35rem 0;
    text-align: left;
  }
  .cat {
    display: block;
  }
  .track {
    display: block;
    height: 6px;
    margin-top: 0.2rem;
    border-radius: 3px;
    background: var(--surface-2);
  }
  .fill {
    display: block;
    height: 100%;
    border-radius: 3px;
    background: var(--bar);
  }
  .pay {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
  }
  .who {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .what {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .link {
    margin-top: 0.5rem;
    padding: 0;
    color: var(--accent);
  }
  @media (max-width: 560px) {
    .modal {
      top: auto;
      bottom: 0;
      transform: translateX(-50%);
      width: 100vw;
      max-height: 90vh;
      border-radius: var(--radius) var(--radius) 0 0;
    }
  }
</style>
