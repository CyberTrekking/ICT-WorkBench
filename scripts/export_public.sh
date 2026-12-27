#!/usr/bin/env bash
# D-573 要求 ②：私有仓转公开的**唯一出口**。
#
# 为什么不能直接 `git push` 到公开仓：私有历史里既有禁止路径的旧版本（config/param-field-important.tsv
# @ 1d520a9），也有写在提交信息里的品牌词。push 出去即不可撤回，改名 / 删 commit 都救不回来。
#
# 本脚本做清洗导出，保留完整演进（**不是** orphan 单提交）：
#   ① 全历史剔除禁止路径的每一个版本（不只是当前树）；
#   ② 提交信息里的品牌词就地替换为占位 `BRAND`（消息改写，提交数与拓扑不变）；
#   ③ 导出后立刻在导出副本上重跑同一把闸，打印 **导出提交数 + 两个 rc**，rc 全 0 才算可用。
#
# 用法：
#   scripts/export_public.sh               # 默认：临时目录导出→验→删（CI/日常自查用这个）
#   scripts/export_public.sh --keep        # 保留导出结果，路径打印在最后
#   scripts/export_public.sh --out DIR     # 指定输出目录（隐含 --keep）
#
# 依赖：只要 git 本体（本机无 git-filter-repo，故用 filter-branch；也正因如此不引第三方）。
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT" || exit 1

KEEP=0
OUT=""
FOR_PUBLIC=0
while [ $# -gt 0 ]; do
  case "$1" in
    --keep) KEEP=1 ;;
    # round 248 Q4：`EXPORT_PUBLIC_OK` 只是**棘轮口径**（相对基线没新增），
    # 而导出的仓带着 62 处存量品牌词——公开即违 R-03。要真公开，加这个开关。
    --for-public) FOR_PUBLIC=1 ;;
    --out) OUT="${2:-}"; KEEP=1; shift ;;
    -h|--help) sed -n '2,22p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "未知参数：$1" >&2; exit 2 ;;
  esac
  shift
done

FORBIDDEN="config/param-field-important.tsv"
# OUT 必须是绝对路径：index-filter 在克隆仓目录里执行，相对路径会指错地方。
if [ -n "$OUT" ]; then
  mkdir -p "$OUT" || exit 1
  OUT="$(cd "$OUT" && pwd)" || exit 1
fi

if [ -z "$OUT" ]; then
  mkdir -p 临时
  OUT="$(mktemp -d 临时/export-public.XXXXXX)" || exit 1
fi
cleanup() {
  if [ "$KEEP" -eq 0 ] && [ -d "$OUT" ]; then rm -rf "$OUT"; fi
}
trap cleanup EXIT

fail() { echo "EXPORT_PUBLIC_FAIL：$*" >&2; exit 1; }

src_commits=$(git rev-list --all --count)
[ "${src_commits}" -gt 0 ] || fail "源仓没有提交"

PUBLIC_ORIGIN="${PUBLIC_ORIGIN:-https://github.com/CyberTrekking/ICT-WorkBench.git}"

echo "== 克隆（--no-local 避免硬链接共用对象）=="
git clone --no-local -q . "$OUT/pub" || fail "克隆失败"
# 只保留默认 main 本地分支：去掉源仓远端跟踪引用（含历史 backup/pre-scrub 分支），
# 避免 filter-branch --all 把 backup 引用一起带进导出副本，也避免 origin 指向本地私有仓。
git -C "$OUT/pub" remote remove origin >/dev/null 2>&1 || true
git -C "$OUT/pub" for-each-ref --format='%(refname)' refs/remotes/ \
  | while read -r r; do [ -n "$r" ] && git -C "$OUT/pub" update-ref -d "$r"; done

