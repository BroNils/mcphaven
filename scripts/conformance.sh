#!/usr/bin/env bash
# Runs the official MCP conformance tests against the project's reference server, once through the gateway for every
# revision of the protocol. Whatever fails here and not without the gateway is the gateway's fault.
set -euo pipefail
cd "$(dirname "$0")/.."

version=0.2.0
revisions="2025-06-18 2025-11-25 2026-07-28"
source="https://raw.githubusercontent.com/modelcontextprotocol/conformance/v$version"

cargo build --locked
binary="$PWD/target/debug/mcphaven"
folder="$(mktemp -d)"
trap 'kill -- $(jobs -p) 2> /dev/null; rm -r "$folder"' EXIT
cd "$folder"

mkdir reference
(
  cd reference
  for file in package.json package-lock.json tsconfig.json everything-server.ts; do
    curl -fsSO "$source/examples/servers/typescript/$file"
  done
  npm ci --no-audit --no-fund --silent
)
npm install --no-audit --no-fund --silent --prefix tests "@modelcontextprotocol/conformance@$version"

(cd reference && PORT=18300 exec node --import tsx everything-server.ts) > reference.log 2>&1 &
gateway=http://localhost:18301
MCPHAVEN_SECRET=conformance-conformance-conformance MCPHAVEN_PASSWORD=conformance "$binary" serve \
  --listen 127.0.0.1:18301 --public-url "$gateway" --data-dir data > gateway.log 2>&1 &
for address in "$gateway/healthz" http://localhost:18300/; do
  curl -sS --retry 30 --retry-delay 1 --retry-connrefused "$address" > /dev/null 2>&1
done

api() { curl -fsS -b cookies -c cookies -H 'content-type: application/json' "$gateway/api/$1" "${@:2}"; }
api session -d '{"password":"conformance"}'
api servers -d '[{"name":"reference","kind":"http","url":"http://localhost:18300/mcp"}]' > /dev/null
address="$gateway/mcp/$(api state | jq -r '.keys[0].secret')"

check() { tests/node_modules/.bin/conformance server "$@"; }
declare -A running
for revision in $revisions; do
  check --url "$address/reference" --spec-version "$revision" > "$revision.log" 2>&1 &
  running["$revision"]=$!
done
# The merged address is a server of its own. The tools have other names there, so only what does not need them fits.
merged() {
  for scenario in server-initialize server-session-lifecycle ping tools-list dns-rebinding-protection; do
    check --url "$address" --spec-version 2025-11-25 --scenario "$scenario" || return 1
  done
}
merged > merged.log 2>&1 &
running[merged]=$!

result=0
for name in "${!running[@]}"; do
  if wait "${running[$name]}"; then
    echo "$name: $(grep '^Total' "$name.log" || echo passed)"
  else
    result=1
    echo "$name failed" >&2
    grep -vE '^(✓|===|Running|$)' "$name.log" | tail -60 >&2
  fi
done
exit "$result"
