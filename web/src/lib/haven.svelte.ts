import { ApiError, api, type HavenState, type Key, type Server } from './api';

export type Status = 'ready' | 'login' | 'failed' | 'checking' | 'off';

export function statusOf(server: Server): Status {
  if (!server.enabled) return 'off';
  if (server.needs_login || server.login_page) return 'login';
  if (!server.probe) return 'checking';
  return server.probe.outcome;
}

/** The page is in the address, so the back button and links to a server work. */
function pageFromAddress() {
  const [page = '', name = ''] = location.hash.replace(/^#\/?/, '').split('/');
  if (page === 'add' || page === 'settings' || page === 'activity') return { page, name: '' } as const;
  if (page === 'server' && name) return { page: 'server' as const, name: decodeURIComponent(name) };
  return { page: 'overview' as const, name: '' };
}

class Haven {
  state = $state.raw<HavenState>();
  signedOut = $state(false);
  offline = $state(false);
  problem = $state('');
  route = $state.raw(pageFromAddress());
  /** Name of the key that addresses and commands are shown for. */
  #key = $state('');
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor() {
    addEventListener('hashchange', () => (this.route = pageFromAddress()));
    document.addEventListener('visibilitychange', () => document.hidden || this.refresh());
    this.#readLoginResult();
    void this.refresh();
  }

  /** The browser comes back from a login with the result in the query. */
  #readLoginResult() {
    const query = new URLSearchParams(location.search);
    if (!query.size) return;
    this.problem = query.get('problem') ?? '';
    const name = query.get('server');
    history.replaceState(null, '', name ? `/#/server/${name}` : '/');
    this.route = pageFromAddress();
  }

  get key(): Key | undefined {
    return this.state?.keys.find((key) => key.name === this.#key) ?? this.state?.keys[0];
  }

  set key(key: Key | undefined) {
    this.#key = key?.name ?? '';
  }

  refresh = async () => {
    clearTimeout(this.#timer);
    try {
      this.state = await api.state();
      this.signedOut = this.offline = false;
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        this.signedOut = true;
        return;
      }
      this.offline = true;
    }
    const checking = this.state?.servers.some((server) => statusOf(server) === 'checking');
    if (!document.hidden) this.#timer = setTimeout(this.refresh, checking ? 1000 : 5000);
  };

  /** Runs an action, shows what went wrong, and brings the page up to date. Tells whether it worked. */
  act = async (action: () => Promise<unknown>): Promise<boolean> => {
    this.problem = '';
    try {
      await action();
      return true;
    } catch (error) {
      this.problem = error instanceof Error ? error.message : String(error);
      return false;
    } finally {
      await this.refresh();
    }
  };

  signOut = async () => {
    await this.act(api.signOut);
    this.state = undefined;
  };
}

export const haven = new Haven();
export const goTo = (path: string) => (location.hash = `/${path}`);
export const serverPath = (name: string) => `server/${encodeURIComponent(name)}`;