# 路径过滤用 **icase 通配**，不是精确路径（round 247 Q3）：
#   精确路径只清 `config/param-field-important.tsv` 一种写法；
#   `Config/Param-Field-Important.tsv`、`archive/config/...` 这类变体会原样留在历史里，
#   而当时那句「残留检查」用的也是同一条精确路径——**漏清与漏检是同一个盲区**。
echo "== 脱敏/验证器自测（转义边界、非 RG 族、非 UTF-8、中性保留）=="
python3 "${ROOT}/scripts/_export_scrub.py" --self-test || fail "脱敏/验证器自测失败"

echo "== 预计算内容脱敏映射（品牌/型号 → 占位；只写导出副本）=="
SCRUB_MAP="${OUT}/scrub-map.json"
python3 "${ROOT}/scripts/_export_scrub.py" prepare "${OUT}/pub" "${SCRUB_MAP}" \
  || fail "内容脱敏映射生成失败"

echo "== 清洗①：全历史剔除任何层级、任何大小写的 ${FORBIDDEN}，并替换命中 blob =="
export FILTER_BRANCH_SQUELCH_WARNING=1
git -C "$OUT/pub" filter-branch -f \
  --index-filter "git rm -r --cached --ignore-unmatch ':(glob,icase)**/param-field-important.*' && python3 \"${ROOT}/scripts/_export_scrub.py\" apply \"${SCRUB_MAP}\"" \
  --msg-filter "python3 \"${ROOT}/scripts/_export_scrub.py\" redact-msg \"${SCRUB_MAP}\"" \
  --tag-name-filter cat -- --all >/dev/null 2>&1 || fail "filter-branch 失败"

echo "== 清洗②：压掉备份 ref、重建对象 =="
git -C "$OUT/pub" for-each-ref --format='%(refname)' refs/original/ \
  | while read -r r; do git -C "$OUT/pub" update-ref -d "$r"; done
git -C "$OUT/pub" reflog expire --expire=now --all >/dev/null 2>&1
git -C "$OUT/pub" gc --prune=now --quiet >/dev/null 2>&1 || fail "gc 失败"
git -C "$OUT/pub" remote add origin "$PUBLIC_ORIGIN" || fail "设置公开仓 origin 失败"
rem_refs=$(git -C "$OUT/pub" for-each-ref --format='%(refname)' refs/remotes/ | tr '\n' ' ')
[ -z "$rem_refs" ] || fail "导出副本仍残留远端跟踪引用：${rem_refs}"

echo "== 深度扫描（全部可达 blob 原文 + 转义/拼接归一 + 提交信息 + 对象路径）=="
deep_out=$(python3 "${ROOT}/scripts/_export_scrub.py" verify "${OUT}/pub" 2>&1)
deep_rc=$?

echo "== 验收（在导出副本上跑同一把闸 + 对象级正向扫描）=="
pub_commits=$(git -C "$OUT/pub" rev-list --all --count)
# 正向扫描：不看「某个已知路径还在不在」，而是把所有历史对象列出来找。
# 前者只能证明「这条路径没了」，后者能证明「这类文件没了」。
obj_left=$(git -C "$OUT/pub" rev-list --objects --all | grep -icE 'param-field-important' || true)
tree_left=$(git -C "$OUT/pub" ls-tree -r --name-only HEAD | grep -icE 'param-field-important' || true)

