<script lang="ts">
  import { text } from '../lib/text';

  interface Props {
    value: string;
    label: string;
    endpoint: string;
  }
  const { value, label, endpoint }: Props = $props();

  // The key opens every server, so it is copied but not displayed: screens get shared and photographed.
  const shown = $derived(value.replaceAll(endpoint, endpoint.replace(/[^/]+\/$/, '••••••/')));
  let copied = $state(false);

  async function copy() {
    await navigator.clipboard.writeText(value);
    copied = true;
    setTimeout(() => (copied = false), 2000);
  }
</script>

<div class="copyable">
  <!-- svelte-ignore a11y_no_noninteractive_tabindex: long content scrolls, and the keyboard has to reach it -->
  <pre tabindex="0" role="region" aria-label={label}>{shown}</pre>
  <button class="button" onclick={copy} aria-label="{text.copy}: {label}">
    <span aria-live="polite">{copied ? text.copied : text.copy}</span>
  </button>
</div>

<style>
  .copyable {
    display: flex;
    align-items: start;
    gap: 0.5rem;
    padding: 0.375rem;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--sunken);
  }

  pre {
    flex: 1;
    max-height: 18rem;
    padding: 0.5625rem 0.625rem;
    overflow: auto;
    border-radius: 3px;
  }

  .button {
    min-width: 5.5rem;
    background: var(--raised);
  }
</style>
