#!/usr/bin/env bash
# Starts a throwaway Vaultwarden server for integration tests on 127.0.0.1:8099.
set -euo pipefail

NAME=qv-vaultwarden
PORT=8099

docker rm -f "$NAME" >/dev/null 2>&1 || true
docker run -d --name "$NAME" \
  -p "127.0.0.1:${PORT}:80" \
  -e SIGNUPS_ALLOWED=true \
  -e I_REALLY_WANT_VOLATILE_STORAGE=true \
  -e LOGIN_RATELIMIT_MAX_BURST=1000 \
  -e LOGIN_RATELIMIT_SECONDS=1 \
  vaultwarden/server:latest >/dev/null

for _ in $(seq 1 30); do
  if curl -fs "http://127.0.0.1:${PORT}/alive" >/dev/null 2>&1; then
    echo "Vaultwarden is up."
    echo "export QV_VAULTWARDEN_URL=http://127.0.0.1:${PORT}"
    exit 0
  fi
  sleep 1
done
echo "Vaultwarden did not become ready within 30 s." >&2
exit 1