brand_rc=0
( cd "$OUT/pub" && python3 scripts/check_brand_history.py >/dev/null 2>&1 ) || brand_rc=$?
neutral_rc=0
abs_line=""
neutral_log="${OUT}/neutral.log"
( cd "$OUT/pub" && python3 scripts/check_brand_neutral.py >"$neutral_log" 2>&1 ) || neutral_rc=$?
# round 249 Q3：判据必须与工具自己写明的目标一致——工具的归零目标是「**可清两列**」，
# 「证据内」是 URL / 取证字段、删了链接打不开（R-13），「白名单」是检测器自身必须持有的正则。
# 原写法按「全量」判，等于把 29 + 43 + 13 = 85 处结构上不可清零的也算进去 —— 永不通过的开关。
# 这里改判「可清两列 = 0」，证据内 / 白名单单列出来给人确认「确实是原文引用」。
clear_line=$(grep -o '可清型号 [0-9]* / 证据内型号 [0-9]* / 可清品牌 [0-9]* / 证据内品牌 [0-9]*' "$neutral_log" | tail -1)
if [ "$neutral_rc" -ne 0 ]; then tail -12 "$neutral_log" >&2; fi
rm -f "$neutral_log"
num() { printf '%s' "$clear_line" | grep -o "$1 [0-9]*" | grep -o '[0-9]*' | head -1; }
clear_model=$(num 可清型号);  clear_model=${clear_model:-0}
evid_model=$(num 证据内型号); evid_model=${evid_model:-0}
clear_brand=$(num 可清品牌);  clear_brand=${clear_brand:-0}
evid_brand=$(num 证据内品牌); evid_brand=${evid_brand:-0}
# 历史扫描：公开仓的历史可以被 `git show` 出来，所以「当前树干净」不够。
# 正则从检测器 import，不在此处写字面（R-03：这里出现品牌词，自己就先违规）
brand_pat=$(python3 -c "import sys;sys.path.insert(0,'${ROOT}/scripts');from check_brand_neutral import BRAND_RE;print(BRAND_RE.pattern)")
model_pat=$(python3 -c "import sys;sys.path.insert(0,'${ROOT}/scripts');from check_brand_neutral import MODEL_RE;print(MODEL_RE.pattern)")
# round 251 P3①：`-i` 是硬编码在下面的调用里的（品牌加、型号不加），而这种一致性只靠人肉维护。
# 哪天有人给 MODEL_RE 加 IGNORECASE，扫描口径就和正则口径悄悄分叉，且分叉方向是**少报**。
# 所以扫之前先断言两边的 flags 对得上，对不上直接停。
pat_flags=$(python3 -c "import sys;sys.path.insert(0,'${ROOT}/scripts');import check_brand_neutral as m;print(int(bool(m.BRAND_RE.flags & 2)), int(bool(m.MODEL_RE.flags & 2)))")
# round 252 Q-A：`^` 阳性对照只证明「管道在跑」，**不证明真实正则被忠实执行**。
# 反例：`\b` 在 Python 是词边界，在 POSIX ERE 里是退格符——Python 匹配、`git grep -E` 静默归零，
# 扫描器「跑通了」却少报。所以扫之前先认一遍构造：出现 Python-only 的写法就停。
pat_ere=$(python3 "${ROOT}/scripts/_pat_ere_check.py")
[ -z "${pat_ere}" ] || fail "正则里有 POSIX ERE 不认的写法（${pat_ere}）——git grep -E 会静默少报，先改成纯 ERE 或换扫描引擎再说"
# round 253 必修：黑名单必漏。品牌首字写成 unicode 转义（如 `\uXXXX` + 「捷」）一样过静态检，Python 命中、
# `git grep -E` 把 `\u9510` 当字面 `u9510` → 一行不匹配 → 打印「历史 0」= 放行。
# 静态只能拦想得到的写法，所以再加**动态对照**：同一份内容（导出副本 HEAD 树），
# Python 的命中文件集合必须与 `git grep -l -E` 完全相等，不相等就停。
pat_equiv=$(python3 "${ROOT}/scripts/_pat_equiv_check.py" "${OUT}/pub" 2>&1)
pat_equiv_rc=$?
# round 254：**先认退出码，再认输出**。rc≠0 说明对照没跑起来（导入失败、clone 不可读、语法错），
# 这时输出可能是 traceback 也可能是空；空输出会被下一行读成「一致」——那就是「仪器坏了 = 放行」。
[ "${pat_equiv_rc}" -eq 0 ] || fail "正则语义对照没跑起来（rc=${pat_equiv_rc}：${pat_equiv}）——没对照不等于一致，先修仪器"
[ -z "${pat_equiv}" ] || fail "正则语义分叉（${pat_equiv}）——Python 与 git grep 判的不是同一件事，历史扫描结果不可信，先修正则/引擎"
[ "$pat_flags" = "1 0" ] || fail "正则 flags 与本脚本传的 -i 不一致（应为「品牌忽略大小写=1 / 型号忽略大小写=0」，实际 ${pat_flags}）——先对齐再扫，否则历史扫描会少报"
# round 250 Q1：`git log -G` 是**双向失真**的仪器——① 它按 diff 行判，把「删掉品牌词」的提交
# 也算命中（HEAD 已经干净了它还红）；② 它看不见「继承来的」：459 个提交的树里带这个词，
# 但只有 12 个提交的 diff 动过它。正确的问法是「**任何一个可达提交的树里**还有没有这个词」
# ——blob / 树级扫描，不是 diff 级。
#
# round 251 必修①：**接住退出码**。原来写 `... 2>/dev/null | wc -l`，`git grep` 坏正则时 rc=128
# 被吞掉，`wc -l` 照样打印 0 ——「扫描器坏了」「rev-list 失败」「历史真干净」三者打印同一个 0，
# 而 0 恰好是**放行**的那个值。这是 fail-open：仪器失效被读成可以公开，比多报危险得多。
# 约定：0=有命中，1=无命中，其它一律当扫描失败（不是「干净」）。
# 函数跑在 `$( )` 子壳里，**父壳变量改不动**——所以错误也走 stdout，用 `ERR ...` 前缀回报，
# 由调用方转成 hist_scan_err。别指望在函数里赋值给外面的变量，那是白写。
hist_scan_err=""
hist_brand=0
hist_model=0

