<script lang="ts">
  import type { ServerForm } from '../lib/form.svelte';
  import { text } from '../lib/text';
  import Secrets from './Secrets.svelte';

  const { form, saved = false }: { form: ServerForm; saved?: boolean } = $props();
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
      <p class="soft">{text.clientHint}</p>
      <label class="field">
        <span>{text.clientId}</span>
        <input class="code" autocomplete="off" spellcheck="false" bind:value={form.clientId} />
      </label>
      <label class="field">
        <span>{text.clientSecret}</span>
        <input class="code" type="password" autocomplete="off" bind:value={form.clientSecret} />
      </label>
    </details>
  {/if}
{:else}
  <label class="field">
    <span>{text.command}</span>
    <input class="code" required spellcheck="false" autocapitalize="off" bind:value={form.command} />
  </label>
  <Secrets bind:secrets={form.secrets} fields={form.fields} title={text.variables} hint={text.variablesHint} add={text.addVariable} />
{/if}

<style>
  summary {
    min-height: 2.5rem;
    align-content: center;
    font-weight: 550;
    cursor: pointer;
  }

  details[open] {
    display: grid;
    gap: 0.75rem;
  }
</style>
