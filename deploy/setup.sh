#!/bin/sh
# Creates .env with fresh secrets. Usage: ./setup.sh https://mcp.example.com
# Run it again after an update: it adds what a newer version needs and changes nothing else.
set -eu
cd "$(dirname "$0")"

random() { head -c "$1" /dev/urandom | base64 | tr -d '\n=' | tr '+/' '-_'; }

if [ ! -e .env ]; then
  case "${1:-}" in
    https://*) ;;
    *) echo "Usage: $0 https://mcp.example.com" >&2; exit 2 ;;
  esac
  password="$(random 15)"
  (
    umask 077
    cat > .env <<EOF
MCPHAVEN_PUBLIC_URL=$1
# Encrypts the saved logins. Keep a copy: without it they are lost.
MCPHAVEN_SECRET=$(random 32)
# For the dashboard. At least 8 characters, better 12 or more. Changing it signs everyone out.
MCPHAVEN_PASSWORD=$password
# Between the containers.
EOF
  )
  echo "Created .env. The dashboard password is: $password"
fi

# A file that was edited by hand may lack the last line break.
[ -z "$(tail -c 1 .env)" ] || echo >> .env
for name in MCPHAVEN_RUNNER_TOKEN MCPHAVEN_BROWSER_TOKEN; do
  grep -q "^$name=" .env || echo "$name=$(random 32)" >> .env
done
