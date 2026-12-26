#!/bin/bash
# packaging/AppIcon.svg からアプリのアイコン (packaging/AppIcon.icns) を作る。
# 使い方: scripts/make-icon.sh   (resvg が要る: brew install resvg)
set -euo pipefail
cd "$(dirname "$0")/.."

SRC=packaging/AppIcon.svg
SET=$(mktemp -d)/AppIcon.iconset
mkdir -p "$SET"
for s in 16 32 128 256 512; do
  resvg -w "$s" -h "$s" "$SRC" "$SET/icon_${s}x${s}.png"
  resvg -w $((s * 2)) -h $((s * 2)) "$SRC" "$SET/icon_${s}x${s}@2x.png"
done
iconutil -c icns "$SET" -o packaging/AppIcon.icns
rm -rf "$(dirname "$SET")"
echo "作成: packaging/AppIcon.icns"
