<script lang="ts">
  import { api } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { canUsePasskeys, signInWithPasskey, wasCancelled } from '../lib/passkeys';
  import { text } from '../lib/text';

  let password = $state('');
  let problem = $state('');
  let busy = $state(false);
  let ways = $state.raw({ password: true, passkey: false });

  $effect(() => {
    void api.ways().then((found) => (ways = found)).catch(() => {});
  });

  async function enter(prove: () => Promise<void>) {
    busy = true;
    problem = '';
    try {
      await prove();
      await haven.refresh();
    } catch (error) {
      if (!wasCancelled(error)) problem = error instanceof Error ? error.message : String(error);
    } finally {
      busy = false;
    }
  }
</script>

<main>
  <form
    onsubmit={(event) => {
      event.preventDefault();
      void enter(() => api.signIn(password));
    }}
  >
    <div>
      <h1>mcphaven</h1>
      <p>{text.tagline}</p>
    </div>
    {#if ways.passkey && canUsePasskeys()}
      <button type="button" class="button primary" disabled={busy} onclick={() => enter(signInWithPasskey)}>{text.usePasskey}</button>
    {/if}
    {#if ways.password}
      <label class="field">
        <span>{text.password}</span>
        <!-- svelte-ignore a11y_autofocus: the only thing to do on this page -->
        <input type="password" autocomplete="current-password" required autofocus bind:value={password} aria-invalid={!!problem} aria-describedby="problem" />
      </label>
    {/if}
    <p id="problem" role="alert">{problem}</p>
    {#if ways.password}
      <button class={['button', !ways.passkey && 'primary']} disabled={busy}>{text.signIn}</button>
    {/if}
  </form>
</main>

<style>
  main {
    --ink-soft: var(--quay-soft);
    --raised: var(--quay-raised);
    --line-strong: var(--quay-soft);
    display: grid;
    min-height: 100dvh;
    padding: 1.5rem;
    place-items: center;
    background: var(--quay);
    color: var(--quay-ink);
  }

  form {
    display: grid;
    gap: 1rem;
    width: min(100%, 21rem);
  }

  h1 {
    font-size: 2.25rem;
    letter-spacing: -0.03em;
  }

  p {
    color: var(--quay-soft);
  }

  #problem {
    color: oklch(0.86 0.09 30);
  }

  #problem:empty {
    display: none;
  }

  .button.primary {
    background: oklch(0.75 0.145 48);
    color: oklch(0.2 0.03 40);
  }

  .button.primary:hover {
    background: oklch(0.81 0.125 52);
  }

  :focus-visible {
    outline-color: var(--quay-ink);
  }
</style>
