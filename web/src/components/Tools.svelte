<script lang="ts">
  import { api, type Tool } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { number, text } from '../lib/text';

  const { name, tools, hidden, guard }: { name: string; tools: Tool[]; hidden: string[]; guard: boolean } = $props();
  let search = $state('');
  let busy = $state(false);
  /** What the person has ticked and not saved yet. Until then the gateway's list counts. */
  let choice = $state.raw<string[]>();
  const off = $derived(new Set(choice ?? hidden));
  const visible = $derived(tools.filter((tool) => !off.has(tool.name)).length);

  const words = $derived(search.toLowerCase().split(/\s+/));
  const found = $derived(
    tools.filter((tool) => {
      const content = `${tool.name} ${tool.title ?? ''} ${tool.description ?? ''}`.toLowerCase();
      return words.every((word) => content.includes(word));
    }),
  );

  function show(shown: boolean, ...names: string[]) {
    const next = new Set(off);
    for (const tool of names) shown ? next.delete(tool) : next.add(tool);
    choice = [...next];
  }

  async function save() {
    busy = true;
    if (await haven.act(() => api.edit(name, { hidden_tools: choice ?? [] }))) choice = undefined;
    busy = false;
  }
</script>

<section>
  <h2>{text.tools} <span class="soft">{visible === tools.length ? number(tools.length) : text.toolsShown(visible, tools.length)}</span></h2>
  {#if tools.length === 0}
    <p class="soft">{text.noTools}</p>
  {:else}
    <p class="soft">{text.toolsHint}</p>
    {#if tools.length > 8}
      <div class="bar">
        <input type="search" aria-label={text.findTool} placeholder={text.findTool} bind:value={search} />
        <button class="button" onclick={() => show(true, ...found.map((tool) => tool.name))}>{text.showAll}</button>
        <button class="button" onclick={() => show(false, ...found.map((tool) => tool.name))}>{text.hideAll}</button>
      </div>
    {/if}
    <ul>
      {#each found as tool, index (index)}
        <li class={{ off: off.has(tool.name) }}>
          <label>
            <input type="checkbox" checked={!off.has(tool.name)} onchange={(event) => show(event.currentTarget.checked, tool.name)} />
            <code>{tool.name}</code>
          </label>
          {#if tool.description}<p>{tool.description}</p>{/if}
        </li>
      {:else}
        <li class="soft">{text.noToolFound}</li>
      {/each}
    </ul>
    <label class="guard">
      <input type="checkbox" checked={guard} onchange={(event) => haven.act(() => api.edit(name, { guard: event.currentTarget.checked }))} />
      <span>{text.guard} <small class="soft">{text.guardHint}</small></span>
    </label>
    {#if choice}
      <div class="actions">
        <button class="button primary" disabled={busy} onclick={save}>{text.save}</button>
        <button class="button" onclick={() => (choice = undefined)}>{text.cancel}</button>
      </div>
    {/if}
  {/if}
</section>

<style>
  section {
    display: grid;
    gap: 0.625rem;
  }

  h2 span {
    font-weight: 400;
  }

  ul {
    max-height: 26rem;
    overflow-y: auto;
    border: 1px solid var(--line);
    border-radius: var(--radius);
  }

  li {
    display: grid;
    grid-template-columns: minmax(10rem, 1fr) 2fr;
    gap: 0.25rem 1.25rem;
    padding: 0.625rem 0.875rem;
  }

  li + li {
    border-top: 1px solid var(--line);
  }

  label {
    display: flex;
    align-items: start;
    gap: 0.625rem;
    cursor: pointer;
  }

  label input {
    margin-top: 0.1875rem;
  }

  .guard small {
    display: block;
    font-size: 0.875rem;
  }

  .off code {
    color: var(--ink-soft);
    font-weight: 400;
  }

  .bar {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    gap: 0.5rem;
  }

  code {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  p {
    display: -webkit-box;
    overflow: hidden;
    color: var(--ink-soft);
    font-size: 0.9375rem;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
  }

  @media (max-width: 40rem) {
    li {
      grid-template-columns: minmax(0, 1fr);
    }

    .bar {
      grid-template-columns: 1fr 1fr;
    }

    .bar input {
      grid-column: 1 / -1;
    }
  }
</style>
