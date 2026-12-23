# Security

## Report a problem

Please use [private reporting](https://github.com/BroNils/mcphaven/security/advisories/new) and not a public issue. You get an answer within a week. Fixes go into the newest version, so update before you report.

## What it protects, and against whom

mcphaven holds the logins of everything you connect. It is built to withstand:

- **Strangers on the internet.** Without a key or a dashboard login they get nothing but the sign-in page, the OAuth pages and `/healthz`. Wrong passwords slow the next attempt down. Passkeys cannot be guessed or phished.
- **A server that turns against you.** It cannot choose addresses in your own network for its login, take your browser session with a page it serves, flood the gateway's memory, or have an API key sent to another host. If it changes what its tools say, you see it. With “ask me before new or changed tools are visible”, clients see neither that nor a new introduction of the server before you agree, and an answer that the gateway cannot read is not passed on.
- **A local program that turns against you.** It runs in a container without the gateway's secrets, as a user of its own, without any privileges, and cannot reach the network your machine is in. New releases of packages wait three days.
- **A stolen backup or disk.** Everything saved is encrypted with `MCPHAVEN_SECRET`. Whoever has `.env` as well can read it.

It does not protect against:

- **Someone with a key.** They can use everything that key opens, with your logins.
- **A server whose address starts to lead into your network.** You chose the address, and the gateway follows it. The answers go to your clients, not to the server's owner.
- **What a tool says.** A web page or an issue that a tool returns can contain instructions for the model. That is between the client and the model; the gateway passes answers on as they are.
- **Local programs and the internet.** A program can send what it is given to anyone.
- **The administrator of the machine**, and anyone who can use Docker on it.

## Check an image

Images are built by [this workflow](.github/workflows/ci.yml) from this repository, and signed statements say so. With the [GitHub CLI](https://cli.github.com):

```sh
gh attestation verify oci://ghcr.io/bronils/mcphaven:1.0.0 --repo BroNils/mcphaven
```

The same works for `mcphaven-runner` and `mcphaven-browser`.
