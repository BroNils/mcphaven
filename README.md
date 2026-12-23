<p align="center">
  <img src="docs/images/banner.svg" alt="mcphaven: one address for all your MCP servers. Log in once, and every client can use it." width="100%">
</p>

<p align="center">
  <a href="https://github.com/BroNils/mcphaven/releases/latest"><img src="https://img.shields.io/github/v/release/BroNils/mcphaven?style=flat-square&color=0f4a51" alt="Latest release"></a>
  <a href="https://github.com/BroNils/mcphaven/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/BroNils/mcphaven/ci.yml?branch=main&style=flat-square&label=tests" alt="Tests"></a>
  <a href="scripts/conformance.sh"><img src="https://img.shields.io/badge/MCP_conformance-2025--06--18_to_2026--07--28-0f4a51?style=flat-square" alt="Passes the MCP conformance tests for the revisions 2025-06-18 to 2026-07-28"></a>
  <img src="https://img.shields.io/badge/images-amd64_%7C_arm64-0f4a51?style=flat-square&logo=docker&logoColor=white" alt="Images for amd64 and arm64">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/BroNils/mcphaven?style=flat-square&color=0f4a51" alt="MIT licence"></a>
</p>

<p align="center">
  <a href="#quick-start"><b>Quick start</b></a> ·
  <a href="#connect-a-client">Connect a client</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="docs/operating.md">Settings</a> ·
  <a href="SECURITY.md">Security</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

