#!/usr/bin/env bash
# Makes the release disk image.
# Usage: scripts/make-dmg.sh APP_PATH VERSION OUT_DIR [IDENTITY [KEYCHAIN]]
# Output: OUT_DIR/QuickVault-VERSION.dmg. With IDENTITY, the DMG is signed.
# With KEYCHAIN, codesign reads the identity from that keychain (--keychain).
set -euo pipefail

if [ "$#" -lt 3 ] || [ "$#" -gt 5 ]; then
  echo "Usage: make-dmg.sh APP_PATH VERSION OUT_DIR [IDENTITY [KEYCHAIN]]" >&2
  exit 1
fi

APP="$1"
VERSION="$2"
OUT_DIR="$3"
IDENTITY="${4:-}"
KEYCHAIN="${5:-}"

[ -d "$APP" ] || { echo "App not found: $APP" >&2; exit 1; }
[ -d "$OUT_DIR" ] || { echo "Output folder not found: $OUT_DIR" >&2; exit 1; }

DMG="$OUT_DIR/QuickVault-$VERSION.dmg"
STAGING="$(mktemp -d)"
trap 'rm -rf "$STAGING"' EXIT

ditto "$APP" "$STAGING/QuickVault.app"
ln -s /Applications "$STAGING/Applications"

if [ -e "$DMG" ]; then
  echo "Replacing existing file: $DMG" >&2
fi
hdiutil create -volname "QuickVault $VERSION" -srcfolder "$STAGING" \
  -format UDZO -ov "$DMG" >/dev/null

if [ -n "$IDENTITY" ]; then
  sign_args=(--force --timestamp=none -s "$IDENTITY")
  if [ -n "$KEYCHAIN" ]; then
    sign_args+=(--keychain "$KEYCHAIN")
  fi
  codesign "${sign_args[@]}" "$DMG"
fi

echo "$DMG"
