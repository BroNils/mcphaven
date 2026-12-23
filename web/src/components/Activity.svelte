<script lang="ts">
  import { api, type Entry, type HavenState } from '../lib/api';
  import { ago, duration, text, whyFailed } from '../lib/text';
  import Confirm from './Confirm.svelte';

  const { state: all }: { state: HavenState } = $props();
  let entries = $state.raw<Entry[]>();
  let problem = $state('');
  let server = $state('');
  let key = $state('');
  let failed = $state(false);

  // Asks again whenever a filter changes, and every few seconds while someone looks.
  $effect(() => {
    const wanted = { server, key, failed };
    let timer: ReturnType<typeof setTimeout>;
    let gone = false;
    const load = async () => {
      try {
        const found = document.hidden ? undefined : await api.activity(wanted);
        if (gone) return;
        entries = found ?? entries;
        problem = '';
      } catch (error) {
        problem = error instanceof Error ? error.message : String(error);
      }
      if (!gone) timer = setTimeout(load, 5000);
    };
    void load();
    return () => {
      gone = true;
      clearTimeout(timer);
    };
  });

  const forget = async () => {
    await api.forgetActivity();
    entries = [];
  };
</script>

<div class="intro">
  <h1>{text.activityTitle}</h1>
  <p class="soft">{text.activityHint}</p>
</div>

<div class="filters">
  <label class="field">
    <span>{text.server}</span>
    <select bind:value={server}>
      <option value="">{text.all}</option>
      {#each all.servers as { name } (name)}<option>{name}</option>{/each}
    </select>
  </label>
  <label class="field">
    <span>{text.client}</span>
    <select bind:value={key}>
      <option value="">{text.all}</option>
      {#each all.keys as { name } (name)}<option>{name}</option>{/each}
    </select>
  </label>
  <label class="only"><input type="checkbox" bind:checked={failed} />{text.onlyFailed}</label>
</div>

{#if problem}<p role="alert">{problem}</p>{/if}
{#if entries?.length === 0}
  <p>{failed ? text.noFailures : text.noActivity}</p>
{:else if entries}
  <ul>
    {#each entries as entry, index (index)}
      <li class={entry.outcome}>
        <span class="sign" aria-hidden="true"></span>
        <div>
          <p><a href="#/server/{entry.server}">{entry.server}</a> <code>{entry.what}</code></p>
          {#if entry.reason}<p class="reason">{whyFailed(entry.reason)}</p>{/if}
          <p class="soft">
            {text.outcome[entry.outcome](duration(entry.after_ms))} · {text.withKey(entry.key)} ·
            <time datetime={new Date(entry.at * 1000).toISOString()} title={new Date(entry.at * 1000).toLocaleString()}>{ago(entry.at)}</time>
          </p>
        </div>
      </li>
    {/each}
  </ul>
  <Confirm label={text.forgetActivity} explanation={text.forgetText} confirm={text.forgetConfirm} action={forget} />
{/if}

<style>
  .intro {
    display: grid;
    gap: 0.375rem;
  }

  .filters {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(11rem, 1fr));
    align-items: end;
    gap: 1rem;
    max-width: 44rem;
  }

  .only {
    display: flex;
    align-items: center;
    gap: 0.625rem;
    min-height: 2.5rem;
  }

  li {
    --tone: var(--ready);
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    gap: 0.75rem;
    padding-block: 0.75rem;
    border-top: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  li p {
    max-width: none;
  }

  .failed {
    --tone: var(--failed);
  }

  .left {
    --tone: var(--off);
  }

  .sign {
    width: 0.625rem;
    height: 0.625rem;
    margin-top: 0.4375rem;
    border: 2px solid var(--tone);
    border-radius: 50%;
    background: var(--tone);
  }

  .left .sign {
    background: none;
  }

  /* Told apart without colour as well. */
  .failed .sign {
    border-radius: 1px;
    transform: rotate(45deg);
  }

  .reason {
    color: var(--failed);
  }

  a {
    color: inherit;
    font-weight: 550;
  }

  li .soft {
    font-size: 0.875rem;
  }
</style>
