#!/usr/bin/env bash
# Helper to save and restore the user keychain search list.
# Source this file. It works with bash 3.2 (macOS /bin/bash).
#
# Why it exists: an old run kept the leading spaces of the saved entries.
# "security list-keychains -s" then read them as relative names, and the
# login keychain fell out of the list. Now the save step accepts an entry
# only if it is an absolute path to an existing file. If one entry fails,
# the caller must stop BEFORE it changes the list.
#
# Functions:
#   qv_keychains_parse        stdin: "security list-keychains" text; stdout: one clean path per line
#   qv_keychains_save         fills QV_KC_SAVED; returns 1 on any bad entry or an empty list
#   qv_keychains_add KC       sets the list to KC plus the saved list
#   qv_keychains_restore      sets the saved list, reads it back, compares it

QV_KC_SAVED=()

# Reads the text from stdin. Prints each valid path on its own line.
# Returns 1 (and prints errors on stderr) if any entry is bad or there is no entry.
qv_keychains_parse() {
  local line entry count=0 bad=0
  while IFS= read -r line || [ -n "$line" ]; do
    # Remove whitespace, then quotes, then whitespace again.
    entry="${line#"${line%%[![:space:]]*}"}"
    entry="${entry%"${entry##*[![:space:]]}"}"
    entry="${entry#\"}"
    entry="${entry%\"}"
    entry="${entry#"${entry%%[![:space:]]*}"}"
    entry="${entry%"${entry##*[![:space:]]}"}"
    [ -z "$entry" ] && continue
    case "$entry" in
      /*) ;;
      *)
        echo "keychain-list: entry is not an absolute path: [$entry]" >&2
        bad=1
        continue
        ;;
    esac
    if [ ! -f "$entry" ]; then
      echo "keychain-list: entry is not an existing file: [$entry]" >&2
      bad=1
      continue
    fi
    count=$((count + 1))
    printf '%s\n' "$entry"
  done
  if [ "$bad" -ne 0 ]; then
    return 1
  fi
  if [ "$count" -eq 0 ]; then
    echo "keychain-list: the keychain list is empty" >&2
    return 1
  fi
  return 0
}

# Prints the entries of a list text as an array fill: used by save and restore.
# Usage: _qv_kc_fill ARRAYNAME TEXT
_qv_kc_fill() {
  local __name="$1" __text="$2" __out __line
  __out="$(printf '%s\n' "$__text" | qv_keychains_parse)" || return 1
  eval "$__name=()"
  while IFS= read -r __line; do
    [ -n "$__line" ] || continue
    eval "$__name+=(\"\$__line\")"
  done <<EOT
$__out
EOT
  return 0
}

# Reads the real list. This does NOT change the list.
qv_keychains_save() {
  local text
  QV_KC_SAVED=()
  if ! text="$(security list-keychains -d user)"; then
    echo "keychain-list: security list-keychains failed" >&2
    return 1
  fi
  if ! _qv_kc_fill QV_KC_SAVED "$text"; then
    QV_KC_SAVED=()
    echo "keychain-list: ERROR: the saved list is not safe. The list was not changed." >&2
    return 1
  fi
  return 0
}

qv_keychains_add() {
  local kc="${1:-}"
  if [ -z "$kc" ]; then
    echo "keychain-list: qv_keychains_add needs a keychain path" >&2
    return 1
  fi
  if [ "${#QV_KC_SAVED[@]}" -eq 0 ]; then
    echo "keychain-list: no saved list. Call qv_keychains_save first." >&2
    return 1
  fi
  security list-keychains -d user -s "$kc" "${QV_KC_SAVED[@]}"
}

qv_keychains_restore() {
  local text now=() i
  if [ "${#QV_KC_SAVED[@]}" -eq 0 ]; then
    echo "keychain-list: ERROR: no saved list. The list was not restored." >&2
    return 1
  fi
  security list-keychains -d user -s "${QV_KC_SAVED[@]}" || true
  text="$(security list-keychains -d user 2>&1)" || true
  if _qv_kc_fill now "$text" && [ "${#now[@]}" -eq "${#QV_KC_SAVED[@]}" ]; then
    i=0
    while [ "$i" -lt "${#now[@]}" ]; do
      if [ "${now[$i]}" != "${QV_KC_SAVED[$i]}" ]; then
        break
      fi
      i=$((i + 1))
    done
    if [ "$i" -eq "${#now[@]}" ]; then
      return 0
    fi
  fi
  {
    echo "keychain-list: ERROR: the keychain list did NOT restore. Fix it by hand:"
    echo "  security list-keychains -d user -s <paths>"
    echo "  saved list:"
    for i in "${QV_KC_SAVED[@]}"; do echo "    [$i]"; done
    echo "  current list (raw text):"
    printf '%s\n' "$text" | sed 's/^/    /'
  } >&2
  return 1
}
