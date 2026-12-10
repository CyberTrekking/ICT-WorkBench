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

echo "== 克隆（--no-local 避免硬链接共用对象）=="
git clone --no-local -q . "$OUT/pub" || fail "克隆失败"

# 路径过滤用 **icase 通配**，不是精确路径（round 247 Q3）：
#   精确路径只清 `config/param-field-important.tsv` 一种写法；
#   `Config/Param-Field-Important.tsv`、`archive/config/...` 这类变体会原样留在历史里，
#   而当时那句「残留检查」用的也是同一条精确路径——**漏清与漏检是同一个盲区**。
echo "== 清洗①：全历史剔除任何层级、任何大小写的 $FORBIDDEN =="
export FILTER_BRANCH_SQUELCH_WARNING=1
git -C "$OUT/pub" filter-branch -f \
  --index-filter "git rm -r --cached --ignore-unmatch ':(glob,icase)**/param-field-important.*'" \
  --msg-filter "python3 \"${ROOT}/scripts/_redact_brand_msg.py\"" \
  --tag-name-filter cat -- --all >/dev/null 2>&1 || fail "filter-branch 失败"

echo "== 清洗②：压掉备份 ref、重建对象 =="
git -C "$OUT/pub" for-each-ref --format='%(refname)' refs/original/ \
  | while read -r r; do git -C "$OUT/pub" update-ref -d "$r"; done
git -C "$OUT/pub" reflog expire --expire=now --all >/dev/null 2>&1
git -C "$OUT/pub" gc --prune=now --quiet >/dev/null 2>&1 || fail "gc 失败"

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
( cd "$OUT/pub" && python3 scripts/check_brand_neutral.py >/tmp/exp_neutral.log 2>&1 ) || neutral_rc=$?
# round 249 Q3：判据必须与工具自己写明的目标一致——工具的归零目标是「**可清两列**」，
# 「证据内」是 URL / 取证字段、删了链接打不开（R-13），「白名单」是检测器自身必须持有的正则。
# 原写法按「全量」判，等于把 29 + 43 + 13 = 85 处结构上不可清零的也算进去 —— 永不通过的开关。
# 这里改判「可清两列 = 0」，证据内 / 白名单单列出来给人确认「确实是原文引用」。
clear_line=$(grep -o '可清型号 [0-9]* / 证据内型号 [0-9]* / 可清品牌 [0-9]* / 证据内品牌 [0-9]*' /tmp/exp_neutral.log | head -1)
num() { printf '%s' "$clear_line" | grep -o "$1 [0-9]*" | grep -o '[0-9]*' | head -1; }
clear_model=$(num 可清型号);  clear_model=${clear_model:-0}
evid_model=$(num 证据内型号); evid_model=${evid_model:-0}
clear_brand=$(num 可清品牌);  clear_brand=${clear_brand:-0}
evid_brand=$(num 证据内品牌); evid_brand=${evid_brand:-0}
# 历史扫描：公开仓的历史可以被 `git show` 出来，所以「当前树干净」不够。
# 用 -G（正则）扫每个提交引入/删除的内容，命中即这条历史里出现过品牌词或真实型号。
# 正则从检测器 import，不在此处写字面（R-03：这里出现品牌词，自己就先违规）
brand_pat=$(python3 -c "import sys;sys.path.insert(0,'${ROOT}/scripts');from check_brand_neutral import BRAND_RE;print(BRAND_RE.pattern)")
model_pat=$(python3 -c "import sys;sys.path.insert(0,'${ROOT}/scripts');from check_brand_neutral import MODEL_RE;print(MODEL_RE.pattern)")
hist_hits=0
hist_brand=$(git -C "$OUT/pub" log --all --format=%H -i -G"${brand_pat}" | wc -l | tr -d ' ')
hist_model=$(git -C "$OUT/pub" log --all --format=%H -G"${model_pat}" | wc -l | tr -d ' ')
hist_hits=$((hist_brand + hist_model))

cat <<EOF

导出提交数：${src_commits}（源） → ${pub_commits}（导出）
禁止路径残留对象（全历史对象级扫描）：${obj_left}
禁止路径残留（当前树）：${tree_left}
check_brand_history.py rc=${brand_rc}
check_brand_neutral.py rc=${neutral_rc}（棘轮口径：相对基线没新增）
当前树：可清型号 ${clear_model} / 可清品牌 ${clear_brand}（公开要求两者都为 0）
当前树：证据内型号 ${evid_model} / 证据内品牌 ${evid_brand}（URL 取证字段，需人工确认为原文引用，不进机检）
历史扫描：品牌命中 ${hist_brand} 个提交 / 型号命中 ${hist_model} 个提交
EOF


[ "${pub_commits}" -gt 1 ] || fail "导出成了单提交（orphan），违背保留演进"
[ "${pub_commits}" -eq "${src_commits}" ] || fail "提交数变了（演进被压扁）：${src_commits} → ${pub_commits}"
# 注意：提交数守恒只证明「没丢提交」，**不证明内容干净**——变体路径可以一条不少地留在历史里。
# 真正说话的判据是下面两条正向扫描。
[ "${obj_left}" -eq 0 ] || fail "禁止路径仍有 ${obj_left} 个历史对象残留（含变体路径）"
[ "${tree_left}" -eq 0 ] || fail "禁止路径仍在当前树（${tree_left} 处）"
[ "${brand_rc}" -eq 0 ] || fail "导出副本品牌历史检查未过（rc=${brand_rc}）"
[ "${neutral_rc}" -eq 0 ] || fail "导出副本当前树品牌检查未过（rc=${neutral_rc}）"

if [ "${FOR_PUBLIC}" -eq 1 ]; then
  unmet=""
  [ "${clear_model}" -eq 0 ] || unmet="${unmet} 可清型号=${clear_model};"
  [ "${clear_brand}" -eq 0 ] || unmet="${unmet} 可清品牌=${clear_brand};"
  [ "${hist_hits}" -eq 0 ] || unmet="${unmet} 历史命中=${hist_hits}（品牌 ${hist_brand} + 型号 ${hist_model} 个提交）;"
  if [ -z "${unmet}" ]; then
    echo "EXPORT_PUBLIC_OK（--for-public）：可清两列为 0、历史扫描为 0，可作为公开仓推送源"
  else
    fail "公开前置未成立：${unmet} ——棘轮口径过不等于能公开"
  fi
else
  echo "EXPORT_PUBLIC_OK（默认口径）：清洗逻辑可用；**这不等于可公开**，公开请用 --for-public"
fi
[ "${KEEP}" -eq 1 ] && echo "导出结果保留在：$OUT/pub"
exit 0
