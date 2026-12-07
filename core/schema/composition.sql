-- 组合依赖图边表（D-021 / D-022 / D-112；契约见 contracts/composition-graph.yaml）
-- 只存形状与约束，不含任何真实型号；边数据由导入流程写入，属业务数据（D-115 / R-18）。
--
-- 方向约定（必须与契约 relations.direction 和 direction_semantics 一致，否则边会建反）：
--   parent_is_whole：parent 是整机，child 是子件（requires / engine_for / power_for / optional）
--   parent_is_part ：parent 是子件，child 是整机（fits_chassis / optical_module_for / license_for）
-- 上面两行是方向表的第二处声明，m0 门禁会把它与契约 direction_semantics 互校；
-- 增删关系时两处都要改，只改一处即 FAIL。

CREATE TABLE IF NOT EXISTS composition_edge (
    edge_id        TEXT    PRIMARY KEY,
    parent_sku     TEXT    NOT NULL,
    child_sku      TEXT    NOT NULL,
    relation       TEXT    NOT NULL CHECK (relation IN (
                       'requires', 'engine_for', 'power_for',
                       'fits_chassis', 'optical_module_for', 'license_for', 'optional')),
    -- 子件种类：孤儿码按它分型（ORPHAN_PSU / ORPHAN_BOARD / ORPHAN_ENGINE / 兜底）。
    -- 必须显式写入，不从 relation 反推：requires 是通用关系，电源 / 板卡 / 引擎都走它。
    part_kind      TEXT    NOT NULL CHECK (part_kind IN (
                       'psu', 'board', 'engine', 'module', 'license', 'other')),
    -- any-of 组：同一 (parent_sku, relation, req_group) 为一组，组内任选
    req_group      TEXT,
    qty_min        INTEGER NOT NULL DEFAULT 1 CHECK (qty_min >= 0),
    qty_max        INTEGER          CHECK (qty_max IS NULL OR qty_max >= qty_min),
    required       INTEGER NOT NULL DEFAULT 1 CHECK (required IN (0, 1)),
    evidence_ref   TEXT    NOT NULL,            -- 手册页码 / 官网页 / 公告原文
    evidence_grade TEXT    NOT NULL CHECK (evidence_grade IN ('E0', 'E1', 'E1-s', 'E2', 'E3')),
    note           TEXT,
    created_at     TEXT    NOT NULL DEFAULT (datetime('now')),

    -- 唯一性**不写在表内**：`UNIQUE (..., req_group)` 在 SQLite 里对 NULL 组不生效
    -- （NULL 互不相等）。本项目 112 条真实边里 90 条 req_group 是 NULL，
    -- 表级 UNIQUE 会变成一条「看起来在管、实际不管」的假护栏（C-94-1，与 B-84-1 同型）。
    -- 唯一性由下面那条表达式唯一索引保证。
    FOREIGN KEY (parent_sku) REFERENCES sku (sku_id),
    FOREIGN KEY (child_sku)  REFERENCES sku (sku_id)
);

-- 一条边只能一行：NULL 组用空串占位，让「无组」也参与唯一性（C-94-1(a)）。
-- 旧库若已有重复，建索引会**报错**而不是静默跳过——这是要的 fail-loud。
CREATE UNIQUE INDEX IF NOT EXISTS ux_composition_edge_key
    ON composition_edge (parent_sku, child_sku, relation, COALESCE(req_group, ''));

-- 查询加速：按父件取「必配子件组」
CREATE INDEX IF NOT EXISTS idx_comp_parent_req
    ON composition_edge (parent_sku, relation, req_group)
    WHERE required = 1;

-- 反向查询：按子件取「它能装进哪些整机」
CREATE INDEX IF NOT EXISTS idx_comp_child
    ON composition_edge (child_sku, relation);

-- 仅 direction=parent_is_whole 且 required=1 的关系参与 MISSING_REQUIRED_CHILD。
-- power_for 只表达「可装」，不得当必配（契约 assertion.must_not 第 1 条），故不在此视图内。
CREATE VIEW IF NOT EXISTS v_required_child_group AS
SELECT parent_sku,
       relation,
       COALESCE(req_group, child_sku) AS group_key,
       COUNT(*)                        AS member_count,
       MAX(qty_min)                    AS need_qty
FROM   composition_edge
WHERE  required = 1
  AND  relation IN ('requires', 'engine_for')
GROUP  BY parent_sku, relation, COALESCE(req_group, child_sku);
