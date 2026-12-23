export type Transport<Secrets = string[]> =
  | { kind: 'http'; url: string; headers: Secrets; client_id?: string | null; login?: LoginOptions }
  | { kind: 'local'; command: string; args: string[]; env: Secrets; shared?: boolean };

export interface LoginOptions {
  scope?: string | null;
  parameters?: Record<string, string>;
}

export interface Tool {
  name: string;
  title: string | null;
  description: string | null;
}

export type Probe = { checked_at: number } & (
  | { outcome: 'ready'; title: string | null; version: string | null }
  | { outcome: 'failed'; reason: string }
);

export interface Server {
  name: string;
  enabled: boolean;
  transport: Transport;
  needs_login: boolean;
  logged_in: boolean;
  /** `null` until the gateway has looked at the server. */
  probe: Probe | null;
  /** All tools the server shows, also those that clients do not get to see. */
  tools: Tool[];
  /** New and changed tools stay hidden until the person agrees. */
  guard: boolean;
  /** Since the person last looked. */
  changes: Changes | null;
  /** For local servers, whose package has a version. `current` is missing if the newest one is taken at every start. */
  update: { current: string | null; version: string; published: number } | null;
  processes: number | null;
  /** Tools that clients do not get to see. */
  hidden_tools: string[];
  /** The page on which a local server wants the person to log in. */
  login_page: string | null;
  failures: Entry[];
  stats: { requests: number; failures: number; last_used: number | null; median_ms: number | null };
}

/** A tool as the server describes it. */
export interface Definition {
  name: string;
  description?: string;
  [field: string]: unknown;
}

export interface Changes {
  at: number;
  added: string[];
  removed: string[];
  changed: { name: string; before: Definition; after: Definition }[];
}

/** Something a client did. */
export interface Entry {
  at: number;
  /** Name of the client's key. */
  key: string;
  server: string;
  /** The tool, or whatever else it was. */
  what: string;
  after_ms: number;
  outcome: 'done' | 'failed' | 'left';
  reason?: string;
}

export interface Key {
  name: string;
  secret: string;
  /** `null` opens all servers, also those added later. */
  servers: string[] | null;
  last_used: number | null;
}

export interface HavenState {
  version: string;
  passkeys: string[];
  passkeys_possible: boolean;
  only_passkeys: boolean;
  /** Address of every server, up to its name. */
  endpoint: string;
  keys: Key[];
  /** The service that gets messages about trouble. */
  notify: string | null;
  has_browser: boolean;
  /** `null` when the gateway has no runner. */
  runner_online: boolean | null;
  servers: Server[];
}

/** A server that was read from pasted text and is not added yet. */
export type Draft = { name: string } & Transport<Record<string, string>>;

/** A server from the public registry. */
export interface CatalogEntry {
  title: string;
  description: string;
  publisher: string;
  website: string | null;
  draft: Draft;
  fields: Field[];
}

/** What the registry says about a header or a variable. */
export interface Field {
  name: string;
  description: string | null;
  required: boolean;
}

/** A request to a page that a local server offers on its `localhost`. Bodies are Base64. */
export interface LocalRequest {
  url: string;
  method?: string;
  headers?: Record<string, string>;
  body?: string;
}

export interface LocalAnswer {
  status: number;
  headers: Record<string, string>;
  body: string;
}

/** `null` keeps the value the gateway already has. */
export type SecretEdits = Record<string, string | null>;

export interface Edit {
  name?: string;
  enabled?: boolean;
  hidden_tools?: string[];
  guard?: boolean;
  transport?: Transport<SecretEdits> & { client_secret?: string };
}

export class ApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

