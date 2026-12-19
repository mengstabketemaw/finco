<script lang="ts">
  // Your habits from the last weeks: a weekly goal worked out from them,
  // how each week went, where money could be kept, and what your notes
  // (sub-tags) add up to.
  import BarChart from './BarChart.svelte'
  import { api } from './api'
  import { weekLabel } from './budget'
  import { LOOKBACK, byWeekday, habits, squeeze, subTags, weeks } from './insights'
  import { birr, category } from './money'
  import { data, toast } from './store.svelte'

  const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']

  // The chart shows more weeks than the habits use.
  const all = $derived(weeks(data.txns, data.plans, 12))
  const recent = $derived(all.slice(-(LOOKBACK + 1)))
  const hs = $derived(habits(recent))
  const done = $derived(recent.filter((w) => !w.current))
  const thisWeek = $derived(recent.find((w) => w.current))
  /** The usual week in each category, added up: the goal is the same sum, a bit lower. */
  const usual = $derived(hs.reduce((s, h) => s + h.typical, 0))
  const suggestedGoal = $derived(hs.reduce((s, h) => s + h.suggested, 0))
  const limitsTotal = $derived(Object.values(data.plans.weekly).reduce((s, v) => s + v, 0))
  const goal = $derived(limitsTotal || suggestedGoal)
  const applied = $derived(hs.filter((h) => h.suggested).every((h) => data.plans.weekly[h.id] === h.suggested))
  const ideas = $derived(squeeze(data.txns, hs))
  const ideasTotal = $derived(ideas.reduce((s, i) => s + i.monthly, 0))
  const weekdays = $derived(byWeekday(recent, data.txns, data.plans))
  const peak = $derived(weekdays.indexOf(Math.max(...weekdays)))
  const tags = $derived(subTags(data.txns, done[0]?.start ?? 0).slice(0, 10))
  const tagMax = $derived(Math.max(1, ...tags.map((t) => t.amount)))

  let busy = $state(false)
  async function useLimits() {
    busy = true
    try {
      const plans = $state.snapshot(data.plans)
      plans.weekly = Object.fromEntries(hs.filter((h) => h.suggested > 0).map((h) => [h.id, h.suggested]))
      await api.savePlans(plans)
      data.plans = plans
      toast('Weekly limits set. Change them any time in Plans.')
    } finally {
      busy = false
    }
  }

  /** "17/11": the Monday a week starts. */
  function short(start: number): string {
    const d = new Date(start + 3 * 3_600_000)
    return `${d.getUTCDate()}/${d.getUTCMonth() + 1}`
  }

  /** A tiny bar per week, for the table. */
  function spark(history: number[]): { x: number; h: number }[] {
    const max = Math.max(1, ...history)
    return history.map((v, i) => ({ x: i * 7, h: Math.max(v > 0 ? 1.5 : 0, (v / max) * 18) }))
  }
</script>

<div class="row top">
  <h2>Insights</h2>
  <span class="spacer"></span>
  <span class="small muted">From your last {done.length} whole weeks</span>
</div>

