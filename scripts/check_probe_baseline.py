#!/usr/bin/env python3
"""探针基线自证与跨轮比对（round 452 新增，CI 第 50 项）。

review 450 P3 / 451 P3 两次点到同一件事：**基线自己说的话没人核**。
451 的头写着 `# HEAD afec1cf`，而当轮提交是 `df9aa51`；307 行数据没错，错的是归属。
451 还点了「基线只留一份，没法比跨轮」。

这个脚本做三件机检：
1. 最新一份 `临时/now*.txt`：`# HEAD` 必须是仓库里真实存在的提交（`git cat-file -e`）；
2. `# TREE clean|dirty+N`：写 clean 就必须等于当前 HEAD，否则 FAIL（脏树声称干净＝撒谎）；
3. 与 `fixtures/probe-baseline.txt` 逐字比对：**已有行不许改、不许删，只许新增**
   —— 这条正是 review 451 P2 的病根（判类改了两轮，基线 diff 0 行）。

`--update` 把最新基线收进 fixtures，并把旧的存成 `probe-baseline-prev.txt`（留两份）。
"""
from __future__ import annotations

import ast
import re
import os
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TMP = ROOT / "临时"
FIX = ROOT / "fixtures" / "probe-baseline.txt"
PREV = ROOT / "fixtures" / "probe-baseline-prev.txt"


def _sha_in_header(upd: str) -> re.Match[str] | None:
    """从 fixture 头的 UPDATED 文本里取 `from <sha>[+dirty]`。

    477 的守卫要求 `re.*` 的入参只能是常量或**当前函数的形参**（`round_token(subject)`
    这类合法解析才不会被误伤）；所以这里把「头文本」显式当形参传进来，不靠闭包里的局部变量。
    """
    return re.search(r"from\s+([0-9a-f]{6,40})(\+dirty)?", upd)


def newest_baseline() -> Path | None:
    files = sorted(TMP.glob("now*.txt"), key=lambda p: p.stat().st_mtime, reverse=True)
    return files[0] if files else None


def has_edge_column(line: str) -> bool:
    """这一行是否带 `|e:<sha6>` 边哈希（round 533）。单独成函数：`re.*` 只吃常量或形参。"""
    return re.search(r"\|e:[0-9a-f]{6}(\|c:[0-9a-f]{6})?$", line) is not None


def has_capacity_column(line: str) -> bool:
    """这一行是否带 `|c:<sha6>` 产能哈希（round 550）。缺列 = 这条判据被悄悄关掉。"""
    return re.search(r"\|c:[0-9a-f]{6}$", line) is not None


def parse(path: Path) -> tuple[dict[str, str], dict[str, str]]:
    head: dict[str, str] = {}
    rows: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line:
            continue
        if line.startswith("# "):
            k, _, v = line[2:].partition(" ")
            head[k] = v.strip()
            continue
        if line.startswith("#"):
            continue
        rows[line.split("|", 1)[0]] = line
    return head, rows


def git(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True)


