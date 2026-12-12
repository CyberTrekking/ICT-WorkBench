-- round 421（收 P2-413-1）：旧口径遗留行的登记簿。
--
-- 为什么需要它：D-528 改了口径（「总光口数」不再算千兆光口）之后，老库里的 `fiber_ports`
-- 仍留着 49 行按旧规则写的值，`verified=1`、`official_field`；引擎取参不过滤新鲜度，
-- 这些旧值就继续让机型「凭已作废的口径满足硬约束」——方向是虚报能力。
--
-- 为什么不在导入时直接删：删账要人拍板。这里只**登记**（哪一行、什么时候、什么原因），
-- 由引擎取参时过滤掉；行本身留在 `sku_param` 里，来源、原值、时间都还能查。
CREATE TABLE IF NOT EXISTS param_stale (
    sku_model   TEXT NOT NULL,
    slot_id     TEXT NOT NULL,
    detected_at TEXT NOT NULL,
    reason      TEXT NOT NULL,
    PRIMARY KEY (sku_model, slot_id)
) STRICT;
