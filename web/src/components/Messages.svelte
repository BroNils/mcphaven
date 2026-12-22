<script lang="ts">
  import { api } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { text } from '../lib/text';

  const { target }: { target: string | null } = $props();
  let url = $state('');
  let busy = $state(false);

  async function run(action: () => Promise<unknown>) {
    busy = true;
    if (await haven.act(action)) url = '';
    busy = false;
  }
</script>

<section>
  <h2>{text.messages}</h2>
  <p class="soft">{text.messagesHint}</p>
  {#if target}
    <p>{text.messagesGoTo(target)}</p>
    <button class="button" disabled={busy} onclick={() => run(api.stopNotifying)}>{text.stopMessages}</button>
  {:else}
    <form
      onsubmit={(event) => {
        event.preventDefault();
        void run(() => api.notifyAt(url));
      }}
    >
      <label class="field">
        <span>{text.messagesAddress}</span>
        <input class="code" type="url" required autocomplete="off" placeholder="https://ntfy.sh/…" bind:value={url} />
        <small>{text.messagesServices}</small>
      </label>
      <button class="button" disabled={busy}>{busy ? text.sending : text.startMessages}</button>
    </form>
  {/if}
</section>

<style>
  section,
  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    max-width: 44rem;
  }

  .button {
    justify-self: start;
  }
</style>
