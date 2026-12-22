<script lang="ts">
  import { api } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { text } from '../lib/text';

  // A local server cannot open a page on the person's screen. It can be opened here, or in the browser the person
  // already uses. That one ends on an address on `localhost`, which means the server's container and not their computer.
  interface Props {
    name: string;
    page: string;
    hasBrowser: boolean;
    look: () => void;
  }
  const { name, page, hasBrowser, look }: Props = $props();
  let returned = $state('');
  let busy = $state(false);
  const host = $derived(new URL(page).host);

  const done = () => haven.act(() => api.loginDone(name));

  async function bringBack(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    const worked = await haven.act(async () => {
      const answer = await api.local(name, { url: returned.trim() });
      if (answer.status >= 400) throw new Error(text.returnRefused(answer.status));
      await api.loginDone(name);
    });
    if (worked) returned = '';
    busy = false;
  }
</script>

<section>
  <h2>{text.localLogin}</h2>
  <p>{text.localLoginText(host)}</p>
  <div class="actions">
    {#if hasBrowser}
      <button class="button primary" onclick={look}>{text.logInHere}</button>
    {/if}
    <a class={['button', !hasBrowser && 'primary']} href={page} target="_blank" rel="noreferrer">{text.logInMyBrowser}</a>
    <button class="button" onclick={done}>{text.loginDone}</button>
  </div>
  <form onsubmit={bringBack}>
    <label class="field">
      <span>{text.returnAddress}</span>
      <small>{text.returnHint}</small>
      <input class="code" type="url" required autocomplete="off" placeholder="http://localhost:…" bind:value={returned} />
    </label>
    <button class="button" disabled={busy}>{text.returnSend}</button>
  </form>
</section>

<style>
  section,
  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    max-width: 44rem;
  }

  section {
    padding: 1.25rem;
    border: 1px solid var(--login);
    border-radius: var(--radius);
    background: color-mix(in oklch, var(--login) 7%, var(--ground));
  }

  form {
    margin-top: 0.5rem;
  }

  form .button {
    justify-self: start;
  }
</style>
