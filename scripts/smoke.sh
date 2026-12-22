#!/usr/bin/env bash
# Sets the published images up the way the README says, lets them run one npx and one uvx server, and opens a page in the
# built-in browser.
# Usage: MCPHAVEN_VERSION=<tag> scripts/smoke.sh
set -euo pipefail

folder="$(mktemp -d)"
cp "$(dirname "$0")"/../deploy/{compose.yml,setup.sh} "$folder"
cd "$folder"
trap 'docker compose logs --no-color; docker compose down --volumes; rm -r "$folder"' EXIT

./setup.sh https://mcp.example.com > /dev/null
docker compose up --detach --wait

gateway=http://127.0.0.1:3220
password="$(sed -n 's/^MCPHAVEN_PASSWORD=//p' .env)"
# The session cookie is meant for HTTPS only, so curl would not send it back by itself.
cookie="$(curl -fsS -D - -H 'content-type: application/json' -d "{\"password\":\"$password\"}" "$gateway/api/session" |
  sed -n 's/^set-cookie: \([^;]*\).*/\1/Ip')"
api() { curl -fsS -H "cookie: $cookie" -H 'content-type: application/json' "$@"; }

api "$gateway/api/servers" -d '[
  {"name":"npx","kind":"local","command":"npx","args":["-y","@modelcontextprotocol/server-sequential-thinking"]},
  {"name":"uvx","kind":"local","command":"uvx","args":["mcp-server-time"]}
]'
for _ in $(seq 60); do
  state="$(api "$gateway/api/state")"
  [ "$(jq '[.servers[] | select(.probe.outcome == "ready")] | length' <<< "$state")" = 2 ] && ready=yes && break
  sleep 2
done
jq '.servers[] | {name, probe: {outcome: .probe.outcome, reason: .probe.reason, tools: (.probe.tools // [] | length)}}' <<< "$state"
[ "${ready:-}" = yes ]

# Every program has a user of its own, who sees neither the files of the others nor the runner's token.
as() { docker compose exec -T --user "$1" runner "${@:2}" > /dev/null 2>&1; }
read -r -d '' one one_home other other_home _ < <(docker compose exec -T runner sh -c 'stat -c "%u %n" /programs/*/' && printf '\0')
[ "$one" -ge 20000 ] && [ "$other" -ge 20000 ] && [ "$one" != "$other" ]
as "$one" ls "$one_home"
as "$other" ls "$other_home"
if as "$one" ls "$other_home" || as "$one" cat /proc/1/environ || as "$one" ls /programs; then
  echo "a program can see what is not its own" >&2
  exit 1
fi

# Nothing of a program survives its server, not even a process that has left the group, and not if it was still starting.
stray='trap "" TERM; mkdir files; cd files; seq 5000 | xargs touch; chmod 500 .; setsid sleep 98765 & while :; do sleep 1; done'
api "$gateway/api/servers" -d "$(jq -n --arg script "$stray" '[{ name: "stray", kind: "local", command: "sh", args: ["-c", $script] }]')"
strays() { docker compose exec -T runner sh -c 'cat /proc/[0-9]*/cmdline 2> /dev/null' | tr '\0' ' ' | grep -c 'sleep 9876[5]'; }
for _ in $(seq 20); do [ "$(strays)" -gt 0 ] && seen=yes && break; sleep 0.5; done
[ "${seen:-}" = yes ]
api "$gateway/api/servers/stray" -X DELETE
[ "$(strays)" = 0 ]
[ "$(docker compose exec -T runner sh -c 'ls -d /programs/*/' | wc -l)" = 2 ]

api "$gateway/api/browser" -d '{"url":"http://haven:8080/","width":800,"height":600}'
timeout 15 curl -sN -H "cookie: $cookie" "$gateway/api/browser/screen" > screen || true
grep -qa '"title":"mcphaven"' screen
grep -qa JFIF screen
api "$gateway/api/browser" -X DELETE

# What was set up has to survive a restart.
docker compose restart
docker compose up --detach --wait
[ "$(api "$gateway/api/state" | jq '.servers | length')" = 2 ]
