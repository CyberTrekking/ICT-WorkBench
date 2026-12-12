-- 补参批次审计（D-587；review 382/383 定口径：13 列、append-only、`due` 是不变量）。
--
-- 为什么要这张表：`audit_log` 是 per-SKU 契约（一行一个型号的一次处理），
-- 「这批 dump 判了全量没有、谁判的、一共到期几个、四个去向各几个」属于**批次事件**，
-- 塞进 per-SKU 行只会让它一列变两种意思。批次账与 SKU 账分开，两边才能各自对齐。
--
-- 不变量：`due = written + params_empty + not_found + not_fetched`——每个到期行
-- 在这次运行里必然且只能落到四个去向之一，总数对不上就是统计漏了，库层直接拒。
-- 这也让「--report 与库表两处数字」有了共同的算术基础（bin 里一次算、两处落）。
CREATE TABLE IF NOT EXISTS batch_audit (
    batch_id    TEXT PRIMARY KEY,
    recorded_at TEXT NOT NULL,                 -- ISO8601（UTC，毫秒）
    dump_dir    TEXT NOT NULL,
    files       INTEGER NOT NULL CHECK (files >= 0),        -- 顶层 .json 文件数（不含 manifest）
    understood  INTEGER NOT NULL CHECK (understood >= 0),   -- 被识别成型号响应的文件数
    models      INTEGER NOT NULL CHECK (models >= 0),       -- 有参数行的型号数（闸门的 models）
    -- manifest / flag / override / none。**被拒用字符串 'none'，不用 NULL**：
    -- 「被拒」是确定知道的状态，NULL 在 SQL 里表示「不知道」；用 NULL 会让
    -- `WHERE source != 'flag'` 这类查询静默漏掉全部被拒行（review 385 §3①）。
    source      TEXT NOT NULL CHECK (source IN ('manifest', 'flag', 'override', 'none')),
    reason      TEXT,                          -- 认下或拒掉的原话（append-only 留痕）
    due         INTEGER NOT NULL CHECK (due >= 0),
    -- 只数**本次 due 队列**里落进「写参数」桶的型号数，与报告顶层
    -- `params_written`（全库本次写入的参数行数，量级完全不同）不是同一个量。
    written     INTEGER NOT NULL CHECK (written >= 0),
    params_empty INTEGER NOT NULL CHECK (params_empty >= 0),
    not_found   INTEGER NOT NULL CHECK (not_found >= 0),
    not_fetched INTEGER NOT NULL CHECK (not_fetched >= 0),
    CHECK (due = written + params_empty + not_found + not_fetched)
) STRICT;
-- STRICT：类型也挡（`files` 塞 'abc' 进不来），与 `source` 的枚举 CHECK 一起，
-- 把「绕过 API 直插也进不去」从「只挡不变量」补全到「挡类型 + 挡枚举」（review 385 §3⑤）。

CREATE INDEX IF NOT EXISTS idx_batch_audit_time ON batch_audit (recorded_at);

-- 与 audit_log 同一套 append-only 边界：只挡 DML，不防 DROP / 直接改 .db 文件。
CREATE TRIGGER IF NOT EXISTS batch_audit_no_update
BEFORE UPDATE ON batch_audit
BEGIN
    SELECT RAISE(ABORT, 'batch_audit 只允许追加，不得修改历史行');
END;

CREATE TRIGGER IF NOT EXISTS batch_audit_no_delete
BEFORE DELETE ON batch_audit
BEGIN
    SELECT RAISE(ABORT, 'batch_audit 只允许追加，不得删除历史行');
END;

-- REPLACE 冲突解决默认不走 DELETE 触发器（recursive_triggers=0 时隐式删除静默进行），
-- 只靠上面两条会漏掉「同 id 覆盖」这一路，所以再挡一次显式已存在 id 的插入。
CREATE TRIGGER IF NOT EXISTS batch_audit_no_replace
BEFORE INSERT ON batch_audit
WHEN EXISTS (SELECT 1 FROM batch_audit WHERE batch_id = NEW.batch_id)
BEGIN
    SELECT RAISE(ABORT, 'batch_audit 行已存在：append-only 不允许覆盖（REPLACE 也不允许）');
END;