def main(allow_changed: bool = False) -> int:
    latest = newest_baseline()
    if latest is None:
        print("PROBE_BASELINE_NOTE：临时/ 下没有 now*.txt，本轮跳过（先跑 scripts 之外的手工基线）")
        return 0

    head, rows = parse(latest)
    bad: list[str] = []

    # round 533（T28 P2-528-1）：第 5 列 `e:<sha6>` 是「连接表父子边全集」的哈希。
    # 措辞指纹看不见「接在谁下面」，这一列专门盯拓扑；**缺列就等于这条判据被悄悄关掉**，
    # 所以每行都必须带，少一行就红（防的是「下次改脚本顺手删了」）。
    no_edge = [ln.split("|", 1)[0] for ln in rows.values() if not has_edge_column(ln)]
    if no_edge:
        bad.append(
            f"这些行缺 `|e:<sha6>` 边哈希列（拓扑变了也看不出来）：{', '.join(no_edge[:5])}"
            f"{' 等' if len(no_edge) > 5 else ''}"
        )
    # round 550（T28 P3-547-1）：`c:<sha6>` 是每条的「口数与口型」哈希。`e:` 只管拓扑之后，
    # 产能变化必须有另一列接住，否则「换台口更多的机器」这种改动两边都不响。
    no_cap = [ln.split("|", 1)[0] for ln in rows.values() if not has_capacity_column(ln)]
    if no_cap:
        bad.append(
            f"这些行缺 `|c:<sha6>` 产能哈希列（换了机型、口数变了也看不出来）：{', '.join(no_cap[:5])}"
            f"{' 等' if len(no_cap) > 5 else ''}"
        )

    sha = head.get("HEAD", "")
    if not sha:
        bad.append("头里缺 `# HEAD`")
    elif git("cat-file", "-e", f"{sha}^{{commit}}").returncode != 0:
        bad.append(f"`# HEAD {sha}` 在仓库里找不到这个提交（写错了，或是别的仓的短 sha）")

    tree = head.get("TREE", "")
    if not re.fullmatch(r"clean|dirty\+\d+", tree):
        bad.append(f"`# TREE {tree or '(缺)'}` 格式不对，只认 `clean` 或 `dirty+N`")
    elif tree == "clean":
        # 干净树 + 声称属于某个提交：那就必须**复现** fixtures 里那份基线，一条不差。
        # （只比 sha 没用：脏树生成时 HEAD 也等于当前提交，照样能"声称干净"——注入实测漏过。）
        cur = git("rev-parse", "--short", "HEAD").stdout.strip()
        if sha and sha != cur:
            # review 468 P3-468-2：收编之后又提了一个只改基线头的提交，`now*.txt` 就永远"落后一个提交"，
            # 交付头上 CI 必红一条（468 实测 49/1）。红的原因不是账错，是证据文件与 HEAD 脱节。
            # 现在这种「now 声称的提交是 HEAD 的祖先、且两者之间基线一个字节没变」的情况算合法：
            # 账仍然对得上，只是头号晚了一拍。
            anc = git("merge-base", "--is-ancestor", sha, "HEAD").returncode == 0
            # 判的是**现在这份基线**与 now 文件的数据行是否一致，不是「now 声称的那个提交里存着什么」。
            # 收编发生在提交之前：`now` 写 HEAD=d329a0a 时，d329a0a 里还只有 370 条，
            # 376 条要等随后的「基线头」提交才进仓——拿 sha 那次提交里的 blob 比会一律不等，等于没放宽。
            # 账对不对由下面「与 fixtures 逐字比」兜着（改行/删行/增行在干净树下一律红）。
            fix_rows = [
                ln for ln in FIX.read_text(encoding="utf-8").splitlines() if ln and not ln.startswith("#")
            ]
            same = anc and fix_rows == list(rows.values())
            if not (anc and same):
                bad.append(
                    f"头里声称 TREE clean 属于 {sha}，可当前 HEAD 是 {cur}"
                    "（且这不是「收编后又只改了基线头」那种情况：祖先关系或基线未变二者不成立）"
                )
            else:
                print(f"PROBE_HEAD_TRAIL：now 头 {sha} 是 HEAD {cur} 的祖先，之间基线未变，按合法处理")

    try:
        claimed = int(head.get("PROBES", "0"))
    except ValueError:
        claimed = -1
    if claimed != len(rows):
        bad.append(f"`# PROBES {head.get('PROBES')}` 与实有 {len(rows)} 行对不上")

    # round 454（review 452 P3-452-1）：`--update` 曾经能把手写的假行洗成永久 canon。
    # 这里加一条硬门槛：每一行都必须对应一个真实存在的探针文件
    # （`临时/probes/<name>.json` 或 `.txt`）——没有出处的行不是「新探针」，是编的。
    probes = TMP / "probes"
    known = {p.stem for p in probes.glob("*.json")} | {p.stem for p in probes.glob("*.txt")}
    if not known:
        bad.append(f"临时/probes 下没有任何探针文件，无法核对 {len(rows)} 行的出处")
    else:
        orphans = [k for k in rows if k not in known]
        if orphans:
            bad.append(f"{len(orphans)} 行找不到探针文件（编的行）：{', '.join(orphans[:6])}")

    if bad:
        print("PROBE_BASELINE_FAIL：" + "；".join(bad))
        return 1

    if not FIX.exists():
        print(f"PROBE_BASELINE_NOTE：{FIX.relative_to(ROOT)} 还没建，本轮只做自证（{len(rows)} 条）")
        return 0

    fix_head, old = parse(FIX)
    # round 460（review 457 P3-457-3）：fixture 头的 `from <hash>` 原来只是自由文本，写哪个 sha 都行——
    # 那个 sha 才是「这份基线是哪个提交跑出来的」唯一凭据，不核等于没写。
    upd = fix_head.get("UPDATED", "")
    m = _sha_in_header(upd)
    if not m:
        print(
            "PROBE_BASELINE_FAIL：fixture 头缺 `from <short sha>`"
            "（没有它，这份基线是谁跑的就无从核对）——用 `--update` 重收一遍"
        )
        return 1
    if git("cat-file", "-e", f"{m.group(1)}^{{commit}}").returncode != 0:
        print(
            f"PROBE_BASELINE_FAIL：fixture 头写的 `from {m.group(1)}` 在仓库里找不到这个提交"
            "——基线归属是假的，先用 `--update` 重收"
        )
        return 1

    changed = [k for k in old if k in rows and rows[k] != old[k]]
    removed = [k for k in old if k not in rows]
    added = [k for k in rows if k not in old]
    if (changed and not allow_changed) or removed:
        msg = []
        if changed and not allow_changed:
            msg.append(f"改了口径 {len(changed)} 条：{', '.join(changed[:8])}")
        if removed:
            msg.append(f"少了 {len(removed)} 条：{', '.join(removed[:8])}")
        print(
            "PROBE_BASELINE_FAIL："
            + "；".join(msg)
            + "——已有行只许「逐字不变」，口径真变了就 `--update` 并在 AGENTS 写清改哪条、为什么"
        )
        return 1

    # round 487（review 485 P3-485-1）：**新增**探针不进 git（`临时/` 被忽略），干净树多出条目
    # 是合法组合；改口径 / 删条目才是「脚本说假话」，仍然拦。
    if tree == "clean" and ((changed and not allow_changed) or removed):
        print(
            "PROBE_BASELINE_FAIL：头里声称 TREE clean，却与 fixtures 基线有差异"
            f"（改 {len(changed)} / 删 {len(removed)} / 增 {len(added)}）"
            "——改口径或删条目不可能出在干净树上；要么树当时是脏的（该写 dirty+N），要么这笔差异没记账"
        )
        return 1

    print(
        f"PROBE_BASELINE_OK：{latest.name} 自证通过（HEAD {sha} / TREE {tree} / {len(rows)} 条）；"
        f"对比 {FIX.name}：{len(old)} 条逐字一致，新增 {len(added)} 条"
        + (f"（{', '.join(added[:6])}{'…' if len(added) > 6 else ''}）" if added else "")
    )
    return 0


def rerun_probe() -> Path | None:
    """亲自跑一遍探针，拿到「现在这一刻」的账（round 456，review 454 P3）。

    审查方实测：`--update` 只要「同名探针文件存在 + 改 `# PROBES`」就能把编的行写成 canon。
    根因是 `--update` 相信传进来的那份 txt。现在它不信了——自己跑，逐行比，
    对不上就拒写。这样「编一行」必须先让仓库真跑出这一行。
    """
    out = TMP / ".fresh-probe.txt"
    # D-760：脚本已迁进仓库（scripts/probe_amounts.sh）；canon 基线仍是「本机原语料」
    # 那一份（含真实型号），所以显式指回 临时/probes，别让默认值（fixtures/probes 脱敏语料）
    # 静默改掉收编口径。
    script = ROOT / "scripts" / "probe_amounts.sh"
    if not script.is_file():  # 老工作区兼容：迁入前只有 临时/ 里那份
        script = TMP / "probe_amounts.sh"
    try:
        r = subprocess.run(
            ["bash", str(script), "-o", str(out)],
            cwd=ROOT,
            capture_output=True,
            text=True,
            env={**os.environ, "PROBES_DIR": str(TMP / "probes")},
        )
    except OSError as e:  # 没有 bash / 脚本不在
        print(f"PROBE_BASELINE_REFUSE：跑不了探针脚本（{e}），拒绝收编")
        return None
    if r.returncode != 0 or not out.exists():
        print(f"PROBE_BASELINE_REFUSE：探针脚本跑失败（exit {r.returncode}），拒绝收编")
        return None
    return out


def from_hash(text: str) -> str:
    for line in text.splitlines():
        if line.startswith("# UPDATED") and "from" in line:
            return line.split("from", 1)[1].strip().split("+")[0].strip()
    return ""


def round_token(subject: str) -> str:
    m = re.search(r"round (\d+)", subject)
    return m.group(1) if m else ""


def explicit_round() -> str:
    """显式 `--round N`（review 469 P3-469-1：轮次由人说，脚本不许猜）。

    只认纯数字；写成 `--round 47o` 这类当没给，后面的必填检查会拒跑。
    """
    for i, a in enumerate(sys.argv):
        if a == "--round":
            nxt = sys.argv[i + 1] if i + 1 < len(sys.argv) else ""
            return nxt if nxt.isdigit() else ""
        if a.startswith("--round="):
            val = a.split("=", 1)[1]
            return val if val.isdigit() else ""
    return ""


