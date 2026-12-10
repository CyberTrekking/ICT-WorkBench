"""检查品牌 / 型号正则里有没有 POSIX ERE 不认、或语义不同的写法。

为什么要有这个：导出脚本用 `git grep -E` 扫历史，而两个正则都是 **Python** 正则。
`\b` 是典型分歧——Python 认「词边界」，POSIX ERE 里 `\b` 是退格符，于是 Python 匹配、
`git grep -E` 安静地返回 0。扫描器「跑通了」，结果却是少报，而少报正是「历史干净」的样子。

`^` 阳性对照挡不住这类：它证明管道活着，不证明这条正则被忠实执行。所以这里静态认一遍构造。

输出：没有问题就打空行；有问题打 `名字 含 token1,token2`（多个用 `; ` 连）。
纯只读，不碰仓库。
"""
import sys
import os

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from check_brand_neutral import BRAND_RE, MODEL_RE  # noqa: E402

# POSIX ERE 不认识或语义不同的：字符类转义、断言、内联 flag、非贪婪量词。
BAD = [
    "\\b", "\\B", "\\d", "\\D", "\\s", "\\S", "\\w", "\\W", "\\A", "\\Z",
    "(?", "*?", "+?", "??",
]


def main() -> int:
    msgs = []
    for name, pat in (("BRAND_RE", BRAND_RE.pattern), ("MODEL_RE", MODEL_RE.pattern)):
        hit = [t for t in BAD if t in pat]
        if hit:
            msgs.append(name + " 含 " + ",".join(hit))
    print("; ".join(msgs))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
