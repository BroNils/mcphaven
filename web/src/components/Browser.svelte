<script lang="ts">
  import { onMount } from 'svelte';
  import { type PageState, RemoteBrowser } from '../lib/browser';
  import { text } from '../lib/text';

  const { name, page, onclose }: { name: string; page: string; onclose: () => void } = $props();
  let dialog: HTMLDialogElement;
  let frame: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let keyboard: HTMLTextAreaElement;
  let leave: HTMLButtonElement;
  let shown = $state.raw<PageState>({ url: '', title: '' });
  let problem = $state('');
  let ready = $state(false);
  let browser: RemoteBrowser;

  const place = $derived(URL.canParse(shown.url) ? new URL(shown.url).host : '');

  onMount(() => {
    dialog.showModal();
    const size = () => ({ width: Math.round(frame.clientWidth), height: Math.round(frame.clientHeight) });
    browser = new RemoteBrowser(name, {
      state: (state) => (shown = state),
      picture: (picture) => {
        if (canvas.width !== picture.width) canvas.width = picture.width;
        if (canvas.height !== picture.height) canvas.height = picture.height;
        canvas.getContext('2d')?.drawImage(picture, 0, 0);
        picture.close();
        ready = true;
      },
    });
    const { width, height } = size();
    const running = browser.run(page, width, height);
    running.then(() => (problem = text.browserEnded)).catch((error: unknown) => (problem = error instanceof Error ? error.message : String(error)));

    let timer: ReturnType<typeof setTimeout>;
    const resized = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = setTimeout(() => ready && browser.send({ kind: 'size', ...size() }), 250);
    });
    resized.observe(frame);
    // A listener in the markup would be passive, and the page behind the dialog would scroll.
    const wheel = (event: WheelEvent) => {
      event.preventDefault();
      browser.send({ kind: 'wheel', ...position(event), dx: event.deltaX, dy: event.deltaY });
    };
    canvas.addEventListener('wheel', wheel, { passive: false });
    return () => {
      resized.disconnect();
      browser.close();
    };
  });

  const position = (event: MouseEvent) => {
    const box = canvas.getBoundingClientRect();
    return { x: ((event.clientX - box.left) * canvas.width) / box.width, y: ((event.clientY - box.top) * canvas.height) / box.height };
  };

  function press(event: PointerEvent, action: 'down' | 'up') {
    if (event.button !== 0) return;
    event.preventDefault();
    if (action === 'down') canvas.setPointerCapture(event.pointerId);
    browser.send({ kind: 'mouse', action, ...position(event), clicks: Math.max(event.detail, 1) });
    keyboard.focus({ preventScroll: true });
  }

  function key(event: KeyboardEvent, down: boolean) {
    // The way out for people without a mouse.
    if (event.key === 'Escape') {
      event.preventDefault();
      leave.focus();
      return;
    }
    // Letters and pasted text arrive as text, which also works with the keyboards of phones.
    const isText = event.key.length === 1 && !event.ctrlKey && !event.metaKey;
    const isPaste = (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'v';
    if (isText || isPaste || event.isComposing || event.key === 'Unidentified' || event.key === 'Process') return;
    event.preventDefault();
    const modifiers = Number(event.altKey) + 2 * Number(event.ctrlKey) + 4 * Number(event.metaKey) + 8 * Number(event.shiftKey);
    browser.send({ kind: 'key', down, key: event.key, code: event.code, number: event.keyCode, modifiers });
  }

  function type(event: Event) {
    if (event instanceof InputEvent && event.isComposing) return;
    if (keyboard.value) browser.send({ kind: 'text', text: keyboard.value });
    keyboard.value = '';
  }
</script>

<dialog bind:this={dialog} aria-label={text.browserTitle(name)} oncancel={(event) => event.preventDefault()}>
  <header>
    <button class="button" aria-label={text.browserBack} onclick={() => browser.send({ kind: 'back' })}>
      <svg viewBox="0 0 16 16" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.750" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 3 5 8l5 5" /></svg>
    </button>
    <!-- The end of a host name says who it belongs to, so a long one is cut at the start. -->
    <p title={shown.url}><strong><bdi>{place || text.loading}</bdi></strong><span class="soft">{shown.title}</span></p>
    <button class="button primary" bind:this={leave} onclick={onclose}>{text.loginDone}</button>
  </header>
  <div class="frame" bind:this={frame}>
    <!-- The page inside cannot be read by assistive technology. The dialog says so and offers the other way. -->
    <canvas
      bind:this={canvas}
      class={{ ready }}
      aria-hidden="true"
      onpointerdown={(event) => press(event, 'down')}
      onpointerup={(event) => press(event, 'up')}
      onpointermove={(event) => ready && browser.send({ kind: 'mouse', action: 'move', ...position(event) })}
      oncontextmenu={(event) => event.preventDefault()}
    ></canvas>
    <!-- svelte-ignore a11y_autofocus: typing should go to the page right away -->
    <textarea
      bind:this={keyboard}
      autofocus
      aria-label={text.browserKeyboard}
      autocomplete="off"
      autocapitalize="off"
      spellcheck="false"
      onkeydown={(event) => key(event, true)}
      onkeyup={(event) => key(event, false)}
      oninput={type}
      oncompositionend={type}
    ></textarea>
    {#if problem}
      <p class="message" role="alert">{problem}</p>
    {:else if !ready}
      <p class="message" role="status">{text.browserStarting}</p>
    {/if}
  </div>
  <p class="soft">{text.browserHint}</p>
</dialog>

<style>
  dialog {
    width: min(72rem, 100vw - 2rem);
    height: min(52rem, 100dvh - 2rem);
    max-width: none;
    max-height: none;
    padding: 0.75rem;
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    background: var(--ground);
    color: var(--ink);
  }

  dialog[open] {
    display: grid;
    grid-template-rows: auto minmax(0, 1fr) auto;
    gap: 0.625rem;
  }

  dialog::backdrop {
    background: oklch(0.2 0.03 205 / 0.6);
  }

  header {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: 0.75rem;
  }

  header p {
    display: flex;
    gap: 0.625rem;
    max-width: none;
  }

  header p > * {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  header strong {
    flex: 0 1 auto;
    direction: rtl;
  }

  header span {
    flex: 0 100 auto;
  }

  header .button:first-child {
    padding-inline: 0.6875rem;
  }

  .frame {
    position: relative;
    display: grid;
    overflow: hidden;
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--sunken);
  }

  .frame:focus-within {
    outline: 2px solid var(--action);
    outline-offset: 1px;
  }

  canvas {
    visibility: hidden;
    max-width: 100%;
    max-height: 100%;
    touch-action: none;
  }

  canvas.ready {
    visibility: visible;
  }

  /* Only there to receive keys and to bring up the keyboard of a phone. */
  textarea {
    position: absolute;
    inset: auto auto 0 0;
    width: 1px;
    min-height: 1px;
    height: 1px;
    padding: 0;
    border: 0;
    opacity: 0;
    resize: none;
  }

  .message {
    position: absolute;
    inset: 0;
    display: grid;
    max-width: none;
    padding: 1rem;
    place-items: center;
    text-align: center;
  }

  dialog > p {
    max-width: none;
    font-size: 0.875rem;
  }

  @media (max-width: 40rem) {
    dialog {
      width: 100vw;
      height: 100dvh;
      border: 0;
      border-radius: 0;
    }
  }
</style>
