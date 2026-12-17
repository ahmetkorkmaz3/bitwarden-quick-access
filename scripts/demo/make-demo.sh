#!/usr/bin/env bash
# Makes the usage video from the snapshot tests. The snapshots use fake data only.
# Usage: scripts/demo/make-demo.sh
# Needs: Xcode 27, ffmpeg. Writes docs/media/quickvault-demo.mp4 and .gif.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
shots="$root/build/screenshots"
work="$root/build/demo"
rm -rf "$shots" "$work"
mkdir -p "$shots" "$work"

(cd "$root/app" && TEST_RUNNER_QV_SNAPSHOT_DIR="$shots" xcodebuild -project QuickVault.xcodeproj \
  -scheme QuickVault -destination 'platform=macOS' test -only-testing:QuickVaultTests/SnapshotTests >/dev/null)

swift "$root/scripts/demo/render.swift" "$shots" "$work/frames"

durs=(3.0 3.5 4.0 4.5 4.5 3.5 3.5 4.0 3.5 3.5 4.5)
fade=0.5
inputs=()
for i in "${!durs[@]}"; do
  inputs+=(-loop 1 -framerate 30 -t "${durs[$i]}" -i "$(printf '%s/frames/scene-%02d.png' "$work" "$i")")
done
filter=""
prev="0:v"
offset=0
for ((i = 1; i < ${#durs[@]}; i++)); do
  offset="$(echo "$offset + ${durs[$((i - 1))]} - $fade" | bc)"
  filter+="[$prev][$i:v]xfade=transition=fade:duration=$fade:offset=$offset[v$i];"
  prev="v$i"
done
filter+="[$prev]format=yuv420p[out]"

mkdir -p "$root/docs/media"
ffmpeg -y -hide_banner -loglevel error "${inputs[@]}" -filter_complex "$filter" -map '[out]' \
  -c:v libx264 -crf 20 -preset slow -movflags +faststart "$root/docs/media/quickvault-demo.mp4"
ffmpeg -y -hide_banner -loglevel error -i "$root/docs/media/quickvault-demo.mp4" \
  -vf "fps=10,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=128[p];[b][p]paletteuse" \
  "$root/docs/media/quickvault-demo.gif"
echo "Wrote docs/media/quickvault-demo.mp4 and docs/media/quickvault-demo.gif"
