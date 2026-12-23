<script lang="ts">
  import { api, type Changes, type Definition } from '../lib/api';
  import { diff } from '../lib/diff';
  import { haven } from '../lib/haven.svelte';
  import { ago, text } from '../lib/text';

  const { name, changes, guard }: { name: string; changes: Changes; guard: boolean } = $props();
  let busy = $state(false);

  /** Everything but the description, which is shown on its own because that is what models read. */
  const rest = ({ name: _, description: __, ...rest }: Definition) => JSON.stringify(rest, null, 2);

  /** A name is empty when it stands for the server itself. */
  const label = (tool: string) => tool || text.introduction;

  async function accept() {
    busy = true;
    await haven.act(() => api.acceptTools(name, changes.at));
    busy = false;
  }
</script>

{#snippet compared(before: string, after: string)}
  {#each diff(before, after) as piece, index (index)}{#if piece.kind === 'gone'}<del>{piece.text}</del>{:else if piece.kind === 'new'}<ins>{piece.text}</ins>{:else}{piece.text}{/if}{/each}
{/snippet}

<section>
  <h2>{guard ? text.changesWait : text.changesSeen}</h2>
  <p>{guard ? text.changesWaitText : text.changesSeenText} <span class="soft">{ago(changes.at)}</span></p>
  {#if changes.added.length}<p><strong>{text.added}:</strong> {changes.added.map(label).join(', ')}</p>{/if}
  {#if changes.removed.length}<p><strong>{text.gone}:</strong> {changes.removed.map(label).join(', ')}</p>{/if}
  {#each changes.changed as change (change.name)}
    <details>
      <summary>{#if change.name}<code>{change.name}</code>{:else}{text.introduction}{/if}</summary>
      <p class="text">{@render compared(String(change.before.description ?? ''), String(change.after.description ?? ''))}</p>
      {#if rest(change.before) !== rest(change.after)}
        <pre>{@render compared(rest(change.before), rest(change.after))}</pre>
      {/if}
    </details>
  {/each}
  <button class="button primary" disabled={busy} onclick={accept}>{guard ? text.agree : text.seen}</button>
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    padding: 1.25rem;
    border: 1px solid var(--login);
    border-radius: var(--radius);
    background: color-mix(in oklch, var(--login) 7%, var(--ground));
    overflow-wrap: anywhere;
  }

  summary {
    min-height: 2.25rem;
    align-content: center;
    cursor: pointer;
  }

  .text {
    white-space: pre-wrap;
  }

  pre {
    max-height: 20rem;
    margin-top: 0.75rem;
    padding: 0.75rem;
    overflow: auto;
    border-radius: var(--radius);
    background: var(--sunken);
  }

  del {
    color: var(--failed);
  }

  ins {
    color: var(--ready);
    font-weight: 600;
    text-decoration: none;
  }

  .button {
    justify-self: start;
  }
</style>
