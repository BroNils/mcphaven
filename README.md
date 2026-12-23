# mcphaven

One self-hosted address for all your MCP servers.

You log in to each server once, in a dashboard. Every client – Claude Code on your laptop, a cloud session, an editor – then uses the same address and needs no login of its own.

![The dashboard: a list of servers, what waits for the owner, and the one command that connects a client](docs/dashboard.png)

## Why

Many MCP servers want a login, and many of them hand out refresh tokens that work only once. As soon as two machines share such a login, one of them breaks the other. Cloud sessions and headless machines often cannot open a login page at all.

mcphaven is the only one that holds the login. It renews tokens for everybody, saves each new one before anyone can lose it, and passes the traffic through.

- **One address for everything.** Set it up once in a client. Servers you add later appear there by themselves. Every server has an address of its own as well.
- **Servers on the internet**, with OAuth, an API key or nothing at all.
- **Local servers** started with `npx` or `uvx`. Every client gets a process of its own, as on a laptop, so two sessions never fight over one browser or one train of thought. Processes start when somebody needs them and stop when nobody does. A browser is included, for servers such as Playwright.
- **Logins you can see.** When a local server wants you to log in, its page opens in a browser inside the dashboard, or in your own. No copying of tokens out of configuration files.
- **An answer to “why did this not work?”** The dashboard lists what clients did and what went wrong, without keeping what they said.
- **No surprises.** Package versions are pinned, and new releases are offered after a few days, not on the day they come out. When a server changes the description of a tool, you see the difference, and can insist on being asked first.
- **A key for every client.** Limit it to some servers, and replace it without disturbing the others. Hide the tools you never use.
- **A message when something breaks**, on Discord, Slack, Telegram, ntfy or your own webhook, before you need the server.
- **No configuration files.** Paste an address, a command or the JSON from the documentation, or pick a server from the public MCP registry.
- **Small.** One static binary that adds about a tenth of a millisecond to a request and needs 20 to 60 MB of memory. Every change has to pass the official MCP conformance tests, for clients of the 2025 and the 2026 protocol.

## Set it up

You need a server with Docker, and a domain that points to it.

```sh
mkdir mcphaven && cd mcphaven
base=https://github.com/BroNils/mcphaven/releases/latest/download
curl -fsSL $base/compose.yml -o compose.yml $base/setup.sh -o setup.sh
sh setup.sh https://mcp.example.com --https   # prints the dashboard password
docker compose up -d --wait
```

`--https` takes ports 80 and 443 and gets a certificate that renews itself. If the machine already has a **reverse proxy**, leave the option out: mcphaven then listens on `127.0.0.1:3220`, and [docs/reverse-proxy.md](docs/reverse-proxy.md) shows how to connect nginx, Caddy or Traefik, and what to mind behind Cloudflare.

Then open your domain, sign in and add a server. The first page has the finished command for your client:

```sh
claude mcp add --scope user --transport http haven https://mcp.example.com/mcp --header "Authorization: Bearer <key>"
```

| Address | What is there |
| --- | --- |
| `/mcp` | All servers as one. Their tools are called `<server>__<tool>`. |
| `/mcp/<server>` | One server, exactly as it is, with its prompts and resources. |
| `/mcp/<key>`, `/mcp/<key>/<server>` | The same for clients that take an address and nothing else, such as custom connectors on the web. |
| `/mcp/` | A list of all servers as MCP configuration, for scripts: `claude --mcp-config "$(curl -fsS -H "Authorization: Bearer $KEY" https://mcp.example.com/mcp/)"` |

## Who can use it

