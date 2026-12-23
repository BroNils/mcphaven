import type { Key, Server } from './api';

/** Single quotes protect everything in a shell except the single quote itself. */
const quoted = (value: string) => `'${value.replaceAll("'", `'\\''`)}'`;

export const opens = (key: Key, server: Server) => key.servers === null || key.servers.includes(server.name);

/** The key goes into a header, because clients write addresses into their logs. */
export const claudeCommand = (server: Server, endpoint: string, key: Key) =>
  `claude mcp add --scope user --transport http ${server.name} ${quoted(endpoint + server.name)} --header ${quoted(`Authorization: Bearer ${key.secret}`)}`;

/** For all servers at once, also those that are added later. */
export const claudeCommandForAll = (endpoint: string, key: Key) =>
  `claude mcp add --scope user --transport http haven ${quoted(endpoint.replace(/\/$/, ''))} --header ${quoted(`Authorization: Bearer ${key.secret}`)}`;

export function configuration(servers: Server[], endpoint: string, key: Key): string {
  const headers = { Authorization: `Bearer ${key.secret}` };
  const entries = servers.map((server) => [server.name, { type: 'http', url: endpoint + server.name, headers }]);
  return JSON.stringify({ mcpServers: Object.fromEntries(entries) }, null, 2);
}

/** For clients that take an address and nothing else. */
export const addressWithKey = (endpoint: string, key: Key, name = '') => `${endpoint}${key.secret}/${name}`;
