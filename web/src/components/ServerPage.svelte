<script lang="ts">
  import { api, type HavenState, type Server } from '../lib/api';
  import { ServerForm } from '../lib/form.svelte';
  import { goTo, haven, serverPath, statusOf } from '../lib/haven.svelte';
  import { addressWithKey, claudeCommand, opens } from '../lib/snippets';
  import { ago, duration, number, text } from '../lib/text';
  import Browser from './Browser.svelte';
  import Changes from './Changes.svelte';
  import Confirm from './Confirm.svelte';
  import Copyable from './Copyable.svelte';
  import Failures from './Failures.svelte';
  import Login from './Login.svelte';
  import ProgramLog from './ProgramLog.svelte';
  import ServerFields from './ServerFields.svelte';
  import Tools from './Tools.svelte';

  const { server, haven: all }: { server: Server; haven: HavenState } = $props();
  const { endpoint, keys, has_browser } = $derived(all);
  const status = $derived(statusOf(server));
  const isLocal = $derived(server.transport.kind === 'local');
  const { name } = $derived(server);
  /** The one chosen on the overview, unless it is for other servers. */
  const key = $derived([haven.key, ...keys].find((key) => key && opens(key, server)));

  // The page is created anew for every server, so the form starts from the current settings and then belongs to
  // the person: updates that arrive while they type must not overwrite it.
  // svelte-ignore state_referenced_locally
  let form = $state.raw(ServerForm.fromServer(server));
  let busy = $state('');
  let saved = $state(false);
  /** The login page that is open in the built-in browser. */
  let looking = $state('');

  async function run(label: string, action: () => Promise<unknown>) {
    busy = label;
    const worked = await haven.act(action);
    busy = '';
    return worked;
  }

  const logIn = () =>
    run('login', async () => {
      const { page } = await api.logIn(name);
      location.assign(page);
      // Keeps the button busy until the browser has left.
      await new Promise((resolve) => setTimeout(resolve, 10_000));
    });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    saved = false;
    const before = haven.state?.servers.map((server) => server.name) ?? [];
    if (!(await run('save', () => api.edit(name, { name: form.name, transport: form.toEdit() })))) return;
    const renamed = haven.state?.servers.find((server) => !before.includes(server.name));
    if (renamed) {
      goTo(serverPath(renamed.name));
      return;
    }
    renew();
    saved = true;
  }

  /** The gateway has changed the settings itself. */
  function renew() {
    form = ServerForm.fromServer(server);
  }
</script>

