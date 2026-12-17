#!/usr/bin/env bash
# Creates the self-signed code signing certificate "QuickVault Self-Signed".
# - Adds the certificate and key to your login keychain.
# - Writes OUT_DIR/quickvault-signing.p12 (for the GitHub secret).
# The script asks for the p12 password. It never prints the password.
# Keep OUT_DIR outside the repository.
#
# Usage: scripts/signing/make-cert.sh OUT_DIR
set -euo pipefail

CN="QuickVault Self-Signed"

if [ "$#" -ne 1 ]; then
  echo "usage: $0 OUT_DIR" >&2
  exit 2
fi

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/signing/identity-lib.sh
. "$HERE/identity-lib.sh"

# Do not use "find-identity -v": the certificate is untrusted.
ids="$(security find-identity -p codesigning)" || { echo "error: cannot list signing identities" >&2; exit 1; }
if [ "$(printf '%s\n' "$ids" | qv_identity_count "$CN")" -gt 0 ]; then
  echo "error: a certificate named \"$CN\" already exists in your keychains." >&2
  echo "A second certificate changes the app signature and breaks updates." >&2
  echo "Keep using the old certificate, or delete it in Keychain Access first." >&2
  exit 1
fi

ROOT="$(cd "$HERE/../.." && pwd -P)"
mkdir -p "$1"
OUT_DIR="$(cd "$1" && pwd -P)"
case "$OUT_DIR/" in
  "$ROOT"/*) echo "error: OUT_DIR is inside the repository: $OUT_DIR" >&2; exit 1 ;;
esac

P12="$OUT_DIR/quickvault-signing.p12"
if [ -e "$P12" ]; then
  echo "error: file exists: $P12" >&2
  exit 1
fi

read -r -s -p "p12 password: " PW; echo
read -r -s -p "p12 password again: " PW2; echo
[ -n "$PW" ] || { echo "error: empty password" >&2; exit 1; }
[ "$PW" = "$PW2" ] || { echo "error: passwords differ" >&2; exit 1; }
unset PW2

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

cat > "$WORK/openssl.cnf" <<CNF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $CN
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
CNF

openssl req -x509 -newkey rsa:3072 -nodes -days 3650 -config "$WORK/openssl.cnf" \
  -keyout "$WORK/key.pem" -out "$WORK/cert.pem" 2>/dev/null

# macOS "security import" needs the legacy p12 format with OpenSSL 3.
# The password goes through the environment, not the command line.
export QV_P12_PW="$PW"
unset PW
openssl pkcs12 -export -legacy -inkey "$WORK/key.pem" -in "$WORK/cert.pem" \
  -name "$CN" -out "$P12" -passout env:QV_P12_PW
rm -f "$WORK/key.pem"
chmod 600 "$P12"

# Import into the login keychain. The user may see a keychain prompt.
security import "$P12" -k "$HOME/Library/Keychains/login.keychain-db" \
  -P "$QV_P12_PW" -T /usr/bin/codesign >/dev/null
unset QV_P12_PW

echo "Certificate \"$CN\" is in your login keychain."
echo "The p12 file is here: $P12"
echo "Next: store the p12 and its password as GitHub secrets yourself."
echo "Then move the p12 file to a safe place. Never commit it."
