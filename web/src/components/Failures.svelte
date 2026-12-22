<script lang="ts">
  import type { Failure } from '../lib/api';
  import { ago, duration, text } from '../lib/text';

  const { failures }: { failures: Failure[] } = $props();
</script>

<details>
  <summary>{text.latestFailures}</summary>
  <ul>
    {#each failures as failure, index (index)}
      <li>
        <span>{failure.reason}</span>
        <span class="soft">{ago(failure.at)}, {text.failedFor(failure.key, duration(failure.after_ms))}</span>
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
