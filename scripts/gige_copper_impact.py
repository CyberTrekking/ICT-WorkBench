#!/usr/bin/env python3
# round 346：只读影响清单——如果把「千兆电口」需求改判到 copper_gige_ports，
# 现有语料里哪些单会换机、差多少钱。
#
# 不碰引擎：原样跑一次，再把 copper_ports 硬约束就地换成 copper_gige_ports 跑一次，比结果。
# 用法：scripts/gige_copper_impact.py [--limit N] <demand.json ...>
#   省略文件列表时扫 临时/probes/*.json 与 .local/demands/*.json
import glob, json, os, re, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(ROOT, "target/debug/plan_network")
DB = os.path.join(ROOT, ".local/ictwb.db")
CLS = os.path.join(ROOT, ".local/device-class.tsv")

TIER_RE = re.compile(r"^--- (.+?)档 ---$")
TOTAL_RE = re.compile(r"合计单价 ([0-9.]+) / 合计成本 ([0-9.]+)")
ROW_RE = re.compile(r"^  (.+?),([^,]*),(\d+),([0-9.]+),([0-9.]+),([0-9.]+),([0-9.]+),(.+)$")


def run(demand_path):
    out = subprocess.run(
        [BIN, "--demand", demand_path, "--db", DB, "--class-file", CLS],
        capture_output=True, text=True,
    ).stdout
    tiers, cur = {}, None
    for line in out.splitlines():
        m = TIER_RE.match(line.strip())
        if m:
            cur = m.group(1)
            tiers.setdefault(cur, {"total": None, "rows": []})
            continue
        if cur is None:
            continue
        t = TOTAL_RE.search(line)
        if t:
            tiers[cur]["total"] = float(t.group(2))
            continue
        r = ROW_RE.match(line)
        if r:
            tiers[cur]["rows"].append((r.group(1), r.group(2), int(r.group(3))))
    return tiers


def gigify(obj):
    """返回改过的行标签列表；就地改 hard 里的 copper_ports → copper_gige_ports。"""
    hit = []
    for ln in obj.get("lines", []):
        changed = False
        for h in ln.get("hard", []):
            if h.get("slot") == "copper_ports":
                h["slot"] = "copper_gige_ports"
                changed = True
        if changed:
            hit.append(ln.get("label", "?"))
    return hit


def preflight():
    """跑之前先确认三件必需文件都在。

    为什么：脚本靠「两次跑出来的合计成本不同」判影响。若 db / 分类表 / 可执行文件缺失，
    `plan_network` 起不来、输出为空，两次都是「解析出 0 个档位」，脚本会静默打印
    「affected_rows=0」并 rc=0——在 worktree 里复核的人会拿到一份「一条都不受影响」的假清单
    （review 346 P3-346-1 实测：scanned=0 affected_rows=0、退出码 0）。
    """
    missing = [p for p in (BIN, DB, CLS) if not os.path.exists(p)]
    if missing:
        print(f"PREFLIGHT_FAIL：缺 {missing}", file=sys.stderr)
        print("  在 worktree 里复跑必须整份复制 .local 顶层："
              "find .local -maxdepth 1 -type f -exec cp -p {} <worktree>/.local/ \\;",
              file=sys.stderr)
        return False
    return True


def main():
    if not preflight():
        return 2
    args = sys.argv[1:]
    limit = None
    if args[:1] == ["--limit"]:
        limit = int(args[1]); args = args[2:]
    files = args or sorted(glob.glob(os.path.join(ROOT, "临时/probes/*.json"))) + sorted(
        glob.glob(os.path.join(ROOT, ".local/demands/*.json")))
    rows, scanned, affected, parse_fail = [], 0, 0, 0
    for f in files:
        if not f.endswith(".json"):
            continue
        try:
            obj = json.load(open(f, encoding="utf-8"))
        except Exception:
            continue
        if not any(h.get("slot") == "copper_ports" for ln in obj.get("lines", []) for h in ln.get("hard", [])):
            continue
        if limit and scanned >= limit:
            break
        scanned += 1
        cur = run(f)
        if not cur:
            # 「一个档位都解析不出来」= 这台机器没跑出方案，不是「金额没变」。必须报错，
            # 不能算进「零影响」（review 346 P3-346-1 的根因）。
            parse_fail += 1
            rows.append((os.path.basename(f)[:-5], "", "", None, None, None, "", "",
                         "跑不出方案（0 个档位）"))
            continue
        var_obj = json.loads(json.dumps(obj))
        labels = gigify(var_obj)
        tmp = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8")
        json.dump(var_obj, tmp, ensure_ascii=False); tmp.close()
        try:
            new = run(tmp.name)
        finally:
            os.unlink(tmp.name)
        if not new:
            parse_fail += 1
            rows.append((os.path.basename(f)[:-5], ",".join(labels), "", None, None, None,
                         "", "", "改后跑不出方案（0 个档位）"))
            continue
        name = os.path.basename(f)[:-5]
        for tier in cur:
            ct, nt = cur[tier]["total"], new.get(tier, {}).get("total")
            if ct is None or nt is None:
                rows.append((name, ",".join(labels), tier, ct, nt, None, "", "", "档位缺总价"))
                affected += 1
                continue
            if abs(ct - nt) < 1e-9:
                continue
            affected += 1
            cm = [m for (l, m, q) in cur[tier]["rows"] if l in labels]
            nm = [m for (l, m, q) in new[tier]["rows"] if l in labels]
            rows.append((name, ",".join(labels), tier, ct, nt, nt - ct, "/".join(cm), "/".join(nm), ""))
    print("demand\tchanged_lines\ttier\tcost_now\tcost_new\tdelta\tmodel_now\tmodel_new\tnote")
    for r in rows:
        print("\t".join("" if v is None else (f"{v:.2f}" if isinstance(v, float) else str(v)) for v in r))
    print(f"# scanned={scanned} affected_rows={affected} parse_fail={parse_fail}", file=sys.stderr)
    if parse_fail:
        print(f"PARSE_FAIL：{parse_fail} 份单跑不出档位，本次清单不完整、不得当证据用",
              file=sys.stderr)
        return 2
    if scanned == 0:
        print("PREFLIGHT_FAIL：语料里没扫到任何带 copper_ports 硬约束的单（路径不对？）",
              file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
