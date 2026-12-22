#!/usr/bin/env bash
# Everything CI checks. Run it before you push.
set -euo pipefail
cd "$(dirname "$0")/.."

(
  cd web
  pnpm install --frozen-lockfile
  pnpm check
  pnpm build
)
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
# Tests enable features the released binary does not have, so it is checked on its own.
cargo check --release --locked