def guessed_round() -> tuple[str, str]:
    """不给 `--round` 时「本轮可能是第几轮」的推断——**只用来写提示，不许写进账**。

    468 靠这条自动认轮次，469 实测出它的前提「本轮还没提交过」在本仓库流程里不总成立
    （每轮的「基线归属头刷新」就是本轮的一次提交）：HEAD 已经是本轮、树又脏时，
    `HEAD+1` 会把本轮算成下一轮，prev 于是取到本轮自己的基线，而且 `got == tok-1` 对得上、
    断言一声不响。所以推断降级成提示，`--update` 必须显式带轮次。
    """
    tok = round_token(git("log", "-1", "--format=%s").stdout.strip())
    dirty = bool(git("status", "--porcelain", "--untracked-files=no").stdout.strip())
    if tok and dirty and tok.isdigit():
        return str(int(tok) + 1), f"HEAD 是 round {tok} 且树脏 → 推断本轮 round {int(tok) + 1}"
    return tok, f"HEAD 标题是 round {tok or '?'}，树{'脏' if dirty else '干净'}"


def current_round() -> tuple[str, str]:
    """本轮是第几轮——**只认显式 `--round N`**（review 469 P3-469-1）。

    468 押在「HEAD 标题的 round NNN」上，可 `--update` 结构性地跑在提交之前，恒小 1。
    469 改成「显式 / 脏树+1 / 干净用 HEAD」，正常流程确实对上了（判词 §1 四组实测），
    但「脏树+1」仍是猜：本轮已经提交过、又在脏树里改一次数据时，它把本轮算成下一轮，
    prev 写成本轮自己的基线，`got == tok-1` 还让它一声不响（判词 P3-469-1 的实测）。
    真正可靠的只有显式轮次，所以这里只认显式；推断挪到 `guessed_round()`，只进提示。
    """
    tok = explicit_round()
    if not tok:
        return "", "未给显式 `--round N`"
    return tok, "显式 --round"


def gap_phrase(tok: str, got: str) -> str:
    """「距本轮差几轮」的统一说法（review 473 P3-473-1 / P3-473-2）。

    473 只在这一支拼了减法、KEPT/STALE 还叫「上一轮」，且 got 不是数字时整段静默消失——
    屏幕上的句子随数据质量忽长忽短，读的人分不清是「没差几轮」还是「算不出」。
    现在一处定义：两个轮次号都读得出才算，否则明说「算不出」，不许静默变短。
    """
    if tok.isdigit() and got.isdigit():
        return f"；距本轮差 {int(tok) - int(got)} 轮"
    return "；轮次号读不出，算不出差几轮"


@dataclass(frozen=True)
class PrevPick:
    """prev 的取值结果：值、说明、取到轮次、本轮轮次都只在这里（review 475 P3-475-1）。

    475 把轮次号搬进了返回值，可「谁把值递给谁」还是各写各的：KEPT 那一行只要有人改回
    正则从 `src` 抠号，纯函数测试照样全绿（审查方把回抠搬回呼叫点，selftest 6/6、CI 51/0 都绿，
    e2e 又打出「差 0 轮」）。现在「怎么说这一行」收成方法——**方法没有参数**，调用点没有可抠的东西；
    selftest 再加一条静态守卫：本文件里不许出现「用正则从说明里找 round」。
    """
    blob: str | None
    # review 479 §4：说明文本改名 `_src`，让人一眼看出「这不是给你拼文案用的」。
    # 主调处一律走下面几个方法，不再绑局部变量——要回抠必须显式写 `pick._src`，
    # 属「显式设计动作」，review 一眼能看见。
    _src: str
    got: str
    tok: str

    def kept_line(self) -> str:
        return (
            "PROBE_PREV_KEPT：本轮只刷头、数据行未变，prev 保留「最近一次发布的基线」"
            f"（已核对：逐字节相同{gap_phrase(self.tok, self.got)}）"
        )

    def stale_line(self) -> str:
        return (
            "PROBE_PREV_STALE：磁盘上的 prev 与「最近一次发布的基线」不一致，"
            f"已按它重取——{self._src}"
        )

    def unresolved_line(self) -> str:
        return (
            f"PROBE_PREV_UNRESOLVED：核不了 prev 是不是上一轮那份{self._src}"
            "——保留磁盘上这份（未改）"
        )

    def refuse_line(self) -> str:
        return (
            f"PROBE_PREV_REFUSE：找不到可用的上一轮基线{self._src}"
            "——prev 不许写成自己的账，拒绝收编（核一下 --round 是不是本轮）"
        )

    def origin_line(self) -> str:
        return f"PROBE_PREV_ROUND：prev 取自{self._src}"


def _regex_arg_violations(src_text: str) -> list[str]:
    """返回「`re.*` 用了非法入参」的行号+表达式（review 476 P3-476-1 / 477 P3-477-1 / 478 P3-478-1）。

    允许：字面常量、当前函数的形参（含 *args/**kwargs 名）、`re` 命名空间里的常量属性。
    其余（局部变量、`pick.src` 这类属性链、闭包变量、`**` 展开）一律算违例——这正是把
    「从说明里抠轮次号」挡在结构层的方式。

    调用形状（478 P3-478-1：判据的适用域，未枚举即放行——发现新形状要加元测试再修判据）：
    `re.f(…)` / `import re as rr` 后的 `rr.f(…)` / `from re import f` 后的裸名 `f(…)`。
    """
    allowed = {"search", "findall", "match", "sub", "finditer", "split"}
    out: list[str] = []

    # 478：别名与裸名必须一起认。`from re import search` 自 477 起一直静默放行。
    tree = ast.parse(src_text)
    re_names = {"re"}
    imported = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for al in node.names:
                if al.name == "re":
                    re_names.add(al.asname or "re")
        elif isinstance(node, ast.ImportFrom) and node.module == "re":
            for al in node.names:
                imported.add(al.asname or al.name)

    def _is_re_call(
        node: ast.AST, re_names: set[str], imported: set[str], allowed: set[str]
    ) -> bool:
        if not isinstance(node, ast.Call):
            return False
        f = node.func
        if (
            isinstance(f, ast.Attribute)
            and isinstance(f.value, ast.Name)
            and f.value.id in re_names
            and f.attr in allowed
        ):
            return True
        return isinstance(f, ast.Name) and f.id in imported

    def walk(node: ast.AST, params: set[str], shadow: set[str]) -> None:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            names = {a.arg for a in node.args.args}
            names |= {a.arg for a in node.args.kwonlyargs}
            if node.args.vararg:
                names.add(node.args.vararg.arg)
            if node.args.kwarg:
                names.add(node.args.kwarg.arg)
            # 479 P3-479-1：名字 ≠ 绑定。形参或局部赋值若遮蔽了 re 的别名，`rr.X` 就不能再当
            # 「re 命名空间里的常量」放行——否则 `def f(rr): rr.search(r"x", rr.field)` 全绿，
            # 数据真的进了正则。失败关闭。局部赋值名从函数体里收（`rr = object()` 也算）。
            # 480 P3-480-2：绑定形态是枚举，没收到的就静默放行——`for rr in …` / `with … as rr` /
            # `if (rr := …)` / 推导式 / `except … as rr` / 元组目标六种实测全绿。改收「任何同名绑定」：
            # 扫 Store/Del 上下文的 Name（含元组/推导式/with/walrus 的目标）+ except 的字符串名。
            local_shadow = shadow | (names & re_names)
            for sub in ast.walk(node):
                if isinstance(sub, ast.Name) and isinstance(sub.ctx, (ast.Store, ast.Del)):
                    if sub.id in re_names:
                        local_shadow.add(sub.id)
                elif isinstance(sub, ast.ExceptHandler) and sub.name in re_names:
                    local_shadow.add(sub.name)
            for child in node.body:
                walk(child, names, local_shadow)
            return
        if _is_re_call(node, re_names, imported, allowed):
            # 477 P3-477-1：关键字值按同一判据查（`string=pick.src` 原先从这里穿过去）。
            # 478 P3-478-1：`**{…}` 展开的值证明不了是常量，失败关闭直接记违例。
            for kw in node.keywords:
                if kw.arg is None:
                    out.append(f"{node.lineno}:**{ast.unparse(kw.value)}")
            for a in list(node.args) + [kw.value for kw in node.keywords if kw.arg]:
                fine = (
                    isinstance(a, ast.Constant)
                    or (isinstance(a, ast.Name) and a.id in params)
                    # `flags=re.IGNORECASE` 这类模块常量属性放行；`pick.src` 之类不放。
                    # 前提：`re` 命名空间里没有装业务数据的名字（review 478 §3），且这个别名
                    # 没有被形参/局部赋值遮蔽（review 479 Q2/§2）。
                    or (
                        isinstance(a, ast.Attribute)
                        and isinstance(a.value, ast.Name)
                        and a.value.id in re_names
                        and a.value.id not in shadow
                    )
                )
                if not fine:
                    out.append(f"{node.lineno}:{ast.unparse(a)}")
        for child in ast.iter_child_nodes(node):
            walk(child, params, shadow)

    walk(ast.parse(src_text), set(), set())
    return out


