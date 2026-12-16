#!/usr/bin/env bash
# Removes the Vaultwarden test container.
set -euo pipefail
docker rm -f qv-vaultwarden >/dev/null 2>&1 || true
echo "Vaultwarden removed."