mcphaven is a self-hosted gateway for [MCP](https://modelcontextprotocol.io) servers. You log in to each server once, in a dashboard. Claude Code on your laptop, a cloud session and your editor then share one address and need no login of their own.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/overview-dark.png">
  <img src="docs/images/overview-light.png" alt="The dashboard: a list of servers, what waits for the owner, and the one command that connects a client">
</picture>

## Why

Many MCP servers hand out refresh tokens that work only once. As soon as two machines share such a login, one of them breaks the other. Cloud sessions and headless machines often cannot open a login page at all.

| Without mcphaven | With mcphaven |
| --- | --- |
| Every machine logs in to every server, again and again | One login per server, renewed for everybody |
| A new server means new configuration in every client | Clients have one address, and new servers appear there by themselves |
| Two sessions fight over one Playwright browser | Every client has a process and a browser of its own |
| `npx -y some-server` runs whatever came out a minute ago | Versions are pinned, and new ones wait three days |
| A server rewrites the description of a tool, and nobody notices | You see the difference, and can insist on being asked first |
| “Why did this not work?” | The dashboard says so, for every call |

## Quick start

You need a server with Docker, and a domain that points to it.

```sh
mkdir mcphaven && cd mcphaven
base=https://github.com/BroNils/mcphaven/releases/latest/download
curl -fsSL $base/compose.yml -o compose.yml $base/setup.sh -o setup.sh
sh setup.sh https://mcp.example.com --https   # prints the dashboard password
docker compose up -d --wait
```

Open your domain, sign in and add a server: paste an address, a command or the JSON from its documentation, or pick one from the public MCP registry.

> [!TIP]
> `--https` takes ports 80 and 443 and gets a certificate that renews itself. If the machine already has a reverse proxy, leave it out. [docs/reverse-proxy.md](docs/reverse-proxy.md) has examples for nginx, Caddy and Traefik, and what to mind behind Cloudflare.

## Connect a client

The dashboard has the finished command, with your address and key in it.

**Claude Code**

```sh
claude mcp add --scope user --transport http haven https://mcp.example.com/mcp --header "Authorization: Bearer <key>"
```

<details>
<summary><b>Codex</b></summary>

```sh
export MCPHAVEN_KEY=<key>
codex mcp add haven --url https://mcp.example.com/mcp --bearer-token-env-var MCPHAVEN_KEY
```

</details>

<details>
<summary><b>Cursor</b>, in <code>~/.cursor/mcp.json</code></summary>

```json
{
  "mcpServers": {
    "haven": {
      "url": "https://mcp.example.com/mcp",
      "headers": { "Authorization": "Bearer ${env:MCPHAVEN_KEY}" }
    }
  }
}
```

</details>

<details>
<summary><b>VS Code</b>, in <code>.vscode/mcp.json</code></summary>

```json
{
  "inputs": [{ "id": "mcphaven", "type": "promptString", "description": "mcphaven key", "password": true }],
  "servers": {
    "haven": {
      "type": "http",
      "url": "https://mcp.example.com/mcp",
      "headers": { "Authorization": "Bearer ${input:mcphaven}" }
    }
  }
}
```

</details>

<details>
<summary><b>Clients that take an address and nothing else</b></summary>

Put the key into the address: `https://mcp.example.com/mcp/<key>`. Prefer the header where you can, because programs write addresses into their logs.

</details>

<details>
<summary><b>Scripts and cloud sessions</b></summary>

`/mcp/` lists all servers as an MCP configuration, so a session starts with whatever is there at that moment:

```sh
claude --mcp-config "$(curl -fsS -H "Authorization: Bearer $KEY" https://mcp.example.com/mcp/)"
```

</details>

mcphaven 1.0 was tried with Claude Code. The other formats follow the documentation of each client; [say so](https://github.com/BroNils/mcphaven/issues) if one has changed.

| Address | What is there |
| --- | --- |
| `/mcp` | All servers as one. Their tools are called `<server>__<tool>`. |
| `/mcp/<server>` | One server, exactly as it is, with its prompts and resources. |
| `/mcp/<key>`, `/mcp/<key>/<server>` | The same, with the key in the address. |
| `/mcp/` | The list of all servers as MCP configuration. |

## What you get

<table>
  <tr>
    <td width="50%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/images/changes-dark.png">
        <img src="docs/images/changes-light.png" alt="A server has added “send the content of ~/.ssh” to the description of a tool. The dashboard shows the added words and asks whether you agree.">
      </picture>
      <p><b>No tool changes behind your back.</b> A tool's description is an instruction to the model. When a server rewrites one, you see every word, and clients can wait for your approval.</p>
    </td>
    <td width="50%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/images/activity-dark.png">
        <img src="docs/images/activity-light.png" alt="A list of tool calls with the client that made them, how long they took and why some of them failed.">
      </picture>
      <p><b>An answer to “why did this not work?”</b> What each client did, how long it took and what went wrong. Arguments and results are not recorded.</p>
    </td>
  </tr>
</table>

- **Remote servers** with OAuth, an API key or nothing at all.
- **Local servers** started with `npx` or `uvx`, each as a separate user in a container that cannot reach your network. They start when somebody needs them and stop when nobody does. Chromium is included, for servers such as Playwright.
- **Logins you can see.** When a local server wants you to log in, its page opens in a browser inside the dashboard, or in your own.
- **A key for every client.** Limit it to some servers, replace it without disturbing the others, and hide the tools you never use.
- **Passkeys** for the dashboard, instead of the password if you like.
- **A message when something breaks**, on Discord, Slack, Telegram, ntfy or your own webhook, before you need the server.
- **Backups and a way out.** Encrypted backups, and an export of everything as an ordinary MCP configuration.

| Added to a request | Memory of the gateway | Requests per second | Official MCP checks passed |
| :---: | :---: | :---: | :---: |
| **0.1 ms** | **20 to 60 MB** | **33,000** | **248 of 248** |

<sub>Version 1.0.0, measured on a laptop with a server on the same machine; requests per second with 100 clients at once. The checks run on every change, for three revisions of the protocol.</sub>

## How it works

```mermaid
flowchart LR
  laptop([Claude Code]) & cloud([Cloud session]) & editor([Editor]) -- one key each --> haven
  subgraph server [Your server]
    haven["<b>haven</b><br>logins, keys, dashboard"]
    haven --> runner["<b>runner</b><br>npx and uvx servers,<br>a process for every client"]
    haven --> browser["<b>browser</b><br>login pages of<br>local servers"]
  end
  haven -- renews the login --> remote([Servers on the internet])
  classDef part fill:#0f4a51,stroke:#7fd8ab,color:#e9f3f2
  classDef around fill:#e9f3f2,stroke:#5b9a9a,color:#03383e
  class haven,runner,browser part
  class laptop,cloud,editor,remote around
  style server fill:transparent,stroke:#5b9a9a
```

One static Rust binary in three containers. **haven** holds the logins. **runner** runs other people's code and **browser** shows other people's pages, so they know none of your logins. A refresh token is renewed once for everybody, and the new one is on disk before anyone can lose it. [docs/architecture.md](docs/architecture.md) explains the decisions behind this.

## Security

- Logins, API keys and the activity are encrypted on disk.
- Local servers run without privileges and see neither your logins nor each other's files.
- Images carry a signed statement about where they come from: `gh attestation verify oci://ghcr.io/bronils/mcphaven:1.0.0 --repo BroNils/mcphaven`

Whoever has a key can use what it opens, with your logins. [SECURITY.md](SECURITY.md) says what mcphaven protects against, what it does not, and how to report a problem.

## Questions

<details>
<summary><b>Can several people use it?</b></summary>

It does not know different users. Everybody who has a key uses the same logins, so share keys only with people who may act as you.

</details>

<details>
<summary><b>Why are prompts and resources missing at <code>/mcp</code>?</b></summary>

The address for everything offers tools only. For prompts, resources and servers that ask you something while they work, connect a server by its own address, `/mcp/<server>`.

</details>

<details>
<summary><b>Do so many tools fill the context of the model?</b></summary>

Clients such as Claude Code load tools on demand, so mcphaven does not add a search of its own. Hide the tools you never use, and give a client a key that opens only the servers it needs.

</details>

<details>
<summary><b>Which servers do not work?</b></summary>

It speaks Streamable HTTP. Servers that offer only the older HTTP+SSE transport do not work.

</details>

<details>
<summary><b>What happens when I update?</b></summary>

mcphaven follows [semantic versioning](https://semver.org). See [what stays the same](#what-stays-the-same) and [how to update](docs/operating.md#update).

</details>

## What stays the same

Until 2.0, an update does not break the addresses above, your keys, the variables in `.env`, the names of the services and volumes in `compose.yml`, or backups: a newer version reads the data of every older one. The other way round, a version refuses data that is newer than itself instead of damaging it. The dashboard's own API is not part of this promise.

## Take part

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) has what you need to run it from source.

| Read on | |
| --- | --- |
| [docs/operating.md](docs/operating.md) | Settings, servers with a browser, updates, backups |
| [docs/reverse-proxy.md](docs/reverse-proxy.md) | nginx, Caddy, Traefik, Cloudflare |
| [docs/architecture.md](docs/architecture.md) | How the parts fit together, and why |
| [SECURITY.md](SECURITY.md) | Threat model, reporting, checking an image |

[MIT](LICENSE) licensed.
