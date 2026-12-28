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

# .icns + Assets.car：用 Xcode actool 编译 .icon，保留 Default/Dark/Tinted 外观变体；
# macOS 26+ 通过 Info.plist 的 CFBundleIconName=AppIcon 读取 Assets.car 切换深色/着色图标。
CAR_OUT="$TMP/actool"; mkdir -p "$CAR_OUT"
xcrun actool --compile "$CAR_OUT" --platform macosx --minimum-deployment-target 26.0 \
  --app-icon AppIcon --output-partial-info-plist "$CAR_OUT/partial.plist" "$ICON" >/dev/null
cp "$CAR_OUT/AppIcon.icns" "$ICON_DIR/AppIcon.icns"
cp "$CAR_OUT/Assets.car" "$ICON_DIR/Assets.car"

# 同步 Tauri 打包图标
T="$ROOT/ui-tauri/src-tauri/icons"
mkdir -p "$T"
cp "$OUT/icon_32.png"  "$T/32x32.png"
cp "$OUT/icon_128.png" "$T/128x128.png"
cp "$OUT/icon_256.png" "$T/128x128@2x.png"
cp "$OUT/icon_1024.png" "$T/icon.png"
cp "$ICON_DIR/AppIcon.icns" "$T/icon.icns"
cp "$ICON_DIR/Assets.car" "$T/Assets.car"

echo "rendered icon: $(ls "$OUT" | tr '\n' ' ')"
