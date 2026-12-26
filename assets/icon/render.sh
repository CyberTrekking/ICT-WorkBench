#!/bin/bash
# 用 Apple Icon Composer 的官方命令行 ictool 导出全部图标资产。
# 依赖：macOS + Xcode 自带 Icon Composer（ictool）、iconutil、swift、sips。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
ICON_DIR="$ROOT/assets/icon"
ICON="$ICON_DIR/AppIcon.icon"
OUT="$ICON_DIR/png"
ICTOOL="${ICTOOL:-/Applications/Xcode.app/Contents/Applications/Icon Composer.app/Contents/Executables/ictool}"
[ -x "$ICTOOL" ] || { echo "找不到 ictool: $ICTOOL" >&2; exit 1; }

rm -rf "$OUT"; mkdir -p "$OUT"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

export_one() {
  local rendition="$1" size="$2" dest="$3"
  "$ICTOOL" "$ICON" --export-image --output-file "$TMP/raw.png" \
    --platform macOS --rendition "$rendition" --width "$size" --height "$size" --scale 1 >/dev/null
  swift "$ICON_DIR/to-8bit.swift" "$TMP/raw.png" "$dest"
}

for s in 16 32 64 128 256 512 1024; do
  export_one Default "$s" "$OUT/icon_${s}.png"
done
export_one Dark 1024 "$OUT/icon_1024_dark.png"
export_one TintedLight 1024 "$OUT/icon_1024_tinted.png"

# .icns：iconutil 需要标准 iconset 命名
ICONSET="$TMP/AppIcon.iconset"; mkdir -p "$ICONSET"
cp "$OUT/icon_16.png"   "$ICONSET/icon_16x16.png"
cp "$OUT/icon_32.png"   "$ICONSET/icon_16x16@2x.png"
cp "$OUT/icon_32.png"   "$ICONSET/icon_32x32.png"
cp "$OUT/icon_64.png"   "$ICONSET/icon_32x32@2x.png"
cp "$OUT/icon_128.png"  "$ICONSET/icon_128x128.png"
cp "$OUT/icon_256.png"  "$ICONSET/icon_128x128@2x.png"
cp "$OUT/icon_256.png"  "$ICONSET/icon_256x256.png"
cp "$OUT/icon_512.png"  "$ICONSET/icon_256x256@2x.png"
cp "$OUT/icon_512.png"  "$ICONSET/icon_512x512.png"
cp "$OUT/icon_1024.png" "$ICONSET/icon_512x512@2x.png"
iconutil -c icns "$ICONSET" -o "$ICON_DIR/AppIcon.icns"

# 同步 Tauri 打包图标
T="$ROOT/ui-tauri/src-tauri/icons"
mkdir -p "$T"
cp "$OUT/icon_32.png"  "$T/32x32.png"
cp "$OUT/icon_128.png" "$T/128x128.png"
cp "$OUT/icon_256.png" "$T/128x128@2x.png"
cp "$OUT/icon_1024.png" "$T/icon.png"
cp "$ICON_DIR/AppIcon.icns" "$T/icon.icns"

echo "rendered icon: $(ls "$OUT" | tr '\n' ' ')"
