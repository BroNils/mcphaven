<script lang="ts">
  import { api, type HavenState } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { claudeCommand, configuration } from '../lib/snippets';
  import { text } from '../lib/text';
  import Confirm from './Confirm.svelte';
  import Copyable from './Copyable.svelte';
  import Notice from './Notice.svelte';

  const { state }: { state: HavenState } = $props();
  const servers = $derived(state.servers.filter((server) => server.enabled));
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
  <section>
    <h2>{text.forClaude}</h2>
    <p class="soft">{text.forClaudeHint}</p>
    <Copyable label={text.forClaude} value={servers.map((server) => claudeCommand(server, state.endpoint)).join('\n')} endpoint={state.endpoint} />
  </section>
  <section>
    <h2>{text.forOthers}</h2>
    <p class="soft">{text.forOthersHint}</p>
    <Copyable label={text.forOthers} value={configuration(servers, state.endpoint)} endpoint={state.endpoint} />
  </section>
  <section>
    <h2>{text.forScripts}</h2>
    <p class="soft">{text.forScriptsHint}</p>
    <Copyable label={text.forScripts} value={state.endpoint} endpoint={state.endpoint} />
  </section>
  <section>
    <p>{text.secretNote}</p>
    <Confirm
      label={text.replaceKey}
      explanation={text.replaceKeyText}
      confirm={text.replaceKeyConfirm}
      action={() => haven.act(api.replaceKey)}
    />
  </section>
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

  .empty {
    justify-items: start;
    gap: 0.75rem;
    margin-top: 12vh;
  }
</style>
