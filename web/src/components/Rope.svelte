<script lang="ts">
  import type { Status } from '../lib/haven.svelte';

  // A server is moored to the quay. The rope shows how well: taut, slack, being pulled in, torn, or cast off.
  const { status }: { status: Status } = $props();
</script>

<svg class={status} viewBox="0 0 40 24" width="40" height="24" fill="none" stroke-linecap="round" aria-hidden="true">
  {#if status === 'ready'}
    <path d="M0 12h26" />
    <circle class="full" cx="31" cy="12" r="4" />
  {:else if status === 'login'}
    <path d="M0 12C8 21 18 21 26 12" />
    <circle cx="31" cy="12" r="4" />
  {:else if status === 'checking'}
    <path d="M0 12h26" stroke-dasharray="3 5" />
    <circle cx="31" cy="12" r="4" />
  {:else if status === 'failed'}
    <path d="M0 12h5c4 0 5 2 6 6M26 12h-3c-3 0-4-2-5-5" />
    <path d="m27.500 8.500 7 7m0-7-7 7" />
  {:else}
    <path d="M27 12h8" />
  {/if}
</svg>

<style>
  svg {
    flex: none;
    stroke: currentColor;
    stroke-width: 2;
  }

  .ready {
    color: oklch(0.82 0.12 160);
  }

  .login {
    color: oklch(0.84 0.135 80);
  }

  .failed {
    color: oklch(0.78 0.14 24);
  }

  .checking,
  .off {
    color: var(--quay-soft);
  }

  .full {
    fill: currentColor;
  }

  .checking path {
    animation: haul 900ms linear infinite;
  }

  @keyframes haul {
    to {
      stroke-dashoffset: -8;
    }
  }
</style>
