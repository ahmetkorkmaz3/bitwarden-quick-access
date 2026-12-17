#!/usr/bin/env bash
# Tests scripts/verify-ed-signature.sh with throwaway Ed25519 keys.
# It never uses the keychain.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
V="$ROOT/scripts/verify-ed-signature.sh"
fail() { echo "FAIL: $*" >&2; exit 1; }

ossl=""
for candidate in "${QV_OPENSSL:-}" openssl /opt/homebrew/opt/openssl@3/bin/openssl /usr/local/opt/openssl@3/bin/openssl; do
  [ -n "$candidate" ] || continue
  command -v "$candidate" >/dev/null 2>&1 || continue
  if "$candidate" list -public-key-algorithms 2>/dev/null | grep -qi 'ED25519'; then ossl="$candidate"; break; fi
done
[ -n "$ossl" ] || fail "no openssl with Ed25519 support"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
cd "$TMP"

make_key() { # NAME: writes NAME.pem and prints the raw public key in base64
  "$ossl" genpkey -algorithm ed25519 -out "$1.pem"
  "$ossl" pkey -in "$1.pem" -pubout -outform DER 2>/dev/null | tail -c 32 | base64 | tr -d '\n'
}

PUB="$(make_key a)"
PUB_OTHER="$(make_key b)"
printf 'QuickVault test file\n' > file.bin
"$ossl" pkeyutl -sign -inkey a.pem -rawin -in file.bin -out sig.raw
SIG="$(base64 < sig.raw | tr -d '\n')"

"$V" "$PUB" file.bin "$SIG" >/dev/null || fail "good signature was rejected"

printf 'QuickVault test file!\n' > tampered.bin
if "$V" "$PUB" tampered.bin "$SIG" >/dev/null 2>&1; then fail "tampered file was accepted"; fi

if "$V" "$PUB_OTHER" file.bin "$SIG" >/dev/null 2>&1; then fail "wrong key was accepted"; fi

if "$V" "" file.bin "$SIG" >/dev/null 2>&1; then fail "empty key was accepted"; fi
if "$V" "$PUB" file.bin "" >/dev/null 2>&1; then fail "empty signature was accepted"; fi

echo "PASS verify-ed-signature-test"
