# Contributing

You need Rust 1.98, Node.js 26, pnpm and Python 3 (one test starts a small MCP server written in it).

```sh
scripts/check.sh          # formatting, lints, types and tests
scripts/conformance.sh    # the official MCP tests, through the gateway

# Run it: the gateway, a runner and the dashboard with live reload
export MCPHAVEN_RUNNER_TOKEN=development-development-development
cargo run -- runner --listen 127.0.0.1:8081 --programs-dir data/programs &
MCPHAVEN_SECRET=$MCPHAVEN_RUNNER_TOKEN MCPHAVEN_PASSWORD=local-password \
  cargo run -- serve --listen 127.0.0.1:8080 --public-url http://127.0.0.1:8080 \
  --data-dir data --runner-url http://127.0.0.1:8081 &
cd web && pnpm dev
```

[docs/architecture.md](docs/architecture.md) explains how the parts fit together and why.

A change is done when its behaviour has a test that goes through the public interface: HTTP for the gateway and the runner, `input::read` for pasted text. `tests/browser.rs` needs a Chromium and does nothing without one: set `MCPHAVEN_CHROMIUM` to its path. `tests/support` has stand-ins for a server with a login and for a local server.

New texts in the dashboard go into `web/src/lib/text.ts`, in both languages.

What people notice goes into `CHANGELOG.md`. To release, set the version in `Cargo.toml`, run `cargo check`, give the changelog's section that version, and push a tag `v<version>`. CI tests the images on both platforms, with an update from 0.2 and a fresh installation, before it gives them their names. `scripts/smoke.sh` does the same with images you name.
