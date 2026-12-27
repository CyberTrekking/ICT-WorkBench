# 应用图标

- 主形象：临摹自用户提供线稿的双翼猫头鹰 + 双 RJ45 端口交换机；Wi-Fi 喙、代码符号 `</>`、指示灯均保留，线条为平滑的贝塞尔矢量轮廓。
- 配色：形象主体内保留品牌蓝渐变（`#0055CD → #0047B0`）；线稿为透明镂空，透出底色（浅色外观为白底白线，深色外观为深底深线）；主体外背景采用 `#FFFFFF` 填充并由 Icon Composer 自动适配深色。
- 唯一矢量源稿：`icon-source.svg`（1024×1024，白底 + 蓝色主体 + 透明镂空线稿，方形不预切圆角）；前景层为 `AppIcon.icon/Assets/owl.svg`（蓝色主体剪影，线稿通过 SVG mask 镂空透明），Icon Composer 背景填充为白色。
- `AppIcon.icon/` 是合法的 Apple Icon Composer 工程，`icon.json` 使用官方分层 schema（`fill.linear-gradient` + `groups[].layers[]` + `supported-platforms`），系统负责应用 macOS 圆角与玻璃质感。
- 重新导出（需要 macOS + Xcode 自带 Icon Composer，`ictool` 在 `/Applications/Xcode.app/Contents/Applications/Icon Composer.app/Contents/Executables/ictool`）：仓库根执行 `bash assets/icon/render.sh`。脚本用官方 `ictool` 导出七个尺寸 PNG（浅色 Default）和 1024 深色/着色预览，再生成 `AppIcon.icns` 并同步 `ui-tauri/src-tauri/icons/`。
- `png/` 里的 `icon_1024_dark.png` 与 `icon_1024_tinted.png` 只是 Icon Composer 的 Dark / TintedLight 外观预览；应用打包仍使用 Default 导出的 `.icns` 与 PNG。
- 配色白名单与对比度：`contracts/icon-palette.yaml`；门禁：`python3 scripts/check_icon.py --static`。
