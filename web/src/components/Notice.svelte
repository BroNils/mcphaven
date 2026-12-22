<script lang="ts">
  import { text } from '../lib/text';

  interface Props {
    kind: 'failed' | 'login';
    message: string;
    onclose?: () => void;
  }
  const { kind, message, onclose }: Props = $props();
</script>

<div class="notice {kind}" role="alert">
  <p>{message}</p>
  {#if onclose}
    <button class="button" onclick={onclose}>{text.close}</button>
  {/if}
</div>

<style>
  .notice {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    padding: 0.75rem 1rem;
    border: 1px solid var(--tone);
    border-radius: var(--radius);
    background: color-mix(in oklch, var(--tone) 9%, var(--ground));
    overflow-wrap: anywhere;
  }

  .failed {
    --tone: var(--failed);
  }

  .login {
    --tone: var(--login);
  }
</style>
