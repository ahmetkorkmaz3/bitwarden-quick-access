#!/usr/bin/env bash
# Verifies the Ed25519 signature of a file with a public key.
# Sparkle sign_update can verify only with the private key.
# This script needs only the public key from the app.
# It uses openssl 3. The macOS system openssl (LibreSSL) cannot do Ed25519.
# Set QV_OPENSSL to choose an openssl program.
#
# Usage: scripts/verify-ed-signature.sh PUBKEY_B64 FILE SIG_B64
# Exit 0: the signature is good. Exit 1: it is not good, or the check cannot run.
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo "usage: $0 PUBKEY_B64 FILE SIG_B64" >&2
  exit 2
fi
pub_b64="$1"
file="$2"
sig_b64="$3"

[ -f "$file" ] || { echo "error: file not found: $file" >&2; exit 1; }

# Find an openssl that knows Ed25519.
ossl=""
for candidate in "${QV_OPENSSL:-}" openssl /opt/homebrew/opt/openssl@3/bin/openssl /usr/local/opt/openssl@3/bin/openssl; do
  [ -n "$candidate" ] || continue
  command -v "$candidate" >/dev/null 2>&1 || continue
  if "$candidate" list -public-key-algorithms 2>/dev/null | grep -qi 'ED25519'; then
    ossl="$candidate"
    break
  fi
done
if [ -z "$ossl" ]; then
  echo "error: no openssl with Ed25519 support. Install openssl@3." >&2
  exit 1
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

printf '%s' "$pub_b64" | base64 --decode > "$work/pub.raw" 2>/dev/null || {
  echo "error: the public key is not valid base64" >&2
  exit 1
}
printf '%s' "$sig_b64" | base64 --decode > "$work/sig.raw" 2>/dev/null || {
  echo "error: the signature is not valid base64" >&2
  exit 1
}
if [ "$(wc -c < "$work/pub.raw" | tr -d ' ')" -ne 32 ]; then
  echo "error: the public key is not 32 bytes" >&2
  exit 1
fi
if [ "$(wc -c < "$work/sig.raw" | tr -d ' ')" -ne 64 ]; then
  echo "error: the signature is not 64 bytes" >&2
  exit 1
fi

# SPKI DER prefix for an Ed25519 public key, then the 32 raw bytes.
{ printf '\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00'; cat "$work/pub.raw"; } > "$work/pub.der"

if "$ossl" pkeyutl -verify -pubin -inkey "$work/pub.der" -keyform DER -rawin \
  -in "$file" -sigfile "$work/sig.raw" >/dev/null 2>&1; then
  echo "Ed25519 signature is good."
else
  echo "error: the Ed25519 signature does not match the file and the key." >&2
  exit 1
fi
