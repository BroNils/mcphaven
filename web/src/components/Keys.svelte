<script lang="ts">
  import { api, type HavenState, type Key } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { ago, text } from '../lib/text';
  import Confirm from './Confirm.svelte';
  import Copyable from './Copyable.svelte';

  const { keys, servers }: Pick<HavenState, 'keys' | 'servers'> = $props();

  /** Name of the key being changed. The keys themselves are replaced with every update. */
  let editing = $state<string>();
  let adding = $state(false);
  let name = $state('');
  let limited = $state(false);
  let chosen = $state<string[]>([]);
  let busy = $state(false);

  function edit(key?: Key) {
    editing = key?.name;
    adding = !key;
    name = key?.name ?? '';
    limited = !!key?.servers;
    chosen = key?.servers ?? [];
  }

  function stop() {
    editing = undefined;
    adding = false;
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    const wanted = { name, servers: limited ? chosen : null };
    const old = editing;
    if (await haven.act(() => (old === undefined ? api.addKey(wanted) : api.editKey(old, wanted)))) stop();
    busy = false;
  }

  const opens = (key: Key) => (key.servers === null ? text.allServers : key.servers.join(', ') || text.noServers);
</script>

{#snippet form()}
  <form onsubmit={save}>
    <label class="field">
      <span>{text.keyName}</span>
      <input required maxlength="48" spellcheck="false" autocapitalize="off" placeholder="laptop" bind:value={name} />
      <small>{text.keyNameHint}</small>
    </label>
    <fieldset>
      <legend>{text.keyOpens}</legend>
      <label class="choice"><input type="radio" name="limited" value={false} bind:group={limited} />{text.allServers}</label>
      <label class="choice"><input type="radio" name="limited" value={true} bind:group={limited} />{text.onlyThese}</label>
      {#if limited}
        <div class="servers">
          {#each servers as server (server.name)}
            <label class="choice"><input type="checkbox" value={server.name} bind:group={chosen} />{server.name}</label>
          {:else}
            <p class="soft">{text.emptyTitle}</p>
          {/each}
        </div>
      {/if}
    </fieldset>
    <div class="actions">
      <button class="button primary" disabled={busy}>{adding ? text.addKey : text.save}</button>
      <button type="button" class="button" onclick={stop}>{text.cancel}</button>
    </div>
  </form>
{/snippet}

<section>
  <h2 id="keys">{text.keys}</h2>
  <p class="soft">{text.keysHint}</p>
  <ul aria-labelledby="keys">
    {#each keys as key (key.name)}
      <li>
        <div class="about">
          <strong>{key.name}</strong>
          <span class="soft">{opens(key)}</span>
          <span class="soft">{text.lastUsed}: {key.last_used === null ? text.never : ago(key.last_used)}</span>
        </div>
        {#if editing === key.name}
          {@render form()}
        {:else}
          <Copyable label="{text.keys}: {key.name}" value={key.secret} secret={key.secret} />
          <div class="actions">
            <button class="button" onclick={() => edit(key)}>{text.edit}</button>
            <Confirm label={text.replaceKey} explanation={text.replaceKeyText} confirm={text.replaceKeyConfirm} action={() => haven.act(() => api.replaceKey(key.name))} />
            <Confirm label={text.removeKey} explanation={text.removeKeyText} confirm={text.removeConfirm} action={() => haven.act(() => api.removeKey(key.name))} />
          </div>
        {/if}
      </li>
    {/each}
  </ul>
  {#if adding}
    {@render form()}
  {:else}
    <button class="button" onclick={() => edit()}>{text.addKey}</button>
  {/if}
</section>

<style>
  section,
  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
  }

  form {
    gap: 1.25rem;
    max-width: 44rem;
  }

  section > .button {
    justify-self: start;
  }

  li {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    padding-block: 1rem;
    border-top: 1px solid var(--line);
  }

  .about {
    display: flex;
    flex-wrap: wrap;
    gap: 0.125rem 1rem;
    align-items: baseline;
    overflow-wrap: anywhere;
  }

  .about strong {
    font-weight: 650;
  }

  .choice {
    display: flex;
    align-items: center;
    gap: 0.625rem;
    min-height: 2.25rem;
  }

  .servers {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(12rem, 1fr));
    gap: 0 1rem;
    padding-inline-start: 1.75rem;
  }
</style>
