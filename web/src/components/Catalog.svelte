<script lang="ts">
  import { api, type CatalogEntry } from '../lib/api';
  import { text } from '../lib/text';

  const { choose }: { choose: (entry: CatalogEntry) => void } = $props();
  let words = $state('');
  let found = $state.raw<CatalogEntry[]>();
  let problem = $state('');
  let busy = $state(false);

  async function search(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = '';
    try {
      found = await api.catalog(words);
    } catch (error) {
      problem = error instanceof Error ? error.message : String(error);
    }
    busy = false;
  }
</script>

<section>
  <h2>{text.catalog}</h2>
  <form role="search" onsubmit={search}>
    <input type="search" required minlength="3" aria-label={text.catalogSearch} placeholder={text.catalogSearch} bind:value={words} />
    <button class="button" disabled={busy}>{busy ? text.searching : text.search}</button>
  </form>
  <p class="soft">{text.catalogNote}</p>
  <div role="status">
    {#if problem}
      <p class="problem">{problem}</p>
    {:else if found?.length === 0}
      <p>{text.catalogEmpty}</p>
    {/if}
  </div>
  {#if found?.length}
    <ul>
      {#each found as entry (entry.publisher)}
        <li>
          <div>
            <strong>{entry.title}</strong>
            <span class="soft">{entry.draft.kind === 'local' ? text.runsHere : text.runsElsewhere}</span>
          </div>
          <p>{entry.description}</p>
          <p class="soft">
            {text.publishedBy(entry.publisher)}
            {#if entry.website}<a href={entry.website} target="_blank" rel="noreferrer">{text.website}</a>{/if}
          </p>
          <button class="button" onclick={() => choose(entry)} aria-label="{text.choose}: {entry.title}">{text.choose}</button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.625rem;
    max-width: 44rem;
    margin-top: 1rem;
  }

  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0.5rem;
  }

  li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0.125rem 1rem;
    padding-block: 0.875rem;
    border-top: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  li > :not(.button) {
    grid-column: 1;
  }

  li div {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0 0.75rem;
  }

  strong {
    font-weight: 650;
  }

  li p.soft,
  li div .soft {
    font-size: 0.875rem;
  }

  li .button {
    grid-area: 1 / 2 / span 3;
    align-self: center;
  }

  a {
    color: inherit;
  }

  .problem {
    color: var(--failed);
  }
</style>
