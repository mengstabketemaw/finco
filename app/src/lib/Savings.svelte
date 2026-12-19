<script lang="ts">
  // The year as a grid of months, coloured by what each one saved: in, out
  // and net on the card, everything else in the window a tap opens.
  import MonthDetail from './MonthDetail.svelte'
  import { level, months, net, type MonthRow } from './savings'
  import { birr } from './money'
  import { data } from './store.svelte'

  /** Newest first. */
  const rows = $derived(months(data.txns, data.plans))
  const done = $derived(rows.filter((r) => !r.running && !r.partial))
  const total = $derived(done.reduce((s, r) => s + r.kept, 0))
  const full = $derived(rows.filter((r) => !r.partial))
  const cost = (r: MonthRow) => r.spent + r.unpaidBills
  const costliest = $derived(full.length > 1 ? full.reduce((a, b) => (cost(b) > cost(a) ? b : a)) : null)
  const best = $derived(done.length > 1 ? done.reduce((a, b) => (b.kept > a.kept ? b : a)) : null)

  /** Newest year first, and its newest month first. */
  const years = $derived([...new Set(rows.map((r) => r.year))].map((year) => ({ year, list: rows.filter((r) => r.year === year) })))

  let open = $state<number | null>(null)
  const signed = (n: number) => (n < 0 ? '−' : n > 0 ? '+' : '') + birr(Math.abs(n), true)
</script>

<header>
  <div>
    <h2>Savings</h2>
    {#if done.length}
      <p class="muted small">{total < 0 ? 'Overspent' : 'Saved'} <strong class="total">{birr(Math.abs(total), true)}</strong> over {done.length} finished month{done.length === 1 ? '' : 's'}</p>
    {/if}
  </div>
  <div class="legend small muted" role="img" aria-label="Colours: red is overspent, green is saved, darkest green reached the savings goal">
    <span>Overspent</span>
    {#each [-3, -2, -1, 0, 1, 2, 3, 4] as l}<i class="l{l}"></i>{/each}
    <span>Goal</span>
  </div>
</header>

{#if !data.loaded}
  <p class="empty">Loading…</p>
{:else if data.txns.length === 0}
  <section class="card"><p class="muted">Your months show up here once there are payments.</p></section>
{:else}
  {#each years as y (y.year)}
    <h3>{y.year}</h3>
    <div class="grid">
      {#each y.list as r (r.period.key)}
        <button class="month l{level(r)}" class:now={r.running} onclick={() => (open = r.index)}>
          <span class="top">
            <strong>{r.month}</strong>
            {#if r.running}<span class="tag">now</span>{/if}
            {#if r === costliest}<span class="tag">costliest</span>{:else if r === best}<span class="tag">best</span>{/if}
            {#if r.partial}<span class="tag">partial</span>{/if}
          </span>
          <span class="line"><span>In</span><span>{birr(r.income, true)}</span></span>
          <span class="line"><span>Out</span><span>{birr(r.spent, true)}</span></span>
          {#if r.unpaidBills}<span class="line"><span>Bills due</span><span>{birr(r.unpaidBills, true)}</span></span>{/if}
          <span class="net">
            <span>{r.partial ? 'Salary not seen' : 'Net'}</span>
            {#if !r.partial}<strong>{signed(net(r))}</strong>{/if}
          </span>
        </button>
      {/each}
    </div>
  {/each}
{/if}

{#if open !== null && rows[open]}
  <MonthDetail {rows} index={open} onmove={(i) => (open = i)} onclose={() => (open = null)} />
{/if}

<style>
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 0.5rem 1rem;
    margin-bottom: 0.75rem;
  }
  header p {
    margin: 0;
  }
  .total {
    color: var(--text);
    font-size: 1.05rem;
  }
  .legend {
    display: flex;
    align-items: center;
    gap: 3px;
  }
  .legend i {
    width: 14px;
    height: 14px;
    border-radius: 3px;
    background: var(--fill);
  }
  .legend span:first-child {
    margin-right: 0.3rem;
  }
  .legend span:last-child {
    margin-left: 0.3rem;
  }
  h3 {
    margin: 0.75rem 0 0.4rem;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 0.6rem;
  }
  .month {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    justify-content: flex-start;
    gap: 0.15rem;
    min-height: 10rem;
    padding: 0.75rem 0.85rem;
    border: none;
    border-radius: 12px;
    background: var(--fill);
    color: var(--ink);
    font: inherit;
    text-align: left;
  }
  button.month:hover:not(:disabled) {
    background: var(--fill);
    box-shadow: 0 0 0 2px var(--text);
  }
  .month.now {
    box-shadow: 0 0 0 2px var(--accent);
  }
  .month:focus-visible {
    outline: 3px solid var(--text);
    outline-offset: 2px;
  }
  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.15rem 0.35rem;
    margin-bottom: 0.35rem;
  }
  .tag {
    padding: 0 0.4rem;
    border: 1px solid currentColor;
    border-radius: 999px;
    font-size: 0.68rem;
    line-height: 1.25rem;
  }
  .line {
    display: flex;
    justify-content: space-between;
    gap: 0.5rem;
    font-size: 0.85rem;
  }
  .net {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 0 0.5rem;
    margin-top: auto;
    padding-top: 0.5rem;
    font-size: 0.85rem;
  }
  .net strong {
    font-size: 1.4rem;
    line-height: 1.2;
  }

  /* Two hues and a neutral middle; the ink stays readable on every step. */
  .l0 { --fill: var(--surface-2); --ink: var(--text); }
  .l1 { --fill: #d8ecdf; --ink: #1d2a22; }
  .l2 { --fill: #aed8be; --ink: #1d2a22; }
  .l3 { --fill: #78ba94; --ink: #14201a; }
  .l4 { --fill: #2b7049; --ink: #ffffff; }
  .l-1 { --fill: #f7ddd5; --ink: #33201b; }
  .l-2 { --fill: #edb5a5; --ink: #33201b; }
  .l-3 { --fill: #a83f2a; --ink: #ffffff; }
  @media (prefers-color-scheme: dark) {
    .l1 { --fill: #213a2d; --ink: #e8e6e1; }
    .l2 { --fill: #28523d; --ink: #e8e6e1; }
    .l3 { --fill: #317050; --ink: #ffffff; }
    .l4 { --fill: #8bd3a2; --ink: #10201a; }
    .l-1 { --fill: #43291f; --ink: #e8e6e1; }
    .l-2 { --fill: #6e3628; --ink: #f4ece9; }
    .l-3 { --fill: #f0937f; --ink: #2a120c; }
  }
  @media (max-width: 720px) {
    .grid {
      grid-template-columns: repeat(2, 1fr);
    }
  }
</style>