- Whoever has a **key** can use the servers it opens. Give every client its own. If one leaks, replace it in the settings; the others keep working. Prefer the header to the address, because programs write addresses into their logs.
- The **dashboard** needs the password from `.env`, or a **passkey** that you add in the settings. You can switch the password off once you have one.
- Logins, API keys, the server list and the activity are stored encrypted. The key for that is `MCPHAVEN_SECRET` in `.env`.
- When you complete a login, the server you started it for receives the token. Add only servers you trust, and check which site asks you to log in.
- Local servers are other people's programs. They cannot see your logins, the files and variables of each other, or the network your machine is in, but they can use the internet. They do see the command lines of each other, so give them keys as variables and not as arguments. Add only what you would also run on your own machine.
- The built-in browser forgets everything when you close it. Chromium's own sandbox does not work in a container without extra rights, so the container is the sandbox: use it to log in, not to browse.

[SECURITY.md](SECURITY.md) says how to report a problem and how to check where an image comes from.

## Settings

All of them live in `.env`. Run `docker compose up -d` after a change.

| Variable | Meaning |
| --- | --- |
| `MCPHAVEN_PUBLIC_URL` | Address of the gateway. Login servers send people back to it, and passkeys belong to it. |
| `MCPHAVEN_PASSWORD` | Dashboard password, at least 8 characters. Guessing is slowed down, but take 12 or more that nobody would guess. |
| `MCPHAVEN_ALLOW_PASSWORD` | `true` lets the password in although the settings allow only passkeys. For when they are lost. |
| `MCPHAVEN_SECRET` | Encrypts the saved data. Changing it makes that data unreadable. |
| `MCPHAVEN_PORT` | Local port for the reverse proxy. Default `3220`. |
| `MCPHAVEN_VERSION` | Image version: `1.0.0`, `1.0`, `1` or, as the default, `latest`. |
| `MCPHAVEN_PACKAGE_AGE` | Days a package has to be out before local servers may use it. Default `3`; `0` takes everything. |
| `MCPHAVEN_LOCAL_NETWORK` | `true` lets local servers reach the network your machine is in, for example your smart home. Default `false`. |
| `MCPHAVEN_MAX_PROCESSES` | Processes of local servers at the same time. Default `12`. When all are in use, the one that has been quiet the longest makes room. |
| `MCPHAVEN_RUNNER_MEMORY` | Memory for all local servers together. Default `1g`. Most need 50 to 100 MB for each client, those with a browser much more. |
| `MCPHAVEN_IDLE_SECONDS` | A process stops after this long without a request. Default `1800`. |

**Servers with a browser** find Chromium in the runner, without a screen. Playwright starts with an empty profile in every session, so that several clients can use it at once. To keep logins in its profile instead, give the server the variable `PLAYWRIGHT_MCP_ISOLATED=false` and let all clients share one process. `chrome-devtools-mcp` needs the argument `--isolated` for more than one client. Each browser takes 200 to 400 MB, so raise `MCPHAVEN_RUNNER_MEMORY` if several run together.

**Update:** fetch `compose.yml` and `setup.sh` again as above, then run `sh setup.sh && docker compose pull && docker compose up -d --wait`. The [changelog](CHANGELOG.md) says what is new and whether there is something to do.

**Back up:** download a backup in the settings and keep it together with `.env`. One is useless without the other. Logins of servers whose refresh tokens change with every use have to be repeated after a restore. The state each of the last 14 days started with is also in the `data` volume, under `earlier/`. Files of local servers are in the `homes` volume and not part of the backup.

**Leave:** the settings also export all servers with their API keys as an ordinary MCP configuration.

## What stays the same

mcphaven follows [semantic versioning](https://semver.org). Until 2.0, an update does not break the addresses above, your keys, the variables in `.env`, the names of the services and volumes in `compose.yml`, or backups: a newer version reads the data of every older one. The other way round, a version refuses data that is newer than itself instead of damaging it. The dashboard's own API is not part of this promise.

## What it does not do

- It does not know different users. Everybody who has the key uses the same logins.
- The address for everything offers tools only. For prompts, resources and servers that ask you something while they work, connect a server by its own address.
- It speaks Streamable HTTP. Servers that offer only the older HTTP+SSE transport do not work.
- It does not search or shorten tools for the model. Clients such as Claude Code load tools on demand themselves, and hiding what you never use does the rest.

## Work on it

See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/architecture.md](docs/architecture.md).

MIT licensed.
