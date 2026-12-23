# Running mcphaven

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

## Who can use it

- Whoever has a **key** can use the servers it opens. Give every client its own. If one leaks, replace it in the settings; the others keep working. Prefer the header to the address, because programs write addresses into their logs.
- The **dashboard** needs the password from `.env`, or a **passkey** that you add in the settings. You can switch the password off once you have one.
- Logins, API keys, the server list and the activity are stored encrypted. The key for that is `MCPHAVEN_SECRET` in `.env`.
- When you complete a login, the server you started it for receives the token. Add only servers you trust, and check which site asks you to log in.
- Local servers are other people's programs. They cannot see your logins, the files and variables of each other, or the network your machine is in, but they can use the internet. They do see the command lines of each other, so give them keys as variables and not as arguments. Add only what you would also run on your own machine.
- The built-in browser forgets everything when you close it. Chromium's own sandbox does not work in a container without extra rights, so the container is the sandbox: use it to log in, not to browse.

[SECURITY.md](../SECURITY.md) has the threat model, and how to report a problem.

## Servers with a browser

They find Chromium in the runner, without a screen. Playwright starts with an empty profile in every session, so that several clients can use it at once. To keep logins in its profile instead, give the server the variable `PLAYWRIGHT_MCP_ISOLATED=false` and let all clients share one process. `chrome-devtools-mcp` needs the argument `--isolated` for more than one client. Each browser takes 200 to 400 MB, so raise `MCPHAVEN_RUNNER_MEMORY` if several run together.

## Update

Fetch `compose.yml` and `setup.sh` again, then start the new version:

```sh
base=https://github.com/BroNils/mcphaven/releases/latest/download
curl -fsSL $base/compose.yml -o compose.yml $base/setup.sh -o setup.sh
sh setup.sh && docker compose pull && docker compose up -d --wait
```

The [changelog](../CHANGELOG.md) says what is new and whether there is something to do.

## Back up

Download a backup in the settings and keep it together with `.env`. One is useless without the other. Logins of servers whose refresh tokens change with every use have to be repeated after a restore. The state each of the last 14 days started with is also in the `data` volume, under `earlier/`. Files of local servers are in the `homes` volume and not part of the backup.

## Leave

The settings export all servers with their API keys as an ordinary MCP configuration.
