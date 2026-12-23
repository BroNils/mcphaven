<script lang="ts">
  import type { ServerForm } from '../lib/form.svelte';
  import { text } from '../lib/text';
  import Secrets from './Secrets.svelte';

  const { form, saved = false }: { form: ServerForm; saved?: boolean } = $props();
  const id = $props.id();
</script>

<label class="field">
  <span>{text.name}</span>
  <input required pattern="[A-Za-z0-9 _\-]*[A-Za-z0-9][A-Za-z0-9 _\-]*" maxlength="48" spellcheck="false" autocapitalize="off" bind:value={form.name} />
  <small>{text.nameHint}</small>
</label>

{#if form.kind === 'http'}
  <label class="field">
    <span>{text.address}</span>
    <input class="code" type="url" required bind:value={form.url} />
  </label>
  <Secrets bind:secrets={form.secrets} fields={form.fields} title={text.headers} hint={text.headersHint} add={text.addHeader} />
  {#if saved}
    <details>
      <summary>{text.advanced}</summary>
      <div>
        <p class="soft">{text.clientHint}</p>
        <label class="field">
          <span>{text.clientId}</span>
          <input class="code" autocomplete="off" spellcheck="false" bind:value={form.clientId} />
        </label>
        <label class="field">
          <span>{text.clientSecret}</span>
          <input class="code" type="password" autocomplete="off" bind:value={form.clientSecret} />
        </label>
        <label class="field">
          <span>{text.scope}</span>
          <input class="code" autocomplete="off" spellcheck="false" bind:value={form.scope} />
          <small>{text.scopeHint}</small>
        </label>
        <label class="field">
          <span>{text.parameters}</span>
          <textarea class="code" spellcheck="false" placeholder="prompt=consent" bind:value={form.parameters}></textarea>
          <small>{text.parametersHint}</small>
        </label>
      </div>
    </details>
  {/if}
{:else}
  <label class="field">
    <span>{text.command}</span>
    <input class="code" required spellcheck="false" autocapitalize="off" bind:value={form.command} />
  </label>
  <Secrets bind:secrets={form.secrets} fields={form.fields} title={text.variables} hint={text.variablesHint} add={text.addVariable} />
  <fieldset>
    <legend>{text.sharing}</legend>
    <label class="choice">
      <input type="radio" name="shared-{id}" value={false} bind:group={form.shared} />
      <span>{text.separate} <small>{text.separateHint}</small></span>
    </label>
    <label class="choice">
      <input type="radio" name="shared-{id}" value={true} bind:group={form.shared} />
      <span>{text.shared} <small>{text.sharedHint}</small></span>
    </label>
  </fieldset>
{/if}

<style>
  summary {
    min-height: 2.5rem;
    align-content: center;
    font-weight: 550;
    cursor: pointer;
  }

  .choice {
    display: flex;
    align-items: start;
    gap: 0.625rem;
    padding-block: 0.375rem;
  }

  .choice input {
    margin-top: 0.1875rem;
  }

  .choice small {
    display: block;
  }

  details > div {
    display: grid;
    gap: 1rem;
  }
</style>
