#!/usr/bin/env bash
# Tests scripts/check-release-env.sh.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
SCRIPT="$ROOT/scripts/check-release-env.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

run() { env -i PATH="$PATH" "$@" bash "$SCRIPT" >"$TMP/out" 2>&1; }

# None set: exit 1 and three missing lines.
if run; then fail "empty environment accepted"; fi
[ "$(grep -c '^missing: ' "$TMP/out")" -eq 3 ] || fail "expected three missing lines"
for n in QV_SIGNING_P12_BASE64 QV_SIGNING_P12_PASSWORD QV_SPARKLE_ED_PRIVATE_KEY; do
  grep -qx "missing: $n" "$TMP/out" || fail "no missing line for $n"
done

# An empty value counts as missing.
if run QV_SIGNING_P12_BASE64= QV_SIGNING_P12_PASSWORD=x QV_SPARKLE_ED_PRIVATE_KEY=y; then
  fail "empty value accepted"
fi

# Only one missing: one line.
if run QV_SIGNING_P12_BASE64=SECRETVALUE1 QV_SIGNING_P12_PASSWORD=SECRETVALUE2; then
  fail "one missing accepted"
fi
[ "$(grep -c '^missing: ' "$TMP/out")" -eq 1 ] || fail "expected one missing line"
grep -qx "missing: QV_SPARKLE_ED_PRIVATE_KEY" "$TMP/out" || fail "wrong missing name"

# All set: exit 0, no value in the output.
run QV_SIGNING_P12_BASE64=SECRETVALUE1 QV_SIGNING_P12_PASSWORD=SECRETVALUE2 \
  QV_SPARKLE_ED_PRIVATE_KEY=SECRETVALUE3 || fail "full environment refused"
if grep -q SECRETVALUE "$TMP/out"; then fail "output contains a value"; fi

# Values never appear on a failure either.
run QV_SIGNING_P12_BASE64=SECRETVALUE1 || true
if grep -q SECRETVALUE "$TMP/out"; then fail "failure output contains a value"; fi

echo "PASS check-release-env-test"
