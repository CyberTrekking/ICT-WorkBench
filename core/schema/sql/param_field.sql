-- 参数字段登记表（D-123）：哪些槽位算「重要参数」由用户勾选，口径以官方文档为准。
CREATE TABLE IF NOT EXISTS param_field (
    field_id             TEXT NOT NULL,
    target_space_version INTEGER NOT NULL,
    nullable             INTEGER NOT NULL CHECK (nullable IN (0, 1)),
    important            INTEGER NOT NULL DEFAULT 0 CHECK (important IN (0, 1)),
    label                TEXT,
    PRIMARY KEY (field_id, target_space_version)
);
