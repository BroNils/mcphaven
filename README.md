# mcphaven

One self-hosted address for all your MCP servers.

You log in to each server once, in a dashboard. Every client – Claude Code on your laptop, a cloud session, a colleague's editor – then uses the same address and needs no login of its own.

![The dashboard with a list of servers and the tools of one of them](docs/dashboard.png)

## Why

Many MCP servers want a login, and many of them hand out refresh tokens that work only once. As soon as two machines share such a login, one of them breaks the other. Cloud sessions and headless machines often cannot open a login page at all.

mcphaven is the only one that holds the login. It renews tokens for everybody, saves each new one before anyone can lose it, and passes the traffic through.

- **Servers on the internet**, with OAuth, an API key or nothing at all.
- **Local servers** started with `npx` or `uvx`. They run in a container of their own, each as a separate user, start when somebody needs them and stop when nobody does.
- **Logins you can see.** When a local server wants you to log in, its page opens in a browser inside the dashboard, or in your own. No copying of tokens out of configuration files.
- **A key for every client.** Limit it to some servers, and replace it without disturbing the others.
- **Only the tools you want.** Hide the rest, and clients neither see nor load them.
- **A message when something breaks**, on Discord, Slack, Telegram, ntfy or your own webhook, before you need the server.
- **No configuration files.** Paste an address, a command or the JSON from the documentation, or pick a server from the public MCP registry.
- **Old and new clients side by side.** Traffic is forwarded byte for byte, whichever version of the protocol it uses.
- **Small and fast.** One static binary, about 30 MB of memory for the gateway, about 20 µs added per request.

## Set it up

You need a server with Docker, and a domain that points to it.

```sh
mkdir mcphaven && cd mcphaven
base=https://raw.githubusercontent.com/BroNils/mcphaven/main/deploy
curl -fsSLO $base/compose.yml -O $base/setup.sh
sh setup.sh https://mcp.example.com   # prints the dashboard password
docker compose up -d --wait
```

mcphaven now listens on `127.0.0.1:3220`. Put a reverse proxy with HTTPS in front of it; [`deploy/nginx.conf.example`](deploy/nginx.conf.example) is a complete nginx site. Then open your domain, sign in and add a server.

**Behind Cloudflare?** Set the DNS record to "DNS only". Bot Fight Mode, which many zones have switched on, challenges requests from data centers. That blocks cloud sessions and also login servers, which look up `/oauth/client.json` before they show their login page.

Every server gets an address like `https://mcp.example.com/mcp/<name>`, and clients send their key as `Authorization: Bearer <key>`. The dashboard has the finished command for every server. For clients that take an address and nothing else, `https://mcp.example.com/mcp/<key>/<name>` works as well.

`https://mcp.example.com/mcp/` lists all servers of a key as an MCP configuration. A script can pass it on at every start, and servers you add later are simply there:

```sh
claude --mcp-config "$(curl -fsS -H "Authorization: Bearer $KEY" https://mcp.example.com/mcp/)"
```

## Who can use it

- Whoever has a **key** can use the servers it opens. Give every client its own. If one leaks, replace it in the settings; the others keep working. Prefer the header to the address, because programs write addresses into their logs.
- The **dashboard** needs the password from `.env`.
- Logins, API keys and the server list are stored encrypted. The key for that is `MCPHAVEN_SECRET` in `.env`.
- When you complete a login, the server you started it for receives the token. Add only servers you trust, and check which site asks you to log in.
- Local servers are other people's programs. They cannot see your logins, or the files and variables of each other. They do see the command lines of each other, so give them keys as variables and not as arguments, and they can use the internet. Add only what you would also run on your own machine.
- The built-in browser forgets everything when you close it. Chromium's own sandbox does not work in a container without extra rights, so the container is the sandbox: use it to log in, not to browse.

## Settings

All of them live in `.env`. Run `docker compose up -d` after a change.

| Variable | Meaning |
| --- | --- |
| `MCPHAVEN_PUBLIC_URL` | Address of the gateway. Login servers send people back to it. |
| `MCPHAVEN_PASSWORD` | Dashboard password, at least 8 characters. Guessing is slowed down, but take 12 or more that nobody would guess. |
| `MCPHAVEN_SECRET` | Encrypts the saved data. Changing it makes that data unreadable. |
| `MCPHAVEN_PORT` | Local port for the reverse proxy. Default `3220`. |
| `MCPHAVEN_VERSION` | Image version. Default `latest`. |
| `MCPHAVEN_IDLE_SECONDS` | A local server stops after this long without a request. Default `1800`. |
| `MCPHAVEN_RUNNER_MEMORY` | Memory for all local servers together. Default `1g`. |

**Update:** `sh setup.sh && docker compose pull && docker compose up -d --wait`. Coming from 0.1, download `compose.yml` and `setup.sh` again first. Local servers then start with fresh folders, so one with a login of its own needs it again, and the old volume `mcphaven_programs` can go.

**Back up:** download a backup in the settings and keep it together with `.env`. One is useless without the other. Logins of servers whose refresh tokens change with every use have to be repeated after a restore. The state each of the last 14 days started with is also in the `data` volume, under `earlier/`. Files of local servers are in the `homes` volume and not part of the backup.

## What it does not do

- It does not know different users. Everybody who has the key uses the same logins.
- It does not merge servers into one. Each keeps its own address, so clients can pick what they need.
- It speaks Streamable HTTP. Servers that offer only the older HTTP+SSE transport do not work.
- Local servers cannot ask the client questions (sampling, elicitation, roots), because many clients share one process.

## Work on it

See [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/architecture.md](docs/architecture.md).

MIT licensed.
