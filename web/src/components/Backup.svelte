<script lang="ts">
  import { api, toBase64 } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { text } from '../lib/text';
  import Confirm from './Confirm.svelte';

  let files = $state<FileList>();
  let secret = $state('');
  let password = $state('');
  let restored = $state(false);
  const file = $derived(files?.[0]);

  const restore = () =>
    haven.act(async () => {
      if (!file) return;
      await api.restore(toBase64(new Uint8Array(await file.arrayBuffer())), secret, password);
      files = undefined;
      secret = '';
      password = '';
      restored = true;
    });
</script>

<section>
  <h2>{text.backup}</h2>
  <p class="soft">{text.backupHint}</p>
  <a class="button" href="/api/backup" download>{text.downloadBackup}</a>
  <details>
    <summary>{text.restoreBackup}</summary>
    <div>
      <label class="field">
        <span>{text.backupFile}</span>
        <input type="file" accept=".bin" bind:files onchange={() => (restored = false)} />
      </label>
      <label class="field">
        <span>{text.backupSecret}</span>
        <input class="code" type="password" autocomplete="off" bind:value={secret} />
        <small>{text.backupSecretHint}</small>
      </label>
      <label class="field">
        <span>{text.password}</span>
        <input type="password" autocomplete="current-password" bind:value={password} />
      </label>
      {#if file && password}
        <Confirm label={text.restoreBackup} explanation={text.restoreText} confirm={text.restoreConfirm} action={restore} />
      {/if}
    </div>
  </details>
  <p role="status">{restored ? text.restored : ''}</p>
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    max-width: 44rem;
  }

  section > .button {
    justify-self: start;
  }

  summary {
    min-height: 2.5rem;
    align-content: center;
    font-weight: 550;
    cursor: pointer;
  }

  details > div {
    display: grid;
    gap: 1rem;
  }

  p:empty {
    display: none;
  }
</style>
