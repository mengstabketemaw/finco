<script lang="ts">
  import { onDestroy, untrack } from 'svelte'
  import { api, type Plans } from './api'
  import BarChart from './BarChart.svelte'
  import { isSalary, weekLabel, weekRows, weekStart } from './budget'
  import { habits, squeeze, weeks } from './habits'
  import { spendCategories, weeklyCategories, birr, category, dayLabel, toSantim } from './money'
  import { data, toast } from './store.svelte'

  /** A salary lasts about this many weeks. */
  const WEEKS = 30 / 7

  // Text being edited, so half-typed numbers aren't reformatted underfoot.
  let salary = $state('')
  let percent = $state(20)
  let bills = $state<{ id: string; name: string; category: string; amount: string }[]>([])
  let weekly = $state<Record<string, string>>({})
  let goalName = $state('')
  let goalTarget = $state('')
  let goalSaved = $state('')

  // Filled in once: what you type is saved as it is, without being
  // reloaded and reformatted under your fingers.
  let ready = $state(false)
  $effect(() => {
    if (!data.loaded || ready) return
    untrack(() => fill(data.plans))
    ready = true
  })

  function fill(p: Plans) {
    salary = p.salary ? birr(p.salary, true) : ''
    percent = p.save_percent
    bills = p.bills.map((b) => ({ ...b, amount: b.amount ? birr(b.amount, true) : '' }))
    weekly = Object.fromEntries(Object.entries(p.weekly).map(([k, v]) => [k, birr(v, true)]))
    goalName = p.goal?.name ?? ''
    goalTarget = p.goal ? birr(p.goal.target, true) : ''
    goalSaved = p.goal ? birr(p.goal.saved, true) : ''
    lastSaved = JSON.stringify(build())
  }

  const amount = (text: string | undefined) => toSantim(text ?? '') ?? 0
  const salaryAmt = $derived(amount(salary))
  const saving = $derived(Math.round((salaryAmt * percent) / 100))
  const billsAmt = $derived(bills.reduce((s, b) => s + amount(b.amount), 0))
  const weeklyAmt = $derived(Object.values(weekly).reduce((s, v) => s + amount(v), 0))
  const dayToDay = $derived(Math.round(weeklyAmt * WEEKS))
  const buffer = $derived(salaryAmt - saving - billsAmt - dayToDay)

  const lastSalary = $derived(
    data.txns.filter((t) => isSalary(t, salaryAmt)).sort((a, b) => b.occurred_at.localeCompare(a.occurred_at))[0],
  )
  const thisWeek = $derived(new Map(weekRows(data.txns, { ...data.plans, weekly: Object.fromEntries(weeklyCategories().map((c) => [c.id, 1])) }, weekStart(Date.now())).map((r) => [r.id, r.spent])))

  // Your habits: what limits would fit, and where money could be kept.
  const history = $derived(weeks(data.txns, data.plans))
  const whole = $derived(history.filter((w) => !w.current).length)
  const hs = $derived(whole >= 2 ? habits(history) : [])
  const usual = $derived(new Map(hs.map((h) => [h.id, h.typical])))
  const suggested = $derived(hs.filter((h) => h.suggested > 0))
  const suggestedAmt = $derived(suggested.reduce((s, h) => s + h.suggested, 0))
  const applied = $derived(suggested.every((h) => amount(weekly[h.id]) === h.suggested))
  const ideas = $derived(squeeze(data.txns, hs))
  const ideasAmt = $derived(ideas.reduce((s, i) => s + i.monthly, 0))

  async function useSuggested() {
    for (const h of suggested) weekly[h.id] = birr(h.suggested, true)
    await save()
    toast('Weekly limits set. You can still change each one.')
  }

  /** "17/11": the Monday a week starts. */
  function monday(start: number): string {
    const d = new Date(start + 3 * 3_600_000)
    return `${d.getUTCDate()}/${d.getUTCMonth() + 1}`
  }

  function build(): Plans {
    const target = toSantim(goalTarget)
    return {
      ...$state.snapshot(data.plans),
      salary: salaryAmt,
      save_percent: percent,
      bills: bills
        .filter((b) => b.name.trim())
        .map((b) => ({ id: b.id, name: b.name.trim(), category: b.category, amount: amount(b.amount) })),
      weekly: Object.fromEntries(Object.entries(weekly).map(([k, v]) => [k, amount(v)] as const).filter(([, v]) => v > 0)),
      goal: goalName.trim() && target ? { name: goalName.trim(), target, saved: toSantim(goalSaved) ?? 0 } : null,
    }
  }

  // Saved as you go: a moment after you stop typing, when a field loses
  // focus, and when you leave the tab.
  let lastSaved = ''
  let status = $state<'' | 'saving' | 'saved'>('')
  let timer: ReturnType<typeof setTimeout> | undefined

  async function save() {
    clearTimeout(timer)
    if (!ready) return
    const plans = build()
    const json = JSON.stringify(plans)
    if (json === lastSaved) return
    lastSaved = json
    status = 'saving'
    await api.savePlans(plans)
    data.plans = plans
    status = 'saved'
  }

  function soon() {
    clearTimeout(timer)
    timer = setTimeout(save, 800)
  }

  onDestroy(() => void save())

  function addBill() {
    bills.push({ id: crypto.randomUUID(), name: '', category: 'other', amount: '' })
  }

  function removeBill(i: number) {
    bills.splice(i, 1)
    save()
  }
