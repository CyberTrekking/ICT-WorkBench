"""读取 M0 已落盘的设备能力契约（D-235 contracts/sku-capability.yaml 的 rows 产物）。

配单引擎长期只读报价单描述，完全没消费这份能力表：
EG / NBR 系列 18+18 台自带 AC 这件事在 M0 已查清并登记（用户 2026-12-04 四问之一），
但引擎仍会判「AP 没配控制器」，属于重复劳动 + 结论错误。

本模块只做一件事：把能力表里配单真正要用的字段读成 dict，供 pick_any 使用。
注意 D-235 的三条硬规矩：
  ① state 与 presence 分两层，null 表示「没看到」而不是「没有」；
  ② 多口径不取极值（路由模式 32 / AC 模式 300，差近十倍），只能按场景取值；
  ③ 性能与容量不互为推导。
"""
import json
import os
import re

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ROWS = os.path.join(ROOT, ".local", "sku-capability-rows.yaml")
CACHE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "capability.json")


def _json_of(text, key):
    """从一行 yaml 里抠出 `key: {...}` 的花括号块并解析。"""
    m = re.search(re.escape(key) + r":\s*\{", text)
    if not m:
        return None
    i = text.index("{", m.start())
    depth = 0
    for j in range(i, len(text)):
        if text[j] == "{":
            depth += 1
        elif text[j] == "}":
            depth -= 1
            if depth == 0:
                try:
                    return json.loads(text[i:j + 1])
                except Exception:
                    return None
    return None


def build():
    if not os.path.exists(ROWS):
        return {}
    s = open(ROWS, encoding="utf-8").read()
    out = {}
    for b in re.split(r"\n  - model: ", s)[1:]:
        m = re.match(r'"([^"]+)"', b)
        if not m:
            continue
        model = m.group(1)
        rec = {}
        for key in ("ac", "ap_group", "poe_out", "host_capacity", "radio"):
            v = _json_of(b, key)
            if v is not None:
                rec[key] = v
        if rec:
            out[model] = rec
    json.dump(out, open(CACHE, "w", encoding="utf-8"), ensure_ascii=False, indent=0)
    return out


def load():
    if os.path.exists(CACHE):
        try:
            return json.load(open(CACHE, encoding="utf-8"))
        except Exception:
            pass
    return build()


def ac_capacity(model, mode="routed"):
    """返回 (是否具备 AC 能力, 该模式下可管 AP 数)。

    mode: routed=路由模式下可管台数；ac_mode=纯 AC 模式；repeater=中继模式。
    D-235 规矩②：不得取 max，必须按实际部署模式取。
    """
    rec = load().get(model) or {}
    ac = rec.get("ac") or {}
    capable = bool(ac.get("capable"))
    aps = ac.get("max_aps") or {}
    n = aps.get(mode)
    return capable, n


if __name__ == "__main__":
    d = build()
    print(f"能力表 {len(d)} 台")
    n = sum(1 for v in d.values() if (v.get("ac") or {}).get("capable"))
    print(f"其中具备 AC 能力 {n} 台")
