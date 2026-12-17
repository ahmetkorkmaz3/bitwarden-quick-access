#!/usr/bin/env bash
# Stops the release early when a signing secret is missing.
# It prints only the names of the missing variables, never a value.
set -euo pipefail

status=0
for name in QV_SIGNING_P12_BASE64 QV_SIGNING_P12_PASSWORD QV_SPARKLE_ED_PRIVATE_KEY; do
  if [ -z "${!name:-}" ]; then
    echo "missing: $name"
    status=1
  fi
done
exit "$status"
