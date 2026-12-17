#!/usr/bin/env bash
# Tests the parse step of keychain-list-lib.sh with fixed text.
# It never reads or changes the real keychain list.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=keychain-list-lib.sh
# shellcheck source-path=SCRIPTDIR
. "$HERE/keychain-list-lib.sh"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/Library/Keychains"
A="$TMP/Library/Keychains/login.keychain-db"
B="$TMP/Library/Keychains/other.keychain-db"
: > "$A"; : > "$B"

fail() { echo "FAIL: $*" >&2; exit 1; }

# 1. Normal indented, quoted lines give clean absolute paths.
out="$(printf '    "%s"\n    "%s"\n' "$A" "$B" | qv_keychains_parse)" || fail "normal input was rejected"
[ "$out" = "$A
$B" ] || fail "normal input gave wrong paths: [$out]"

# 2. A path that does not exist is an error.
if printf '    "%s"\n    "%s/missing.keychain-db"\n' "$A" "$TMP" | qv_keychains_parse >/dev/null 2>&1; then
  fail "a missing path was accepted"
fi

# 3. A relative entry is an error.
if printf '    "%s"\n    "login.keychain-db"\n' "$A" | qv_keychains_parse >/dev/null 2>&1; then
  fail "a relative entry was accepted"
fi

# 4. The real incident: whitespace inside the quotes, then a second path.
if printf '    "%s/    %s"\n' "$TMP/Library/Keychains" "$A" | qv_keychains_parse >/dev/null 2>&1; then
  fail "the corrupted incident entry was accepted"
fi

# 5. Empty input and blank lines are errors.
if printf '' | qv_keychains_parse >/dev/null 2>&1; then fail "empty input was accepted"; fi
if printf '\n   \n' | qv_keychains_parse >/dev/null 2>&1; then fail "blank input was accepted"; fi

# 6. One bad entry fails the whole list, even if others are good.
if printf '"%s"\n"relative"\n"%s"\n' "$A" "$B" | qv_keychains_parse >/dev/null 2>&1; then
  fail "a list with one bad entry was accepted"
fi

# 7. A path with a space in it stays whole.
mkdir -p "$TMP/with space"; : > "$TMP/with space/x.keychain-db"
out="$(printf '    "%s/with space/x.keychain-db"\n' "$TMP" | qv_keychains_parse)" || fail "path with space rejected"
[ "$out" = "$TMP/with space/x.keychain-db" ] || fail "path with space changed: [$out]"

# 8. restore refuses an empty saved list and does not call security.
# shellcheck disable=SC2329
security() { echo "FAIL: security was called" >&2; exit 1; }
# shellcheck disable=SC2034
QV_KC_SAVED=()
if qv_keychains_restore 2>/dev/null; then fail "restore accepted an empty list"; fi
unset -f security

echo "PASS keychain-list-lib-test"
