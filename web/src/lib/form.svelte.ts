import type { Secret } from '../components/Secrets.svelte';
import { secretsToEdit } from '../components/Secrets.svelte';
import type { CatalogEntry, Draft, Field, SecretEdits, Server, Transport } from './api';

/** The fields of a server while a person edits them. */
export class ServerForm {
  name = $state('');
  url = $state('');
  command = $state('');
  secrets = $state<Secret[]>([]);
  clientId = $state('');
  clientSecret = $state('');
  scope = $state('');
  /** One `name=value` per line. */
  parameters = $state('');
  shared = $state(false);

  constructor(
    source: Draft | Server,
    readonly kind: Transport['kind'],
    /** What the catalog says about headers and variables. */
    readonly fields: Field[] = [],
  ) {
    this.name = source.name;
    if ('transport' in source) {
      this.#fill(source.transport);
      this.secrets = this.#names(source.transport).map((name) => ({ name, value: null }));
    } else {
      this.#fill(source);
      const values = source.kind === 'http' ? source.headers : source.env;
      this.secrets = Object.entries(values).map(([name, value]) => ({ name, value: isPlaceholder(value) ? '' : value }));
    }
  }

  static fromDraft = (draft: Draft) => new ServerForm(draft, draft.kind);
  static fromCatalog = ({ draft, fields }: CatalogEntry) => new ServerForm(draft, draft.kind, fields);
  static fromServer = (server: Server) => new ServerForm(server, server.transport.kind);

  #names = (transport: Transport) => (transport.kind === 'http' ? transport.headers : transport.env);

  #fill(transport: Transport<unknown>) {
    if (transport.kind === 'http') {
      this.url = transport.url;
      this.clientId = transport.client_id ?? '';
      this.scope = transport.login?.scope ?? '';
      this.parameters = Object.entries(transport.login?.parameters ?? {}).map((pair) => pair.join('=')).join('\n');
    } else {
      this.shared = transport.shared ?? false;
      this.command = [transport.command, ...transport.args].map(quoteWord).join(' ');
    }
  }

  /** The words of the command line, as the gateway wants them. */
  get #words() {
    return splitWords(this.command);
  }

  toDraft(): Draft {
    const secrets = secretsToEdit(this.secrets) as Record<string, string>;
    if (this.kind === 'http') return { name: this.name, kind: 'http', url: this.url.trim(), headers: secrets };
    const [command = '', ...args] = this.#words;
    return { name: this.name, kind: 'local', command, args, env: secrets, shared: this.shared };
  }

  toEdit(): Transport<SecretEdits> & { client_secret?: string } {
    const secrets = secretsToEdit(this.secrets);
    if (this.kind === 'http') {
      const client = { client_id: this.clientId.trim() || null, client_secret: this.clientSecret.trim() || undefined };
      const pairs = this.parameters.split('\n').filter((line) => line.includes('='));
      const parameters = Object.fromEntries(pairs.map((line) => [line.slice(0, line.indexOf('=')).trim(), line.slice(line.indexOf('=') + 1).trim()]));
      const login = { scope: this.scope.trim() || null, parameters };
      return { kind: 'http', url: this.url.trim(), headers: secrets, ...client, login };
    }
    const [command = '', ...args] = this.#words;
    return { kind: 'local', command, args, env: secrets, shared: this.shared };
  }
}

/** Documentation shows things like `YOUR_API_KEY` or `<token>` where the real value belongs. */
const isPlaceholder = (value: string) => /^(<.*>|\$\{.*\}|\[.*\]|x{3,}|\.{3}|your[-_ ].*)$/i.test(value.trim());

const quoteWord = (word: string) => (/^[\w@%+=:,./-]+$/.test(word) ? word : `"${word.replace(/(["\\])/g, '\\$1')}"`);

/** Splits a command line at spaces, except inside quotation marks. */
function splitWords(line: string): string[] {
  const words = line.matchAll(/(?:[^\s"']|"(?:\\.|[^"\\])*"|'[^']*')+/g);
  return Array.from(words, ([word]) =>
    word.replace(/"((?:\\.|[^"\\])*)"|'([^']*)'/g, (_, double?: string, single?: string) => double?.replace(/\\(.)/g, '$1') ?? single ?? ''),
  );
}
