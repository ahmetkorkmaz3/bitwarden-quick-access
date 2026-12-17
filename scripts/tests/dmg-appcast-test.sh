#!/usr/bin/env bash
# Tests scripts/make-dmg.sh and scripts/make-appcast.sh with a fake app.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TMP="$(mktemp -d)"
MNT=""

cleanup() {
  if [ -n "$MNT" ]; then
    hdiutil detach "$MNT" -force >/dev/null 2>&1 || true
  fi
  rm -rf "$TMP"
}
trap cleanup EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

# Fake app: only the files that the script copies.
APP="$TMP/in/QuickVault.app"
mkdir -p "$APP/Contents"
cat > "$APP/Contents/Info.plist" <<'PL'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleName</key><string>QuickVault</string></dict></plist>
PL
echo dummy > "$APP/Contents/dummy"

OUT="$TMP/out"
mkdir -p "$OUT"
bash "$ROOT/scripts/make-dmg.sh" "$APP" 1.2.3 "$OUT" >/dev/null
DMG="$OUT/QuickVault-1.2.3.dmg"
[ -f "$DMG" ] || fail "DMG missing"

MNT="$TMP/mnt"
mkdir -p "$MNT"
hdiutil attach -readonly -nobrowse -mountpoint "$MNT" "$DMG" >/dev/null
[ -f "$MNT/QuickVault.app/Contents/Info.plist" ] || fail "app missing in DMG"
[ -f "$MNT/QuickVault.app/Contents/dummy" ] || fail "app file missing in DMG"
[ -L "$MNT/Applications" ] || fail "Applications link missing"
[ "$(readlink "$MNT/Applications")" = "/Applications" ] || fail "wrong link target"
diskutil info "$MNT" | grep -q "Volume Name:.*QuickVault 1.2.3" || fail "wrong volume name"
hdiutil detach "$MNT" >/dev/null
MNT=""

# A second run replaces the file and names it.
msg="$(bash "$ROOT/scripts/make-dmg.sh" "$APP" 1.2.3 "$OUT" 2>&1)"
echo "$msg" | grep -q "QuickVault-1.2.3.dmg" || fail "no replace message"

# Bad arguments.
if bash "$ROOT/scripts/make-dmg.sh" "$TMP/none.app" 1.2.3 "$OUT" >/dev/null 2>&1; then
  fail "missing app accepted"
fi

# Signing with a keychain. A stub codesign records its arguments.
STUB="$TMP/stub"
mkdir -p "$STUB"
cat > "$STUB/codesign" <<'SH'
#!/usr/bin/env bash
printf '%s ' "$@" > "$QV_CODESIGN_LOG"
SH
chmod +x "$STUB/codesign"
QV_CODESIGN_LOG="$TMP/codesign.log" PATH="$STUB:$PATH" \
  bash "$ROOT/scripts/make-dmg.sh" "$APP" 1.2.3 "$OUT" ID KC >/dev/null
[ "$(cat "$TMP/codesign.log")" = "--force --timestamp=none -s ID --keychain KC $OUT/QuickVault-1.2.3.dmg " ] \
  || fail "codesign arguments wrong: $(cat "$TMP/codesign.log")"
QV_CODESIGN_LOG="$TMP/codesign.log" PATH="$STUB:$PATH" \
  bash "$ROOT/scripts/make-dmg.sh" "$APP" 1.2.3 "$OUT" ID >/dev/null
[ "$(cat "$TMP/codesign.log")" = "--force --timestamp=none -s ID $OUT/QuickVault-1.2.3.dmg " ] \
  || fail "codesign arguments without keychain wrong"
if bash "$ROOT/scripts/make-dmg.sh" "$APP" 1.2.3 "$OUT" ID KC extra >/dev/null 2>&1; then
  fail "six arguments accepted"
fi

# Appcast.
URL='https://example.com/d/QuickVault-1.2.3.dmg?a=1&b=2'
SIG='abc+/def=='
bash "$ROOT/scripts/make-appcast.sh" 1.2.3 45 "$URL" 123456 "$SIG" > "$TMP/appcast.xml"
xmllint --noout "$TMP/appcast.xml" || fail "appcast is not valid XML"
grep -q 'a=1&amp;b=2' "$TMP/appcast.xml" || fail "ampersand not escaped"
grep -q '<sparkle:version>45</sparkle:version>' "$TMP/appcast.xml" || fail "build missing"
grep -q '<sparkle:shortVersionString>1.2.3</sparkle:shortVersionString>' "$TMP/appcast.xml" || fail "version missing"
grep -q '<sparkle:minimumSystemVersion>14.0</sparkle:minimumSystemVersion>' "$TMP/appcast.xml" || fail "min OS missing"
grep -q 'length="123456"' "$TMP/appcast.xml" || fail "length missing"
grep -q 'sparkle:edSignature="abc+/def=="' "$TMP/appcast.xml" || fail "signature missing"
grep -q 'type="application/octet-stream"' "$TMP/appcast.xml" || fail "type missing"
[ "$(grep -c '<item>' "$TMP/appcast.xml")" = 1 ] || fail "not one item"

# Escaping of all five characters in the signature value.
bash "$ROOT/scripts/make-appcast.sh" 1.2.3 45 "$URL" 1 "<>\"'&" > "$TMP/esc.xml"
xmllint --noout "$TMP/esc.xml" || fail "escaped appcast is not valid XML"

# Argument checks.
for args in "" "1.2.3 45 u 12" "1.2.3 x u 12 s" "1.2.3 45 u x s"; do
  # shellcheck disable=SC2086
  if bash "$ROOT/scripts/make-appcast.sh" $args >/dev/null 2>&1; then
    fail "bad arguments accepted: $args"
  fi
done

echo "PASS dmg-appcast-test"
