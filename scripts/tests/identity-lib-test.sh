#!/usr/bin/env bash
# Tests qv_identity_count with fixed sample text. No keychain access.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
. "$ROOT/scripts/signing/identity-lib.sh"

check() { [ "$2" = "$3" ] || { echo "FAIL: $1: expected $3, got $2" >&2; exit 1; }; }

none='     0 valid identities found'
one='  1) AAAA "QuickVault Self-Signed" (CSSMERR_TP_NOT_TRUSTED)
     1 identities found'
two='  1) AAAA "QuickVault Self-Signed" (CSSMERR_TP_NOT_TRUSTED)
  2) BBBB "QuickVault Self-Signed" (CSSMERR_TP_NOT_TRUSTED)
     2 identities found'
other='  1) CCCC "QuickVault Self-Signed 2" (CSSMERR_TP_NOT_TRUSTED)
  2) DDDD "Other" (CSSMERR_TP_NOT_TRUSTED)'

check none "$(qv_identity_count "QuickVault Self-Signed" <<<"$none")" 0
check one "$(qv_identity_count "QuickVault Self-Signed" <<<"$one")" 1
check two "$(qv_identity_count "QuickVault Self-Signed" <<<"$two")" 2
check other "$(qv_identity_count "QuickVault Self-Signed" <<<"$other")" 0
echo "PASS identity-lib-test"
