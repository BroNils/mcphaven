import { api, toBase64 } from './api';

export type BrowserInput =
  | { kind: 'mouse'; action: 'down' | 'up' | 'move'; x: number; y: number; clicks?: number }
  | { kind: 'wheel'; x: number; y: number; dx: number; dy: number }
  | { kind: 'key'; down: boolean; key: string; code: string; number: number; modifiers: number }
  | { kind: 'text'; text: string }
  | { kind: 'size'; width: number; height: number }
  | { kind: 'back' | 'reload' }
  | { kind: 'answer'; id: string; status: number; headers: [string, string][]; body: string };

export interface PageState {
  url: string;
  title: string;
}

/** A request of the page to `localhost`, where the browser's container has nothing. */
interface LocalRequest {
  id: string;
  method: string;
  url: string;
  headers: Record<string, string>;
  body: string | null;
}

interface Events {
  picture: (picture: ImageBitmap) => void;
  state: (state: PageState) => void;
}

/** The browser in its container: pictures and news come in one long answer, and input goes there in small requests. */
export class RemoteBrowser {
  #waiting: BrowserInput[] = [];
  #sending = false;
  #end = new AbortController();

  constructor(
    readonly server: string,
    readonly events: Events,
  ) {}

  /** Resolves when the browser has ended. */
  async run(page: string, width: number, height: number): Promise<void> {
    await api.openBrowser({ url: page, width, height });
    if (this.#end.signal.aborted) return;
    const answer = await fetch('/api/browser/screen', { signal: this.#end.signal });
    if (!answer.ok || !answer.body) throw new Error(`${answer.status} ${answer.statusText}`);
    await this.#read(answer.body.getReader()).catch((error: unknown) => {
      if (!this.#end.signal.aborted) throw error;
    });
  }

  close() {
    this.#end.abort();
    void api.closeBrowser().catch(() => {});
  }

  send(input: BrowserInput) {
    const last = this.#waiting.at(-1);
    // Only the latest position of the pointer matters.
    if (input.kind === 'mouse' && input.action === 'move' && last?.kind === 'mouse' && last.action === 'move') this.#waiting.pop();
    this.#waiting.push(input);
    void this.#flush();
  }

  /** One request at a time, so that letters arrive in the order they were typed. */
  async #flush() {
    if (this.#sending) return;
    this.#sending = true;
    while (this.#waiting.length && !this.#end.signal.aborted) {
      await api.browserInput(this.#waiting.splice(0)).catch(() => {});
    }
    this.#sending = false;
  }

  /** Every part is one letter, four bytes with its length, and its content. */
  async #read(reader: ReadableStreamDefaultReader<Uint8Array>) {
    let buffer = new Uint8Array();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      const joined = new Uint8Array(buffer.length + value.length);
      joined.set(buffer);
      joined.set(value, buffer.length);
      buffer = joined;
      for (;;) {
        if (buffer.length < 5) break;
        const length = new DataView(buffer.buffer, buffer.byteOffset).getUint32(1);
        if (buffer.length < 5 + length) break;
        const kind = String.fromCharCode(buffer[0] ?? 0);
        await this.#handle(kind, buffer.slice(5, 5 + length));
        buffer = buffer.subarray(5 + length);
      }
    }
  }

  async #handle(kind: string, content: Uint8Array<ArrayBuffer>) {
    if (kind === 'p') {
      this.events.picture(await createImageBitmap(new Blob([content], { type: 'image/jpeg' })));
      return;
    }
    const news: unknown = JSON.parse(new TextDecoder().decode(content));
    if (kind === 's') this.events.state(news as PageState);
    if (kind === 'r') void this.#answer(news as LocalRequest);
  }

  /** Asks the local server, whose `localhost` it is, and hands its answer to the page. */
  async #answer({ id, method, url, headers, body }: LocalRequest) {
    const passedOn = Object.entries(headers).filter(([name]) => /^(accept|content-type|cookie|origin|referer)$/i.test(name));
    try {
      const request = { method, url, headers: Object.fromEntries(passedOn), body: body ? toBase64(new TextEncoder().encode(body)) : '' };
      const answer = await api.local(this.server, request);
      this.send({ kind: 'answer', id, status: answer.status, headers: Object.entries(answer.headers), body: answer.body });
    } catch (error) {
      const message = toBase64(new TextEncoder().encode(error instanceof Error ? error.message : String(error)));
      this.send({ kind: 'answer', id, status: 502, headers: [['content-type', 'text/plain; charset=utf-8']], body: message });
    }
  }
}

