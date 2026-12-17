#!/usr/bin/env bash
# Builds the Release app and signs it when the signing identity exists.
#
# Usage: scripts/build-app.sh [VERSION BUILD]
# Output: build/QuickVault.app
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

IDENTITY="QuickVault Self-Signed"
VERSION_ARGS=()
if [ "$#" -ge 2 ]; then
  VERSION_ARGS=("MARKETING_VERSION=$1" "CURRENT_PROJECT_VERSION=$2")
elif [ "$#" -ne 0 ]; then
  echo "usage: $0 [VERSION BUILD]" >&2
  exit 2
fi

scripts/build-core.sh release
(
  cd app
  xcodegen generate
  xcodebuild -project QuickVault.xcodeproj -scheme QuickVault \
    -configuration Release -destination 'generic/platform=macOS' \
    -derivedDataPath ../build/dd ${VERSION_ARGS[@]+"${VERSION_ARGS[@]}"} build
)

rm -rf build/QuickVault.app
cp -R build/dd/Build/Products/Release/QuickVault.app build/QuickVault.app

# The certificate is untrusted, so do not use "find-identity -v".
if security find-identity -p codesigning 2>/dev/null | grep -qF "\"$IDENTITY\""; then
  scripts/sign-app.sh "$IDENTITY" build/QuickVault.app
else
  echo "signing identity not found, the app stays ad-hoc signed"
fi
echo "built: build/QuickVault.app"
