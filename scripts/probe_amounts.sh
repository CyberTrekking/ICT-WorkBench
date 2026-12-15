#!/bin/bash
# 探针金额基线（从 临时/probe_amounts.sh 迁入仓库：语料已脱敏进 fixtures/probes，D-760）
#
# 为什么要迁：417 份探针语料原来只在 临时/，仓库里只有基线。别人拿到仓库看得见金额、
# 拿不到输入——「可复现」押在某一台机器上。现在语料（脱敏）+ 脚本 + 基线都在仓库里。
#
# 用法：
#   bash scripts/probe_amounts.sh -o /tmp/now.txt           # 默认跑 fixtures/probes
#   PROBES_DIR=临时/probes bash scripts/probe_amounts.sh    # 跑本机原语料（含真实型号）
#   python3 scripts/check_probe_baseline.py --diff          # 与 fixtures/probe-baseline.txt 比
#
# **两份基线，别混用**：
#   fixtures/probe-baseline.txt               = 本机原语料（含真实型号），门禁用这份
#   fixtures/probe-baseline-desensitized.txt  = 脱敏语料（34 份型号换成 MDL-xxxx）
# 脱敏那 34 份会走「库外型号」分支，金额**不可逐字对账**；其余 383 份应完全一致。
# round 533（T28 P2-528-1）：第 5 列 `e:<sha6>` = 连接表父子边全集的哈希（拓扑判据）。
# round 550（T28 P3-547-1）：`e:` 原来哈希的是**整行连接文案**（含口数与「跨过没选出的层」标记），
# 于是往品类表加两行整机就把 385/417 行掀翻——拓扑判据被候选池污染，真出拓扑回归时淹在噪声里。
# 现在拆成两列：`e:` 只哈希「父 → 子」标签对（拓扑），`c:` 哈希每条的「口数与口型」（产能）。
E0=$(python3 -c "import hashlib;print(hashlib.sha256(b'').hexdigest()[:6])")
C0=$E0
# round 336（收 review 必修 P3-334）：
# ① 文件头落一行 `# HEAD <sha>`，让每份 base 自带「这是哪个提交跑出来的」；
# ② 金额列固定成 `n|a/b/c`（去掉「合计成本」四个字，避免同一份基线里两种格式）。
# round 339：排序按字节序固定。macOS 的本地化 collation 会把「层-次 / 层级」这类中文名
# 判成等价键，两次跑的相对顺序会漂——diff 里冒出「只换了行序」的假差异。
export LC_ALL=C
cd /Users/CyberTrek/Coding/WorkBench
# round 344（收 review 343 建议）：先断言 .local 顶层名单齐不齐。缺一份就停，
# 免得「只复制 db + 品类表」的 worktree 跑出一堆假差异还拿去当结论（343 实测 114 行）。
# round 345（收 review 344 nits）：PROBE_ROOT 可能给相对路径，先归一成绝对路径——
# 这行前面已经 `cd` 到仓库根，相对路径若不补前缀就会指到别处去。
PROBE_ROOT="${PROBE_ROOT:-$PWD}"
case "$PROBE_ROOT" in /*) ;; *) PROBE_ROOT="$PWD/$PROBE_ROOT" ;; esac
PROBES_DIR="${PROBES_DIR:-$PROBE_ROOT/fixtures/probes}"
case "$PROBES_DIR" in /*) ;; *) PROBES_DIR="$PROBE_ROOT/$PROBES_DIR" ;; esac
if [ ! -d "$PROBES_DIR" ]; then
  echo "PROBE_DIR_FAIL：语料目录不存在：$PROBES_DIR" >&2
  exit 1
fi
# round 447（review 446 P3-446-3）：依赖检查成功时**不出声**。
# 446 的基线里多出的那行 `PROBE_DEPS_OK` 就是它打出来的——生成时用了 `2>&1`，
# 一行 banner 让 304 变 305，逐条比对时变成一个「只有新基线才有」的键。
dep_out=$(bash scripts/check_probe_deps.sh "$PROBE_ROOT" 2>&1) || {
  printf '%s\n' "$dep_out" >&2
  exit 1
}

# round 439（P3-438-3 建议）：只抓金额等于对提示文案全盲——改一句提示探针照样零差异。
# 每行加提示指纹 h:<端口富余|⚠|不可交付|不含|偏离|上联已占满|降速|主备|向上取整> 九个计数，顺序固定。
# round 441（P3-440-1）：计数口径从「裸词出现次数」改成「整行去重后的条数」（由 scripts/prompt_fingerprint.py 算），
# 措辞微调不再改数字，同一句在多档区重复打印也只算一次。
# round 440（P3-439-1）：四类指纹把「[偏离] 能力富余 / 上联已占满 / 降速 / 主备 / 向上取整」全漏在网外，
# 删掉这些提示探针照样全绿——比没指纹更危险。
# round 447（review 446 P3-446-3）：**行数必须等于探针份数**。
# 446 的基线里混进过一行 `PROBE_DEPS_OK`（生成时 2>&1 把依赖检查并进了 stdout），
# 304 变 305，逐条比对时多出一个「只有新基线才有的键」——这已经是第 6 次「脚本自己说假话」。
# 所以输出先收进变量、数清 `|` 行，少了多了都当场退出，不许写完才被人发现。
# round 452（review 450 P2-450-2 / 451 P2-451-3）：**文本探针**。
# 判类（`looks_like_ap`）只活在文本解析里，可两轮探针都是手写 `class:"ap"` 的 JSON，
# 于是同一批道具在判类修好前后跑出 diff 0 行——谁把判类删了，探针一条都不红。
# 现在 `临时/probes/*.txt` 走「parse_demand_text → plan_network」两步，判类才算进了端到端基线。
body=$(
for f in "$PROBES_DIR"/*.json "$PROBES_DIR"/*.txt; do
  [ -e "$f" ] || continue
  # 注：这里不能用 case——macOS 自带 bash 3.2 在 `$( … )` 里遇到 case 分支的 `)` 会当场报
  # 「syntax error near unexpected token `;;`」（已最小复现）。改用后缀判断。
  if [ "${f%.txt}" != "$f" ]; then
      n=$(basename "$f" .txt)
      j="${TMPDIR:-/tmp}/probe_txt_$$_$n.json"
      # round 529（D-666）：文本路径带上品类端口能力表（与真机同一份配置），
      # 否则「接不接得了」这条判据在探针里永远走不到。
      ./target/debug/parse_demand_text --text "$(cat "$f")" --out "$j" --capacity .local/port-capacity.tsv >/dev/null 2>&1
      if [ ! -s "$j" ]; then
        # `*_err.txt`：故意留的「应当配不出来」的探针（比如只写了 CAPWAP、没写端口的交换机）。
        # 这类句子的正确行为是「问客户」而不是「按别的品类报价」，所以把错误行本身记进基线：
        # 哪天它又开始出方案（错品类带价），这一行就会变，门禁就红。
        if [ "${n%_err}" != "$n" ]; then
          # round 456（review 454 P3）：原来记「ERR:【配不出来】+ 24 字话术」，
          # 话术一改基线就假红。只记「这句配不出来」这个事实本身；
          # 真要出声（错品类带价）时这里会变成 PLAN:…，门禁照样红。
          if ./target/debug/parse_demand_text --text "$(cat "$f")" 2>&1 | grep -q '配不出来'; then
            echo "$n|ERR|-|n0|e:$E0|c:$C0"
          else
            echo "$n|PLAN:出方案了（这句应当拒答）|-|n0|e:$E0|c:$C0"
          fi
          rm -f "$j"
          continue
        fi
        # round 457（review 456 §4）：文本探针解析不出 JSON 时原来直接 exit 1，
        # 于是「本轮该句从配不出来变成能配」这种**最想看的差异**，会让整份基线一条都不落盘，
        # 双侧对比根本做不了（审查方实测：455 侧 6 条新探针触发 PROBE_FRAME_FAIL）。
        # 现在统一记 `ERR` 行——它和 `*_err.txt` 用的是同一个合法值，含义就是「这句没出方案」。
        # 真正的解析崩溃仍然会在 stderr 里吵，但不再毁掉整份基线。
        echo "$n|ERR|-|n0|e:$E0|c:$C0"
        rm -f "$j"
        continue
      fi
      out=$(./target/debug/plan_network --demand "$j" --db .local/ictwb.db --class-file .local/device-class.tsv 2>&1)
      rc=$?
      # round 465（review 464 P3-464-1）：只改提示、不改金额的修复，探针原来全盲
      # （两侧金额与九类指纹同值，diff 0 行）。这里把 demand 里 parse_notes 的条数记成第 4 列，
      # 「凭空出交换机但加了提示」这种修复才算看得见；提示条数变了门禁会红。
      nc=$(python3 -c "import json,sys;d=json.load(open(sys.argv[1]));print(len(d.get('parse_notes') or []))" "$j" 2>/dev/null || echo 0)
      rm -f "$j"
  else
      n=$(basename "$f" .json)
      out=$(./target/debug/plan_network --demand "$f" --db .local/ictwb.db --class-file .local/device-class.tsv 2>&1)
      rc=$?
      nc=$(python3 -c "import json,sys;d=json.load(open(sys.argv[1]));print(len(d.get('parse_notes') or []))" "$f" 2>/dev/null || echo 0)
  fi
  a=$(printf '%s' "$out" | grep -o '合计成本 [0-9,]*' | head -3 | sed 's/合计成本 //' | tr '\n' '/' | sed 's#/$##')
  # round 559（T28 P3-558-1）：**金额列为空就当跑挂了，不许记成基线**。
  # 558 收编时磁盘满，plan_network 写临时文件失败、照样退出、照样没有「合计成本」，
  # 脚本照常写「空金额 + e3b0c4」，行数还是 417——T28 与我各撞到一次（54 行假 diff）。
  # 这种空行一旦被 `--update` 收编，门禁就永久失真。`*_err` 探针是唯一合法例外：
  # 它本来就该「配不出来」，走上面的分支，到不了这里。
  # 注：这里不能用 case——macOS 自带 bash 3.2 在 `$( … )` 里遇到 case 分支的 `)` 会当场报
  # syntax error（本脚本头部的注已经踩过一次），改用 grep 判。
  #
  # 判据不是「金额为空」（不少探针本来就该「配不出来」，金额天然为空），而是
  # **崩溃特征**：退出码非 0、panic、或磁盘写失败。558 收编时磁盘满，
  # plan_network 照样退出 0、照样没有「合计成本」，被记成合法空行——这种行一旦
  # `--update` 收编，门禁就永久失真（T28 与我各撞到一次，54 行假 diff）。
  # 退出码也不能当崩溃信号：`r519-rate-semi-porttail` 这种本来就该「配不出来」的行走 exit 2。
  if printf '%s' "$out" | grep -qE 'panicked at|No space left on device|os error 28'; then
    echo "PROBE_ROW_FAIL：$n 跑挂了（退出码 $rc）——本次不输出基线" >&2
    printf '%s\n' "$out" | tail -5 >&2
    exit 1
  fi
  h=$(printf '%s' "$out" | python3 scripts/prompt_fingerprint.py --no-hash)
  # round 533（T28 P2-528-1）：措辞类指纹只看「这句话在不在」，看不出**接在谁下面**——
  # 把「8口接入层交换机」换成「智能网核心交换机」，指纹一字不变（T28 实测）。
  # 这里补第 5 列 `e:<sha6>`：连接表里所有「子 → 父」边排序去重后取哈希。
  # 措辞微调不动它，父子关系一变就红。
  ec=$(printf '%s' "$out" | python3 -c "
import sys, hashlib
topo, cap = set(), []
for ln in sys.stdin:
    if '→' not in ln:
        continue
    # round 550 实测：选型统计那几行（句首是「· 出口路由器（要 1 台）→ 淘汰 203 …」）
    # 也用这个箭头，被一起算进「边」——于是往品类表加两行整机，417 行里 385 行的 e 全变，
    # 变的其实是「可选/淘汰」的条数，不是父子关系。只认真正的连接行：缩进四个空格、右边带「N 个」。
    if ln.lstrip().startswith('·'):
        continue
    left, _, right = ln.partition('→')
    if ' 个' not in right:
        continue
    parent = left.strip()
    # round 553（T28 P3-550-2）：原来取**第一个**全角括号当端口段，层名自己带括号时
    # （「办公楼（A 栋）核心」）就会把名字碎片装进 c:，还把 A 栋/B 栋两个父塌成同一个「办公楼」。
    # 现在只认内容以「N 个」开头的括号——那才是连接行里的端口段（输出格式固定是「（N 个电口 / 光口）」）。
    import re
    m = re.search(r'（(\d+(?:\.\d+)?) 个', right)
    if m:
        child = right[:m.start()].strip()
        tail = right[m.start() + 1:].split('）', 1)[0]
    else:
        child = right.split('（', 1)[0].strip()
        tail = ''
    topo.add(parent + '->' + child)
    cap.append(child + '@' + tail.strip())
print(hashlib.sha256('\n'.join(sorted(topo)).encode()).hexdigest()[:6]
      + ' c:' + hashlib.sha256('\n'.join(sorted(cap)).encode()).hexdigest()[:6])
")
  e=${ec%% *}
  c=${ec##* }
  echo "$n|$a|$h|n$nc|e:$e|$c"
done | sort
)
frames=$(ls "$PROBES_DIR"/*.json "$PROBES_DIR"/*.txt 2>/dev/null | wc -l | tr -d ' ')
rows=$(printf '%s\n' "$body" | grep -c '|')
# round 448（review 447 P3-447-1）：**先判后打**。
# 447 是先 printf 再判——注入噪声时退出码确实是 1，可那 305 行已经原封不动写进了 stdout，
# `> 临时/nowX.txt` 这种用法下坏基线照样落盘，唯一信号是退出码（还没人看）。
# 现在不通过就一行都不打：宁可没有基线文件，也不给一份「看起来像基线」的坏文件。
if [ "$rows" -ne "$frames" ]; then
  echo "PROBE_FRAME_FAIL：探针 $frames 份、基线 $rows 行——多出来的是命令噪声，少了的是跑挂了（本次不输出基线）" >&2
  exit 1
fi
# round 449（review 448 P3-448-2）：`> 临时/nowX.txt` 在脚本启动**之前**就已经把目标文件截断了——
# 448 挡住的是「假基线像真的」，没挡住「坏跑把上一份好基线毁成 0 字节」（review 448 实测：
# 先写一份 GOOD-BASELINE、再让坏跑重定向同一路径，文件变成 0 字节 0 行）。
# 所以正路是交给脚本自己收路径：`-o 文件` → 先写同目录临时文件，判过了再 mv；
# 判不过就 rm 临时文件、原基线一个字都不动。
# round 452（review 451 P3-451-1）：451 那份基线头里写着 `# HEAD afec1cf`，可当轮提交是 `df9aa51`——
# 346 行数据一个字没错，错的是「这份基线属于哪个提交」这句话本身。
# 根因是基线在**提交前**生成：那时工作树是脏的，HEAD 只能指向上一个提交。
# 现在把头写成两行：`# HEAD <上一提交>` ＋ `# TREE clean|dirty+N`，脏就是脏，不许含糊；
# 再由 `scripts/check_probe_baseline.py` 在 CI 里机检「dirty 声称」与「HEAD 是否存在」。
# round 454（review 452 P3-452-2）：`dirty+2` 一直是「两个基线文件自己」，没有信息量。
# 计数排除 `临时/` 与基线文件本身——剩下的才是真正改了代码/文档。
_tree_changes=$(git status --porcelain -- . ':(exclude)临时' ':(exclude)fixtures/probe-baseline*' 2>/dev/null)
if [ -z "$_tree_changes" ]; then
  tree="clean"
else
  tree="dirty+$(printf '%s\n' "$_tree_changes" | grep -c .)"
fi
full=$(printf '# HEAD %s\n# TREE %s\n# PROBES %s\n%s\n' "$(git rev-parse --short HEAD)" "$tree" "$frames" "$body")
if [ "${1:-}" = "-o" ] && [ -n "${2:-}" ]; then
  tmp="$2.new.$$"
  printf '%s\n' "$full" > "$tmp" || { echo "PROBE_WRITE_FAIL：写不了 $tmp" >&2; exit 1; }
  mv -f "$tmp" "$2"
  echo "PROBE_BASE_OK：$frames 条写入 $2" >&2
else
  printf '%s\n' "$full"
fi
