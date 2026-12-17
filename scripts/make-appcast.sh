#!/usr/bin/env bash
# Prints a Sparkle appcast with one item on stdout.
# Usage: scripts/make-appcast.sh VERSION BUILD URL LENGTH ED_SIGNATURE > appcast.xml
set -euo pipefail

usage() {
  echo "Usage: make-appcast.sh VERSION BUILD URL LENGTH ED_SIGNATURE" >&2
  exit 1
}

[ "$#" -eq 5 ] || usage
VERSION="$1"; BUILD="$2"; URL="$3"; LENGTH="$4"; SIG="$5"
[[ "$BUILD" =~ ^[0-9]+$ ]] || usage
[[ "$LENGTH" =~ ^[0-9]+$ ]] || usage

# Escape the five XML special characters. "&" must go first.
esc() {
  local s="$1"
  s="${s//&/&amp;}"
  s="${s//</&lt;}"
  s="${s//>/&gt;}"
  s="${s//\"/&quot;}"
  s="${s//\'/&apos;}"
  printf '%s' "$s"
}

PUB_DATE="$(LC_ALL=C date -u "+%a, %d %b %Y %H:%M:%S +0000")"

cat <<XML
<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>QuickVault</title>
    <item>
      <title>Version $(esc "$VERSION")</title>
      <pubDate>$PUB_DATE</pubDate>
      <sparkle:version>$(esc "$BUILD")</sparkle:version>
      <sparkle:shortVersionString>$(esc "$VERSION")</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>14.0</sparkle:minimumSystemVersion>
      <enclosure url="$(esc "$URL")" length="$(esc "$LENGTH")" type="application/octet-stream" sparkle:edSignature="$(esc "$SIG")"/>
    </item>
  </channel>
</rss>
XML
