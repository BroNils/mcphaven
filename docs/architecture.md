# Architecture

```
MCP client ──► reverse proxy ──► haven ──► MCP servers on the internet
   browser ──►                     │
                                   └─────► runner ──► npx / uvx programs (stdio)
```

`haven` and `runner` are the same binary in two containers. `haven` owns the server list, the logins and the dashboard. `runner` runs other people's code, so it knows none of that: `haven` tells it what to run, and it answers over HTTP.

| Module | Job |
| --- | --- |
| `gateway` | Forwards `/mcp/<key>/<name>`. The hot path. |
| `oauth` | Finds out how to log in to a server, does it, and renews the tokens. |
| `registry` | The server list, its encrypted file, and the live state of each server. |
| `runner` | Starts stdio programs and lets many clients share one. |
| `probe` | Asks a server for its name and tools, for the dashboard. |
| `admin` | The dashboard's API. `input` reads pasted text. |
| `web/` | The dashboard: Svelte, compiled into the binary. |

## Decisions

**Bodies are not parsed on the way through.** MCP changes often: revision 2026-07-28 removed sessions and the handshake. A gateway that only moves bytes and `mcp-*` headers works with both eras and with the next one. It is also the fastest option. The price is that there is no merged endpoint with the tools of all servers.

**Requests read the configuration without locks.** The registry is immutable. A change builds a new one, saves it, and swaps a pointer. Lookups are a B-tree over a few dozen names.

**One renewal at a time, in a task of its own.** A refresh token may work only once. Requests that find an expired token queue up and share one renewal, and the renewal continues even if the client that caused it hangs up or the gateway is told to stop. The new token is on disk before the renewal counts as finished. `tests/gateway.rs` has a login server that behaves this way.

**A client never sees a server's 401.** It would try to log in by itself. It gets a 502 that points to the dashboard.

**The key is part of the path.** Every MCP client can be given an address, but not every one can be given a header, least of all in a cloud session. Paths end up in logs more easily than headers, so the gateway does not log them, the nginx example switches the access log off, and the key can be replaced at any time.

**Servers are not trusted.** An answer that the gateway itself reads has a size limit. Of the headers a client gets to see, only those MCP uses are passed on, and a browser is told not to run anything, because a server's address lies on the same origin as the dashboard. Redirects to another host are refused, since they would take the API key along. A login has to be for the address the server was added with.

**One encrypted file instead of a database.** The state is a few kilobytes and has one writer. Saving means writing a new file and renaming it.

**Clients share a local process.** One process per client would cost 50 to 100 MB each. The runner gives every request an id of its own and translates it back, and does the same for progress tokens and cancellations. Requests from the program to the client are refused, because the program does not say which client it means.

**Tool calls on local servers are answered as an event stream.** Proxies, Cloudflare among them, close a connection that stays silent for 100 seconds, and tools can take longer. The stream sends a sign of life every 15 seconds.
