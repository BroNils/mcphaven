# Architecture

```
MCP client ──► reverse proxy ──► haven ──► MCP servers on the internet
   dashboard ──►                   │
                                   ├─────► runner ──► npx / uvx programs (stdio)
                                   └─────► browser ──► Chromium
```

`haven`, `runner` and `browser` are the same binary in three containers. `haven` owns the server list, the logins and the dashboard. `runner` runs other people's code and `browser` shows other people's pages, so they know none of that: `haven` tells them what to do, and they answer over HTTP.

| Module | Job |
| --- | --- |
| `gateway` | Forwards `/mcp/<name>`. The hot path. |
| `oauth` | Finds out how to log in to a server, does it, and renews the tokens. |
| `registry` | The server list, its encrypted file, and the live state of each server. |
| `runner` | Starts stdio programs and lets many clients share one. |
| `probe` | Asks a server for its name and tools, for the dashboard. |
| `browser` | Drives Chromium for logins of local servers. |
| `catalog` | Searches the public MCP registry. |
| `notify` | Sends a message when a server stops working. |
| `admin` | The dashboard's API. `input` reads pasted text. |
| `web/` | The dashboard: Svelte, compiled into the binary. |

## Decisions

**Bodies are not parsed on the way through.** MCP changes often: revision 2026-07-28 removed sessions and the handshake. A gateway that only moves bytes and `mcp-*` headers works with both eras and with the next one. It is also the fastest option. The price is that there is no merged endpoint with the tools of all servers.

**Requests read the configuration without locks.** The registry is immutable. A change builds a new one, saves it, and swaps a pointer. Lookups are a B-tree over a few dozen names.

**One renewal at a time, in a task of its own.** A refresh token may work only once. Requests that find an expired token queue up and share one renewal, and the renewal continues even if the client that caused it hangs up or the gateway is told to stop. The new token is on disk before the renewal counts as finished. `tests/gateway.rs` has a login server that behaves this way.

**A client never sees a server's 401.** It would try to log in by itself. It gets a 502 that points to the dashboard.

**Hidden tools are the exception.** To keep a tool from clients, the gateway has to read tool lists and calls. It does so only for servers that have hidden tools. Everything else still passes unread.

**A key travels in a header, or in the path if it must.** Clients write addresses into their logs, but not headers. Not every client can send a header, though, so the path works as well. The gateway logs neither, the nginx example switches the access log off, and every client can have a key of its own.

**Servers are not trusted.** An answer that the gateway itself reads has a size limit. Of the headers a client gets to see, only those MCP uses are passed on, and a browser is told not to run anything, because a server's address lies on the same origin as the dashboard. Redirects to another host are refused, since they would take the API key along. A login has to be for the address the server was added with.

**One encrypted file instead of a database.** The state is a few kilobytes and has one writer. Saving means writing a new file and renaming it.

**Clients share a local process.** One process per client would cost 50 to 100 MB each. The runner gives every request an id of its own and translates it back, and does the same for progress tokens and cancellations. Requests from the program to the client are refused, because the program does not say which client it means.

**Tool calls on local servers are answered as an event stream.** Proxies, Cloudflare among them, close a connection that stays silent for 100 seconds, and tools can take longer. The stream sends a sign of life every 15 seconds.

**Every local program has a user of its own.** They all live in one container, and as one user they could read each other's keys from `/proc`. The runner is root with just enough rights to switch users, and a program's folder belongs to its user. The folder has a random name that stays when the server is renamed, and it is deleted together with the server.

**Logins of local programs come to the person.** Such a program opens a page and waits on `localhost` for the browser to return. The runner stands in for `xdg-open` and also looks for login pages in what programs print. The dashboard shows the page, and sends the final request to `localhost` back into the runner's container, whether a person pasted it or the built-in browser made it.

**The built-in browser is a series of pictures.** Chromium sends JPEGs of what changed, and clicks and keys go back in small requests. That needs no WebSocket and therefore nothing special in the reverse proxy. Chromium is controlled through a pipe and not a port, so nothing else in the container can take it over. It starts empty, and ends a minute after the last look at it.
