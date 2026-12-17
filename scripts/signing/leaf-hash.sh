#!/usr/bin/env bash
# Prints the certificate leaf hash from the designated requirement of an app.
# The hash is 40 hex characters in lower case.
# Exit 1 if the requirement has no certificate leaf.
#
# Usage: scripts/signing/leaf-hash.sh APP
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "usage: $0 APP" >&2
  exit 2
fi

requirement="$(codesign -d -r- "$1" 2>&1)" || {
  echo "error: codesign cannot read the requirement of $1" >&2
  exit 1
}
hash="$(printf '%s\n' "$requirement" | sed -n 's/.*certificate leaf = H"\([0-9A-Fa-f]\{40\}\)".*/\1/p' | head -n 1 | tr 'A-F' 'a-f')"
if [ -z "$hash" ]; then
  echo "error: the designated requirement of $1 has no certificate leaf hash" >&2
  exit 1
fi
printf '%s\n' "$hash"
