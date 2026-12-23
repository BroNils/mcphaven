<script lang="ts">
  import type { HavenState, Server } from '../lib/api';
  import { haven, serverPath, statusOf } from '../lib/haven.svelte';
  import { addressWithKey, claudeCommand, claudeCommandForAll, configuration, opens } from '../lib/snippets';
  import { text } from '../lib/text';
  import Copyable from './Copyable.svelte';
  import Notice from './Notice.svelte';

  const { state }: { state: HavenState } = $props();
  const servers = $derived(state.servers.filter((server) => server.enabled));
  const key = $derived(haven.key);
  const open = $derived(servers.filter((server) => key && opens(key, server)));
  /** What only the person can do. */
  const task = (server: Server) => {
    const status = statusOf(server);
    if (status === 'login') return text.todoLogin;
    if (status === 'failed') return text.todoFailed;
    if (server.changes) return server.guard ? text.todoAgree : text.todoLook;
    if (server.update) return server.update.current ? text.todoUpdate(server.update.version) : text.todoPin;
    return '';
  };
  const waiting = $derived(servers.map((server) => ({ server, what: task(server) })).filter(({ what }) => what));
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
  {#if waiting.length}
    <section class="todo">
      <h1>{text.todo}</h1>
      <ul>
        {#each waiting as { server, what } (server.name)}
          <li><a href="#/{serverPath(server.name)}">{server.name}</a> {what}</li>
        {/each}
      </ul>
    </section>
  {/if}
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
      <h2>{text.oneAddress}</h2>
      <p class="soft">{text.oneAddressHint}</p>
      <Copyable label="{text.oneAddress}: {text.forClaude}" value={claudeCommandForAll(state.endpoint, key)} secret={key.secret} />
      <p class="soft">{text.addressOnly}</p>
      <Copyable label="{text.oneAddress}: {text.address}" value={addressWithKey(state.endpoint, key)} secret={key.secret} />
    </section>
    <details>
      <summary>{text.singleServers}</summary>
      <p class="soft">{text.singleServersHint}</p>
      <section>
        <h3>{text.forClaude}</h3>
        <p class="soft">{text.forClaudeHint}</p>
        <Copyable label={text.forClaude} value={open.map((server) => claudeCommand(server, state.endpoint, key)).join('\n')} secret={key.secret} />
      </section>
      <section>
        <h3>{text.forOthers}</h3>
        <p class="soft">{text.forOthersHint}</p>
        <Copyable label={text.forOthers} value={configuration(open, state.endpoint, key)} secret={key.secret} />
      </section>
    </details>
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

  .todo {
    gap: 0.75rem;
    margin: 0 0 1rem;
    padding-bottom: 1.5rem;
    border-bottom: 1px solid var(--line);
  }

  .todo ul {
    display: grid;
    gap: 0.375rem;
  }

  .todo a {
    font-weight: 600;
  }

  h3 {
    font-size: 1rem;
    font-weight: 650;
  }

  summary {
    min-height: 2.5rem;
    align-content: center;
    font-size: 1.125rem;
    font-weight: 650;
    cursor: pointer;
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
