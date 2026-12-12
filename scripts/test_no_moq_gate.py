#!/usr/bin/env python3
"""`check_no_moq_gate.py` 的回归用例（round 230 / 232 审查要求把攻击面钉住）。

每个用例造一个最小仓库影子（scripts/ + core/ingest/src/lib.rs + 需要的 config/），
跑闸看退出码。用完当场删，不留 /tmp。

跑法：`python3 scripts/test_no_moq_gate.py`
"""
from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GATE = ROOT / "scripts" / "check_no_moq_gate.py"
LIB = ROOT / "core" / "ingest" / "src" / "lib.rs"

MOQ = "最小提货量 4 台"


def run_case(name: str, *, lib_text: str | None, config: str | None, files: dict[str, str], want: int,
             config_dir: bool = False) -> list[str]:
    """lib_text=None 表示不放 lib.rs；files 为「相对路径 → 内容」。"""
    tmp = Path(tempfile.mkdtemp(prefix="moq-gate-"))
    try:
        (tmp / "scripts").mkdir()
        shutil.copy(GATE, tmp / "scripts" / GATE.name)
        if lib_text is not None:
            (tmp / "core" / "ingest" / "src").mkdir(parents=True)
            (tmp / "core" / "ingest" / "src" / "lib.rs").write_text(lib_text, encoding="utf-8")
        if config is not None:
            (tmp / "config").mkdir()
            (tmp / "config" / "quote-aliases.json").write_text(config, encoding="utf-8")
        if config_dir:
            (tmp / "config").mkdir()
            (tmp / "config" / "quote-aliases.json").mkdir()
        for rel, body in files.items():
            p = tmp / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(body, encoding="utf-8")
        r = subprocess.run([sys.executable, str(tmp / "scripts" / GATE.name)], capture_output=True, text=True)
        out = r.stdout + r.stderr
        problems = []
        if r.returncode != want:
            problems.append(f"退出码 {r.returncode}，期望 {want}｜{out.strip().splitlines()[-1][:140]}")
        return [f"{name}: {p}" for p in problems] or [f"{name}: OK"]
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def main() -> int:
    base = LIB.read_text(encoding="utf-8")
    out: list[str] = []

    out += run_case("干净副本", lib_text=base, config=None, files={}, want=0)
    out += run_case("根 fixtures 的 .rs 豁免", lib_text=base, config=None,
                    files={"fixtures/x.rs": f'fn t() {{ let s = "{MOQ}"; }}\n'}, want=0)
    out += run_case("根 fixtures 的 html 照拦", lib_text=base, config=None,
                    files={"fixtures/page.html": f"<p>{MOQ}</p>\n"}, want=1)
    out += run_case("合法配置（单列）", lib_text=base, config='{"aliases":{"m":"产品型号"}}', files={}, want=0)
    out += run_case("少一个臂", lib_text=base.replace(
        '            SemanticColumn::ChannelPrice => &["核心分销渠道参考价", "channel_price"],\n', ""),
        config=None, files={}, want=1)
    out += run_case("一个臂改成常量", lib_text=base.replace(
        'SemanticColumn::Category => &["类别", "category"],', "SemanticColumn::Category => CATEGORY_ALIASES,"),
        config=None, files={}, want=1)
    out += run_case("注释里塞被禁文案", lib_text=base.replace(
        'SemanticColumn::Category => &["类别", "category"],',
        'SemanticColumn::Category => &["类别", "category", /* 代理商口径 "最小提货量 4 台" */],'),
        config='{"aliases":{"note":"最小提货量 4 台"}}', files={}, want=1)
    out += run_case("嵌套注释里塞被禁文案", lib_text=base.replace(
        'SemanticColumn::Category => &["类别", "category"],',
        'SemanticColumn::Category => &["类别", "category", /* /* 内层 */ "最小提货量 4 台" */],'),
        config='{"aliases":{"note":"最小提货量 4 台"}}', files={}, want=1)
    out += run_case("字符串含 //（不许被当注释吃掉）", lib_text=base.replace(
        '"产品型号", "model"', '"产品型号", "http://example/x"'),
        config='{"aliases":{"u":"http://example/x"}}', files={}, want=0)
    out += run_case("字符串含 /* */（不许被当注释剥掉）", lib_text=base.replace(
        '"产品型号", "model"', '"产品型号", "x/*y*/z"'),
        config='{"aliases":{"u":"x/*y*/z"}}', files={}, want=0)
    out += run_case("原始串 r#\"…#\"#", lib_text=base.replace(
        '"产品型号", "model"', 'r#"产品型号"#, "model"'),
        config='{"aliases":{"m":"产品型号"}}', files={}, want=0)
    out += run_case("lib.rs 里写客户成品句", lib_text=base + '\npub fn customer_note() -> &\'static str { "最小提货量 4 台起订" }\n',
        config=None, files={}, want=1)
    out += run_case("`& [` 中间多空格", lib_text=base.replace(
        'SemanticColumn::Category => &["类别", "category"],',
        'SemanticColumn::Category => & ["类别", "category"],'),
        config=None, files={}, want=0)
    out += run_case("字符字面量不把字符串错位", lib_text=base.replace(
        'SemanticColumn::Series => &["产品系列", "series"],',
        'SemanticColumn::Series => &[\'"\', "产品系列", "series"],'),
        config='{"aliases":{"s":"产品系列"}}', files={}, want=0)
    out += run_case("version 里塞被禁文案", lib_text=base,
        config='{"aliases":{},"version":"最小提货量 4 台起订"}', files={}, want=1)
    out += run_case("scripts 里的生成器带文案", lib_text=base, config=None,
        files={"scripts/gen_result_copy.py": f'print("结果页提示：{MOQ}起订")\n'}, want=1)
    out += run_case("scripts/xlsx_to_csv.py 豁免可达", lib_text=base, config=None,
        files={"scripts/xlsx_to_csv.py": f'print("{MOQ}")\n'}, want=0)
    out += run_case("注释洗白客户成品句", lib_text=base + '\npub fn customer_note() -> &\'static str { "最小提货量 4 台起订" } // min_order_qty\n',
        config=None, files={}, want=1)
    out += run_case("`let reason:` 绑定洗白", lib_text=base + '\nfn f() { let reason: &str = "最小提货量 4 台起订"; }\n',
        config=None, files={}, want=1)
    out += run_case("测试里一句 \"{\" 后追加客户句", lib_text=base + '\n#[cfg(test)]\nmod extra {\n    #[test]\n    fn t() {\n        let open = "{";\n        assert!(!open.is_empty());\n    }\n}\n\npub fn customer_note() -> &\'static str { "最小提货量 4 台起订" }\n',
        config=None, files={}, want=1)
    # round 386：`find_matching_brace` 的区段列表原来按 (kind,start) 排序，字符串/注释
    # 分区后起点不单调导致乱跳；实测后果是「测试模块里的 JSON 字符串」会让模块末尾 `}`
    # 被跳过、整份文件被当成未闭合测试模块，文件尾的禁用文案全部漏检。这里把形状钉住。
    out += run_case("测试里含带转义引号的 JSON 后再追加客户句（区段排序回归）",
        lib_text=base + '\n#[cfg(test)]\nmod extra2 {\n    #[test]\n    fn t() { let s = "{\\"a\\":1}"; assert!(!s.is_empty()); }\n}\n\npub fn customer_note2() -> &\'static str { "最小提货量 4 台起订" }\n',
        config=None, files={}, want=1)
    out += run_case("多行 reason: format!（合法，别误红）", lib_text=base + '\nfn e() { let x = IngestError::BadField { line: 1, column: "c", value: "v", reason: format!(\n        "最小提货量必须 ≥ 1"\n    ) }; }\n',
        config=None, files={}, want=0)
    # round 238：config 只走结构校验（合法列名要能过、随手字符串要红、version 要管类型）
    out += run_case("config 登记合法列名（不许误红）", lib_text=base,
        config='{"aliases":{"m":"最小提货量"}}', files={}, want=0)
    out += run_case("config 值不是列名", lib_text=base,
        config='{"aliases":{"u":"随便什么"}}', files={}, want=1)
    out += run_case("config version 不是数字", lib_text=base,
        config='{"aliases":{},"version":"abc"}', files={}, want=1)
    out += run_case("config 值不是字符串", lib_text=base,
        config='{"aliases":{"x":{"a":1}}}', files={}, want=1)
    out += run_case("config 塞 result_copy（round 224 那扇门）", lib_text=base,
        config='{"aliases":{},"result_copy":"最少 4 台起"}', files={}, want=1)
    # round 240：键名正则 + 路径是目录
    out += run_case("config 键名夹带被禁文案", lib_text=base,
        config='{"aliases":{"最小提货量 4 台起订":"产品型号"}}', files={}, want=1)
    out += run_case("config 路径是目录", lib_text=base,
        config=None, files={}, want=1, config_dir=True)
    # round 241：键名正则原来太紧，驼峰与带点的正当键会被误红
    out += run_case("config 键名驼峰不误红", lib_text=base,
        config='{"aliases":{"userPrice":"用户参考价"}}', files={}, want=0)
    out += run_case("config 键名带点不误红", lib_text=base,
        config='{"aliases":{"price.cost":"工程商参考价"}}', files={}, want=0)
    out += run_case("块注释里的口径说明（合法，别误红）", lib_text=base + '\n/* 口径：最小提货量只对代理商，不针对客户 */\n',
        config=None, files={}, want=0)
    out += run_case("或模式合并两臂", lib_text=base.replace(
        '            SemanticColumn::Model => &["产品型号", "model"],\n'
        '            SemanticColumn::Series => &["产品系列", "series"],\n',
        '            SemanticColumn::Model | SemanticColumn::Series => &["产品型号", "model", "产品系列", "series"],\n'),
        config=None, files={}, want=1)
    out += run_case("重复臂（Category 顶成 Model）", lib_text=base.replace(
        'SemanticColumn::Category => &["类别", "category"],', 'SemanticColumn::Model => &["类别", "category"],'),
        config=None, files={}, want=1)
    out += run_case("lib.rs 放回新列后配置合法", lib_text=base.replace(
        'SemanticColumn::Category => &["类别", "category"],',
        'SemanticColumn::Category => &["类别", "category", "物料编码"],'),
        config='{"aliases":{"mat":"物料编码"}}', files={}, want=0)

    # 缺 lib.rs：非 0 退出，且要一行 SystemExit 文案，不许 traceback
    tmp = Path(tempfile.mkdtemp(prefix="moq-gate-"))
    try:
        (tmp / "scripts").mkdir()
        shutil.copy(GATE, tmp / "scripts" / GATE.name)
        r = subprocess.run([sys.executable, str(tmp / "scripts" / GATE.name)], capture_output=True, text=True)
        blob = r.stdout + r.stderr
        ok = r.returncode != 0 and "找不到" in blob and "Traceback" not in blob
        out.append("缺 lib.rs 文案可读: " + ("OK" if ok else "FAIL｜" + blob.strip().splitlines()[-1][:140]))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    bad = [o for o in out if not o.endswith("OK")]
    for line in out:
        print(line)
    print(f"\n{len(out) - len(bad)}/{len(out)} 通过")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
