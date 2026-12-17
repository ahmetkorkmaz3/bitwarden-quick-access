#!/usr/bin/env bash
# Signs an app bundle from the inside out. No --deep on signing.
# Order: *.xpc, nested *.app and Autoupdate, *.framework, then the app.
#
# Usage: scripts/sign-app.sh IDENTITY APP_PATH [KEYCHAIN]
set -euo pipefail

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  echo "usage: $0 IDENTITY APP_PATH [KEYCHAIN]" >&2
  exit 2
fi
IDENTITY="$1"
APP="${2%/}"
KEYCHAIN="${3:-}"

[ -d "$APP/Contents" ] || { echo "error: not an app bundle: $APP" >&2; exit 1; }

ARGS=(--force --timestamp=none --sign "$IDENTITY")
if [ -n "$KEYCHAIN" ]; then
  ARGS+=(--keychain "$KEYCHAIN")
fi

sign() {
  echo "signing: ${1#"$APP"/}"
  codesign "${ARGS[@]}" "$1"
}

# Signs each path read from stdin.
sign_matches() {
  local path
  while IFS= read -r path; do
    [ -n "$path" ] && sign "$path"
  done
}

depth_sorted() {
  # Prints paths sorted by depth, deepest first.
  awk -F/ '{ print NF "\t" $0 }' | sort -rn -s -k1,1 | cut -f2-
}

# 1. XPC services
find "$APP/Contents" -type d -name '*.xpc' | depth_sorted | sign_matches
# 2. Nested apps, then Autoupdate executables
find "$APP/Contents" -type d -name '*.app' | depth_sorted | sign_matches
find "$APP/Contents" -type f -name 'Autoupdate' -perm -u+x | depth_sorted | sign_matches
# 3. Frameworks
find "$APP/Contents" -type d -name '*.framework' | depth_sorted | sign_matches
# 4. The app
sign "$APP"

codesign --verify --strict --deep "$APP"
echo "signed and verified: $APP"
