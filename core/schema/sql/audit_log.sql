-- 审计表（D-106 / 3.6.4：`audit_log` append-only）。
-- 一行 = 一次 `spec_job::RunReport::audit_row()` 的落库结果；字段与 v=1 行格式逐段对齐，
-- 加段必须同时升 schema_v 与 spec_job 的 `v=`，否则解析侧会拒收（fail-loud，不做兼容猜测）。
--
-- 为什么带 schema_v 而不只带时间：行格式是契约（第 138 轮 X3），
-- 只存字符串会让「哪个版本的字段语义」在一年后无人能复原。
CREATE TABLE IF NOT EXISTS audit_log (
    audit_id       INTEGER PRIMARY KEY AUTOINCREMENT,
    schema_v       INTEGER NOT NULL CHECK (schema_v >= 1),
    recorded_at    TEXT    NOT NULL DEFAULT (datetime('now')),
    sku            TEXT    NOT NULL,
    state          TEXT    NOT NULL,
    fail_reason    TEXT,
    params_basis   TEXT    NOT NULL,
    params_written INTEGER NOT NULL CHECK (params_written >= 0),
    attempts       INTEGER NOT NULL CHECK (attempts >= 0),
    fetch_calls    INTEGER NOT NULL CHECK (fetch_calls >= 0),
    last_error     TEXT
);

-- append-only 必须由库自己保证：应用层「我们不会 UPDATE」是一句承诺，
-- 不是约束。与 decision_log 同口径（1.3 / D-106）。
CREATE TRIGGER IF NOT EXISTS audit_log_no_update
BEFORE UPDATE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log 只允许追加，不得修改历史行');
END;

CREATE TRIGGER IF NOT EXISTS audit_log_no_delete
BEFORE DELETE ON audit_log
BEGIN
    SELECT RAISE(ABORT, 'audit_log 只允许追加，不得删除历史行');
END;

CREATE INDEX IF NOT EXISTS idx_audit_sku_time ON audit_log (sku, recorded_at);
