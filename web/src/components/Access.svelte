<script lang="ts">
  import { api, type HavenState } from '../lib/api';
  import { haven } from '../lib/haven.svelte';
  import { addPasskey, canUsePasskeys, wasCancelled } from '../lib/passkeys';
  import { text } from '../lib/text';
  import Confirm from './Confirm.svelte';

  const { state: all }: { state: HavenState } = $props();
  let adding = $state(false);
  let password = $state('');
  let name = $state('');
  let busy = $state(false);

  async function add(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    const added = await haven.act(async () => {
      try {
        await addPasskey(password, name);
      } catch (error) {
        if (!wasCancelled(error)) throw error;
      }
    });
    if (added) {
      adding = false;
      password = name = '';
    }
    busy = false;
  }
</script>

<section>
  <h2 id="passkeys">{text.passkeys}</h2>
  <p class="soft">{text.passkeysHint}</p>
  {#if !all.passkeys_possible}
    <p>{text.passkeysNeed}</p>
  {:else if canUsePasskeys()}
    <ul aria-labelledby="passkeys">
      {#each all.passkeys as passkey (passkey)}
        <li>
          <strong>{passkey}</strong>
          <Confirm label={text.removeKey} explanation={text.removePasskeyText} confirm={text.removeConfirm} action={() => haven.act(() => api.removePasskey(passkey))} />
        </li>
      {/each}
    </ul>
    {#if adding}
      <form onsubmit={add}>
        <label class="field">
          <span>{text.passkeyName}</span>
          <input maxlength="48" placeholder="laptop" bind:value={name} />
        </label>
        <label class="field">
          <span>{text.password}</span>
          <input type="password" autocomplete="current-password" required bind:value={password} />
          <small>{text.passwordAgain}</small>
        </label>
        <div class="actions">
          <button class="button primary" disabled={busy}>{text.goOn}</button>
          <button type="button" class="button" onclick={() => (adding = false)}>{text.cancel}</button>
        </div>
      </form>
    {:else}
      <button class="button" onclick={() => (adding = true)}>{text.addPasskey}</button>
    {/if}
    {#if all.passkeys.length}
      <label class="choice">
        <input type="checkbox" checked={all.only_passkeys} onchange={(event) => haven.act(() => api.onlyPasskeys(event.currentTarget.checked))} />
        <span>{text.onlyPasskeys} <small class="soft">{text.onlyPasskeysHint}</small></span>
      </label>
    {/if}
  {/if}
  <Confirm label={text.signOutOthers} explanation={text.signOutOthersText} confirm={text.signOutOthersConfirm} action={() => haven.act(api.signOutOthers)} />
</section>

<style>
  section,
  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.75rem;
    max-width: 44rem;
  }

  section > .button {
    justify-self: start;
  }

  li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 0.75rem;
    padding-block: 0.75rem;
    border-top: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  strong {
    font-weight: 650;
  }

  .choice {
    display: flex;
    align-items: start;
    gap: 0.625rem;
    padding-block: 0.5rem;
  }

  .choice input {
    margin-top: 0.1875rem;
  }

  .choice small {
    display: block;
    font-size: 0.875rem;
  }
</style>
