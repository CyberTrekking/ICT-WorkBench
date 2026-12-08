-- 案例库（原型「规则与案例」页的案例部分 / D-446）。
--
-- 案例是**参考**，不是规则、更不是硬约束（R-25）：它不出现在任何淘汰判定里，
-- 只在两处起作用——① 结果页给「库内案例 N 是这么配的」的旁证；
-- ② 案例型号在本层候选里时把它置顶，其余候选照留不删。
--
-- 三通道（channel）按证据强度分层，不是三种状态：
--   verified 客户/人工裁定过成品方案的，可作排序参考
--   weak     有需求但没裁定，只作提示
--   audit    只留痕，不进任何展示
CREATE TABLE IF NOT EXISTS case_lib (
    case_id     TEXT PRIMARY KEY,
    scene       TEXT NOT NULL,          -- 场景一句话（如「连锁酒店客房改造」）
    demand_text TEXT NOT NULL,          -- 需求原文，相似度就靠它比
    solution    TEXT,                   -- 成品方案：型号或型号清单，JSON 或逗号串
    channel     TEXT NOT NULL DEFAULT 'audit'
                CHECK (channel IN ('verified', 'weak', 'audit')),
    level       INTEGER NOT NULL DEFAULT 0 CHECK (level >= 0),  -- 使用级别，0 = 未评
    source      TEXT,                   -- 出处（文件名 / 裁定人 / 日期），可追溯
    adopted     INTEGER NOT NULL DEFAULT 0 CHECK (adopted IN (0, 1)),
    created_at  TEXT,
    note        TEXT
);

CREATE INDEX IF NOT EXISTS idx_case_channel ON case_lib (channel, level);
