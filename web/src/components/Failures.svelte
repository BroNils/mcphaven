<script lang="ts">
  import type { Entry } from '../lib/api';
  import { ago, duration, text, whyFailed } from '../lib/text';

  const { failures }: { failures: Entry[] } = $props();
</script>

<details>
  <summary>{text.latestFailures}</summary>
  <ul>
    {#each failures as failure, index (index)}
      <li>
        <span><code>{failure.what}</code> {whyFailed(failure.reason)}</span>
        <span class="soft">{text.outcome.failed(duration(failure.after_ms))} · {text.withKey(failure.key)} · {ago(failure.at)}</span>
      </li>
    {/each}
  </ul>
</details>

<style>
  summary {
    min-height: 2.5rem;
    align-content: center;
    font-weight: 550;
    cursor: pointer;
  }

  li {
    display: grid;
    padding-block: 0.5rem;
    border-top: 1px solid var(--line);
    overflow-wrap: anywhere;
  }

  .soft {
    font-size: 0.875rem;
  }
</style>