async function call<T = void>(method: string, path: string, body?: unknown): Promise<T> {
  const init: RequestInit = { method };
  if (body !== undefined) {
    init.body = JSON.stringify(body);
    init.headers = { 'content-type': 'application/json' };
  }
  const answer = await fetch(`/api/${path}`, init);
  if (!answer.ok) {
    const problem = (await answer.json().catch(() => ({}))) as { error?: string };
    throw new ApiError(answer.status, problem.error ?? `${answer.status} ${answer.statusText}`);
  }
  const text = await answer.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

export function toBase64(bytes: Uint8Array): string {
  let binary = '';
  // In pieces, because a function takes only so many arguments.
  for (let start = 0; start < bytes.length; start += 0x8000) binary += String.fromCharCode(...bytes.subarray(start, start + 0x8000));
  return btoa(binary);
}

const key = (name: string) => `keys/${encodeURIComponent(name)}`;
const server = (name: string) => `servers/${encodeURIComponent(name)}`;

export const api = {
  signIn: (password: string) => call('POST', 'session', { password }),
  /** What the gateway accepts from someone who is not signed in. */
  ways: () => call<{ password: boolean; passkey: boolean }>('GET', 'session'),
  askForPasskey: () => call<{ id: string; publicKey: PublicKeyCredentialRequestOptionsJSON }>('POST', 'session/passkey/new'),
  signInWithPasskey: (answer: { id: string; credential: unknown }) => call('POST', 'session/passkey', answer),
  newPasskey: (password: string) => call<{ id: string; publicKey: PublicKeyCredentialCreationOptionsJSON }>('POST', 'passkeys/new', { password }),
  addPasskey: (answer: { id: string; name: string; credential: unknown }) => call('POST', 'passkeys', answer),
  removePasskey: (name: string) => call('DELETE', `passkeys/${encodeURIComponent(name)}`),
  onlyPasskeys: (only: boolean) => call('PUT', 'passkeys/only', { only }),
  signOutOthers: () => call('DELETE', 'sessions'),
  export: (password: string) => call<unknown>('POST', 'export', { password }),
  activity: ({ server, key, failed }: { server: string; key: string; failed: boolean }) => {
    const wanted = new URLSearchParams({ failed: String(failed) });
    if (server) wanted.set('server', server);
    if (key) wanted.set('key', key);
    return call<Entry[]>('GET', `activity?${wanted}`);
  },
  forgetActivity: () => call('DELETE', 'activity'),
  signOut: () => call('DELETE', 'session'),
  state: () => call<HavenState>('GET', 'state'),
  addKey: (wanted: Pick<Key, 'name' | 'servers'>) => call('POST', 'keys', wanted),
  editKey: (name: string, wanted: Pick<Key, 'name' | 'servers'>) => call('PUT', key(name), wanted),
  replaceKey: (name: string) => call('POST', `${key(name)}/replace`),
  removeKey: (name: string) => call('DELETE', key(name)),
  notifyAt: (url: string) => call('PUT', 'notify', { url }),
  stopNotifying: () => call('DELETE', 'notify'),
  restore: (file: string, secret: string, password: string) => call('POST', 'restore', { file, secret, password }),
  catalog: (words: string) => call<CatalogEntry[]>('GET', `catalog?q=${encodeURIComponent(words)}`),
  read: (text: string) => call<Draft[]>('POST', 'read', { text }),
  add: (drafts: Draft[]) => call('POST', 'servers', drafts),
  edit: (name: string, edit: Edit) => call('PUT', server(name), edit),
  remove: (name: string) => call('DELETE', server(name)),
  check: (name: string) => call('POST', `${server(name)}/check`),
  logIn: (name: string) => call<{ page: string }>('POST', `${server(name)}/login`),
  logOut: (name: string) => call('DELETE', `${server(name)}/login`),
  log: (name: string) => call<string[]>('GET', `${server(name)}/log`),
  restart: (name: string) => call('POST', `${server(name)}/restart`),
  acceptTools: (name: string, at: number) => call('POST', `${server(name)}/tools`, { at }),
  update: (name: string) => call('POST', `${server(name)}/update`),
  local: (name: string, request: LocalRequest) => call<LocalAnswer>('POST', `${server(name)}/local`, request),
  loginDone: (name: string) => call('DELETE', `${server(name)}/local`),
  openBrowser: (page: { url: string; width: number; height: number }) => call('POST', 'browser', page),
  browserInput: (inputs: unknown[]) => call('POST', 'browser/input', inputs),
  closeBrowser: () => call('DELETE', 'browser'),
};