# 树级扫描：$1=pattern $2=额外 flag（品牌 -i，型号无）$3=可选 mask（过滤 JSON integrity 哈希误命中）
# → echo 命中提交数，或 `ERR <原因>`
tree_scan() {
  local pat="$1" iflag="$2" mask="${3:-}" shas line rc out hits="" n=0 filtered frc
  local flag=""
  local -a chunk=()
  # 不能用「空数组 + ${extra[@]}」：macOS 自带 bash 3.2 在 set -u 下把空数组展开当 unbound，
  # 子壳 rc=1 —— 与「无命中」的 rc=1 **完全同码**，于是扫描器坏了也打印 0（就是 fail-open）。
  [ -n "$iflag" ] && flag="$iflag"
  if ! shas=$(git -C "$OUT/pub" rev-list --all 2>/dev/null); then
    echo "ERR rev-list --all 失败"; return 0
  fi
  [ -n "$shas" ] || { echo 0; return 0; }
  # 分块：2.4 万提交量级下 $(rev-list --all) 会撞 ARG_MAX，一次塞 200 个。
  chunk=()
  while IFS= read -r line; do
    chunk+=("$line"); n=$((n+1))
    if [ "$n" -ge 200 ]; then
      rc=0
      out=$(git -C "$OUT/pub" grep -l ${flag} -E "$pat" "${chunk[@]}" 2>/dev/null) || rc=$?
      case "$rc" in
        0)
          if [ -n "$mask" ]; then
            filtered=$(printf '%s\n' "$out" | python3 "${ROOT}/scripts/_hist_hit_filter.py" "$OUT/pub" "$pat" "$flag" 2>/dev/null)
            frc=$?
            [ "$frc" -eq 0 ] || { echo "ERR 历史命中过滤失败（rc=${frc}）"; return 0; }
            hits="${hits}${filtered}"$'\n'
          else
            hits="${hits}${out}"$'\n'
          fi
          ;;
        1) ;;  # 无命中，正常
        *) echo "ERR git grep 退出码 ${rc}（正则或仓库有问题，不是「干净」）"; return 0 ;;
      esac
      chunk=(); n=0
    fi
  done <<< "$shas"
  if [ "$n" -gt 0 ]; then
    rc=0
    out=$(git -C "$OUT/pub" grep -l ${flag} -E "$pat" "${chunk[@]}" 2>/dev/null) || rc=$?
    case "$rc" in
      0)
        if [ -n "$mask" ]; then
          filtered=$(printf '%s\n' "$out" | python3 "${ROOT}/scripts/_hist_hit_filter.py" "$OUT/pub" "$pat" "$flag" 2>/dev/null)
          frc=$?
          [ "$frc" -eq 0 ] || { echo "ERR 历史命中过滤失败（rc=${frc}）"; return 0; }
          hits="${hits}${filtered}"$'\n'
        else
          hits="${hits}${out}"$'\n'
        fi
        ;;
      1) ;;
      *) echo "ERR git grep 退出码 ${rc}（正则或仓库有问题，不是「干净」）"; return 0 ;;
    esac
  fi
  printf '%s' "$hits" | cut -d: -f1 | sort -u | sed '/^$/d' | wc -l | tr -d ' '
}

