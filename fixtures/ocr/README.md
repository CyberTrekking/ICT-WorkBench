# OCR 扫描件夹具（D-764 / D-765）

中性、无品牌、无型号、无客户信息的自造图片/PDF 夹具：

| 文件 | 内容 | 用途 |
|---|---|---|
| `scan-sample.png` | 1000×260 PNG，白底黑字：「设备清单 (图片样例) / 交换机 2 台 / 24 个千兆电口」 | 本机 Tesseract 图片路径（D-764）回归 |
| `scan-sample.pdf` | 由 `scan-sample.png` 用 macOS CoreGraphics 画成的 1 页**纯图片 PDF**（无文本层、非扫描仪生成） | 扫描 PDF 命中 AnyDoc `NeedsOcr` → hayro 纯 Rust 逐页栅格化 → 本机 Tesseract（D-765）回归 |
| `scan-sample-2p.pdf` | 同一张图片画成的 2 页**纯图片 PDF**（无文本层、无品牌型号） | 多页扫描 PDF 逐页栅格化 + 逐页 OCR + 整份 C 档（D-765）回归 |

`scan-sample.pdf` / `scan-sample-2p.pdf` 走真实入口 `parse_doc_table` 的预期：退出码 1、stdout 带「扫描 PDF 逐页栅格化（hayro，纯 Rust）」+ OCR 原文（2 页夹具每页原文都出现）、notes 带「逐页栅格化（N 页）」「未重建单元格」与 `E_NO_HEAD_TABLE`；`--json` 的 `models=[]`、`--demand-out` 的 `lines=[]`（整份 C 档、不自动建层、不出价）。缺本地 Tesseract 或识别失败时退出码 2 并明确报错，不会改用云端 OCR。