{#if server.changes}
  <Changes {name} changes={server.changes} guard={server.guard} />
{/if}

<header>
  <h1>{name}</h1>
  <p class="status {status}">
    <strong>{text[status]}</strong>
    {#if status === 'ready' && server.probe?.outcome === 'ready' && server.probe.title}
      <span class="soft">{server.probe.title} {server.probe.version ?? ''}</span>
    {/if}
  </p>
  {#if server.needs_login}
    <p>{text.loginText}</p>
  {:else if status === 'failed' && server.probe?.outcome === 'failed'}
    <p class="reason">{server.probe.reason}</p>
  {:else if status === 'off'}
    <p>{text.offText}</p>
  {:else if server.logged_in}
    <p class="soft">{text.loggedIn}</p>
  {/if}
  <div class="actions">
    {#if status === 'off'}
      <button class="button primary" disabled={!!busy} onclick={() => run('on', () => api.edit(name, { enabled: true }))}>{text.turnOn}</button>
    {:else}
      {#if server.needs_login}
        <button class="button primary" disabled={!!busy} onclick={logIn}>{busy === 'login' ? text.openingLogin : text.logIn}</button>
      {/if}
      <button class="button" disabled={!!busy} onclick={() => run('check', () => api.check(name))}>
        {busy === 'check' ? text.checking : text.check}
      </button>
      {#if isLocal}
        <button class="button" disabled={!!busy} onclick={() => run('restart', () => api.restart(name))}>{text.restart}</button>
      {/if}
      {#if server.logged_in}
        <button class="button" disabled={!!busy} onclick={() => run('logout', () => api.logOut(name))}>{text.logOut}</button>
      {/if}
      <button class="button" disabled={!!busy} onclick={() => run('off', () => api.edit(name, { enabled: false }))}>{text.turnOff}</button>
    {/if}
  </div>
</header>

{#if server.login_page && server.enabled}
  <Login {name} page={server.login_page} hasBrowser={has_browser} look={() => (looking = server.login_page ?? '')} />
{/if}
<!-- Stays until the person closes it, whatever the server says in the meantime. -->
{#if looking}
  <Browser
    {name}
    page={looking}
    onclose={() => {
      looking = '';
      void haven.act(() => api.loginDone(name));
    }}
  />
{/if}

{#if server.update}
  <section class="update">
    {#if server.update.current}
      <p>{text.updateReady(server.update.current, server.update.version)} <span class="soft">{text.published(ago(server.update.published))}</span></p>
      <button class="button" disabled={!!busy} onclick={() => run('update', () => api.update(name)).then(renew)}>{text.updateNow(server.update.version)}</button>
    {:else}
      <p>{text.notPinned}</p>
      <button class="button" disabled={!!busy} onclick={() => run('update', () => api.update(name)).then(renew)}>{text.pin(server.update.version)}</button>
    {/if}
  </section>
{/if}

{#if status !== 'off' && key}
  <section>
    <h2>{text.use}</h2>
    <p class="soft">{text.useHint} <a href="#/">{text.overview}</a></p>
    <Copyable label={text.forClaude} value={claudeCommand(server, endpoint, key)} secret={key.secret} />
    <p class="soft">{text.addressOnly}</p>
    <Copyable label={text.address} value={addressWithKey(endpoint, key, name)} secret={key.secret} />
  </section>
{/if}

{#if server.tools.length && server.enabled}
  <Tools {name} tools={server.tools} hidden={server.hidden_tools} guard={server.guard} />
{/if}

<section>
  <h2>{text.activity}</h2>
  <dl>
    <div><dt>{text.requests}</dt><dd>{number(server.stats.requests)}</dd></div>
    <div><dt>{text.failures}</dt><dd>{number(server.stats.failures)}</dd></div>
    <div><dt>{text.median}</dt><dd>{server.stats.median_ms === null ? '–' : duration(server.stats.median_ms)}</dd></div>
    <div><dt>{text.lastUsed}</dt><dd>{server.stats.last_used === null ? text.never : ago(server.stats.last_used)}</dd></div>
    {#if isLocal && server.processes !== null}
      <div><dt>{text.processes}</dt><dd>{number(server.processes)}</dd></div>
    {/if}
  </dl>
  {#if server.failures.length}
    <Failures failures={server.failures} />
  {/if}
  <a href="#/activity">{text.allActivity}</a>
</section>

{#if isLocal}
  <ProgramLog {name} />
{/if}

<section>
  <h2>{text.settings}</h2>
  <form onsubmit={save} oninput={() => (saved = false)}>
    <ServerFields {form} saved />
    <div class="actions">
      <button class="button primary" disabled={!!busy}>{text.save}</button>
      <span class="soft" role="status">{saved ? text.saved : ''}</span>
    </div>
  </form>
</section>

<section class="end">
  <Confirm label={text.remove} explanation={text.removeText} confirm={text.removeConfirm} action={() => haven.act(() => api.remove(name))} />
</section>

<style>
  header,
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.625rem;
  }

  section {
    margin-top: 0.75rem;
  }

  .update {
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    padding-block: 0.875rem;
    border-block: 1px solid var(--line);
  }

  a {
    justify-self: start;
    color: inherit;
  }

  h1 {
    overflow-wrap: anywhere;
  }

  .status {
    --tone: var(--ink-soft);
    display: flex;
    flex-wrap: wrap;
    gap: 0 0.625rem;
  }

  .status strong {
    color: var(--tone);
    font-weight: 650;
  }

  .ready {
    --tone: var(--ready);
  }

  .login {
    --tone: var(--login);
  }

  .failed {
    --tone: var(--failed);
  }

  .reason {
    overflow-wrap: anywhere;
  }

  header .actions {
    margin-top: 0.375rem;
  }

  dl {
    display: flex;
    flex-wrap: wrap;
    gap: 0.75rem 2.5rem;
  }

  dt {
    color: var(--ink-soft);
    font-size: 0.875rem;
  }

  dd {
    font-weight: 550;
    font-variant-numeric: tabular-nums;
  }

  form {
    display: grid;
    gap: 1.25rem;
    max-width: 44rem;
  }

  form .actions {
    align-items: center;
  }

  .end {
    padding-top: 1.5rem;
    border-top: 1px solid var(--line);
  }
</style>
