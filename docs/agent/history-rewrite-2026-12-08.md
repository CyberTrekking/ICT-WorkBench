# 历史重写记录（2026-12-08）

> 本文只记一件已经发生、且**不可回退**的事：为了让 `临时/` 里的真实厂商型号与成本数字
> 不再出现在任何可达提交里，本仓库的 git 历史被重写过一次。写下来是为了让后来的人
> 知道「旧 SHA 为什么解析不了」「bundle 能不能救命」。

## 为什么重写

第 83 轮独立审查（T12）实测：`临时/` 目录里 17 个文件，含 **12 个真实厂商型号**与
**2 行成本价**。`git rm --cached` 只能让它们不在 HEAD 里，历史中仍可 `git log -p` 看到。
公开仓库一旦 push，任何人可检出。这违反 R-03（界面 / 代码 / 文档不得出现真实厂商标识）。

## 怎么做的

1. `git filter-branch --index-filter` 从**全部历史**剔除 `临时/`（本机无 `git-filter-repo`）。
2. 重写后旧 SHA 全部失效。用 `.local/pre-scrub-backup.bundle`（清洗前的 `--all` 全量 bundle）
   逐条比对，生成 **160 行旧→新映射表**：`.local/scrub-map-83.md`（0 条未匹配）。
3. `reflog expire --expire=now --all` + `git gc --prune=now`，让旧对象不再被引用。
4. `.gitignore` 增加 `临时/`（依据用户规则「新项目同时建立临时文件夹」）。

## 关键映射（T12 第 84 轮已核定 1:1 对应）

| 旧 SHA | 新 SHA | 说明 |
|---|---|---|
| `fcc3256` | `cf09f29` | 第 82 轮整改（B-82-1~5 + 等级守门） |
| `cec227d` | `9000fc5` | `临时/` 移出索引 + tech-baseline 钉版本（`9000fc5` 的父恰为 `cf09f29`） |

其余 158 条见 `.local/scrub-map-83.md`。

## 必须知道的限制

- **本仓库内已无法解析旧 SHA**：`git cat-file -t fcc3256` → `fatal: Not a valid object name`。
  这是重写的必然结果，不是仓库损坏。
- **`backup/pre-scrub-20261208` 分支不能当救援用**：它指向 `d3cf3d5`，是**重写后**的提交。
  据它回退得到的是重写后的历史，救不回旧对象。留它只为记录「重写发生在这个时间点」。
- **旧对象唯一实体在** `.local/pre-scrub-backup.bundle`（`git bundle create ... --all` 生成，
  已在 `.gitignore` 内、不入库）。要检视某条旧提交：`git fetch <bundle> main:refs/heads/tmp`
  → 检视 → `git update-ref -d refs/heads/tmp` + `git reflog expire --expire=now --all`
  + `git gc --prune=now`，避免把含真实型号的对象又带回可达范围。
- **审查留痕的唯一权威仍是** `.local/009-review.md`。`临时/` 里那份第 42 轮 append 副本
  已随历史清除，不要再造第二份可编辑的审查记录。

## 教训（写给下一次）

重写历史这类不可回退操作，第一步应当**先打 tag 或建 bundle 并落盘验证可解析**，再动手。
这次是「先重写、后发现 bundle 是事后生成的」，靠 `.local` 里那份清洗前 bundle 才补回映射表；
若那份 bundle 不在，160 条对应关系就永久丢失了。