def _underscore_src_violations(src_text: str) -> list[str]:
    """`_src` 只许出现在 `class PrevPick` 的方法体内（review 480 P3-480-1 / 481 P3-481-1）。

    守两样：**属性访问**（`pick._src`）与**字面量 `"_src"`**。后者是 481 的漏——
    `getattr(pick, "_src")` / `dataclasses.asdict(pick)["_src"]` / `vars(pick)["_src"]`
    都不碰属性，结构守原来全绿；改禁字面量后一条规则盖住四种写法，不用认识它们的名字。
    """
    # 482 P3-482-1 小瑕疵：常量必须在 docstring 之后，否则 __doc__ 变 None。
    # 另：运行期拼接 `"_" + "src"` 仍能绕——绊线不是证明，docs 已写明。
    _SRC_KEY = "_" + "src"
    module = ast.parse(src_text)
    cls = next(
        (n for n in module.body if isinstance(n, ast.ClassDef) and n.name == "PrevPick"),
        None,
    )
    allowed_ids: set[int] = set()
    if cls is not None:
        for node in ast.walk(cls):
            if isinstance(node, ast.Attribute) and node.attr == _SRC_KEY:
                allowed_ids.add(id(node))
            elif isinstance(node, ast.Constant) and node.value == _SRC_KEY:
                allowed_ids.add(id(node))
    return [
        f"{node.lineno}:{ast.unparse(node)}"
        for node in ast.walk(module)
        if id(node) not in allowed_ids
        and (
            (isinstance(node, ast.Attribute) and node.attr == _SRC_KEY)
            or (isinstance(node, ast.Constant) and node.value == _SRC_KEY)
        )
    ]


