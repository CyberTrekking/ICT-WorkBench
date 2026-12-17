# M3 多格式文档夹具（D-626 / M3 第 2 项）

固定、中性、无品牌/型号/客户信息的文档夹具，用于回归 `parse_doc_table` 的真实入口：
`AnyDoc → doc::markdown_tables → doc::tables_to_demand → --demand-out`。

统一表格内容（5 个格式完全一致）：

| 序号 | 设备名称 | 项目特征 | 单位 | 数量 |
|---|---|---|---|---|
| 1 | 接入交换机 | 24个千兆电口，4个千兆光口 | 台 | 2 |

期望：`parse_doc_table` 退出码 0；型号 `接入交换机`、数量 `2`、归槽 `copper_ports=24` /
`fiber_ports=4`；需求 JSON 一层 `class=switch`、硬约束至少 24 铜口 + 4 光口；不得走 OCR /
云端兜底。门禁脚本：`scripts/check_doc_formats.py`（接 `ci_local`）。

## 已覆盖格式（可稳定生成）

| 文件 | 生成方式 |
|---|---|
| `sample.docx` | 最小 OOXML（`word/document.xml` 带 `w:tbl`），Python 标准库 zipfile 写出 |
| `sample.pptx` | 最小 OOXML（`ppt/slides/slide1.xml` 带 `a:tbl`），Python 标准库 zipfile 写出 |
| `sample.xlsx` | openpyxl 3.1.5 写单 sheet `清单` |
| `sample.csv` | UTF-8 文本，含表头与一行带引号的项目特征 |
| `sample.pdf` | macOS CoreGraphics/CoreText 画的 1 页文本 PDF（带表格网格线，文字可提取，不是扫描件） |

## 本轮未硬凑的旧二进制格式

`doc` / `ppt` / `xls`（Office 97-2003 OLE 二进制）本机没有 LibreOffice / soffice / pandoc，也没有
可用的旧格式导出库：macOS `textutil -convert doc` 产出的 `.doc` 经 AnyDoc 实测拒收
（`Malformed MiniFAT`）；Numbers / Keynote 的脚本导出只支持现代 OOXML，不支持 `.xls` / `.ppt`。
按「不可用/生成不了的说明原因，不硬凑」本轮不放入伪造扩展名或手工拼的残缺 OLE 文件；
后续若要补齐，需用户拍板引入转换工具或由真实脱敏 Office 文件补入。
