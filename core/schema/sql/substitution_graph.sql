-- 替代关系图（3.6.4 关键表；原型「替代兼容图谱」页的数据底座）。
-- 目的：需求里出现友商型号或停产型号时**直接查表替换**，不让引擎去猜。
-- 与 composition_edge 的分工：那是「同一方案内部件之间的装配关系」，这是
-- 「A 型号可以顶 B 型号」的平级替换关系，两者不能混。
CREATE TABLE IF NOT EXISTS substitution_graph (
    from_model  TEXT NOT NULL,      -- 需求里出现的型号（可能不在本库，故不设外键）
    to_model    TEXT NOT NULL,      -- 顶上去的型号（必须在 sku 表里才有意义，由 Rust 侧判）
    relation    TEXT NOT NULL CHECK (relation IN (
                    'equivalent',   -- 同档同能力，可互换
                    'successor',    -- 上一代被新一代替代（含停产后的推荐替代）
                    'discontinued', -- 已知停产，替代目标待定（to_model 可为待定）
                    'foreign_brand' -- 友商型号在自库里的对应型号
                )),
    -- auto = 直接替换不再问；ask = 只在方案里提示「可替代」，由人来决定
    scope       TEXT NOT NULL DEFAULT 'ask' CHECK (scope IN ('auto', 'ask')),
    note        TEXT,               -- 差异说明（差在速率/端口/成本哪个维度）
    confidence  REAL NOT NULL DEFAULT 0.0 CHECK (confidence >= 0.0 AND confidence <= 1.0),
    source      TEXT NOT NULL,      -- 数据来源（人工核对的表名 / 官网 / 用户确认）
    reviewed    INTEGER NOT NULL DEFAULT 0 CHECK (reviewed IN (0, 1)),
    created_at  TEXT,
    PRIMARY KEY (from_model, to_model),
    -- 自指替代没有意义，且会让「查一次表跳两次」变成死循环
    CHECK (from_model <> to_model)
);

CREATE INDEX IF NOT EXISTS idx_sub_from ON substitution_graph (from_model, scope);
CREATE INDEX IF NOT EXISTS idx_sub_to ON substitution_graph (to_model);