</script>

<div class="row top">
  <h2>Plans</h2>
  <span class="spacer"></span>
  <span class="small muted" aria-live="polite">{status === 'saving' ? 'Saving…' : status === 'saved' ? 'Saved ✓' : 'Changes save by themselves'}</span>
</div>

<div class="cols" oninput={soon} onchange={save}>
  <div class="stack">
    <section class="card stack">
      <h3>Salary</h3>
      <label class="field">
        <span class="small muted">Monthly salary (ETB)</span>
        <input inputmode="decimal" bind:value={salary} placeholder="60,000" />
      </label>
      <p class="small muted">
        {#if lastSalary}Last seen {dayLabel(lastSalary.occurred_at)}: {birr(lastSalary.amount, true)} into Zemen. Each one starts a new budget period.
        {:else if salaryAmt}No Zemen deposit of about {birr(salaryAmt, true)} found yet.{:else}A Zemen deposit of about this amount starts a new budget period.{/if}
      </p>

      <label class="field">
        <span class="small muted">Keep aside from each salary</span>
        <div class="row"><input type="range" min="0" max="60" step="5" bind:value={percent} /><strong>{percent}%</strong></div>
      </label>
      <p class="small">= ETB {birr(saving, true)} a month you don't plan to spend.</p>
    </section>

    <section class="card stack">
      <h3>Fixed bills</h3>
      <p class="small muted">Paid once per salary. Their money is kept aside until a payment tagged with their category appears, or you mark them paid.</p>
      {#each bills as b, i (b.id)}
        <div class="bill">
          <input bind:value={b.name} placeholder="Name" aria-label="Bill name" />
          <input class="num" inputmode="decimal" bind:value={b.amount} placeholder="0" aria-label="{b.name} amount" />
          <select bind:value={b.category} aria-label="{b.name} category">
            {#each spendCategories() as c (c.id)}<option value={c.id}>{c.emoji} {c.label}</option>{/each}
          </select>
          <button class="ghost" onclick={() => removeBill(i)} aria-label="Remove {b.name}">✕</button>
        </div>
      {/each}
      <div><button onclick={addBill}>Add bill</button></div>
    </section>

    <section class="card">
      <h3>Does it add up?</h3>
      <dl>
        <dt>Salary</dt><dd>{birr(salaryAmt, true)}</dd>
        <dt>Kept aside ({percent}%)</dt><dd>− {birr(saving, true)}</dd>
        <dt>Fixed bills</dt><dd>− {birr(billsAmt, true)}</dd>
        <dt>Weekly limits × {WEEKS.toFixed(1)} weeks</dt><dd>− {birr(dayToDay, true)}</dd>
        <dt class="total">{buffer >= 0 ? 'Unplanned buffer' : 'Planned more than you earn'}</dt>
        <dd class="total" class:good={buffer >= 0} class:over={buffer < 0}>{birr(Math.abs(buffer), true)}</dd>
      </dl>
    </section>
  </div>

  <div class="stack">
    <section class="card">
      <h3>Weekly limits</h3>
      <p class="small muted">Monday to Sunday. Leave empty for no limit. Bars show this week so far.</p>
      <ul>
        {#each weeklyCategories() as c (c.id)}
          {@const limit = amount(weekly[c.id])}
          {@const spent = thisWeek.get(c.id) ?? 0}
          <li>
            <span aria-hidden="true">{c.emoji}</span>
            <span class="label">{category(c.id).label}{#if usual.get(c.id)}<span class="muted usual">usually {birr(usual.get(c.id) ?? 0, true)}</span>{/if}</span>
            <span class="muted small">{birr(spent, true)} /</span>
            <input class="num" inputmode="decimal" bind:value={weekly[c.id]} placeholder="—" aria-label="{c.label} weekly limit" />
            {#if limit}
              <div class="track"><div class="fill" class:over={spent > limit} class:near={spent <= limit && spent >= limit * 0.9} style:width="{Math.min(100, (spent / limit) * 100)}%"></div></div>
            {/if}
          </li>
        {/each}
      </ul>
      {#if suggested.length}
        <div class="suggest">
          <button class="primary" disabled={applied} onclick={useSuggested}>{applied ? 'Using the suggested limits ✓' : `Use suggested limits (${birr(suggestedAmt, true)} a week)`}</button>
          <p class="small muted">About a tenth less than your usual week in each category, from your last {whole} weeks.</p>
        </div>
      {/if}
    </section>

    {#if whole >= 2}
      <section class="card">
        <h3>Week by week</h3>
        <p class="small muted">Day-to-day spending{weeklyAmt ? ' against all your limits together' : ''}. The faded bar is this week so far.</p>
        <BarChart
          label="Day-to-day spending per week"
          bars={history.map((w) => ({
            label: monday(w.start),
            value: w.total,
            faded: w.current,
            detail: `${weekLabel(w.start)}: ${birr(w.total, true)}${w.current ? ' so far' : ''}${weeklyAmt ? ` · limits ${birr(weeklyAmt, true)}` : ''}`,
          }))}
          goal={weeklyAmt ? { value: weeklyAmt, label: 'Limits' } : null}
        />
      </section>
    {/if}

    {#if ideas.length}
      <section class="card">
        <h3>Where you could save</h3>
        {#if ideasAmt}<p class="small">Together, about <strong>{birr(ideasAmt, true)} a month</strong>.</p>{/if}
        {#each ideas as idea (idea.title)}
          <div class="idea">
            <div class="row">
              <strong>{idea.title}</strong>
              <span class="spacer"></span>
              {#if idea.monthly}<span class="good small">≈ {birr(idea.monthly, true)} a month</span>{/if}
            </div>
            <p class="small muted">{idea.detail}</p>
          </div>
        {/each}
      </section>
    {/if}

    <section class="card stack">
      <h3>Savings goal</h3>
      <label class="field"><span class="small muted">What for</span><input bind:value={goalName} placeholder="Emergency fund" /></label>
      <div class="two">
        <label class="field"><span class="small muted">Target (ETB)</span><input inputmode="decimal" bind:value={goalTarget} placeholder="100,000" /></label>
        <label class="field"><span class="small muted">Saved so far (ETB)</span><input inputmode="decimal" bind:value={goalSaved} placeholder="0" /></label>
      </div>
    </section>
  </div>
</div>

<style>
  .top {
    margin-bottom: 0.75rem;
  }
  .cols > *,
  .bill > *,
  li > * {
    min-width: 0;
  }
  .bill input,
  .bill select,
  li input {
    width: 100%;
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0.75rem;
    align-items: start;
  }
  @media (max-width: 760px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    min-width: 0;
  }
  .field > input:not([type='range']) {
    width: 100%;
  }
  .two > * {
    min-width: 0;
  }
  .two {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0.5rem;
  }
  input[type='range'] {
    flex: 1;
    accent-color: var(--accent);
  }
  p {
    margin: 0;
  }
  .bill {
    display: grid;
    grid-template-columns: 1fr 6rem 9rem auto;
    gap: 0.4rem;
  }
  @media (max-width: 480px) {
    .bill {
      grid-template-columns: 1fr 5.5rem auto;
    }
    .bill select {
      grid-column: 1 / 3;
      grid-row: 2;
    }
  }
  .num {
    text-align: right;
  }
  ul {
    list-style: none;
    margin: 0.5rem 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
  }
  li {
    display: grid;
    grid-template-columns: 1.5rem 1fr auto 5.5rem;
    align-items: center;
    gap: 0.15rem 0.5rem;
  }
  .usual {
    display: block;
    font-size: 0.75rem;
  }
  .suggest {
    margin-top: 0.9rem;
  }
  .suggest p {
    margin-top: 0.35rem;
  }
  .idea {
    margin-top: 0.6rem;
    padding-top: 0.6rem;
    border-top: 1px solid var(--border);
  }
  .idea .good {
    white-space: nowrap;
  }
  .track {
    grid-column: 2 / -1;
    height: 4px;
    border-radius: 2px;
    background: var(--surface-2);
  }
  .fill {
    height: 100%;
    border-radius: inherit;
    background: var(--accent);
  }
  .fill.near {
    background: var(--warn);
  }
  .fill.over {
    background: var(--danger);
  }
  dl {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 0.35rem 1rem;
    margin: 0;
  }
  dd {
    margin: 0;
    text-align: right;
  }
  .total {
    font-weight: 700;
    border-top: 1px solid var(--border);
    padding-top: 0.35rem;
  }
  .good {
    color: var(--in);
  }
  .over {
    color: var(--danger);
  }
</style>
