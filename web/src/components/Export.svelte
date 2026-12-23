<script lang="ts">
  import { api } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { text } from '../lib/text';

  let password = $state('');
  let busy = $state(false);

  async function download(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    await haven.act(async () => {
      const file = new Blob([JSON.stringify(await api.export(password), null, 2)], { type: 'application/json' });
      const link = document.createElement('a');
      link.href = URL.createObjectURL(file);
      link.download = 'mcp.json';
      link.click();
      URL.revokeObjectURL(link.href);
      password = '';
    });
    busy = false;
  }
</script>

<section>
  <h2>{text.export}</h2>
  <p class="soft">{text.exportHint}</p>
  <form onsubmit={download}>
    <label class="field">
      <span>{text.password}</span>
      <input type="password" autocomplete="current-password" required bind:value={password} />
    </label>
    <button class="button" disabled={busy}>{text.download}</button>
  </form>
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    max-width: 44rem;
  }

  form {
    display: grid;
    grid-template-columns: minmax(0, 20rem) auto;
    align-items: end;
    justify-content: start;
    gap: 0.625rem;
  }

  @media (max-width: 30rem) {
    form {
      grid-template-columns: minmax(0, 1fr);
      justify-items: start;
    }

    label {
      width: 100%;
    }
  }
</style>
