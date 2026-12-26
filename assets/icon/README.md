# 应用图标

- 主形象：3D 软陶质感猫头鹰站在深靛蓝 4 口网络交换机上；身体 3/4 微侧、头扭回正视，头部明显放大，双爪搭在正面 RJ45 网口簧片区域。
- 唯一源稿：`icon-source.png`（1536×1536，透明底，边缘已去白边）。`AppIcon.icon/` 是合法的 Apple Icon Composer 工程，资源在 `Assets/owl.png`，`icon.json` 使用官方分层 schema（`fill.linear-gradient` + `groups[].layers[]` + `supported-platforms`）。
- 重新导出（需要 macOS + Xcode 自带 Icon Composer，`ictool` 在 `/Applications/Xcode.app/Contents/Applications/Icon Composer.app/Contents/Executables/ictool`）：仓库根执行 `bash assets/icon/render.sh`。脚本用官方 `ictool` 导出七个尺寸 PNG（浅色 Default）和 1024 深色/着色预览，再生成 `AppIcon.icns` 并同步 `ui-tauri/src-tauri/icons/`。
- 配色白名单与竞品避让色：`contracts/icon-palette.yaml`；门禁：`python3 scripts/check_icon.py --static`。
- 说明：`png/icon_1024_dark.png` 与 `png/icon_1024_tinted.png` 只是 Icon Composer 的 Dark / TintedLight 外观预览；应用打包仍使用 Default 导出的 `.icns` 与 PNG。