def selftest() -> int:
    """把「读不出轮次号时不许报差 0 轮」钉成机检（review 474 P3-474-1 的回归）。

    474 那一版用 `re.search(r"round (\\d+)")` 从人话里抠轮次号：`round ?` 不匹配，正则跳过去
    抓到「本轮 round N」，刷头支于是打「距本轮差 0 轮」，同一次运行里机读行却是 `PROBE_PREV_GAP=?`。
    这里不重构 git：只钉最容易退化的那一段纯函数。
    """
    n = 0

    def ok(cond: bool, what: str) -> None:
        nonlocal n
        if not cond:
            raise SystemExit(f"PROBE_SELFTEST_FAIL：{what}")
        n += 1

    ok(gap_phrase("476", "475") == "；距本轮差 1 轮", "数字对：差 1 轮")
    ok(gap_phrase("476", "472") == "；距本轮差 4 轮", "数字对：差 4 轮")
    ok(gap_phrase("476", "") == "；轮次号读不出，算不出差几轮", "读不出：算不出")
    unread = PrevPick(blob=None, _src="", got="", tok="476").kept_line()
    ok("算不出差几轮" in unread, "KEPT 读不出：说算不出")
    ok("差 0 轮" not in unread, "KEPT 读不出：不许报差 0 轮")
    ok("差 1 轮" in PrevPick(blob=None, _src="", got="475", tok="476").kept_line(), "KEPT 数字对：差 1 轮")

    # 接线守卫（review 475 P3-475-1 → 476 P3-476-1）：476 那版只判 `Name(id="src")`，
    # `re.search(..., pick.src)`（Attribute）与 `prose = pick.src` 后改名（Name(id="prose")）
    # 两种旁路都穿过去了——dataclass 落地后最自然的写法反而把守卫绕开。现在**认形不认名**：
    # `re.*` 的每个入参只许「字面常量」或「当前函数的形参」（`round_token(subject)` 因此不误伤），
    # 属性链、局部变量、闭包变量一律红。
    src_text = Path(__file__).read_text(encoding="utf-8")
    bad = _regex_arg_violations(src_text)
    ok(not bad, f"接线守卫：re.* 入参只许常量或形参（违例 {bad}）——轮次号只能来自 PrevPick")
    ann = str(getattr(prev_from_previous_round, "__annotations__", {}).get("return", ""))
    ok("PrevPick" in ann, "返回类型守卫：prev_from_previous_round 必须返回 PrevPick")
    # review 476 §4：KEPT 那一行文案全文件只许一处，抄第二份再自己拼 gap 等于把方法架空。
    # 针串拆开拼，免得守卫自己的源码把它数进去。
    needle = '"' + "PROBE_PREV_" + "KEPT：" 
    ok(src_text.count(needle) == 1, "文案唯一性：PROBE_PREV_KEPT 的字符串字面量全文件只一处")

    # 守卫元测试（review 477 §3）：守卫自己的匹配面也要有机检，否则「空跑」或「漏一半」
    # 只能靠人手改一行再跑才发现。喂合成源码，四条各盯一种形态。
    # 元测试：`|e:<sha6>` 缺列必须被认出来（否则这条判据删了也没人知道）
    ok(not has_edge_column("x|1|h:0|n0"), "元测试：没有 e 列的行必须判缺")
    ok(has_edge_column("x|1|h:0|n0|e:14a049"), "元测试：带 e 列的行必须判有")
    # round 550：c 列同样必须有——「缺列等于判据被关掉」这条对它一样成立
    ok(not has_capacity_column("x|1|h:0|n0|e:14a049"), "元测试：没有 c 列的行必须判缺")
    ok(has_capacity_column("x|1|h:0|n0|e:14a049|c:aa11bb"), "元测试：带 c 列的行必须判有")
    ok(has_edge_column("x|1|h:0|n0|e:14a049|c:aa11bb"), "元测试：带 c 列的行 e 判据仍认")
    meta_attr = 'def f(pick):\n    return re.search(r"x", pick.src)\n'
    meta_kw = 'def f(pick):\n    return re.search(pattern=r"x", string=pick.src)\n'
    meta_ok_const = 'def f():\n    return re.search(r"x", "abc")\n'
    meta_ok_param = 'def round_token(subject):\n    return re.search(r"x", subject)\n'
    ok(bool(_regex_arg_violations(meta_attr)), "元测试：属性链必须红")
    ok(bool(_regex_arg_violations(meta_kw)), "元测试：关键字传参必须红")
    ok(not _regex_arg_violations(meta_ok_const), "元测试：纯常量必须绿")
    ok(not _regex_arg_violations(meta_ok_param), "元测试：形参必须绿")
    # 478 P3-478-1：判据的适用域也是形状。这三种 477/478 实测都是 []，各补一条盯住。
    meta_star = 'def f(pick):\n    return re.search(**{"string": pick.src})\n'
    meta_alias = 'import re as rr\ndef f(pick):\n    return rr.search(r"x", pick.src)\n'
    meta_bare = 'from re import search\ndef f(pick):\n    return search(r"x", pick.src)\n'
    ok(bool(_regex_arg_violations(meta_star)), "元测试：** 展开必须红")
    ok(bool(_regex_arg_violations(meta_alias)), "元测试：别名 import 必须红")
    ok(bool(_regex_arg_violations(meta_bare)), "元测试：from re import 裸名必须红")
    # 479 P3-479-1：名字 ≠ 绑定。形参遮蔽别名后 `rr.field` 曾被当成 `re.*` 常量放行，
    # 数据真的进了正则而守卫全绿。现在遮蔽失败关闭。
    meta_shadow = 'import re as rr\ndef f(rr):\n    return rr.search(r"x", rr.field)\n'
    ok(bool(_regex_arg_violations(meta_shadow)), "元测试：形参遮蔽别名必须红")
    # 480 P3-480-2：绑定的形态也是枚举。六种实测全绿过，各补一条。
    shadow_forms = {
        "for": 'import re as rr\ndef f(lst):\n    for rr in lst:\n        return rr.search(r"x", rr.field)\n',
        "with": 'import re as rr\ndef f(cm):\n    with cm as rr:\n        return rr.search(r"x", rr.field)\n',
        "walrus": 'import re as rr\ndef f(v):\n    if (rr := v):\n        return rr.search(r"x", rr.field)\n',
        "comp": 'import re as rr\ndef f(lst):\n    return [rr.search(r"x", rr.field) for rr in lst]\n',
        "except": 'import re as rr\ndef f():\n    try:\n        pass\n    except Exception as rr:\n        return rr.search(r"x", rr.field)\n',
        "tuple": 'import re as rr\ndef f(a, b):\n    rr, x = a, b\n    return rr.search(r"x", rr.field)\n',
    }
    for form, code in shadow_forms.items():
        ok(bool(_regex_arg_violations(code)), f"元测试：{form} 绑定遮蔽必须红")

    # 480 P3-480-1：上一版守的是 `def main`（它从不持有 src），真正的主调处在 `__main__` 块——
    # 把 `expected, src = pick.blob, pick._src` 加回去，18 项全绿。守错对象等于空断言。
    # 正解：`_src` 这个属性只许出现在 `class PrevPick` 的方法体内；主调处一碰 `pick._src` 就红。
    # 这样即使接线守卫被删，回抠也必须先改 dataclass——显式设计动作，躲不掉。
    ok(not _underscore_src_violations(src_text), "结构守卫：_src 只许在 PrevPick 方法内出现")
    meta_out = 'class Other:\n    pass\n\ndef f(pick):\n    return re.search(r"x", pick._src)\n'
    ok(bool(_underscore_src_violations(meta_out)), "元测试：_src 出类必须红")
    # 481 P3-481-1：四种「不碰属性」的读法原来全绿。禁字面量后一条规则盖住。
    meta_getattr = 'def f(pick):\n    return re.search(r"x", getattr(pick, "_src"))\n'
    meta_asdict = 'import dataclasses\ndef f(pick):\n    return re.search(r"x", dataclasses.asdict(pick)["_src"])\n'
    meta_vars = 'def f(pick):\n    return re.search(r"x", vars(pick)["_src"])\n'
    ok(bool(_underscore_src_violations(meta_getattr)), "元测试：getattr(_src) 必须红")
    ok(bool(_underscore_src_violations(meta_asdict)), "元测试：asdict[_src] 必须红")
    ok(bool(_underscore_src_violations(meta_vars)), "元测试：vars[_src] 必须红")

    print(f"PROBE_SELFTEST_OK：{n} 项（gap/KEPT 两种 + 接线守卫（三种调用形状）+ 元测试 18 条 + 返回类型 + 文案唯一 + _src 不出类（含字面量））")
    return 0


