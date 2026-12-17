#!/usr/bin/env bash
# Shared helper. Source this file. It defines functions only.

# Reads the output of "security find-identity -p codesigning" on stdin.
# Prints the number of identities with the exact quoted name $1.
qv_identity_count() {
  local n
  n="$(grep -cF "\"$1\"" || true)"
  echo "$n"
}
