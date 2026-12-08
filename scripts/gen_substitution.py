#!/usr/bin/env python3
"""把「待填-角色口径与等价候选」里的等价判读搬成替代表初稿。

输入：.local/待填-角色口径与等价候选-2026-12-07.xlsx 的「② 等价候选」
输出：.local/substitution-rows.csv（不入库，含真实型号，R-18）

口径（照抄原表，不另立规矩）：
  - 「可算等价=是」→ relation=equivalent / scope=auto / confidence 0.9
  - 「可算等价=否」→ 不写自动替换，只写 scope=ask（提示可替代，人来定）/ 0.6
  - 方向固定为「引擎当时选的 → 人工期望的」：这条表的语义就是"下次该选人工那个"。
    不写反向，否则 A↔B 来回跳，谁也不会赢。
"""
import csv
import openpyxl

SRC = ".local/待填-角色口径与等价候选-2026-12-07.xlsx"
OUT = ".local/substitution-rows.csv"
SHEET = "② 等价候选"

def main():
    wb = openpyxl.load_workbook(SRC, data_only=True)
    ws = wb[SHEET]
    rows = list(ws.iter_rows(min_row=2, values_only=True))
    out = []
    for r in rows:
        if not r[0]:
            continue
        want = (r[3] or "").strip()      # 人工期望型号
        got = (r[4] or "").strip()       # 引擎实际选
        if not want or not got or want == got:
            continue
        same = (r[8] or "").strip() == "是"
        diff = (r[6] or "").strip().replace("\n", " ")
        cost = (r[7] or "").strip()
        note = diff + (f"；成本 {cost}" if cost else "")
        out.append({
            "from_model": got,
            "to_model": want,
            "relation": "equivalent",
            "scope": "auto" if same else "ask",
            "note": note,
            "confidence": "0.9" if same else "0.6",
            "source": f"人工核对-等价候选-{r[1]}",
            "reviewed": "1",
        })
    with open(OUT, "w", newline="", encoding="utf-8") as f:
        w = csv.DictWriter(f, fieldnames=list(out[0].keys()))
        w.writeheader()
        w.writerows(out)
    auto = sum(1 for x in out if x["scope"] == "auto")
    print(f"写出 {OUT}：{len(out)} 条（直接替换 {auto} / 只提示 {len(out)-auto}）")

if __name__ == "__main__":
    main()
