#!/usr/bin/env bash
# Prints the version numbers for a release tag.
# Usage: scripts/version.sh vX.Y.Z
# Output: MARKETING=X.Y.Z and BUILD=<commit count>. Run it in the git repository.
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "Usage: version.sh vX.Y.Z" >&2
  exit 1
fi

TAG="$1"
if ! [[ "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Bad tag: '$TAG'. The tag must look like vX.Y.Z (digits only)." >&2
  exit 1
fi

if [ "$(git rev-parse --is-shallow-repository)" = "true" ]; then
  echo "This is a shallow clone. The commit count is wrong. Fetch the full history: git fetch --unshallow" >&2
  exit 1
fi

echo "MARKETING=${TAG#v}"
echo "BUILD=$(git rev-list --count HEAD)"