{#if done.length < 2}
  <section class="card"><p class="muted">After two whole weeks of payments, your habits and a weekly goal show up here.</p></section>
{:else}
  <div class="cols">
    <div class="stack">
      <section class="card stack">
        <h3>Weekly goal</h3>
        <div class="hero">
          <span class="big">{birr(suggestedGoal, true)}</span>
          <span class="muted small">a week for day-to-day spending</span>
        </div>
        <p class="small">
          A usual week, category by category, adds up to <strong>{birr(usual, true)}</strong>. The goal asks for about a tenth less in each,
          never less than your cheaper weeks, so it's within reach. Rent, bills, emergencies and big one-offs aren't in it.
        </p>
        {#if thisWeek && goal}
          {@const pct = thisWeek.total / goal}
          <div class="progress" aria-label="This week so far">
            <div class="fill" class:near={pct >= 0.9 && pct <= 1} class:over={pct > 1} style:width="{Math.min(100, pct * 100)}%"></div>
          </div>
          <p class="small muted">This week so far: {birr(thisWeek.total, true)} of {birr(goal, true)}{limitsTotal ? ' (your limits)' : ''}.</p>
        {/if}
        <div class="row">
          <button class="primary" disabled={busy || applied} onclick={useLimits}>{applied ? 'These are your weekly limits ✓' : 'Use as my weekly limits'}</button>
        </div>
      </section>

      <section class="card">
        <h3>Week by week</h3>
        <p class="small muted">Day-to-day spending. Grey: the week still running.</p>
        <BarChart
          label="Day-to-day spending per week"
          bars={all.map((w) => ({
            label: short(w.start),
            value: w.total,
            faded: w.current,
            detail: `${weekLabel(w.start)}: ${birr(w.total, true)}${w.current ? ' so far' : ''}${goal ? ` · goal ${birr(goal, true)}` : ''}`,
          }))}
          goal={goal ? { value: goal, label: 'Goal' } : null}
        />
      </section>

      <section class="card">
        <h3>Where you can squeeze</h3>
        {#if ideas.length}
          {#if ideasTotal}<p class="small">Together, about <strong>{birr(ideasTotal, true)} a month</strong>.</p>{/if}
          <ul class="ideas">
            {#each ideas as idea (idea.title)}
              <li>
                <div class="row">
                  <strong>{idea.title}</strong>
                  <span class="spacer"></span>
                  {#if idea.monthly}<span class="save">≈ {birr(idea.monthly, true)}/month</span>{/if}
                </div>
                <p class="small muted">{idea.detail}</p>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="small muted">Nothing stands out: your weeks are steady.</p>
        {/if}
      </section>
    </div>

    <div class="stack">
      <section class="card">
        <h3>By category</h3>
        <p class="small muted">Last {done.length} weeks, oldest bar first. Usual: the middle week.</p>
        <table>
          <thead><tr><th></th><th></th><th>Usual</th><th>Goal</th><th>Now</th></tr></thead>
          <tbody>
            {#each hs as h (h.id)}
              {@const c = category(h.id)}
              <tr>
                <td class="name"><span aria-hidden="true">{c.emoji}</span> {c.label}</td>
                <td>
                  <svg width={h.history.length * 7} height="20" aria-hidden="true">
                    {#each spark(h.history) as s, i (i)}<rect x={s.x} y={20 - s.h} width="5" height={s.h} rx="1" class="spark" />{/each}
                  </svg>
                </td>
                <td class="num">{birr(h.typical, true)}</td>
                <td class="num">{birr(data.plans.weekly[h.id] ?? h.suggested, true)}</td>
                <td class="num" class:over={h.thisWeek > (data.plans.weekly[h.id] ?? h.suggested)}>{birr(h.thisWeek, true)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </section>

      {#if weekdays.some((v) => v > 0)}
        <section class="card">
          <h3>By day of the week</h3>
          <p class="small muted">On average, {WEEKDAYS[peak]} costs the most.</p>
          <BarChart
            label="Average day-to-day spending per weekday"
            height={120}
            bars={weekdays.map((v, i) => ({ label: WEEKDAYS[i], value: v, detail: `${birr(v, true)} on an average ${WEEKDAYS[i]}` }))}
          />
        </section>
      {/if}

      <section class="card">
        <h3>Sub-tags</h3>
        <p class="small muted">Your notes, added up over the last {done.length} weeks. Use the same note again and it counts here together.</p>
        {#if tags.length}
          <ul class="tags">
            {#each tags as t (t.note)}
              <li>
                <span class="label"><span aria-hidden="true">{category(t.category).emoji}</span> {t.note} <span class="muted small">×{t.count}</span></span>
                <span class="amt">{birr(t.amount, true)}</span>
                <div class="track"><div class="fill" style:width="{(t.amount / tagMax) * 100}%"></div></div>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="small muted">No notes yet. Add one to a payment, like "vegetables" or "lunch".</p>
        {/if}
      </section>
    </div>
  </div>
{/if}

<style>
  .top {
    margin-bottom: 0.75rem;
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0.75rem;
    align-items: start;
  }
  .cols > * {
    min-width: 0;
  }
  @media (max-width: 760px) {
    .cols {
      grid-template-columns: 1fr;
    }
  }
  p {
    margin: 0;
  }
  .hero {
    display: flex;
    flex-direction: column;
  }
  .big {
    font-size: 2rem;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  .progress,
  .track {
    height: 6px;
    border-radius: 3px;
    background: var(--surface-2);
    overflow: hidden;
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
  ul {
    list-style: none;
    margin: 0.5rem 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
  }
  .ideas li {
    border-top: 1px solid var(--border);
    padding-top: 0.5rem;
  }
  .ideas li:first-child {
    border-top: none;
    padding-top: 0;
  }
  .save {
    color: var(--in);
    font-weight: 600;
    white-space: nowrap;
    font-size: 0.9rem;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    margin-top: 0.5rem;
    font-size: 0.88rem;
  }
  th {
    font-weight: 500;
    font-size: 0.75rem;
    color: var(--muted);
    text-align: right;
  }
  td {
    padding: 0.3rem 0.2rem;
    border-top: 1px solid var(--border);
  }
  .name {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 9rem;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  td.over {
    color: var(--danger);
  }
  .spark {
    fill: var(--accent);
  }
  .tags li {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 0.2rem 0.5rem;
  }
  .tags .label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tags .amt {
    font-variant-numeric: tabular-nums;
  }
  .tags .track {
    grid-column: 1 / -1;
    height: 4px;
  }
</style>
