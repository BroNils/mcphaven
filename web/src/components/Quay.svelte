<script lang="ts">
  import type { HavenState } from '../lib/api';
  import { haven, serverPath, statusOf } from '../lib/haven.svelte';
  import { text } from '../lib/text';
  import Rope from './Rope.svelte';

  const { state }: { state: HavenState } = $props();
  const current = (page: string, name = '') => (haven.route.page === page && haven.route.name === name ? 'page' : undefined);
</script>

<header>
  <div class="top">
    <a class="brand" href="#/">mcphaven</a>
    <button onclick={haven.signOut}>{text.signOut}</button>
  </div>
  {#if haven.route.page !== 'overview'}
    <a class="back" href="#/">
      <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.750" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 3 5 8l5 5" /></svg>
      {text.back}
    </a>
  {/if}
  <nav aria-label={text.servers}>
    <a class="plain" href="#/" aria-current={current('overview')}>{text.overview}</a>
    <ul>
      {#each state.servers as server (server.name)}
        <li>
          <a href="#/{serverPath(server.name)}" aria-current={current('server', server.name)}>
            <Rope status={statusOf(server)} />
            <span class="name">
              {server.name}
              <small>{text[statusOf(server)]}</small>
            </span>
          </a>
        </li>
      {/each}
    </ul>
    <a class="plain add" href="#/add" aria-current={current('add')}>
      <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.750" stroke-linecap="round" aria-hidden="true"><path d="M8 3v10M3 8h10" /></svg>
      {text.addServer}
    </a>
    <a class="plain" href="#/activity" aria-current={current('activity')}>{text.activityTitle}</a>
    <a class="plain" href="#/settings" aria-current={current('settings')}>{text.settings}</a>
  </nav>
  <p class="version">mcphaven {state.version}</p>
</header>

<style>
  header {
    position: sticky;
    top: 0;
    display: grid;
    grid-template-rows: auto auto 1fr;
    align-content: start;
    gap: 1.25rem;
    height: 100dvh;
    padding: 1.5rem 0.75rem;
    overflow-y: auto;
    background: var(--quay);
    color: var(--quay-ink);
    scrollbar-color: var(--quay-soft) transparent;
  }

  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 0.75rem;
  }

  .brand {
    font-size: 1.25rem;
    font-weight: 700;
    letter-spacing: -0.02em;
  }

  a,
  button {
    color: inherit;
    text-decoration: none;
  }

  button {
    padding: 0.375rem 0;
    border: 0;
    background: none;
    color: var(--quay-soft);
    font-size: 0.875rem;
    cursor: pointer;
  }

  button:hover,
  .back:hover {
    color: var(--quay-ink);
    text-decoration: underline;
    text-underline-offset: 0.2em;
  }

  :focus-visible {
    outline-color: var(--quay-ink);
  }

  nav {
    display: grid;
    gap: 0.5rem;
  }

  nav a {
    display: flex;
    align-items: center;
    min-height: 2.75rem;
    border-radius: var(--radius);
    transition: background-color 120ms ease-out;
  }

  nav a:hover {
    background: color-mix(in oklch, var(--quay-raised) 60%, transparent);
  }

  nav a[aria-current] {
    background: var(--quay-raised);
  }

  .plain {
    gap: 0.5rem;
    padding: 0 0.75rem;
    font-weight: 550;
  }

  /* The quay itself: every rope in the list is tied to this edge. */
  ul {
    display: grid;
    gap: 0.125rem;
    margin-left: 0.75rem;
    border-left: 3px solid var(--quay-soft);
  }

  li a {
    gap: 0.625rem;
    padding: 0.3125rem 0.75rem 0.3125rem 0;
    border-start-start-radius: 0;
    border-end-start-radius: 0;
  }

  .name {
    display: grid;
    min-width: 0;
    font-weight: 550;
    line-height: 1.25;
    overflow-wrap: anywhere;
  }

  small {
    color: var(--quay-soft);
    font-size: 0.8125rem;
    font-weight: 400;
  }

  .version {
    align-self: end;
    padding: 0 0.75rem;
    color: var(--quay-soft);
    font-size: 0.8125rem;
  }

  ul:empty {
    display: none;
  }

  .back {
    display: none;
  }

  @media (max-width: 48rem) {
    header {
      position: static;
      height: auto;
      padding-block: 1rem;
    }

    /* On a phone the list and a server are two pages. */
    :global(.inside) :is(nav, .version) {
      display: none;
    }

    :global(.inside) .back {
      display: flex;
      align-items: center;
      gap: 0.375rem;
      min-height: 2.75rem;
      padding: 0 0.75rem;
    }
  }
</style>
