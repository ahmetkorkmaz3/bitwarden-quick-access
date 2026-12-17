#!/usr/bin/env bash
# Tests scripts/update-cask.sh on a temporary copy of the cask.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="$ROOT/scripts/update-cask.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

CASK="$TMP/quickvault.rb"
cp "$ROOT/Casks/quickvault.rb" "$CASK"
cp "$CASK" "$TMP/orig.rb"

SHA="$(printf 'a%.0s' $(seq 1 63))b"
bash "$SCRIPT" 1.2.3 "$SHA" "$CASK" || fail "valid input refused"
[ "$(diff "$TMP/orig.rb" "$CASK" | grep -c '^>')" -eq 2 ] || fail "expected two changed lines"
grep -qx "  version \"1.2.3\"" "$CASK" || fail "version line wrong"
grep -qx "  sha256 \"$SHA\"" "$CASK" || fail "sha256 line wrong"
# Other lines are unchanged.
diff <(grep -v -e '^  version ' -e '^  sha256 ' "$TMP/orig.rb") \
     <(grep -v -e '^  version ' -e '^  sha256 ' "$CASK") >/dev/null || fail "another line changed"

# Bad format: exit 1 and the file stays the same.
cp "$CASK" "$TMP/before.rb"
GOOD="$SHA"; UPPER="$(printf %s "$GOOD" | tr a-f A-F)"
for args in "1.2 $GOOD" "v1.2.3 $GOOD" "1.2.3-beta $GOOD" "1.2.3 ${GOOD:1}" \
            "1.2.3 ${GOOD}0" "1.2.3 $UPPER" "1.2.3 ${GOOD/b/g}" "1.2.3"; do
  # shellcheck disable=SC2086
  if bash "$SCRIPT" $args "$CASK" >/dev/null 2>"$TMP/err"; then
    fail "bad input accepted: $args"
  fi
  [ -s "$TMP/err" ] || fail "no error text for: $args"
  cmp -s "$TMP/before.rb" "$CASK" || fail "file changed on bad input: $args"
done

echo "PASS update-cask-test"
