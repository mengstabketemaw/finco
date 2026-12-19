<script lang="ts">
  // "Who was this?" for a transaction whose message names only a bank or a
  // wallet number, or nobody. Until it's answered nothing is guessed.
  import { api, type Txn, type Whose } from './api'
  import { isIncoming } from './money'
  import { reload, toast } from './store.svelte'

  let { t }: { t: Txn } = $props()

  let name = $state('')
  $effect(() => {
    name = t.named ? (t.counterparty ?? '') : ''
  })
  const incoming = $derived(isIncoming(t))
  const changed = $derived(name.trim() !== (t.named ? (t.counterparty ?? '') : ''))

  async function saveName() {
    if (!changed) return
    try {
      await api.setParty(t.id, name)
      await reload()
    } catch (e) {
      toast(`Couldn't save the name: ${e}`)
    }
  }

  async function setWhose(whose: Whose | null) {
    await api.setWhose(t.id, whose)
    await reload()
  }
</script>

<form class="who-card" onsubmit={(e) => (e.preventDefault(), saveName())}>
  {#if t.unknown_party}
    <strong>{incoming ? 'Who sent this?' : 'Who was this to?'}</strong>
    <span class="small muted">
      {#if incoming}
        The message doesn't name the sender.{#if t.flow === 'internal'}{' '}It isn't counted until you decide.{/if}
      {:else}
        The message doesn't name them. Add a name, then tag it.
      {/if}
    </span>
  {:else}
    <span class="small muted">Name you gave</span>
  {/if}
  <div class="line">
    <input type="text" bind:value={name} placeholder="Name" aria-label="Name" />
    <button class="primary" disabled={!changed}>{t.named && !name.trim() ? 'Remove' : 'Save'}</button>
  </div>
  {#if t.unknown_party}
    <button type="button" class="ghost small own" onclick={() => setWhose('own')}>It was me, between my own accounts</button>
  {/if}
</form>

<style>
  .who-card {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
    background: var(--surface-2);
    border-radius: 8px;
    padding: 0.6rem 0.75rem;
  }
  .line {
    display: flex;
    gap: 0.5rem;
  }
  input {
    flex: 1;
    min-width: 0;
  }
  .own {
    align-self: flex-start;
    padding-left: 0;
    color: var(--accent);
  }
</style>
