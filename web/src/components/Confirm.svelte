<script lang="ts">
  import { text } from '../lib/text';

  interface Props {
    label: string;
    explanation: string;
    confirm: string;
    action: () => Promise<unknown>;
  }
  const { label, explanation, confirm, action }: Props = $props();
  let asking = $state(false);
  let busy = $state(false);

  async function run() {
    busy = true;
    await action();
    busy = asking = false;
  }
</script>

{#if asking}
  <div class="question" role="group" aria-label={label}>
    <p>{explanation}</p>
    <div class="actions">
      <button class="button danger" disabled={busy} onclick={run}>{confirm}</button>
      <button class="button" onclick={() => (asking = false)}>{text.cancel}</button>
    </div>
  </div>
{:else}
  <button class="button" onclick={() => (asking = true)}>{label}</button>
{/if}

<style>
  .question {
    display: grid;
    gap: 0.75rem;
  }

  .button {
    justify-self: start;
  }
</style>
