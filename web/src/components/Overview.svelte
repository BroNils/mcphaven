<script lang="ts">
  import type { HavenState } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { addressWithKey, claudeCommand, configuration, opens } from '../lib/snippets';
  import { text } from '../lib/text';
  import Copyable from './Copyable.svelte';
  import Notice from './Notice.svelte';

  const { state }: { state: HavenState } = $props();
  const servers = $derived(state.servers.filter((server) => server.enabled));
  const key = $derived(haven.key);
  const open = $derived(servers.filter((server) => key && opens(key, server)));
  const usesRunner = $derived(servers.some((server) => server.transport.kind === 'local'));
</script>

{#if usesRunner && state.runner_online === false}
  <Notice kind="login" message={text.runnerOffline} />
{/if}

{#if state.servers.length === 0}
  <section class="empty">
    <h1>{text.emptyTitle}</h1>
    <p>{text.emptyText}</p>
    <a class="button primary" href="#/add">{text.addServer}</a>
  </section>
{:else}
  <header>
    <h1>{text.overviewTitle}</h1>
    <p class="soft">{text.overviewIntro}</p>
  </header>
  {#if key}
    {#if state.keys.length > 1}
      <label class="field which">
        <span>{text.whichKey}</span>
        <select bind:value={() => key.name, (name) => (haven.key = state.keys.find((other) => other.name === name))}>
          {#each state.keys as { name } (name)}<option>{name}</option>{/each}
        </select>
      </label>
    {/if}
    <section>
      <h2>{text.forClaude}</h2>
      <p class="soft">{text.forClaudeHint}</p>
      <Copyable label={text.forClaude} value={open.map((server) => claudeCommand(server, state.endpoint, key)).join('\n')} secret={key.secret} />
    </section>
    <section>
      <h2>{text.forOthers}</h2>
      <p class="soft">{text.forOthersHint}</p>
      <Copyable label={text.forOthers} value={configuration(open, state.endpoint, key)} secret={key.secret} />
    </section>
    <section>
      <h2>{text.forScripts}</h2>
      <p class="soft">{text.forScriptsHint}</p>
      <Copyable label={text.forScripts} value={addressWithKey(state.endpoint, key)} secret={key.secret} />
    </section>
  {:else}
    <p>{text.noKeys}</p>
  {/if}
  <p>{text.secretNote} <a href="#/settings">{text.manageKeys}</a></p>
{/if}

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.5rem;
    margin-top: 0.75rem;
  }

  section > :global(.copyable) {
    margin-top: 0.25rem;
  }

  header {
    display: grid;
    gap: 0.375rem;
  }

  .which {
    max-width: 20rem;
  }

  a:not(.button) {
    color: inherit;
  }

  .empty {
    justify-items: start;
    gap: 0.75rem;
    margin-top: 12vh;
  }
</style>
