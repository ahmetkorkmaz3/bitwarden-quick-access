#!/usr/bin/env bash
# Tests scripts/sign-app.sh with a temporary keychain and a temporary
# self-signed certificate. The user keychains stay unchanged.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
APP_SRC="${QV_TEST_APP:-$ROOT/build/dd/Build/Products/Release/QuickVault.app}"
CN="QV Test Signing"

if [ ! -d "$APP_SRC" ]; then
  echo "FAIL: app not found: $APP_SRC" >&2
  echo "Build it first: scripts/build-core.sh release && (cd app && xcodegen generate && xcodebuild -project QuickVault.xcodeproj -scheme QuickVault -configuration Release -destination 'generic/platform=macOS' -derivedDataPath ../build/dd build)" >&2
  exit 1
fi

TMP="$(mktemp -d)"
KC="$TMP/test.keychain-db"
PW="$(openssl rand -hex 16)"
# shellcheck source=keychain-list-lib.sh
# shellcheck source-path=SCRIPTDIR
. "$(dirname "${BASH_SOURCE[0]}")/keychain-list-lib.sh"
# Save the list first. If the check fails, stop before any change to the list.
qv_keychains_save || { echo "FAIL: keychain list is not safe to change. The list was not touched." >&2; rm -rf "$TMP"; exit 1; }
LIST_CHANGED=0

cleanup() {
  local rc=$?
  if [ "$LIST_CHANGED" = 1 ]; then
    if ! qv_keychains_restore; then
      echo "FAIL: keychain list did not restore. Fix it by hand." >&2
      rc=1
    fi
  fi
  security delete-keychain "$KC" >/dev/null 2>&1 || true
  rm -rf "$TMP"
  exit "$rc"
}
trap cleanup EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

# Test certificate: same openssl settings as make-cert.sh.
cat > "$TMP/openssl.cnf" <<CNF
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
openssl req -x509 -newkey rsa:3072 -nodes -days 3650 -config "$TMP/openssl.cnf" \
  -keyout "$TMP/key.pem" -out "$TMP/cert.pem" 2>/dev/null
openssl pkcs12 -export -legacy -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
  -name "$CN" -out "$TMP/test.p12" -passout "pass:$PW"
rm -f "$TMP/key.pem"

security create-keychain -p "$PW" "$KC"
security unlock-keychain -p "$PW" "$KC"
security import "$TMP/test.p12" -k "$KC" -P "$PW" -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$PW" "$KC" >/dev/null
rm -f "$TMP/test.p12"

# codesign needs the keychain in the search list. The trap restores the list.
LIST_CHANGED=1
qv_keychains_add "$KC"

APP="$TMP/QuickVault.app"
cp -R "$APP_SRC" "$APP"

dr() { codesign -d -r- "$APP" 2>&1 | grep '^designated' || true; }

"$ROOT/scripts/sign-app.sh" "$CN" "$APP" "$KC" >/dev/null
DR1="$(dr)"
case "$DR1" in
  *'identifier "org.quickvault.QuickVault"'*) ;;
  *) fail "designated requirement has no identifier: $DR1" ;;
esac
case "$DR1" in
  *'certificate leaf = H"'*) ;;
  *) fail "designated requirement has no certificate leaf: $DR1" ;;
esac

# leaf-hash.sh prints a 40 character hash that is in the requirement.
LEAF="$("$ROOT/scripts/signing/leaf-hash.sh" "$APP")" || fail "leaf-hash.sh failed on a signed app"
printf '%s' "$LEAF" | grep -Eq '^[0-9a-f]{40}$' || fail "leaf hash is not 40 hex characters: $LEAF"
case "$DR1" in
  *"certificate leaf = H\"$LEAF\""*) ;;
  *) fail "leaf hash is not in the requirement: $LEAF vs $DR1" ;;
esac
# An ad-hoc signed copy has no certificate leaf. The script must fail.
ADHOC="$TMP/adhoc.app"
cp -R "$APP_SRC" "$ADHOC"
codesign --force --deep --sign - "$ADHOC" >/dev/null 2>&1
if "$ROOT/scripts/signing/leaf-hash.sh" "$ADHOC" >/dev/null 2>&1; then
  fail "leaf-hash.sh accepted an app without a certificate leaf"
fi

# Second build: add a file, then sign again.
echo "second build" > "$APP/Contents/Resources/qv-test-marker.txt"
"$ROOT/scripts/sign-app.sh" "$CN" "$APP" "$KC" >/dev/null
DR2="$(dr)"
[ "$DR1" = "$DR2" ] || fail "requirement changed after rebuild: [$DR1] vs [$DR2]"

codesign --verify --strict --deep "$APP" || fail "verify failed"

echo "PASS sign-app-test"
