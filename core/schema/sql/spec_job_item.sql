-- 补参队列（D-587 接线：库表部分；规格见 plans/023 §九）。
--
-- 为什么单独一张表而不是塞进 sku：补参是**过程状态**（第几次、下次哪天、为什么失败），
-- 而 sku 是主数据。混在一起后，任何改主数据的路径都得小心别把过程状态覆盖掉；
-- 反过来过期队列行也会挡住院重导。D-587 要的三件事（首次失败日 / 下次 due / 尝试次数）
-- 都落在这一张表里，sku 行不动。
--
-- 天数口径（D-587）：due_on 是**下限**不是定时器——App 当天没开，下次启动看到
-- due_on <= 今天 就该补跑（顺延），不是跳过。比较用 ISO 日期串，字典序即时序。
CREATE TABLE IF NOT EXISTS spec_job_item (
    sku_id          TEXT PRIMARY KEY REFERENCES sku (sku_id),
    state           TEXT NOT NULL DEFAULT 'pending' CHECK (state IN (
                        'pending', 'running', 'done', 'not_found',
                        'manual_required', 'failed')),
    fail_reason     TEXT,                    -- 8 个枚举之一，见 §9.2；done 时为 NULL
    attempts        INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    first_failed_on TEXT,                    -- 首次失败日 YYYY-MM-DD（偏移量的原点）
    due_on          TEXT,                    -- 下次自动尝试日；NULL = 不再自动跑
    last_attempt_at TEXT,                    -- 最后一次尝试的时刻（含成功）
    last_error      TEXT,                    -- 抓取器失败原文（审计行同源）
    note            TEXT,                    -- 判成这一态的理由原话
    updated_at      TEXT NOT NULL DEFAULT (datetime('now'))
);

-- 启动续跑的主查询就是「谁到期了」，按 (state, due_on) 走索引。
CREATE INDEX IF NOT EXISTS idx_spec_job_due ON spec_job_item (state, due_on);
