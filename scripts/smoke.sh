#!/usr/bin/env bash
# Sets the published images up the way the README says, as an update of the last 0.2 and afresh, and looks at what only a
# real installation can show: containers, users, networks, HTTPS, npx, uvx and the built-in browser.
# Usage: MCPHAVEN_VERSION=<tag> scripts/smoke.sh   (needs ports 3220 and 8443, and jq)
set -euo pipefail

deploy="$(cd "$(dirname "$0")/../deploy" && pwd)"
folder="$(mktemp -d)"
cd "$folder"
trap 'docker compose logs --no-color; docker compose down --volumes; rm -r "$folder"' EXIT

gateway=http://127.0.0.1:3220
sign_in() {
  local password; password="$(sed -n 's/^MCPHAVEN_PASSWORD=//p' .env)"
  # The session cookie is meant for HTTPS only, so curl would not send it back by itself.
  cookie="$(curl -fsS -D - -H 'content-type: application/json' -d "{\"password\":\"$password\"}" "$gateway/api/session" |
    sed -n 's/^set-cookie: \([^;]*\).*/\1/Ip')"
}
api() { curl -fsS -H "cookie: $cookie" -H 'content-type: application/json' "$@"; }
key() { api "$gateway/api/state" | jq -r '.keys[0].secret'; }
step() { echo "--- $*"; }
fail() { echo "$*" >&2; exit 1; }
wait_until_ready() {
  for _ in $(seq 60); do
    state="$(api "$gateway/api/state")"
    [ "$(jq '[.servers[] | select(.probe.outcome == "ready")] | length' <<< "$state")" = "$1" ] && return
    sleep 2
  done
  jq '.servers[] | {name, probe: {outcome: .probe.outcome, reason: .probe.reason}}' <<< "$state"
  fail "the servers do not get ready"
}
servers='[
  {"name":"npx","kind":"local","command":"npx","args":["-y","@modelcontextprotocol/server-sequential-thinking"]},
  {"name":"uvx","kind":"local","command":"uvx","args":["mcp-server-time"]}
]'

step "an update keeps everything"
old=https://raw.githubusercontent.com/BroNils/mcphaven/v0.2.2/deploy
curl -fsSL "$old/compose.yml" -o compose.yml
curl -fsSL "$old/setup.sh" -o setup.sh
sh setup.sh https://localhost > /dev/null
MCPHAVEN_VERSION=0.2.2 docker compose up --detach --wait
sign_in
api "$gateway/api/servers" -d "$servers"
wait_until_ready 2
before="$(key)"
cp "$deploy"/{compose.yml,setup.sh} .
sh setup.sh
docker compose up --detach --wait
sign_in
wait_until_ready 2
[ "$(key)" = "$before" ] || fail "the key has changed"
docker compose down --volumes
rm .env

step "a fresh installation with HTTPS"
sh setup.sh https://localhost:8443 --https > /dev/null
# Ports 80 and 443 may be taken where this runs.
printf 'services:\n  https:\n    ports: !override ["8443:8443"]\n' > compose.override.yml
docker compose up --detach --wait
sign_in
api "$gateway/api/servers" -d "$servers"
wait_until_ready 2
jq -e '[.servers[] | .tools | length] | min > 0' <<< "$state"

step "every client has a process of its own, without npx around it"
key="$(key)"
hello='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"smoke","version":"1"}}}'
mcp() { curl -fsSk -H "authorization: Bearer $key" -H 'content-type: application/json' -H 'accept: application/json, text/event-stream' "$@"; }
for _ in 1 2; do mcp https://localhost:8443/mcp/npx -d "$hello" > /dev/null; done
[ "$(api "$gateway/api/state" | jq '.servers[] | select(.name == "npx") | .processes')" = 2 ]
commands="$(docker compose exec -T runner sh -c 'cat /proc/[0-9]*/cmdline 2> /dev/null' | tr '\0' ' ')"
if grep -q 'npm exec' <<< "$commands"; then fail "npx is still there"; fi
docker compose exec -T runner cat /sys/fs/cgroup/memory.current | awk '{ print "the runner uses " int($1 / 1048576) " MB" }'

step "every client has a browser of its own"
api "$gateway/api/servers" -d '[{"name":"pages","kind":"local","command":"npx","args":["-y","@playwright/mcp"]}]'
wait_until_ready 3
browse() {
  local session; session="$(mcp https://localhost:8443/mcp/pages -d "$hello" -D - -o /dev/null | sed -n 's/^mcp-session-id: \(.*\)\r$/\1/Ip')"
  local call='{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"%s","arguments":%s}}'
  # shellcheck disable=SC2059
  mcp https://localhost:8443/mcp/pages -H "mcp-session-id: $session" -d "$(printf "$call" browser_navigate "{\"url\":\"data:text/html,<title>$1</title>\"}")" > "page-$1"
  sleep 3
  # shellcheck disable=SC2059
  mcp https://localhost:8443/mcp/pages -H "mcp-session-id: $session" -d "$(printf "$call" browser_evaluate '{"function":"() => document.title"}')" >> "page-$1"
}
browse mine & browse yours & wait
for page in mine yours; do
  grep -qF "### Result\\n\\\"$page\\\"" "page-$page" || { cat "page-$page"; fail "the browser does not show the page of its client"; }
