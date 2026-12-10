"""动态对照：同一条正则，Python 与 `git grep -E` 在**同一份内容**上必须给出同样的判定。

为什么必须有这一层（round 253 必修）：
静态黑名单只能拦住想得到的写法。`\\b` 被拦住了，但 `\BRAND`（「锐」写成 unicode 转义）一样
能过检——Python 认成「BRAND」并命中，`git grep -E` 把 `\\u9510` 当字面 `u9510`，一行都匹配不上。
结果就是「扫描器跑通了、打印历史 0」，而 0 正是放行的值。黑名单挡不住这一类，只有实测语义。

做法：只比对 HEAD 当前树（不是全部历史），扩展名白名单内逐个文本对象，
Python `re` 找出的命中文件集合 与 `git grep -l -E` 的命中文件集合 必须相等。
不相等就打印两边数量差异并非零退出——宁可拦住导出，也不许「安静地少报」。

用法：`python3 scripts/_pat_equiv_check.py <仓库路径>`；无问题打空行、rc=0，**有问题 rc=1 并打印**。
自检：`--probe-pattern '<正则>'` 用给定正则跑同一套对照，用来证明「分叉真的会被抓出来」——
拿一条已知会分叉的写法（如把品牌首字写成 unicode 转义）去跑，必须打印分叉并 rc=1；
若它照样打空行，说明对照没接对，别信它。
"""
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from check_brand_neutral import BRAND_RE, MODEL_RE  # noqa: E402

# 只比文本类；二进制（图片、sqlite）两边的处理本来就不同，混进来只会制造假警报。
EXTS = (".rs", ".md", ".py", ".sh", ".json", ".tsv", ".yaml", ".yml", ".toml", ".txt", ".csv", ".html", ".css", ".js")
GLOBS = ["*" + e for e in EXTS]


def head_texts(repo: str) -> dict:
    """HEAD 里所有白名单文本对象 → 内容（一次 cat-file --batch，不做 N 次进程）。"""
    names = subprocess.run(
        ["git", "-C", repo, "ls-tree", "-r", "--name-only", "-z", "HEAD"],
        capture_output=True, check=True,
    ).stdout.decode("utf-8", "replace").split("\0")
    keep = [n for n in names if n and n.endswith(EXTS)]
    if not keep:
        return {}
    inp = "".join(f"HEAD:{n}\n" for n in keep).encode()
    raw = subprocess.run(
        ["git", "-C", repo, "cat-file", "--batch"],
        input=inp, capture_output=True, check=True,
    ).stdout
    out, i = {}, 0
    for n in keep:
        nl = raw.find(b"\n", i)
        header = raw[i:nl].split()
        if len(header) < 3 or header[1] == b"missing":
            i = nl + 1
            continue
        size = int(header[2])
        body = raw[nl + 1: nl + 1 + size]
        out[n] = body.decode("utf-8", "replace")
        i = nl + 1 + size + 1
    return out


def main() -> int:
    if len(sys.argv) < 2:
        print("用法：_pat_equiv_check.py <仓库路径>")
        return 2
    repo = sys.argv[1]
    pairs = [("BRAND_RE", BRAND_RE, True), ("MODEL_RE", MODEL_RE, False)]
    if len(sys.argv) >= 4 and sys.argv[2] == "--probe-pattern":
        # 自检通道：换成给定正则跑一遍，证明分叉能被抓出来；不改变默认口径。
        pairs = [("PROBE", re.compile(sys.argv[3], re.IGNORECASE), True)]
    texts = head_texts(repo)
    problems = []
    # 口径必须和真实扫描一致：品牌那路带 -i，型号不带（正则自身 flags 决定，不由人记）。
    for name, rx, i_flag in pairs:
        py_hits = {p for p, t in texts.items() if rx.search(t)}
        try:
            cmd = ["git", "-C", repo, "-c", "core.quotepath=false", "grep", "-l"]
            if i_flag:
                cmd.append("-i")
            cmd += ["-E", rx.pattern, "HEAD", "--", *GLOBS]
            grep_out = subprocess.run(cmd,
                capture_output=True,
            ).stdout.decode("utf-8", "replace")
        except Exception as e:  # noqa: BLE001
            problems.append(f"{name} git grep 调不起来：{e}")
            continue
        grep_hits = {ln.split(":", 1)[1] for ln in grep_out.splitlines() if ":" in ln}
        if py_hits != grep_hits:
            only_py = sorted(py_hits - grep_hits)[:3]
            only_git = sorted(grep_hits - py_hits)[:3]
            problems.append(
                f"{name} 语义分叉：Python {len(py_hits)} 个文件 / git-grep-E {len(grep_hits)} 个文件"
                + (f"；只在 Python 命中 {only_py}" if only_py else "")
                + (f"；只在 grep 命中 {only_git}" if only_git else "")
            )
    print("; ".join(problems))
    # 有分叉就 rc=1：父脚本要能区分「一致」「分叉」「对照根本没跑起来」三种情况。
    return 1 if problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
