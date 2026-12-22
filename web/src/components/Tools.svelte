<script lang="ts">
  import type { Tool } from '../lib/api';
  import { number, text } from '../lib/text';

  const { tools }: { tools: Tool[] } = $props();
  let search = $state('');
  const words = $derived(search.toLowerCase().split(/\s+/));
  const found = $derived(
    tools.filter((tool) => {
      const content = `${tool.name} ${tool.title ?? ''} ${tool.description ?? ''}`.toLowerCase();
      return words.every((word) => content.includes(word));
    }),
  );
</script>

<section>
  <h2>{text.tools} <span class="soft">{number(tools.length)}</span></h2>
  {#if tools.length === 0}
    <p class="soft">{text.noTools}</p>
  {:else}
    {#if tools.length > 8}
      <input type="search" aria-label={text.findTool} placeholder={text.findTool} bind:value={search} />
    {/if}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex: the list scrolls, and the keyboard has to reach it -->
    <ul tabindex="0" aria-label={text.tools}>
      {#each found as tool (tool.name)}
        <li>
          <code>{tool.name}</code>
          {#if tool.description}<p>{tool.description}</p>{/if}
        </li>
      {:else}
        <li class="soft">{text.noToolFound}</li>
      {/each}
    </ul>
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
  }
</style>
