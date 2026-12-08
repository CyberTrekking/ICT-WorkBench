-- 自然语言规则表（D-437 解析 / D-438 接线 / 原型「规则与案例」页）。
-- 存的是**解析后的结构化条件**，不是原话照抄：原话进 text，条件进 when_json，
-- 这样配单时不必再解析一遍，也不会因为规则文本改动而悄悄改变语义。
CREATE TABLE IF NOT EXISTS rule (
    rule_id    TEXT PRIMARY KEY,
    text       TEXT NOT NULL,          -- 用户原话，只读留档
    when_json  TEXT NOT NULL,          -- [[slot, [value...]], ...] 命中条件
    prefer     TEXT NOT NULL,          -- 命中后要优先的型号
    enabled    INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    status     TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('draft', 'active', 'retired')),
    -- 规则只能改「择优」，不能改「淘汰」（D-417）。库里没有淘汰字段是刻意的：
    -- 想让规则淘汰型号，得先改契约，不能靠插一行数据绕过。
    version    INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    created_at TEXT,
    note       TEXT
);

CREATE INDEX IF NOT EXISTS idx_rule_enabled ON rule (enabled, status);
