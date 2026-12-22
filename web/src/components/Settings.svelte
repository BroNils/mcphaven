<script lang="ts">
  import type { HavenState } from '../lib/api';
  import { text } from '../lib/text';
  import Backup from './Backup.svelte';
  import Keys from './Keys.svelte';
  import Messages from './Messages.svelte';

  const { state }: { state: HavenState } = $props();
</script>

<h1>{text.settings}</h1>
<div>
  <Keys keys={state.keys} servers={state.servers} />
  <Messages target={state.notify} />
  <Backup />
</div>

<style>
  div {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 3rem;
  }
</style>
