<script lang="ts">
  import CategorySelect from './CategorySelect.svelte'
  import Settle from './Settle.svelte'
  import SplitEditor from './SplitEditor.svelte'
  import CreditPicker from './CreditPicker.svelte'
  import NoteInput from './NoteInput.svelte'
  import WhoCard from './WhoCard.svelte'
  import { api, type Whose } from './api'
  import { SOURCES, birr, incomeCategories, spendCategories, dayLabel, day, isIncoming, mustName, needsSender, recipientKey, time, title } from './money'
  import { categorize, data, reload, toast, ui } from './store.svelte'

  const t = $derived(data.txns.find((t) => t.id === ui.open))
  const pair = $derived(t?.pair_id ? data.txns.find((p) => p.id === t.pair_id) : undefined)
  let remember = $state(true)
  let note = $state('')
  /** The "Money back" picker is open. */
  let picking = $state(false)

  $effect(() => {
    note = t?.note ?? ''
  })
  // Another transaction opened: the picker belongs to the old one.
  $effect(() => {
    void ui.open
    picking = false
  })

  function close() {
    picking = false
    ui.open = null
  }

  /** "Use this for every payment to …" covers the note too. */
  const remembers = $derived(!!t && remember && t.flow === 'spend' && recipientKey(t) !== null && t.category !== null)

  async function saveNote() {
    if (t && note.trim() !== (t.note ?? '')) {
      await api.setNote(t.id, note, remembers)
      await reload()
    }
  }

  async function setWhose(whose: Whose | null) {
    if (!t) return
    await api.setWhose(t.id, whose)
    await reload()
  }

  async function pick(id: string | null) {
    if (!t) return
    if (mustName(t, id)) return toast('Add a name first, then tag it')
    await categorize(t, id, remember && t.flow === 'spend' && recipientKey(t) !== null && id !== null)
  }

  const flowText: Record<string, string> = {
    internal: 'Moved between your own accounts. Not counted as spending or income.',
    loan: "Credit movement. The payment it covered is counted on its own, so this isn't counted again.",
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && (picking ? (picking = false) : close())} />

{#if t}
  <div class="backdrop" onclick={close} role="presentation"></div>
  <div class="sheet card" role="dialog" aria-modal="true" aria-label="Transaction">
    <div class="row">
      <span class="muted small">{dayLabel(day(t))} · {time(t)} · {SOURCES[t.source] ?? t.source}</span>
      <span class="spacer"></span>
      <button class="ghost" onclick={close} aria-label="Close">✕</button>
    </div>
    <div class="amount" class:in={t.flow === 'income'}>
      {t.flow === 'income' ? '+' : t.flow === 'spend' ? '−' : ''}ETB {birr(t.amount)}
    </div>
    <div class="who">{title(t)}</div>

    {#if needsSender(t) || (t.unknown_party && t.flow === 'spend') || t.named}
      <WhoCard {t} />
    {/if}

    {#if flowText[t.flow] && !needsSender(t)}
      <p class="note-box small">{flowText[t.flow]}</p>
    {/if}
    {#if t.whose}
      <p class="note-box small row">
        <span>{t.whose === 'own' ? 'You marked this as your own account.' : 'Marked as not your own account.'}</span>
        <span class="spacer"></span>
        <button class="ghost link" onclick={() => setWhose(null)}>Undo</button>
      </p>
    {:else if t.flow === 'internal'}
      <button class="ghost not-own" onclick={() => setWhose('external')}>
        Not my account — count as {isIncoming(t) ? 'income' : 'spending'}
      </button>
    {/if}

    <Settle {t} />

    <!-- A repayment has no category of its own: it just cancels out. -->
    {#if (t.flow === 'spend' || t.flow === 'income') && t.settles.length === 0}
      <h3>Category</h3>
      <CategorySelect
        kind={t.flow === 'spend' ? 'spend' : 'income'}
        categories={t.flow === 'spend' ? spendCategories() : incomeCategories()}
        value={t.category}
        none="Untagged"
        onchange={pick}
        actions={t.flow === 'spend' ? [{ id: 'money_back', label: '↩ Money back…', run: () => (picking = true) }] : []}
      />
      {#if t.flow === 'spend' && recipientKey(t)}
        <label class="row small remember"><input type="checkbox" bind:checked={remember} /> Also use this for untagged and future payments to {title(t)} (tagged ones keep theirs)</label>
      {/if}
    {/if}

    {#if t.flow === 'spend' && t.kind !== 'fee' && t.settles.length === 0 && !['lent', 'written_off'].includes(t.category ?? '')}
      <SplitEditor {t} />
    {/if}

    <div class="field">
      <span class="small muted">Note <span class="hint">· a sub-tag: pick one you used before to count them together</span></span>
      <NoteInput bind:value={note} category={t.category} onsave={saveNote} />
    </div>

    <dl class="small">
      {#if t.fee}<dt>Fees</dt><dd>ETB {birr(t.fee)}</dd>{/if}
      {#if t.balance !== null}<dt>Balance after</dt><dd>ETB {birr(t.balance)}</dd>{/if}
      {#if t.outstanding !== null}<dt>Credit owed after</dt><dd>ETB {birr(t.outstanding)}</dd>{/if}
      {#if t.counterparty_account}<dt>Their account</dt><dd>{t.counterparty_account}</dd>{/if}
      {#if t.target_number}<dt>Number</dt><dd>{t.target_number}</dd>{/if}
      {#if t.description && t.description !== title(t)}<dt>Details</dt><dd>{t.description}</dd>{/if}
      {#if t.reference}<dt>Reference</dt><dd class="ref">{t.reference}</dd>{/if}
      {#if pair}
        <dt>Other side</dt>
        <dd><button class="ghost link" onclick={() => (ui.open = pair.id)}>{SOURCES[pair.source]} · {time(pair)}</button></dd>
      {/if}
    </dl>
  </div>
  {#if picking && t.flow === 'spend'}
    <CreditPicker {t} onclose={() => (picking = false)} />
  {/if}
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 0.35);
    z-index: 10;
  }
  .sheet {
    position: fixed;
    z-index: 11;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    width: min(560px, calc(100vw - 2rem));
    max-height: calc(100vh - 2rem);
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    box-shadow: 0 10px 40px rgb(0 0 0 / 0.2);
  }
  /* Phones: a bottom sheet. */
  @media (max-width: 560px) {
    .sheet {
      top: auto;
      bottom: 0;
      transform: translateX(-50%);
      width: 100vw;
      max-height: 88vh;
      border-radius: var(--radius) var(--radius) 0 0;
    }
  }
  .amount {
    font-size: 1.8rem;
    font-weight: 700;
    line-height: 1.1;
  }
  .who {
    font-size: 1.05rem;
  }
  .note-box {
    background: var(--surface-2);
    border-radius: 6px;
    padding: 0.5rem 0.7rem;
    margin: 0.25rem 0;
  }
  h3 {
    margin-top: 0.5rem;
  }
  .remember {
    margin-top: 0.1rem;
  }
  .hint {
    font-size: 0.72rem;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    margin-top: 0.5rem;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 0.3rem 1rem;
    margin: 0.5rem 0 0;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    text-align: right;
    overflow-wrap: anywhere;
  }
  .ref {
    font-family: ui-monospace, monospace;
  }
  .link {
    padding: 0;
    color: var(--accent);
  }
  .not-own {
    align-self: flex-start;
    padding-left: 0;
    color: var(--accent);
  }
</style>