# 解析必须写在**父壳**里：`num_or_err` 若也塞进 `$( )`，它赋的 hist_scan_err 同样出不来。
scan_b=$(tree_scan "$brand_pat" "-i" "mask")
case "$scan_b" in
  ''|*[!0-9]*) hist_scan_err="${scan_b#ERR }"; hist_brand=0 ;;
  *) hist_brand="$scan_b" ;;
esac
scan_m=$(tree_scan "$model_pat" "" "mask")
case "$scan_m" in
  ''|*[!0-9]*) [ -n "$hist_scan_err" ] || hist_scan_err="${scan_m#ERR }"; hist_model=0 ;;
  *) hist_model="$scan_m" ;;
esac
# round 251 必覆①补丁：**阳性对照**。`^` 能命中任何文本行；如果它都返回 0，
# 说明扫描管道没跑起来（而不是仓库干净）。rc 语义在坏 shell 下会撞车，这条才分得开。
ctrl=$(tree_scan "^" "")
case "$ctrl" in
  ''|*[!0-9]*) [ -n "$hist_scan_err" ] || hist_scan_err="${ctrl#ERR }" ;;
  *) [ "$ctrl" -gt 0 ] || hist_scan_err="阳性对照（pattern ^）命中 0——扫描管道没跑起来，不是仓库干净" ;;
esac
hist_brand=${hist_brand:-0}
hist_model=${hist_model:-0}
hist_hits=$((hist_brand + hist_model))

cat <<EOF

导出提交数：${src_commits}（源） → ${pub_commits}（导出）
禁止路径残留对象（全历史对象级扫描）：${obj_left}
禁止路径残留（当前树）：${tree_left}
check_brand_history.py rc=${brand_rc}
check_brand_neutral.py rc=${neutral_rc}（棘轮口径：相对基线没新增）
当前树：可清型号 ${clear_model} / 可清品牌 ${clear_brand}（公开要求两者都为 0）
当前树：证据内型号 ${evid_model} / 证据内品牌 ${evid_brand}（URL 取证字段，需人工确认为原文引用，不进机检）
历史扫描（树级）：品牌命中 ${hist_brand} 个提交 / 型号命中 ${hist_model} 个提交（任一可达提交的树含该词）
历史扫描自检：${hist_scan_err:-OK（git grep 退出码全为 0/1，未出现仪器错误）}
正则语义对照：${pat_equiv:-OK（HEAD 树上 Python 与 git grep -E 的命中文件集合完全相等）}
深度扫描：${deep_out}
导出副本 origin：$(git -C "$OUT/pub" remote get-url origin)
导出副本引用：$(git -C "$OUT/pub" for-each-ref --format="%(refname)" | tr "\n" " ")
EOF
[ "${deep_rc}" -eq 0 ] || fail "深度扫描未过（rc=${deep_rc}）：${deep_out}"


