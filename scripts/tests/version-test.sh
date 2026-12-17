#!/usr/bin/env bash
# Tests scripts/version.sh with temporary git repositories.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="$ROOT/scripts/version.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

REPO="$TMP/repo"
git init -q "$REPO"
git -C "$REPO" config user.name "QV Test"
git -C "$REPO" config user.email "test@example.invalid"
git -C "$REPO" config commit.gpgsign false
for i in 1 2 3; do
  echo "$i" > "$REPO/f"
  git -C "$REPO" add f
  git -C "$REPO" commit -q -m "commit $i"
done

out="$(cd "$REPO" && bash "$SCRIPT" v1.2.3)" || fail "valid tag was refused"
[ "$out" = "$(printf 'MARKETING=1.2.3\nBUILD=3')" ] || fail "wrong output: $out"

for bad in v1.2 v1.2.3-beta 1.2.3 v1.2.3.4 "v1.2.3 "; do
  if (cd "$REPO" && bash "$SCRIPT" "$bad") >/dev/null 2>"$TMP/err"; then
    fail "bad tag accepted: $bad"
  fi
  [ -s "$TMP/err" ] || fail "no error text for: $bad"
done

if (cd "$REPO" && bash "$SCRIPT") >/dev/null 2>&1; then
  fail "missing argument accepted"
fi

git clone -q --depth 1 "file://$REPO" "$TMP/shallow" 2>/dev/null
if (cd "$TMP/shallow" && bash "$SCRIPT" v1.2.3) >/dev/null 2>"$TMP/err"; then
  fail "shallow clone accepted"
fi
grep -q "shallow clone" "$TMP/err" || fail "error does not say shallow clone"

echo "PASS version-test"
