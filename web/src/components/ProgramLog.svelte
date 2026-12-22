<script lang="ts">
  import { api } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { text } from '../lib/text';

  const { name }: { name: string } = $props();
  let lines = $state.raw<string[]>();

  const load = () => haven.act(async () => (lines = await api.log(name)));
</script>

<details ontoggle={(event) => event.currentTarget.open && load()}>
  <summary>{text.log}</summary>
  {#if lines?.length === 0}
    <p class="soft">{text.logEmpty}</p>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex: long content scrolls, and the keyboard has to reach it -->
    <pre tabindex="0" role="region" aria-label={text.log}>{lines?.join('\n') ?? text.loading}</pre>
  {/if}
  <button class="button" onclick={load}>{text.refresh}</button>
</details>

<style>
  summary {
    min-height: 2.5rem;
    align-content: center;
    font-size: 1.125rem;
    font-weight: 650;
    cursor: pointer;
  }

  pre {
    max-height: 22rem;
    margin-block: 0.5rem 0.75rem;
    padding: 0.75rem;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--sunken);
  }
</style>
