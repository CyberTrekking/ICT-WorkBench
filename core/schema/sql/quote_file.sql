-- 报价单文件（D-007 / D-213）：只留版本与列映射，不留原文（R-16 出机白名单）。
CREATE TABLE IF NOT EXISTS quote_file (
    quote_file_id   TEXT PRIMARY KEY,
    brand           TEXT NOT NULL,
    file_sha256     TEXT NOT NULL UNIQUE,   -- 同内容不重复导入；按「库内全量 + 本次批内」判（C-81-1）
    quote_date      TEXT,                   -- 报价单自带日期，形如 261123
    column_map_json TEXT NOT NULL,          -- 表头名 → 字段，禁止存列序号（R-05）
    row_count       INTEGER NOT NULL DEFAULT 0,
    imported_at     TEXT NOT NULL DEFAULT (datetime('now')),
    superseded_by   TEXT REFERENCES quote_file (quote_file_id)
);
