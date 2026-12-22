#!/bin/sh
# Creates .env with fresh secrets. Usage: ./setup.sh https://mcp.example.com
set -eu
cd "$(dirname "$0")"

address="${1:-}"
case "$address" in
  https://*) ;;
  *) echo "Usage: $0 https://mcp.example.com" >&2; exit 2 ;;
esac
if [ -e .env ]; then
  echo ".env already exists. Its secret decrypts your data, so it is not replaced." >&2
  exit 1
fi

random() { head -c "$1" /dev/urandom | base64 | tr -d '\n=' | tr '+/' '-_'; }
password="$(random 15)"
umask 077
cat > .env <<EOF
MCPHAVEN_PUBLIC_URL=$address
# Encrypts the saved logins. Keep a copy: without it they are lost.
MCPHAVEN_SECRET=$(random 32)
MCPHAVEN_RUNNER_TOKEN=$(random 32)
# For the dashboard. At least 12 characters. Changing it signs everyone out.
MCPHAVEN_PASSWORD=$password
EOF
echo "Created .env. The dashboard password is: $password"
