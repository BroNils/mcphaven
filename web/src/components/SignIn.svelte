<script lang="ts">
  import { api } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { text } from '../lib/text';

  let password = $state('');
  let problem = $state('');
  let busy = $state(false);

  async function signIn(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    problem = '';
    try {
      await api.signIn(password);
      await haven.refresh();
    } catch (error) {
      problem = error instanceof Error ? error.message : String(error);
    } finally {
      busy = false;
    }
  }
</script>

<main>
  <form onsubmit={signIn}>
    <div>
      <h1>mcphaven</h1>
      <p>{text.tagline}</p>
    </div>
    <label class="field">
      <span>{text.password}</span>
      <!-- svelte-ignore a11y_autofocus: the only thing to do on this page -->
      <input type="password" autocomplete="current-password" required autofocus bind:value={password} aria-invalid={!!problem} aria-describedby="problem" />
    </label>
    <p id="problem" role="alert">{problem}</p>
    <button class="button primary" disabled={busy}>{text.signIn}</button>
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
