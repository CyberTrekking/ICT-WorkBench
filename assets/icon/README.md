# 应用图标（M5）

- 唯一真源：`icon-source.svg`（三节点拓扑三角 + 一个点亮节点，无文字、无具体设备、无云/信号波）。
- 重新导出：仓库根执行 `swift assets/icon/render.swift`，生成 `png/icon_{16,32,64,128,256,512,1024}.png`、深色/单色变体与 `AppIcon.icon/Assets/`。
- 配色白名单与避让色：`contracts/icon-palette.yaml`；门禁：`python3 scripts/check_icon.py --static`。
- A 版：`AppIcon.icon/`（背景不透明、Default/Dark/Mono 三外观）；B 版：静态 `.icns` + PNG，不宣称原生 Liquid Glass 材质。
- 说明：`AppIcon.icon/` 当前为最小工程结构（本机无 Icon Composer 图形工具），正式上架前可在 Icon Composer 打开核对分层外观。