# 导出后完整性校验①：二进制文件必须逐字节没被脱敏器碰过（压缩流里的偶然 ASCII 不是型号）
binary_mismatch=""
while IFS= read -r rel; do
  case "${rel##*.}" in
    PNG|png|jpg|jpeg|gif|ico|icns|woff|woff2|ttf|otf|xlsx|zip|gz|db|sqlite|dmg|exe|deb|mp3|mp4|pdf|bin) ;;
    *) continue ;;
  esac
  src_sha=$(git -C "$ROOT" rev-parse "HEAD:$rel" 2>/dev/null || echo missing)
  pub_sha=$(git -C "$OUT/pub" rev-parse "HEAD:$rel" 2>/dev/null || echo missing)
  [ "$src_sha" = "$pub_sha" ] || binary_mismatch="${binary_mismatch}${rel};"
done < <(git -C "$OUT/pub" ls-tree -r --name-only HEAD | grep -E '\.(PNG|png|jpg|jpeg|gif|ico|icns|woff|woff2|ttf|otf|xlsx|zip|gz|db|sqlite|dmg|exe|deb|mp3|mp4|pdf|bin)$' || true)
[ -z "${binary_mismatch}" ] || fail "导出副本二进制文件与源仓库字节不一致：${binary_mismatch}"

# 导出后完整性校验②：PNG 可解压、Python 可编译、JSON 可解析
python3 "${ROOT}/scripts/_export_validate.py" "$OUT/pub" || fail "导出副本完整性校验失败（PNG/Python/JSON/JS）"
python3 "${ROOT}/scripts/_export_validate.py" --all-history "$OUT/pub" || fail "导出副本全历史完整性校验失败（唯一 PNG/Python）"

[ "${pub_commits}" -gt 1 ] || fail "导出成了单提交（orphan），违背保留演进"
[ "${pub_commits}" -eq "${src_commits}" ] || fail "提交数变了（演进被压扁）：${src_commits} → ${pub_commits}"
# 注意：提交数守恒只证明「没丢提交」，**不证明内容干净**——变体路径可以一条不少地留在历史里。
# 真正说话的判据是下面两条正向扫描。
[ "${obj_left}" -eq 0 ] || fail "禁止路径仍有 ${obj_left} 个历史对象残留（含变体路径）"
[ "${tree_left}" -eq 0 ] || fail "禁止路径仍在当前树（${tree_left} 处）"
[ "${brand_rc}" -eq 0 ] || fail "导出副本品牌历史检查未过（rc=${brand_rc}）"
[ "${neutral_rc}" -eq 0 ] || fail "导出副本当前树品牌检查未过（rc=${neutral_rc}）"
# round 251 必修① 的落点：扫描没跑成 ≠ 历史干净。仪器坏了必须红，不许沉默放行。
[ -z "${hist_scan_err}" ] || fail "历史扫描没跑成：${hist_scan_err}——这不是「历史干净」，是扫描器失效，不许当通过"

if [ "${FOR_PUBLIC}" -eq 1 ]; then
  unmet=""
  [ "${clear_model}" -eq 0 ] || unmet="${unmet} 可清型号=${clear_model};"
  [ "${clear_brand}" -eq 0 ] || unmet="${unmet} 可清品牌=${clear_brand};"
  [ -z "${hist_scan_err}" ] || unmet="${unmet} 历史扫描失败=${hist_scan_err};"
  [ "${hist_hits}" -eq 0 ] || unmet="${unmet} 历史命中=${hist_hits}（品牌 ${hist_brand} + 型号 ${hist_model} 个提交）;"
  if [ -z "${unmet}" ]; then
    echo "EXPORT_PUBLIC_OK（--for-public）：可清两列为 0、历史扫描为 0，可作为公开仓推送源"
  else
    fail "公开前置未成立：${unmet} ——棘轮口径过不等于能公开。详见 AGENTS.md D-573 ⑪。"
  fi
else
  echo "EXPORT_PUBLIC_OK（默认口径）：清洗逻辑可用；**这不等于可公开**，公开请用 --for-public"
fi
[ "${KEEP}" -eq 1 ] && echo "导出结果保留在：$OUT/pub"
exit 0