def prev_from_previous_round(
    new_rows: list[str],
) -> PrevPick:
    """prev 只认「上一轮」的那份基线（review 467 P3-467-1 / 468 P2-468-1）。

    467 暴露的病：一轮里改了两次数据时，prev 被写成「本轮自己的中间版」，跨轮 diff 恒空。
    468 的修法改去读别人的提交标题，但 `--update` 结构性地跑在提交之前，HEAD 标题还是上一轮
    → 认出的轮次恒小 1，prev 恒取「上上轮」。469 两条一起修：轮次来源改「显式 / 脏树+1 / 干净用 HEAD」，
    并且**优先精确取 round 本轮−1**；只有仓库里确实没有那一轮的提交（上一轮没动基线）才退一格。
    取到的轮次既不是本轮−1、而那一轮又确实存在 → 判 OFF（不许跨轮取，也别装作成功）。

    返回 `PrevPick`（全文 / 说明 / 取到轮次 / 本轮轮次）。轮次号只以**值**的形式给，说这一行的话
    由 `PrevPick.kept_line()` 负责——方法无参数，调用点没有可抠的东西（review 474 P3-474-1 →
    475 P3-475-1：474 把值搬进返回值，但「谁递给谁」没约束，回抠搬回呼叫点后纯函数测试照样全绿）。
    """
    tok, how = current_round()
    if not tok:
        return PrevPick(None, f"（认不出本轮轮次：{how}）", "", "")
    cands: list[tuple[str, str, str]] = []  # (轮次, 提交, 基线全文)
    for line in git("log", "--format=%H|%s", "--", "fixtures/probe-baseline.txt").stdout.splitlines():
        h, _, subj = line.partition("|")
        if not h:
            continue
        got = round_token(subj)
        if got == tok:
            continue
        r = git("show", f"{h}:fixtures/probe-baseline.txt")
        if r.returncode != 0 or not r.stdout.strip():
            continue
        cands.append((got, h, r.stdout))
        if tok.isdigit() and got.isdigit() and int(got) == int(tok) - 1:
            break  # 精确命中上一轮就停，不再往回翻

    def detail(got: str, h: str, blob: str) -> str:
        n = len([ln for ln in blob.splitlines() if ln and not ln.startswith("#")])
        # review 469 P3-469-1：原来只印「本轮 round N」，不印 N 是怎么来的——推断偏了人看不出来。
        return (
            f"提交 {h[:7]}（round {got or '?'}，{n} 条，from {from_hash(blob) or '?'}；"
            f"本轮 round {tok}，来源 {how}）"
        )

    for got, h, blob in cands:
        if tok.isdigit() and got.isdigit() and int(got) == int(tok) - 1:
            return PrevPick(blob, detail(got, h, blob), got, tok)
    if not cands:
        return PrevPick(None, "（历史里找不到上一轮的基线）", "", tok)
    want = str(int(tok) - 1) if tok.isdigit() else ""
    if want and not has_round_baseline_commit(want):
        got, h, blob = cands[0]
        # review 472 §4：只写「没动基线」时，读者得自己把两个轮次相减才知道差几轮，
        # 而「差几轮」正是判断这份 prev 能不能接受的唯一量——补一次减法。
        # review 473 §5：退格是静默自愈，只靠人读括号里的后缀；再落一行机读标记。
        print(f"PROBE_PREV_GAP={int(tok) - int(got) if tok.isdigit() and got.isdigit() else '?'}")
        return PrevPick(
            blob,
            detail(got, h, blob) + f"（round {want} 没动基线，退一格取{gap_phrase(tok, got)}）",
            got,
            tok,
        )
    # 走到这里（cands 非空）只剩一种事实：round <want> 确实动过基线，但那份**读不出来**（该提交里文件为空 / 被删 /
    # 部分克隆）。注意「只剩一种」只在 cands 非空时成立——tok 空、cands 空另有两条到 None 的路（review 473 §2）。原来这里打印「上一轮动过基线，prev 不许跨轮取」——归因错了，会把人往「查轮次」带，
    # 而真实原因在「那份文件读不出」（review 472 P3-472-1）。两句分开写。
    got, h, _ = cands[0]
    print(
        f"PROBE_PREV_UNREADABLE：round {want} 动过基线，但那份基线读不出来"
        f"（该提交里 fixtures/probe-baseline.txt 为空/被删，或克隆不全）；"
        f"最新可读的是 {('round ' + got) if got else '某一轮（轮次号读不出）'}"
        "——fail-closed：不拿别的轮次顶「上一轮」"
    )
    return PrevPick(None, f"（round {want} 动过基线但读不出；最新可读 round {got}）", "", tok)


def has_round_baseline_commit(tok: str) -> bool:
    """round <tok> 有没有**动过基线**的提交（review 471 P3-471-1）。

    原来这里数的是「有没有 round <tok> 的提交」——可一轮里只改文档、不碰 fixtures 的提交也算「有提交」，
    于是「上一轮有提交但没动基线」被误判成「上一轮动过了、只是取错」，走进 OFF/None，而不是退一格取
    最新发布的那份。审查方在 clone 里用「标题写 round 472 的文档提交」构造出这一支：prev 停在 470 那份、
    比最近一次发布的基线旧一轮，且 rc=0；把 prev 换成 466 的 359 条时也原样保留——等于默认放行错账。
    现在只认「在 fixtures/probe-baseline.txt 历史上真出现过 round <tok>」：
    没出现过就是「那一轮没动基线」，按退一格取 `cands[0]`（最新发布的基线）处理。
    """
    log = git(
        "log", "--format=%s", "-n", "200", "--", "fixtures/probe-baseline.txt"
    ).stdout.splitlines()
    return any(round_token(subj) == tok for subj in log)


def split_fields(line: str) -> tuple[str, str, str, str, str, str]:
    """把一行拆成 (名字, 金额, 措辞指纹, 提示条数, 边哈希, 产能哈希)。

    不能按位置取：`h:` 那一列本身含 4 段（用 `|` 分隔），位置一变全错位——
    round 550 第一版就是这么写的，于是「e 变了」被判成没变（差 0 项）。
    这里按前缀认列，缺列的返回空串，由调用方说「缺列」。
    """
    f = line.split("|")
    name = f[0] if f else ""
    amount = f[1] if len(f) > 1 else ""
    h = "|".join(x for x in f[2:] if x.startswith("h:"))
    n = next((x for x in f if x.startswith("n") and x[1:].isdigit()), "")
    e = next((x for x in f if x.startswith("e:")), "")
    c = next((x for x in f if x.startswith("c:")), "")
    return name, amount, h, n, e, c


def diff_lines(old: dict[str, str], new: dict[str, str]) -> tuple[list[str], dict[str, int]]:
    """逐字段分类两份基线的差异（round 549 新增，550 改成按前缀认列）。

    为什么需要它：`--update` 收编之后「与基线逐字一致」是**恒真的**——基线就是刚跑出来的这份。
    T28 实测 547 就是被这条空判据放过的：3 条变了，其中 2 条金额不同，屏幕上却只有「逐字一致」。
    真判据只能是「**旧基线 → 新账单**逐字段分类」，把「金额变了」和「只是措辞/边哈希变了」分开，
    因为前者是钱，后者是话。
    """
    labels = ("金额", "措辞指纹", "提示条数", "边哈希", "产能口径", "缺列")
    out: list[str] = []
    tally = {k: 0 for k in labels}
    tally["新增"] = 0
    tally["删除"] = 0
    for name in old:
        if name not in new:
            tally["删除"] += 1
            out.append(f"[删除] {name}：{old[name].split('|')[1] if '|' in old[name] else ''} → （这条不再出账）")
            continue
        a = split_fields(old[name])
        b = split_fields(new[name])
        diffs: list[str] = []
        for i, label in enumerate(labels[:5], start=1):
            if a[i] != b[i]:
                diffs.append(label)
                tally[label] += 1
        if not b[5]:
            diffs.append("缺列 c")
            tally["缺列"] += 1
        if diffs:
            out.append(f"[{'/'.join(diffs)}] {name}：{a[1]} → {b[1]}")
    for name in new:
        if name not in old:
            tally["新增"] += 1
            f = name
            out.append(f"[新增] {f}：{new[name].split('|')[1] if '|' in new[name] else ''}")
    return out, tally


