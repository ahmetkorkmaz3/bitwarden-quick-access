#!/usr/bin/env bash
# Sets the version and the sha256 in the Homebrew cask.
# Usage: scripts/update-cask.sh VERSION SHA256 [CASK_PATH]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

usage() {
  echo "Usage: update-cask.sh VERSION SHA256 [CASK_PATH]" >&2
  exit 1
}

[ "$#" -ge 2 ] && [ "$#" -le 3 ] || usage
VERSION="$1"; SHA="$2"; CASK="${3:-$ROOT/Casks/quickvault.rb}"

[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Version must be X.Y.Z." >&2; exit 1; }
[[ "$SHA" =~ ^[0-9a-f]{64}$ ]] || { echo "SHA256 must be 64 lowercase hex characters." >&2; exit 1; }
[ -f "$CASK" ] || { echo "Cask file not found: $CASK" >&2; exit 1; }

TMP="$(mktemp)"
trap 'rm -f "$TMP"' EXIT
sed -e "s/^  version \".*\"$/  version \"$VERSION\"/" \
    -e "s/^  sha256 \".*\"$/  sha256 \"$SHA\"/" "$CASK" > "$TMP"
cat "$TMP" > "$CASK"
