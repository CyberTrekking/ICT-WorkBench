# M3 多格式文档夹具（D-626 / M3 第 2 项）

固定、中性、无品牌/型号/客户信息的文档夹具，用于回归 `parse_doc_table` 的真实入口：
`AnyDoc → doc::markdown_tables → doc::tables_to_demand → --demand-out`。

统一表格内容（7 种表格格式完全一致；`sample.ppt` 因 AnyDoc 无表格模型不适用）：

| 序号 | 设备名称 | 项目特征 | 单位 | 数量 |
|---|---|---|---|---|
| 1 | 接入交换机 | 24个千兆电口，4个千兆光口 | 台 | 2 |

期望：`parse_doc_table` 退出码 0；型号 `接入交换机`、数量 `2`、归槽 `copper_ports=24` /
`fiber_ports=4`；需求 JSON 一层 `class=switch`、硬约束至少 24 铜口 + 4 光口；不得走 OCR /
云端兜底。`sample.ppt` 例外：AnyDoc 0.2.5 无 ppt 表格模型，期望为解析成功后 C 档拒答
（exit 1、0 张表、`E_NO_HEAD_TABLE`）。门禁脚本：`scripts/check_doc_formats.py`（接 `ci_local`）。

## 已覆盖格式（可稳定生成）

| 文件 | 生成方式 |
|---|---|
| `sample.docx` | 最小 OOXML（`word/document.xml` 带 `w:tbl`），Python 标准库 zipfile 写出 |
| `sample.pptx` | 最小 OOXML（`ppt/slides/slide1.xml` 带 `a:tbl`），Python 标准库 zipfile 写出 |
| `sample.xlsx` | openpyxl 3.1.5 写单 sheet `清单` |
| `sample.csv` | UTF-8 文本，含表头与一行带引号的项目特征 |
| `sample.pdf` | macOS CoreGraphics/CoreText 画的 1 页文本 PDF（带表格网格线，文字可提取，不是扫描件） |
| `sample.doc` / `sample.xls` / `sample.ppt` | `python3 scripts/make_doc_formats.py` 纯标准库生成（见下节） |

## 旧二进制格式（doc / ppt / xls，纯标准库脚本生成）

本机没有 LibreOffice / soffice / pandoc，也没有旧格式导出库；`scripts/make_doc_formats.py` 用
Python 标准库直接写出合法 OLE2 Compound File（512B 扇区 + 64B 迷你扇区）与最小格式流，
不依赖外部工具、不新增依赖，重复运行字节一致（sha256 稳定）：

| 文件 | 生成内容 | 回归预期 |
|---|---|---|
| `sample.doc` | FIB + `0Table` PAPX FKP（GBK 压缩文本 + `sprmPFInTable`/`sprmPFTtp`/`sprmTDefTable` 5 列 2 行表格） | 与 docx/xlsx 等一致：1 表 2 行、接入交换机 2 台、24 电口 + 4 光口、1 层需求 |
| `sample.xls` | BIFF8 `Workbook` 流（BOF/CODEPAGE/XF/BOUNDSHEET + 一页 `LABEL` 单元格 5 列 2 行） | 同上 |
| `sample.ppt` | `Current User` + `PowerPoint Document`（UserEditAtom/PersistDirectoryAtom/DocumentContainer/SlideContainer + 文本 shape） | AnyDoc 0.2.5 ppt 前端只抽文本段落、**没有表格模型**，不能重建单元格结构；必须解析成功并如实走 C 档 `E_NO_HEAD_TABLE`（exit 1、0 张表），不伪造表格 |

可证伪边界：若 AnyDoc 版本升级后 `.ppt` 前端支持表格块，`sample.ppt` 的 C 档预期会在
`check_doc_formats.py` 变红，届时需按新能力更新夹具与预期；当前 0.2.5 源码 `src/formats/ppt/mod.rs`
仅处理 `TextHeaderAtom`/`TextCharsAtom` 文本记录，无 `Block::Table` 输出。
