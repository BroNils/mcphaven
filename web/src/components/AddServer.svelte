<script lang="ts">
  import { api } from '../lib/api';
  import { ServerForm } from '../lib/form.svelte';
  import { goTo, haven, serverPath } from '../lib/haven.svelte';
  import { presets } from '../lib/presets';
  import { language, text } from '../lib/text';
  import Catalog from './Catalog.svelte';
  import ServerFields from './ServerFields.svelte';

  let pasted = $state('');
  let forms = $state.raw<ServerForm[]>([]);
  let busy = $state(false);

  async function read(source: string) {
    busy = true;
    await haven.act(async () => (forms = (await api.read(source)).map(ServerForm.fromDraft)));
    busy = false;
  }

  async function add(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    const drafts = forms.map((form) => form.toDraft());
    const before = new Set(haven.state?.servers.map((server) => server.name));
    if (await haven.act(() => api.add(drafts))) {
      const added = haven.state?.servers.find((server) => !before.has(server.name));
      goTo(added && drafts.length === 1 ? serverPath(added.name) : '');
    }
    busy = false;
  }

  function leaveOut(form: ServerForm) {
    forms = forms.filter((other) => other !== form);
  }
</script>

{#if forms.length === 0}
  <h1>{text.addTitle}</h1>
  <form
    onsubmit={(event) => {
      event.preventDefault();
      void read(pasted);
    }}
  >
    <label class="field">
      <span>{text.addLabel}</span>
      <small>{text.addHint}</small>
      <textarea class="code" required spellcheck="false" autocapitalize="off" placeholder="https://mcp.example.com/mcp" bind:value={pasted}></textarea>
    </label>
    <button class="button primary" disabled={busy}>{text.read}</button>
  </form>
  <section>
    <h2>{text.known}</h2>
    <ul>
      {#each presets as preset (preset.name)}
        <li>
          <button onclick={() => read(preset.text)} disabled={busy}>
            <span>{preset.name}</span>
            <span class="soft">{preset.note[language]}</span>
          </button>
        </li>
      {/each}
    </ul>
  </section>
  <Catalog choose={(entry) => (forms = [ServerForm.fromCatalog(entry)])} />
{:else}
  <div>
    <h1>{text.review}</h1>
    <p class="soft">{text.reviewHint}</p>
  </div>
  <form onsubmit={add}>
    {#each forms as form (form)}
      <div class="draft">
        <ServerFields {form} />
        {#if forms.length > 1}
          <button type="button" class="button" onclick={() => leaveOut(form)}>{text.leaveOut}</button>
        {/if}
      </div>
    {/each}
    <div class="actions">
      <button class="button primary" disabled={busy}>{text.addNow(forms.length)}</button>
      <button type="button" class="button" onclick={() => (forms = [])}>{text.cancel}</button>
    </div>
  </form>
{/if}

<style>
  form,
  .draft {
    display: grid;
    gap: 1.25rem;
    max-width: 44rem;
  }

  .draft + .draft {
    padding-top: 1.75rem;
    border-top: 1px solid var(--line);
  }

  form > .button,
  .draft > .button {
    justify-self: start;
  }

  section {
    display: grid;
    gap: 0.5rem;
    max-width: 44rem;
    margin-top: 1rem;
  }

  li + li {
    border-top: 1px solid var(--line);
  }

  li button {
    display: grid;
    grid-template-columns: 8rem minmax(0, 1fr);
    gap: 0.75rem;
    align-items: center;
    width: 100%;
    min-height: 3rem;
    padding: 0.5rem 0.625rem;
    border: 0;
    border-radius: var(--radius);
    background: none;
    text-align: start;
    cursor: pointer;
  }

  li button:hover {
    background: var(--sunken);
  }

  li span:first-child {
    font-weight: 550;
  }
</style>
