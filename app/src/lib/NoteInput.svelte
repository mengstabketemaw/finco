<script lang="ts">
  // A note that doubles as a sub-tag: while typing, notes used before are
  // offered (those used with the same category first), so "vegetables"
  // stays one spelling and can be counted up later.
  import { data } from './store.svelte'

  let {
    value = $bindable(''),
    category = null,
    onsave,
    placeholder = 'What was it for?',
    multiline = false,
  }: {
    value: string
    /** Notes used with this category come first. */
    category?: string | null
    /** Called on leaving the field or picking a suggestion. */
    onsave?: () => void
    placeholder?: string
    multiline?: boolean
  } = $props()

  let focused = $state(false)

  /** Every note in use, with how often and how often with `category`. */
  const known = $derived.by(() => {
    const m = new Map<string, { text: string; uses: number; here: number }>()
    const add = (note: string | null | undefined, cat: string | null) => {
      const text = note?.trim()
      if (!text) return
      const k = text.toLowerCase()
      const e = m.get(k) ?? { text, uses: 0, here: 0 }
      e.uses++
      if (category && cat === category) e.here++
      m.set(k, e)
    }
    for (const t of data.txns) {
      add(t.note, t.category)
      for (const p of t.splits) add(p.note, p.category)
    }
    return [...m.values()]
  })

  const shown = $derived.by(() => {
    const q = value.trim().toLowerCase()
    return known
      .filter((e) => e.text.toLowerCase() !== q && (!q || e.text.toLowerCase().includes(q)))
      .sort((a, b) => b.here - a.here || b.uses - a.uses || a.text.localeCompare(b.text))
      .slice(0, 8)
  })

  function pick(text: string) {
    value = text
    onsave?.()
  }

  function blur() {
    focused = false
    onsave?.()
  }
</script>

{#if multiline}
  <textarea rows="2" bind:value {placeholder} onfocus={() => (focused = true)} onblur={blur}></textarea>
{:else}
  <input bind:value {placeholder} onfocus={() => (focused = true)} onblur={blur} onkeydown={(e) => e.key === 'Enter' && (e.currentTarget as HTMLInputElement).blur()} />
{/if}
{#if focused && shown.length}
  <div class="chips" role="listbox" aria-label="Notes used before">
    {#each shown as e (e.text)}
      <!-- mousedown: pick before the field loses focus and hides these. -->
      <button type="button" class="chip small" role="option" aria-selected="false" onmousedown={(ev) => ev.preventDefault()} onclick={() => pick(e.text)}>
        {e.text}{#if e.uses > 1}<span class="muted"> ×{e.uses}</span>{/if}
      </button>
    {/each}
  </div>
{/if}

<style>
  input,
  textarea {
    width: 100%;
  }
  textarea {
    font: inherit;
    color: inherit;
    border: 1px solid var(--border);
    background: var(--surface);
    border-radius: 6px;
    padding: 0.4rem 0.55rem;
    resize: vertical;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 0.3rem;
    margin-top: 0.35rem;
  }
</style>
