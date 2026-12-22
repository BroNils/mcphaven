import type { Server } from './api';

/** Single quotes protect everything in a shell except the single quote itself. */
const quoted = (value: string) => `'${value.replaceAll("'", `'\\''`)}'`;

export const claudeCommand = (server: Server, endpoint: string) =>
  `claude mcp add --scope user --transport http ${server.name} ${quoted(endpoint + server.name)}`;

export function configuration(servers: Server[], endpoint: string): string {
  const entries = servers.map((server) => [server.name, { type: 'http', url: endpoint + server.name }]);
  return JSON.stringify({ mcpServers: Object.fromEntries(entries) }, null, 2);
}