def report_diff(path: Path) -> int:
    """`--diff`：只读地把「最新 now 文件」与 fixtures 基线分类比一遍，不写任何东西。"""
    if not FIX.exists():
        print(f"PROBE_DIFF_NOTE：{FIX.name} 还不存在，无从比")
        return 0
    _, old = parse(FIX)
    _, new = parse(path)
    lines, tally = diff_lines(old, new)
    # round 550 修：原来 n 只数 tally，而「列数变了」不进 tally —— 整份基线加列时
    # 屏幕上会打「差 0 项 / 逐字段一致」，等于把一次全表变更说成没有变化。
    n = len(lines)
    print(f"PROBE_DIFF：{path.name} 对比 {FIX.name}，{len(old)} → {len(new)} 条，差 {n} 项")
    if n == 0:
        print("PROBE_DIFF_CLEAN：逐字段一致")
        return 0
    for ln in lines:
        print("  " + ln)
    print(
        "PROBE_DIFF_TALLY="
        + ",".join(f"{k}:{v}" for k, v in tally.items() if v)
        + ("  ← 金额变了，必须写清是哪条判据改的" if tally["金额"] else "")
    )
    return 0


def _reject_stray_args() -> None:
    """位置参数没人消费——不许静默忽略。

    round 553（T28 P3-550-1）：`--diff A B` 传了两个路径，脚本一声不响照样拿「最新 now
    文件」跟 fixtures 比，还打一句「逐字段一致」。T28 差点把它当成「加列不影响判据」的证据。
    没撒谎（输出里写了参与比较的文件名），但界面会误导，那就直说读不懂。
    """
    takes_value = {"--now", "--round", "--refresh-prev"}
    stray: list[str] = []
    skip = False
    for a in sys.argv[1:]:
        if skip:
            skip = False
            continue
        if a in takes_value:
            skip = True
            continue
        if a.startswith("-"):
            continue
        stray.append(a)
    if stray:
        print(
            "PROBE_DIFF_ARGS：这些参数没人消费："
            + " ".join(stray)
            + "\n  本脚本只认 --diff / --update --round N / --selftest / --now <文件>；"
            "要比对指定文件请写 --now <文件>（上一版会静默忽略并照样打「逐字段一致」）"
        )
        raise SystemExit(2)


