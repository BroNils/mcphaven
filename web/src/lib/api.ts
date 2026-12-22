export type Transport<Secrets = string[]> =
  | { kind: 'http'; url: string; headers: Secrets; client_id?: string | null }
  | { kind: 'local'; command: string; args: string[]; env: Secrets };

export interface Tool {
  name: string;
  title: string | null;
  description: string | null;
}

export type Probe = { checked_at: number } & (
  | { outcome: 'ready'; title: string | null; version: string | null; tools: Tool[] }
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
  stats: { requests: number; failures: number; last_used: number | null; median_ms: number | null };
}

export interface HavenState {
  endpoint: string;
  /** `null` when the gateway has no runner. */
  runner_online: boolean | null;
  servers: Server[];
}

/** A server that was read from pasted text and is not added yet. */
export type Draft = { name: string } & Transport<Record<string, string>>;

/** `null` keeps the value the gateway already has. */
export type SecretEdits = Record<string, string | null>;

export interface Edit {
  name?: string;
  enabled?: boolean;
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

const server = (name: string) => `servers/${encodeURIComponent(name)}`;

export const api = {
  signIn: (password: string) => call('POST', 'session', { password }),
  signOut: () => call('DELETE', 'session'),
  state: () => call<HavenState>('GET', 'state'),
  replaceKey: () => call('POST', 'key'),
  read: (text: string) => call<Draft[]>('POST', 'read', { text }),
  add: (drafts: Draft[]) => call('POST', 'servers', drafts),
  edit: (name: string, edit: Edit) => call('PUT', server(name), edit),
  remove: (name: string) => call('DELETE', server(name)),
  check: (name: string) => call('POST', `${server(name)}/check`),
  logIn: (name: string) => call<{ page: string }>('POST', `${server(name)}/login`),
  logOut: (name: string) => call('DELETE', `${server(name)}/login`),
  log: (name: string) => call<string[]>('GET', `${server(name)}/log`),
  restart: (name: string) => call('POST', `${server(name)}/restart`),
};
