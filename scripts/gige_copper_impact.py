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


def main():
    args = sys.argv[1:]
    limit = None
    if args[:1] == ["--limit"]:
        limit = int(args[1]); args = args[2:]
    files = args or sorted(glob.glob(os.path.join(ROOT, "临时/probes/*.json"))) + sorted(
        glob.glob(os.path.join(ROOT, ".local/demands/*.json")))
    rows, scanned, affected = [], 0, 0
    for f in files:
        if not f.endswith(".json"):
            continue
        try:
            obj = json.load(open(f, encoding="utf-8"))
        except Exception:
            continue
        if not any(h.get("slot") == "copper_ports" for ln in obj.get("lines", []) for h in ln.get("hard", [])):
            continue
        scanned += 1
        if limit and scanned > limit:
            break
        cur = run(f)
        var_obj = json.loads(json.dumps(obj))
        labels = gigify(var_obj)
        tmp = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8")
        json.dump(var_obj, tmp, ensure_ascii=False); tmp.close()
        try:
            new = run(tmp.name)
        finally:
            os.unlink(tmp.name)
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
    print(f"# scanned={scanned} affected_rows={affected}", file=sys.stderr)


if __name__ == "__main__":
    main()
