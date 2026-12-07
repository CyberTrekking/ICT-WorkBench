-- SKU 主数据（D-007 / D-021 / D-202）。价格口径：price = 用户参考价，cost = 工程商/普通渠道参考价（D-008/009）。
CREATE TABLE IF NOT EXISTS sku (
    sku_id        TEXT PRIMARY KEY,          -- 报价单型号原样，去空格后作为键
    brand         TEXT NOT NULL,
    series        TEXT,
    role          TEXT NOT NULL CHECK (role IN (
                      'finished', 'accessory', 'license', 'subassembly', 'bundle', 'cable', 'unknown')),
    price         REAL NOT NULL CHECK (price >= 0),
    cost          REAL CHECK (cost >= 0),    -- 允许缺失：缺失时按 R-32 兜底留痕，不得静默用 price
    currency      TEXT NOT NULL DEFAULT 'CNY',
    min_order_qty INTEGER NOT NULL DEFAULT 1 CHECK (min_order_qty >= 1),
    hot           INTEGER NOT NULL DEFAULT 0 CHECK (hot IN (0, 1)),
    quote_file_id TEXT NOT NULL REFERENCES quote_file (quote_file_id),
    note          TEXT,
    created_at    TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_sku_role ON sku (role);
