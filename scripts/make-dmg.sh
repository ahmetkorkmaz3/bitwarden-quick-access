#!/usr/bin/env bash
# Makes the release disk image.
# Usage: scripts/make-dmg.sh APP_PATH VERSION OUT_DIR [IDENTITY]
# Output: OUT_DIR/QuickVault-VERSION.dmg. With IDENTITY, the DMG is signed.
set -euo pipefail

if [ "$#" -lt 3 ] || [ "$#" -gt 4 ]; then
  echo "Usage: make-dmg.sh APP_PATH VERSION OUT_DIR [IDENTITY]" >&2
  exit 1
fi

APP="$1"
VERSION="$2"
OUT_DIR="$3"
IDENTITY="${4:-}"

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
  codesign --force --timestamp=none -s "$IDENTITY" "$DMG"
fi

echo "$DMG"
