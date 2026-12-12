-- round 422（P2-413-1 的第二半）：引擎能用的参数 = 没被登记作废的那些。
--
-- 为什么是视图而不是「每个查询各加一句 NOT EXISTS」：`plan.rs` 里读 `sku_param` 的地方
-- 不止一处（子件能力、成品选型、主控引擎槽、配套网关）。round 421 只堵了第一处，
-- 剩下几处照样会把作废的行当能力用——「装配看不见、选型看得见」比两边都错更难查。
-- 视图把口径收在一处，读取方只要 `FROM sku_param_live` 就自动带上。
--
-- 写入方仍用 `sku_param`（导入、人工补录、登记），视图只服务「读能力」。
CREATE VIEW IF NOT EXISTS sku_param_live AS
SELECT p.*
FROM sku_param p
WHERE NOT EXISTS (
    SELECT 1 FROM param_stale s
    WHERE s.sku_model = p.sku_model AND s.slot_id IS p.slot_id
);
