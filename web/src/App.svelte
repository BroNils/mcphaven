<script lang="ts">
  import Activity from './components/Activity.svelte';
  import AddServer from './components/AddServer.svelte';
  import Notice from './components/Notice.svelte';
  import Overview from './components/Overview.svelte';
  import Quay from './components/Quay.svelte';
  import ServerPage from './components/ServerPage.svelte';
  import Settings from './components/Settings.svelte';
  import SignIn from './components/SignIn.svelte';
  import { goTo, haven } from './lib/haven.svelte';
  import { text } from './lib/text';

  const server = $derived(haven.state?.servers.find((server) => server.name === haven.route.name));

  // The address can name a server that was removed or renamed elsewhere.
  $effect(() => {
    if (haven.state && haven.route.page === 'server' && !server) goTo('');
  });
</script>

{#if haven.signedOut}
  <SignIn />
{:else if !haven.state}
  <p class="waiting" role="status">{haven.offline ? text.offline : text.loading}</p>
{:else}
  <div class={['shell', haven.route.page !== 'overview' && 'inside']}>
    <Quay state={haven.state} />
    <main>
      {#if haven.offline}
        <Notice kind="failed" message={text.offline} />
      {/if}
      {#if haven.problem}
        <Notice kind="failed" message={haven.problem} onclose={() => (haven.problem = '')} />
      {/if}
      {#if haven.route.page === 'add'}
        <AddServer />
      {:else if haven.route.page === 'activity'}
        <Activity state={haven.state} />
      {:else if haven.route.page === 'settings'}
        <Settings state={haven.state} />
      {:else if server}
        {#key server.name}
          <ServerPage {server} haven={haven.state} />
        {/key}
      {:else}
        <Overview state={haven.state} />
      {/if}
    </main>
  </div>
{/if}

<style>
  .waiting {
    display: grid;
    min-height: 100dvh;
    max-width: none;
    place-items: center;
    color: var(--ink-soft);
  }

  .shell {
    display: grid;
    grid-template-columns: minmax(15rem, 19rem) minmax(0, 1fr);
    min-height: 100dvh;
  }

  main {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    align-content: start;
    gap: 1.5rem;
    width: 100%;
    max-width: 58rem;
    padding: 2.5rem clamp(1.25rem, 4vw, 3.5rem) 4rem;
  }

  @media (max-width: 48rem) {
    .shell {
      grid-template-columns: minmax(0, 1fr);
      align-content: start;
    }

    main {
      padding-top: 1.5rem;
    }
  }
</style>
