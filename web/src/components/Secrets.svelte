<script lang="ts" module>
  /** `null` stands for a value the gateway has and does not show. */
  export interface Secret {
    name: string;
    value: string | null;
  }

  export const secretsToEdit = (secrets: Secret[]) =>
    Object.fromEntries(secrets.filter(({ name }) => name.trim()).map(({ name, value }) => [name.trim(), value]));
</script>

<script lang="ts">
  import { text } from '../lib/text';

  interface Props {
    secrets: Secret[];
    title: string;
    hint: string;
    add: string;
  }
  let { secrets = $bindable(), title, hint, add }: Props = $props();
</script>

<fieldset>
  <legend>{title}</legend>
  <small>{hint}</small>
  {#each secrets as secret, index (secret)}
    <div class="row">
      <input class="code" aria-label={text.secretName} placeholder={text.secretName} spellcheck="false" bind:value={secret.name} />
      <input
        class="code"
        type="password"
        autocomplete="off"
        aria-label="{text.secretValue}: {secret.name}"
        placeholder={secret.value === null ? text.secretKept : text.secretValue}
        bind:value={() => secret.value ?? '', (value) => (secret.value = value)}
      />
      <button type="button" class="button" aria-label={text.removeRow(secret.name)} onclick={() => secrets.splice(index, 1)}>
        <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.750" stroke-linecap="round" aria-hidden="true"><path d="m4 4 8 8m0-8-8 8" /></svg>
      </button>
    </div>
  {/each}
  <button type="button" class="button add" onclick={() => secrets.push({ name: '', value: '' })}>{add}</button>
</fieldset>

<style>
  legend {
    padding: 0;
  }

  fieldset {
    display: grid;
    gap: 0.5rem;
  }

  .row {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(0, 3fr) auto;
    gap: 0.5rem;
  }

  .row .button {
    padding-inline: 0.6875rem;
  }

  .add {
    justify-self: start;
  }

  @media (max-width: 30rem) {
    .row {
      grid-template-columns: minmax(0, 1fr) auto;
    }

    .row input:first-child {
      grid-column: 1 / -1;
    }
  }
</style>
