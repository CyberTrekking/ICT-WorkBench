-- SKU 参数（D-010 / D-105 / D-404）。字段逐项对齐 contracts/sku-param-fields.yaml。
-- 硬约束（DB 层能挡的用 CHECK 挡，挡不了的由 core/schema::check_all 在启动与入库时判）：
--   INV-1 manual_entry ∧ anchor_ok ⇒ E1-s；manual_entry ∧ ¬anchor_ok ⇒ E3
--         注意 anchor_ok 含「在册 ∧ 版本一致」，DB 只能判非空，完整判据在 Rust 侧。
--   INV-2 E0 ⇒ source_count ≥ 2 ∧ distinct(source_domains) ≥ 2
--   INV-3 E2 ⇒ norm_value IS NULL
CREATE TABLE IF NOT EXISTS sku_param (
    sku_model                  TEXT NOT NULL REFERENCES sku (sku_id),
    slot_id                    TEXT,
    normalization_target_version INTEGER,
    param_value_raw            TEXT,
    norm_value                 TEXT,
    source_url                 TEXT,
    source_type                TEXT NOT NULL CHECK (source_type IN (
                                   'quote_desc', 'manual_typed', 'ocr',
                                   'official_page_text', 'official_field')),
    fetched_at                 TEXT,
    verified                   INTEGER NOT NULL DEFAULT 0 CHECK (verified IN (0, 1)),
    manual_entry               INTEGER NOT NULL DEFAULT 0 CHECK (manual_entry IN (0, 1)),
    evidence_grade             TEXT NOT NULL CHECK (evidence_grade IN ('E0', 'E1', 'E1-s', 'E2', 'E3')),
    source_count               INTEGER NOT NULL DEFAULT 0 CHECK (source_count >= 0),
    source_domains             TEXT NOT NULL DEFAULT '[]',
    PRIMARY KEY (sku_model, slot_id),

    -- INV-3：E2 是「线索级」，不得进值通道
    CHECK (evidence_grade <> 'E2' OR norm_value IS NULL),
    -- INV-2 的保守下限：E0 必须至少两源，域名数由 Rust 侧再判（JSON 数组无法在 SQL 里安全去重）
    CHECK (evidence_grade <> 'E0' OR source_count >= 2),
    -- 锚点成对出现：只写一半等于没锚点，直接拒
    CHECK ((slot_id IS NULL) = (normalization_target_version IS NULL))
);

CREATE INDEX IF NOT EXISTS idx_param_grade ON sku_param (evidence_grade);

-- B-84-1（T12 第 84 轮，已实测）：`slot_id` 可空且是 PK 成员，而 SQLite 的 PK 允许 NULL
-- 且 `NULL != NULL` —— 无锚点行（E2 线索 / E3 无槽）**永不参与唯一性冲突**，
-- `ON CONFLICT (sku_model, slot_id)` 对它们永远不命中，`upsert_param` 退化成纯 INSERT：
-- 同一份报价单重导一次，这些行就翻一倍，且全程不报错。
-- 用表达式唯一索引把 NULL 归一成 ''，让无锚点行也有唯一性约束。
CREATE UNIQUE INDEX IF NOT EXISTS ux_sku_param_anchor
    ON sku_param (sku_model, COALESCE(slot_id, ''));
