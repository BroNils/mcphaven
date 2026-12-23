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
| `gateway` | Forwards `/mcp/<name>`, the hot path, and in `merged` offers all servers at `/mcp`. |
| `upstream` | The gateway as a client of a server: for the merged address and for looks at a server. |
| `oauth` | Finds out how to log in to a server, does it, and renews the tokens. |
| `outside` | Resolves names, but only to addresses on the internet. |
| `registry` | The server list, the encrypted files (`vault`), and the live state of each server. |
| `probe`, `definitions` | Ask a server for its name and tools, and notice when those change. |
| `packages` | Finds the version in an `npx` or `uvx` command, and newer ones in the registries. |
| `activity` | What clients did, and why it failed. |
| `runner` | Starts stdio programs, one process for each client. |
| `browser` | Drives Chromium for logins of local servers. |
| `catalog` | Searches the public MCP registry. |
| `notify` | Sends a message when a server stops working. |
| `admin` | The dashboard's API, with sign-in and `passkeys`. `input` reads pasted text. |
| `web/` | The dashboard: Svelte, compiled into the binary. |

## Decisions

**Traffic passes through as it is.** MCP changes often: revision 2026-07-28 removed sessions and the handshake. At the address of a single server, the gateway moves bytes and `mcp-*` headers, which works with both eras and with the next one. It reads along where it has to know something: the name of the called tool and whether the call failed, for the activity, and tool lists where tools are hidden or wait for approval. `scripts/conformance.sh` runs the official tests through it.

**The merged address is a server of its own.** It speaks the protocol with sessions, and newer clients fall back to that when it refuses them. Tool lists come from what the gateway has remembered, so a server that sleeps or is slow holds nobody up. Each client has a conversation of its own with every server it uses, which begins with the first call. It offers tools only: resources and prompts have names that clients store and servers mention in their answers, and rewriting those would be guesswork.

**An unknown session is welcome at the merged address, an ended one is not.** After a restart of the gateway, clients that cannot begin anew just go on, because nothing they need was lost.

**The gateway does not search tools for the model.** Clients load tools on demand by now, and know better than a gateway what the conversation is about. A search in the gateway would add a round trip and hide tools from those clients.

**Requests read the configuration without locks.** The registry is immutable. A change builds a new one, saves it, and swaps a pointer. Lookups are a B-tree over a few dozen names.

**One renewal at a time, in a task of its own.** A refresh token may work only once. Requests that find an expired token queue up and share one renewal, and the renewal continues even if the client that caused it hangs up or the gateway is told to stop. The new token is on disk before the renewal counts as finished. `tests/gateway.rs` has a login server that behaves this way.

**A client never sees a server's 401.** It would try to log in by itself. It gets a 502 that points to the dashboard.

**Changes of tools are news.** A tool's description is an instruction to the model, and a server can change it after everyone has looked at it. So the gateway keeps the definitions that the person has seen and compares. By default it only shows the difference; with “ask me”, clients neither see nor reach a new or changed tool until the person agrees. The same goes for how the server introduces itself. Where tools are kept back, requests and tool lists are written anew, so that nobody can read them in another way than the gateway did, and what the gateway cannot read stops there.

**Activity has no contents.** Arguments and results can be secret, and a log of them would be the most valuable file on the machine. Names, times and error messages answer most questions. It is kept in memory and saved every now and then, so that requests never wait for a disk.

**A key travels in a header, or in the path if it must.** Clients write addresses into their logs, but not headers. Not every client can send a header, though, so the path works as well. The gateway logs neither, the nginx example switches the access log off, and every client can have a key of its own.

**Servers are not trusted.** An answer that the gateway itself reads has a size limit. Of the headers a client gets to see, only those MCP uses are passed on, and a browser is told not to run anything, because a server's address lies on the same origin as the dashboard. Redirects to another host are refused, since they would take the API key along. A login has to be for the address the server was added with. Addresses that a server names for its login must not lead into the owner's network, unless the server itself is there.

**Encrypted files instead of a database.** The state is a few kilobytes and has one writer. Saving means writing a new file and renaming it. What can be found out again, such as definitions and activity, lies in files of its own, so losing them does not touch logins. The state has a version number, and one from the future is refused.

**Passkeys belong to the owner, not to users.** There is one account. A passkey is asked for by the address in `MCPHAVEN_PUBLIC_URL`, and `MCPHAVEN_ALLOW_PASSWORD` is the way back in for someone who has lost them and owns the machine.

**Every client has a process of its own.** Programs written for one client keep things in memory: an open browser, a train of thought, a project folder. Sharing such a process mixes up sessions in ways nobody can see from the outside. The MCP session is what ties a client to its process, which ends with the session, when it has been idle for long, or when another client needs the place. A client whose process is gone gets a 404, which tells it to begin anew; Claude Code does so by itself. If a program stops in the middle of a call, the client gets an error at once and does not wait for an answer that cannot come. For programs that only look things up, the person can choose one process for all. The runner then gives every request an id of its own and translates it back, and refuses questions from the program, because the program does not say which client it means.

**`npx` runs once per version, not once per client.** It stays around while the server it started runs, and needs more memory than most servers. npm hands the final command to a shell, so the runner gives it a shell that also tells the runner. Later starts run that command directly. If it stops working, the runner goes back to `npx`; a restart in the dashboard does the same.

**Packages wait.** A hijacked release is usually found within hours, and `npx some-server` would have run it at once. So a command names a version, which only the person changes, and npm and uv are told to ignore anything younger than `MCPHAVEN_PACKAGE_AGE`, which also covers what a package depends on.

**Tool calls on local servers are answered as an event stream.** Proxies, Cloudflare among them, close a connection that stays silent for 100 seconds, and tools can take longer. The stream sends a sign of life every 15 seconds.

**Every local program has a user of its own.** They all live in one container, and as one user they could read each other's keys from `/proc`. The runner is root with just enough rights to switch users, and a program's folder belongs to its user. The folder has a random name that stays when the server is renamed, and it is deleted together with the server.

**Local programs see the internet, not the neighbourhood.** Other containers, a router or a cloud's metadata service trust whoever reaches them. A firewall rule in the runner's own network refuses private addresses to the programs' users. It does not concern the runner, which the gateway has to reach, or the container's name service. If the rule cannot be set up, the runner does not start, because nobody would notice otherwise.

**Logins of local programs come to the person.** Such a program opens a page and waits on `localhost` for the browser to return. The runner stands in for `xdg-open` and also looks for login pages in what programs print. The dashboard shows the page, and sends the final request to `localhost` back into the runner's container, whether a person pasted it or the built-in browser made it.

**The built-in browser is a series of pictures.** Chromium sends JPEGs of what changed, and clicks and keys go back in small requests. That needs no WebSocket and therefore nothing special in the reverse proxy. Chromium is controlled through a pipe and not a port, so nothing else in the container can take it over. It starts empty, and ends a minute after the last look at it.