if __name__ == "__main__":
    _reject_stray_args()
    if "--diff" in sys.argv:
        latest = newest_baseline()
        if latest is None:
            print("PROBE_DIFF_NOTE：临时/ 下没有 now*.txt")
            raise SystemExit(0)
        raise SystemExit(report_diff(latest))
    if "--selftest" in sys.argv:
        raise SystemExit(selftest())
    if "--update" in sys.argv:
        # review 469 P3-469-1：轮次必填。理由见 `guessed_round()`：一轮里的第二次提交会让
        # 「脏树 +1」把本轮算成下一轮，prev 于是写成自己的账，而且断言对得上、静默。
        if not explicit_round():
            guess, why = guessed_round()
            print(
                "PROBE_ROUND_REQUIRED：`--update` 必须显式给 `--round NNN`"
                "（本轮轮次由人说，脚本不猜——猜错时 prev 会写成自己的账且不报）。"
            )
            print(f"  推断（仅是提示，不写进账）：{why}")
            if guess:
                print(
                    f"  若本轮是 round {guess}：python3 scripts/check_probe_baseline.py "
                    f"--update --round {guess}"
                )
            raise SystemExit(1)
        # 先按只读口径自证一遍，红了就拒写——不然 `--update` 就是一键洗白。
        # round 456（review 453 P3 / 454 P3）：`--update` 允许「已有行的行内容变了」（口径真改时
        # 本来就会变），但**不许删行**，而且下面一定会跟「刚跑出来的这份」逐行比——
        # 编出来的行仍然进不来（审查方上一轮实测的绕过口已堵）。
        if main(allow_changed=True) != 0:
            print("PROBE_BASELINE_REFUSE：基线没通过自证，拒绝收编（先修基线再 --update）")
            raise SystemExit(1)
        # round 559（T28 P3-558-1）：**金额从有变空，一律拒收**。
        # 磁盘满时 plan_network 退出码仍是 0、只是没有「合计成本」，探针脚本把它记成合法空行，
        # `--update` 就收进基线——门禁从此对这个探针永久失明（T28 与我各撞到一次）。
        # 「本来就该配不出来」的行旧基线里本来就是空金额，不受这条影响；确有业务理由就带 `--allow-empty`。
        _regressed = []
        try:
            _prev = newest_baseline()
            if _prev is not None and _prev != FIX:
                _, _old = parse(FIX)
                _, _new = parse(_prev)
                for k, v in _new.items():
                    if "|" not in v:
                        continue
                    a_new = v.split("|")[1]
                    a_old = _old.get(k, "").split("|")[1] if "|" in _old.get(k, "") else ""
                    if a_new.strip() == "" and a_old.strip() != "":
                        _regressed.append(k)
        except Exception:
            _regressed = []
        if _regressed and "--allow-empty" not in sys.argv:
            print(
                "PROBE_BASELINE_REFUSE：{} 行的金额从有变空（{}）——多半是磁盘满/崩溃，"
                "不是业务改口径；确认是业务变化再加 `--allow-empty`".format(
                    len(_regressed), "、".join(sorted(_regressed)[:6])
                )
            )
            raise SystemExit(1)
        latest = newest_baseline()
        if latest is None:
            print("PROBE_BASELINE_FAIL：没有可收的基线文件")
            raise SystemExit(1)
        fresh = rerun_probe()
        if fresh is None:
            raise SystemExit(1)
        # 收编的是「刚跑出来的这一份」，且逐行与待收那份比过——两边不一致说明中间有人动过手脚。
        _, a = parse(latest)
        _, b = parse(fresh)
        diff = sorted(set(a) ^ set(b)) + [k for k in a if k in b and a[k] != b[k]]
        if diff:
            print(
                "PROBE_BASELINE_REFUSE：待收基线（{}）与刚刚重跑的结果不一致（{} 行差：{}）"
                "——基线不是这份代码跑出来的".format(
                    latest.name, len(diff), "、".join(diff[:6])
                )
            )
            fresh.unlink(missing_ok=True)
            raise SystemExit(1)
        # 头统一由这里重写：HEAD 写**收编时**的 short HEAD，TREE 用刚跑出来的真实状态。
        # round 457（review 456 P3-455-3）：fixture 里**不再写 `# HEAD` / `# TREE`**。
        # 那两行天生滞后：收编发生在提交之前，写进去的永远是上一个提交 + 本机脏树计数，
        # 而「这份账属于哪个提交」的真正证据是 `临时/now*.txt`（走只读自证的那份）。
        # fixture 只声明两件可核对的事：多少条、哪一天从哪个提交之后收的。
        cur = git("rev-parse", "--short", "HEAD").stdout.strip()
        today = __import__("datetime").date.today().isoformat()
        # round 461（review 459 P3-459-1）：`from <hash>` 记的是「收编那一刻的 HEAD」，
        # 而收编通常发生在提交之前——工作树里还带着这一轮的改动，那批数**不是**这个提交跑出来的。
        # 旧写法把两件事混成一句，review 实测抓到实例（head 写 3382605，可里面有一行只有 459 的代码能跑出来）。
        # 现在树不干净就明写 `from <hash>+dirty`：hash 是基线，`+dirty` 是说「还叠了工作树改动」。
        fresh_tree = (parse(fresh)[0].get("TREE", "") or "").strip()
        suffix = "+dirty" if fresh_tree.startswith("dirty") else ""
        lines = [
            f"# PROBES {len(b)}",
            f"# UPDATED {today} from {cur}{suffix}",
        ]
        body = fresh.read_text(encoding="utf-8").splitlines()
        rows = [ln for ln in body if ln and not ln.startswith("#")]
        # round 466（review 465 P3-465-5）：原来「收编就把旧 fixture 拷进 prev」——同一轮里
        # 第二次 `--update`（只刷头不改数据）会把 prev 也覆盖成**本轮自己**，于是 `prev`→`new`
        # 这对文件从这一轮起漂移恒为空，上一轮的真账（464 的 346 条）被自己的头刷新吃掉。
        # 现在两条：①只改头不改数据（数据行逐行相同）→ prev 一个字不动；
        # ②数据确实变了 → prev 取**上一轮的提交**（`git show <旧头 hash>:fixtures/...`），
        # 拿不到才回落到拷旧 fixture。
        old_rows = [ln for ln in FIX.read_text(encoding="utf-8").splitlines() if ln and not ln.startswith("#")]
        force_prev = "--refresh-prev" in sys.argv
        tail_msg = ""  # 尾部那句话跟着这一支真正做的事走（round 467 / 470 / 471）
        if old_rows == rows and not force_prev:
            tail_msg = "prev 未动（只刷头）"
            # round 471（review 470 P3-470-1）：这条路径原来什么都不核——数据没变就沿用磁盘上的 prev。
            # 可 prev 早可能是错的（人工手滑、老版本回落、`--refresh-prev` 忘带），之后所有「数据没变」的
            # 轮次都会把它原样传下去，下一轮 `prev`→`new` 的跨轮 diff 会把旧账当成「本轮变化」，且零提示。
            # 审查方实测：把 prev 换成 466 的 359 条（from 6b4c37f）后再 `--update --round 470` →
            # rc=0、prev 一个字没改、屏幕上一句提醒都没有。
            # 现在即使「只刷头」也比一次：磁盘 prev 与「round 本轮−1 那份基线」逐字节不同 → 重取。
            pick = prev_from_previous_round(rows)
            # review 479 §4：主调处不再绑说明文本（原 `expected, src = pick.blob, pick.src`）。
            # 要说这一行就调方法；要回抠必须显式写 `pick._src`，藏不住。
            cur_prev = PREV.read_text(encoding="utf-8") if PREV.exists() else ""
            if pick.blob is None:
                print(pick.unresolved_line())
                tail_msg = "prev 未动（只刷头，未能核对）"
            elif cur_prev == pick.blob:
                # review 473 P3-473-2：退格之后 prev 可能是 ≥2 轮前那份，再说「上一轮」就是这轮口径要消的错位。
                # review 474 P3-474-1：轮次号必须用函数返回的**值**，不许拿正则从说明里抠——
                # 抠的时候 `round ?` 会被 `\d+` 跳过、抓到「本轮 round N」，打出「差 0 轮」。
                print(pick.kept_line())
            else:
                PREV.write_text(pick.blob, encoding="utf-8")
                print(pick.stale_line())
                tail_msg = "prev 已按最近一次发布的基线重取"
        else:
            pick = prev_from_previous_round(rows)
            if pick.blob is None:
                # review 469 P3-469-1 同族：原来这里回落成「拷旧 fixture」，可旧 fixture 就是
                # 本轮的账（数据刚变）——prev 会变成自己的中间版，而且只印一句 OFF 就继续写。
                # 现在 fail-closed：一条都不写。
                print(pick.refuse_line())
                raise SystemExit(1)
            PREV.write_text(pick.blob, encoding="utf-8")
            print(pick.origin_line())
        # round 549（T28 P3-547-1）：收编**之前**把「旧基线 → 这一份」分类打出来。
        # 否则收编后的自证恒真，金额变了也看不见（547 就漏了 2 条）。
        _, old_rows_map = parse(FIX)
        _, new_rows_map = parse(fresh)
        dlines, dtally = diff_lines(old_rows_map, new_rows_map)
        print(f"PROBE_DIFF_BEFORE_UPDATE：{sum(dtally.values())} 项差异")
        for ln in dlines:
            print("  " + ln)
        if dtally["金额"]:
            print("PROBE_DIFF_AMOUNT_CHANGED：金额变了——AGENTS 必须写清是哪条判据改的、影响哪些单")
        FIX.write_text("\n".join(lines + rows) + "\n", encoding="utf-8")
        fresh.unlink(missing_ok=True)
        # round 467（review 466 P3）：prev 被保留时原来还写「旧版存入 prev」，与实际不符——
        # 话术跟着行为走，别让下一轮的人拿着这句话去 diff 一份根本没变的文件。
        if not tail_msg:
            # 数据确实变了的那一支，prev 是从上一轮提交里取出来的「旧版」。
            tail_msg = f"旧版存入 {PREV.name}"
        print(
            f"PROBE_BASELINE_UPDATED：{latest.name} 与重跑结果逐行一致，收编 {len(b)} 条 → "
            f"{FIX.relative_to(ROOT)}（HEAD {cur} / {tail_msg}）"
        )
        raise SystemExit(0)
    # review 470 P3-470-2：`--refresh-prev` 名字像独立模式，实际只是 `--update` 的修饰符；
    # 单独跑它 rc=0、什么都不做、也不出声——以为「强制刷了一次」，其实 prev 一个字节没动。
    if "--refresh-prev" in sys.argv:
        print("PROBE_FLAG_NOOP：`--refresh-prev` 是 `--update` 的修饰符，没带 `--update` 什么也没做（rc=2）")
        raise SystemExit(2)
    if explicit_round():
        print(f"PROBE_NOTE：`--round {explicit_round()}` 只对 `--update` 有意义，只读自证不看轮次")
    raise SystemExit(main())
