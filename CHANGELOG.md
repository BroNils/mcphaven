# Changelog

What changes for people who run mcphaven. Versions follow [semantic versioning](https://semver.org); the README says what stays the same until 2.0.

## 1.0.0 – 2026-12-23

**To do when you update:** fetch `compose.yml` and `setup.sh` from [the release](https://github.com/BroNils/mcphaven/releases/latest) and run `sh setup.sh`, because the containers now have networks of their own. Everything you set up stays. Local servers can no longer reach the network your machine is in; if one has to, set `MCPHAVEN_LOCAL_NETWORK=true`. To go back to 0.2, restore a backup from before the update.

### New

- **Every client has a process of its own on local servers.** Two sessions no longer share one browser or one train of thought, and servers can ask their client questions. For servers that only look things up, “shared by everyone” saves memory. `MCPHAVEN_MAX_PROCESSES` limits them.
- **A browser for local servers.** Servers such as Playwright work without further setup, with a browser for each client.
- **One address for everything.** `/mcp` offers the tools of all servers as `<server>__<tool>`, and tells clients when the list changes.
- **Activity.** What clients did, how long it took and why it failed. Arguments and results are not kept.
- **Changed tools are shown.** You see what a server changed in the description of a tool, and can have changes wait for your approval, also of what the server says about itself.
- **Pinned packages.** `npx` and `uvx` servers name a version. The dashboard offers newer ones once they have been out for three days, and packages they need are held back as well.
- **Passkeys** for the dashboard, also instead of the password, and a button that signs out all other browsers.
- **HTTPS included.** `setup.sh --https` adds a container that gets and renews the certificate.
- **Export** of all servers as an ordinary MCP configuration.
- Logins ask for lasting access when a service offers it, and take a scope and extra parameters for services with special wishes.

### Better

- Servers started with `npx` need half the memory and a third of the time for every client after the first.
- Local servers cannot reach the network your machine is in. Containers see only those they need, and none can write to its own system.
- A server on the internet cannot name addresses in your own network for its login.
- Restoring a backup asks for the password, and leaves it to the present who may sign in.
- An API key stays with the address it was entered for. Point a server at another host, and you are asked for it again.
- Images carry a signed statement about where they come from.
- Every change passes the official MCP conformance tests for the protocol revisions 2025-06-18, 2025-11-25 and 2026-07-28.

## 0.2.2 – 2026-12-22

- Passwords from 8 characters are allowed, with a warning below 12.

## 0.2.1 – 2026-12-22

- A local server that is removed while it starts no longer ends others by accident.

## 0.2.0 – 2026-12-22

- Logins of local servers in a browser inside the dashboard, or in your own.
- Keys for single clients, hidden tools, messages on Discord, Slack, Telegram, ntfy or a webhook, backups, and a search in the public MCP registry.
- Every local server runs as a user of its own.

## 0.1.0 – 2026-12-22

- First version.