done
docker compose exec -T runner cat /sys/fs/cgroup/memory.current | awk '{ print "with two browsers, the runner uses " int($1 / 1048576) " MB" }'
api "$gateway/api/servers/pages" -X DELETE

step "one address has the tools of all, and streams through the proxy"
# The first line of the stream has to arrive while it is open.
(mcp -N --max-time 8 -H 'accept: text/event-stream' https://localhost:8443/mcp -D stream-headers || true) > stream &
session="$(mcp https://localhost:8443/mcp -d "$hello" -D - -o /dev/null | sed -n 's/^mcp-session-id: \(.*\)\r$/\1/Ip')"
tools="$(mcp https://localhost:8443/mcp -H "mcp-session-id: $session" -d '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' | sed 's/^data: //' | grep '^{')"
jq -e '[.result.tools[].name | split("__")[0]] | unique == ["npx", "uvx"]' <<< "$tools"
wait $!
grep -qi '^content-type: text/event-stream' stream-headers

step "young releases are left alone"
docker compose exec -T runner sh -c 'npm --version && npm config get min-release-age' | tee versions
[ "$(sed -n 2p versions)" = 3 ]
printf '11.10.0\n%s\n' "$(sed -n 1p versions)" | sort --version-sort --check

step "programs cannot see each other, the gateway's secrets or the local network"
as() { docker compose exec -T --user "$1" runner "${@:2}" > /dev/null 2>&1; }
read -r -d '' one one_home other other_home _ < <(docker compose exec -T runner sh -c 'stat -c "%u %n" /programs/*/' && printf '\0')
[ "$one" -ge 20000 ] && [ "$other" -ge 20000 ] && [ "$one" != "$other" ]
as "$one" ls "$one_home"
as "$other" ls "$other_home"
if as "$one" ls "$other_home" || as "$one" cat /proc/1/environ || as "$one" ls /programs; then fail "a program can see what is not its own"; fi
reach() { as "$1" node -e "fetch('$2').then(() => process.exit(0), () => process.exit(1))"; }
reach 0 http://haven:8080/healthz
reach "$one" https://registry.npmjs.org/
if reach "$one" http://haven:8080/healthz; then fail "a program can reach the local network"; fi
if docker compose exec -T runner getent hosts browser; then fail "the runner can see the browser"; fi

step "nothing of a program survives its server"
# Not even a process that has left the group, and not if it was still starting.
stray='trap "" TERM; mkdir files; cd files; seq 5000 | xargs touch; chmod 500 .; setsid sleep 98765 & while :; do sleep 1; done'
api "$gateway/api/servers" -d "$(jq -n --arg script "$stray" '[{ name: "stray", kind: "local", command: "sh", args: ["-c", $script] }]')"
strays() { docker compose exec -T runner sh -c 'cat /proc/[0-9]*/cmdline 2> /dev/null' | tr '\0' ' ' | grep -c 'sleep 9876[5]'; }
for _ in $(seq 20); do [ "$(strays)" -gt 0 ] && seen=yes && break; sleep 0.5; done
[ "${seen:-}" = yes ]
api "$gateway/api/servers/stray" -X DELETE
[ "$(strays)" = 0 ]
[ "$(docker compose exec -T runner sh -c 'ls -d /programs/*/' | wc -l)" = 2 ]

step "the built-in browser shows pages"
api "$gateway/api/browser" -d '{"url":"http://haven:8080/","width":800,"height":600}'
timeout 15 curl -sN -H "cookie: $cookie" "$gateway/api/browser/screen" > screen || true
grep -qa '"title":"mcphaven"' screen
grep -qa JFIF screen
api "$gateway/api/browser" -X DELETE

step "what was set up survives a restart"
# A client that listens must not keep the runner from stopping.
session="$(mcp https://localhost:8443/mcp/npx -d "$hello" -D - -o /dev/null | sed -n 's/^mcp-session-id: \(.*\)\r$/\1/Ip')"
(mcp -N -H 'accept: text/event-stream' -H "mcp-session-id: $session" https://localhost:8443/mcp/npx || true) > /dev/null 2>&1 &
sleep 1
SECONDS=0
docker compose restart runner
[ "$SECONDS" -lt 9 ] || fail "the runner had to be killed"
docker compose restart
docker compose up --detach --wait
[ "$(api "$gateway/api/state" | jq '.servers | length')" = 2 ]
step "done"
