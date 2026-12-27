//! 官网参数批量抓取 + 入库（原 `scripts/bulk_dump_spec.py` + `scripts/import_official_params.py`）。
//!
//! D-906：放在官网抓取独立模块 `core/fetch`（联网是本职；解析层 `ingest`/`model` 保持无网络 R-15），
//! 由 FFI 注入已解析的数据根，Tauri 壳层只经 FFI 透传。展示边库写入用 `rusqlite`。
//! 约束与脚本一致：只 GET、不带 cookie/token；接口返回 code 非 0 或 data 为空都视为失败；
//! 单型号失败不影响其它型号，批量失败明细写到 `.local/spec-dump-misses.csv`。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::Value;

const USER_AGENT: &str = "spec-probe/1.0";
const ENDPOINT_SOFTWARE: &str = "spec/productSoftware";
const ENDPOINT_TABLE: &str = "spec/specTable";

#[derive(Debug, Clone)]
pub struct BackfillOptions {
    pub timeout: Duration,
    pub delay: Duration,
    pub retries: usize,
}

impl Default for BackfillOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(20),
            delay: Duration::from_millis(200),
            retries: 1,
        }
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::new();
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn join_url(base: &str, endpoint: &str, params: &[(&str, &str)]) -> String {
    let q = params
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{}/{endpoint}?{q}", base.trim_end_matches('/'))
}

fn clean_url_input(raw: &str) -> &str {
    raw.trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '<' | '>'))
        .trim()
}

fn split_http_url(raw: &str) -> Result<(String, String, String), String> {
    let cleaned = clean_url_input(raw);
    if cleaned.is_empty() {
        return Err("网址为空".to_string());
    }
    let with_scheme = if cleaned.contains("://") {
        cleaned.to_string()
    } else {
        format!("https://{cleaned}")
    };
    let (scheme, rest) = with_scheme
        .split_once("://")
        .ok_or_else(|| format!("网址格式非法：{cleaned}"))?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(format!("只支持 http/https 网址：{cleaned}"));
    }
    let without_fragment = rest.split('#').next().unwrap_or(rest);
    let without_query = without_fragment.split('?').next().unwrap_or(without_fragment);
    let (authority, path) = match without_query.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (without_query, String::new()),
    };
    if authority.is_empty() || authority.contains('@') || authority.chars().any(char::is_whitespace) {
        return Err(format!("网址缺少有效主机名：{cleaned}"));
    }
    let host = authority.to_ascii_lowercase();
    if !host.contains('.') && host != "localhost" && !host.starts_with('[') {
        return Err(format!("网址主机名格式非法：{cleaned}"));
    }
    Ok((scheme, host, path))
}

/// 把后台填写的官网地址归一成可回显/可复用的 origin 列表。
/// 支持完整网址、裸域名、多个网址用逗号/分号/空白分隔。
pub fn normalize_brand_domains(raw: &str) -> Result<String, String> {
    let cleaned = clean_url_input(raw);
    if cleaned.is_empty() {
        return Ok(String::new());
    }
    let mut out: Vec<String> = Vec::new();
    for token in cleaned.split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；')) {
        let token = clean_url_input(token);
        if token.is_empty() {
            continue;
        }
        let (scheme, host, _path) = split_http_url(token)?;
        let origin = format!("{scheme}://{host}");
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&origin)) {
            out.push(origin);
        }
    }
    Ok(out.join(", "))
}

/// 把后台填写的补参地址归一成基地址：允许粘贴完整接口 URL（带 `spec/productSoftware`
/// 或 `spec/specTable` 后缀、查询串、锚点、首尾引号），也允许省略协议。
/// 补参请求再在基地址后拼固定的两个端点。
pub fn normalize_api_base(raw: &str) -> Result<String, String> {
    let cleaned = clean_url_input(raw);
    if cleaned.is_empty() {
        return Ok(String::new());
    }
    let (scheme, host, mut path) = split_http_url(cleaned)?;
    while path.ends_with('/') {
        path.pop();
    }
    path = path.replace("//", "/");
    let lower = path.to_ascii_lowercase();
    for suffix in ["/spec/productsoftware", "/spec/spectable"] {
        if lower.ends_with(suffix) {
            let keep = path.len() - suffix.len();
            path.truncate(keep);
            break;
        }
    }
    while path.ends_with('/') {
        path.pop();
    }
    if path.to_ascii_lowercase().ends_with("/spec") {
        let keep = path.len() - "/spec".len();
        path.truncate(keep);
    }
    while path.ends_with('/') {
        path.pop();
    }
    // 官网搜索站只填了域名时，补参接口实际挂在 /anno/api 下；自动补全，避免拼出 /spec/... 404。
    if path.is_empty() && host == "BRAND.com" {
        path = "/anno/api".to_string();
    }
    if path.is_empty() {
        Ok(format!("{scheme}://{host}"))
    } else if path.starts_with('/') {
        Ok(format!("{scheme}://{host}{path}"))
    } else {
        Ok(format!("{scheme}://{host}/{path}"))
    }
}

fn read_env_local_value(root: &Path, key: &str) -> Option<String> {
    let mut candidates = vec![PathBuf::from(".env.local")];
    let root_env = root.join(".env.local");
    if root_env != candidates[0] {
        candidates.push(root_env);
    }
    for cfg in candidates {
        let Ok(text) = std::fs::read_to_string(&cfg) else { continue };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || !line.contains('=') {
                continue;
            }
            let (k, v) = line.split_once('=').unwrap();
            if k.trim() == key {
                return Some(v.trim().trim_matches('\'').trim_matches('"').to_string());
            }
        }
    }
    None
}

/// 当前生效的官网配置：本机 `.local/official-source.json` 优先，其次环境变量与 `.env.local`。
/// 返回值尽量归一；旧配置不合法时原样返回供界面提示与重新编辑。
pub fn configured_source(root: &Path) -> (String, String) {
    let saved = root.join(".local/official-source.json");
    let mut domains = String::new();
    let mut api = String::new();
    if let Ok(text) = std::fs::read_to_string(&saved) {
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            domains = v.get("brand_domains").and_then(Value::as_str).unwrap_or("").trim().to_string();
            api = v.get("api_base").and_then(Value::as_str).unwrap_or("").trim().to_string();
        }
    }
    if api.is_empty() {
        api = std::env::var("SPEC_API_BASE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| read_env_local_value(root, "SPEC_API_BASE"))
            .unwrap_or_default();
    }
    if domains.is_empty() {
        domains = std::env::var("SPEC_BRAND_DOMAINS")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| read_env_local_value(root, "SPEC_BRAND_DOMAINS"))
            .unwrap_or_default();
    }
    if !domains.is_empty() {
        if let Ok(norm) = normalize_brand_domains(&domains) {
            domains = norm;
        }
    }
    if !api.is_empty() {
        if let Ok(norm) = normalize_api_base(&api) {
            api = norm;
        }
    }
    (domains, api)
}

fn validate_base_url(explicit: &str, data_root: &Path) -> Result<String, String> {
    let mut raw = clean_url_input(explicit).to_string();
    if raw.is_empty() {
        let (_, configured) = configured_source(data_root);
        raw = configured;
    }
    if raw.is_empty() {
        return Err(
            "还没填官网补参地址，请到设置页填写"
                .to_string(),
        );
    }
    normalize_api_base(&raw)
}

fn main_db_path(root: &Path) -> PathBuf {
    std::env::var("ICTWB_DB")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".local/ictwb.db"))
}

fn official_db_path(root: &Path) -> PathBuf {
    std::env::var("ICTWB_OFFICIAL_DB")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join(".local/official-params.db"))
}

fn dump_dir(root: &Path) -> PathBuf {
    root.join(".local/spec-dump")
}

pub fn file_name(model: &str) -> String {
    model
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' => '_',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn probe_name(model: &str) -> String {
    let m = model.trim();
    if m.to_ascii_uppercase().starts_with("MODEL-") {
        m.to_string()
    } else {
        format!("MODEL-{m}")
    }
}

fn split_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
            '"' => in_quotes = true,
            ',' if !in_quotes => {
                out.push(cur.trim().to_string());
                cur.clear();
            }
            other => cur.push(other),
        }
    }
    out.push(cur.trim().to_string());
    out
}

fn load_models(roles_csv: &Path, evidence: &Path, finished_only: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    if roles_csv.is_file() {
        if let Ok(text) = std::fs::read_to_string(roles_csv) {
            let mut lines = text.lines();
            let header = lines.next().unwrap_or_default();
            let cols = split_csv_line(header);
            let model_idx = cols.iter().position(|c| c == "产品型号");
            let role_idx = cols.iter().position(|c| c == "建议角色");
            for line in lines {
                if line.trim().is_empty() {
                    continue;
                }
                let row = split_csv_line(line);
                let model = model_idx
                    .and_then(|i| row.get(i))
                    .or_else(|| row.first())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                let role = role_idx
                    .and_then(|i| row.get(i))
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if model.is_empty() || !seen.insert(model.clone()) {
                    continue;
                }
                if finished_only && !role.starts_with("finished") {
                    continue;
                }
                out.push(model);
            }
        }
    }
    if evidence.is_file() && !finished_only {
        if let Ok(text) = std::fs::read_to_string(evidence) {
            for line in text.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(line) {
                    if let Some(m) = v.get("model").and_then(Value::as_str).map(str::trim) {
                        if !m.is_empty() && seen.insert(m.to_string()) {
                            out.push(m.to_string());
                        }
                    }
                }
            }
        }
    }
    out.sort();
    out
}

#[derive(Debug)]
struct HttpFailure {
    deterministic: bool,
    message: String,
}

fn http_get_json(agent: &ureq::Agent, url: &str) -> Result<Value, HttpFailure> {
    let mut resp = agent
        .get(url)
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| HttpFailure {
            deterministic: false,
            message: format!("请求失败 @ {url}: {e}"),
        })?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(HttpFailure {
            deterministic: false,
            message: format!("HTTP {status} @ {url}"),
        });
    }
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| HttpFailure {
            deterministic: false,
            message: format!("响应读取失败 @ {url}: {e}"),
        })?;
    let data: Value = serde_json::from_str(&body).map_err(|e| HttpFailure {
        deterministic: false,
        message: format!("响应非 JSON @ {url}: {e}"),
    })?;
    if !data.is_object() {
        return Err(HttpFailure {
            deterministic: false,
            message: format!("响应顶层非对象 @ {url}"),
        });
    }
    Ok(data)
}

fn resolve_software(agent: &ureq::Agent, base: &str, model: &str) -> Result<String, HttpFailure> {
    let url = join_url(base, ENDPOINT_SOFTWARE, &[("productModel", model)]);
    let data = http_get_json(agent, &url)?;
    if let Some(code) = data.get("code") {
        let ok = code.as_i64() == Some(0)
            || code.as_str() == Some("0")
            || code.is_null();
        if !ok {
            return Err(HttpFailure {
                deterministic: false,
                message: format!("版本接口 code 非 0：{code}"),
            });
        }
    }
    let versions = data
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if versions.is_empty() {
        return Err(HttpFailure {
            deterministic: true,
            message: "版本接口返回空 data（型号不存在或库内无数据）".into(),
        });
    }
    let mut chosen: Option<String> = None;
    for item in &versions {
        let latest = item.get("latest").is_some_and(|v| {
            v.as_bool() == Some(true)
                || v.as_str() == Some("true")
                || v.as_i64() == Some(1)
                || v.as_str() == Some("1")
        });
        if latest {
            if let Some(s) = item.get("software").and_then(Value::as_str).map(str::trim) {
                if !s.is_empty() {
                    chosen = Some(s.to_string());
                    break;
                }
            }
        }
    }
    if chosen.is_none() {
        for item in &versions {
            if let Some(s) = item.get("software").and_then(Value::as_str).map(str::trim) {
                if !s.is_empty() {
                    chosen = Some(s.to_string());
                    break;
                }
            }
        }
    }
    chosen.ok_or_else(|| HttpFailure {
        deterministic: true,
        message: "版本列表存在但无可用 software 值".into(),
    })
}

fn fetch_table(
    agent: &ureq::Agent,
    base: &str,
    model: &str,
    software: &str,
) -> Result<Value, HttpFailure> {
    let url = join_url(
        base,
        ENDPOINT_TABLE,
        &[("productModel", model), ("software", software)],
    );
    let data = http_get_json(agent, &url)?;
    if let Some(code) = data.get("code") {
        let ok = code.as_i64() == Some(0)
            || code.as_str() == Some("0")
            || code.is_null();
        if !ok {
            return Err(HttpFailure {
                deterministic: false,
                message: format!("参数表 code 非 0：{code}"),
            });
        }
    }
    let has_items = data
        .get("data")
        .and_then(|d| d.get("specItems"))
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    if !has_items {
        return Err(HttpFailure {
            deterministic: true,
            message: "参数表返回空 specItems（型号存在但无参数，或 software 版本不匹配）".into(),
        });
    }
    Ok(data)
}

fn fetch_one(
    agent: &ureq::Agent,
    base: &str,
    model: &str,
    options: &BackfillOptions,
) -> Result<Value, HttpFailure> {
    let pm = probe_name(model);
    let mut last: Option<HttpFailure> = None;
    for attempt in 0..=options.retries {
        if !options.delay.is_zero() {
            std::thread::sleep(options.delay);
        }
        match resolve_software(agent, base, &pm).and_then(|sw| {
            if !options.delay.is_zero() {
                std::thread::sleep(options.delay);
            }
            fetch_table(agent, base, &pm, &sw)
        }) {
            Ok(payload) => return Ok(payload),
            Err(e) => {
                let deterministic = e.deterministic;
                last = Some(e);
                if deterministic || attempt == options.retries {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    Err(last.unwrap_or(HttpFailure {
        deterministic: false,
        message: "未知抓取错误".into(),
    }))
}

fn load_skus(main_db: &Path) -> Result<Vec<String>, String> {
    let conn = Connection::open_with_flags(
        main_db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|e| format!("打不开主库 {}：{e}", main_db.display()))?;
    let mut st = conn
        .prepare("SELECT sku_id FROM sku ORDER BY sku_id")
        .map_err(|e| format!("读取型号清单失败：{e}"))?;
    let rows = st
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| format!("读取型号清单失败：{e}"))?;
    let mut out = Vec::new();
    for r in rows.flatten() {
        out.push(r);
    }
    Ok(out)
}

fn match_sku(dump_model: &str, skus: &[String]) -> Option<String> {
    let by_file: std::collections::BTreeMap<String, &String> = skus
        .iter()
        .map(|s| (file_name(s), s))
        .collect();
    if let Some(hit) = by_file.get(dump_model) {
        return Some((*hit).clone());
    }
    let norm = |s: &str| s.replace('/', "_");
    let target = norm(dump_model);
    let cands: Vec<&String> = skus.iter().filter(|s| norm(s) == target).collect();
    if cands.len() == 1 {
        Some(cands[0].clone())
    } else {
        None
    }
}

fn dump_path_for(root: &Path, model: &str) -> PathBuf {
    dump_dir(root).join(format!("{}.json", file_name(model)))
}

fn write_dump(root: &Path, model: &str, payload: &Value) -> Result<PathBuf, String> {
    let dir = dump_dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建抓取目录失败：{e}"))?;
    let out = dump_path_for(root, model);
    let tmp = out.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(payload).map_err(|e| format!("序列化失败：{e}"))?;
    std::fs::write(&tmp, body).map_err(|e| format!("写入抓取快照失败：{e}"))?;
    std::fs::rename(&tmp, &out).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("落盘抓取快照失败：{e}")
    })?;
    Ok(out)
}

fn read_spec_items(path: &Path) -> Vec<(String, String, String)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let items = v
        .get("data")
        .and_then(|d| d.get("specItems"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for it in items {
        let Some(obj) = it.as_object() else { continue };
        let pick = |keys: &[&str]| -> String {
            keys.iter()
                .find_map(|k| obj.get(*k).and_then(Value::as_str))
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let name = pick(&["title", "spec2"]);
        let val = pick(&["val"]);
        let cat = pick(&["spec1"]);
        if !name.is_empty() && !val.is_empty() {
            out.push((cat, name, val));
        }
    }
    out
}

fn ensure_official_table(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sku_official_param (
            sku_model   TEXT NOT NULL,
            seq         INTEGER NOT NULL,
            category    TEXT NOT NULL DEFAULT '',
            param_name  TEXT NOT NULL,
            param_value TEXT NOT NULL,
            PRIMARY KEY (sku_model, seq)
        );
        CREATE INDEX IF NOT EXISTS idx_official_param_sku
            ON sku_official_param (sku_model);",
    )
    .map_err(|e| format!("初始化官网参数展示表失败：{e}"))
}

fn import_dumps(root: &Path, main_db: &Path, official_db: &Path, sku: &str) -> Result<(usize, usize), String> {
    let skus = load_skus(main_db)?;
    if skus.is_empty() {
        return Err(format!("库里没有型号：{}", main_db.display()));
    }
    if let Some(parent) = official_db.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建官网参数库目录失败：{e}"))?;
    }
    let mut conn = Connection::open(official_db).map_err(|e| format!("打不开官网参数库：{e}"))?;
    ensure_official_table(&conn)?;
    let tx = conn.transaction().map_err(|e| format!("开启事务失败：{e}"))?;
    // D-905 复核修复：不再全表 DELETE。随包展示表已含完整官网参数，而安装包不带
    // spec-dump 缓存；离线/失败或只抓成品时清表会把已有展示参数抹掉。这里按“有 dump
    // 且解析出非空参数”的型号逐个覆盖，其余型号原样保留。
    let mut targets: Vec<(String, PathBuf)> = Vec::new();
    if !sku.trim().is_empty() {
        targets.push((sku.trim().to_string(), dump_path_for(root, sku.trim())));
    } else if let Ok(entries) = std::fs::read_dir(dump_dir(root)) {
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .collect();
        paths.sort();
        for p in paths {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if let Some(matched) = match_sku(stem, &skus) {
                targets.push((matched, p));
            }
        }
    }
    let mut covered = 0usize;
    let mut total = 0usize;
    for (sku_id, path) in targets {
        if !path.is_file() {
            continue;
        }
        let rows = read_spec_items(&path);
        if rows.is_empty() {
            // 空/损坏 dump 不得清掉已有展示参数。
            continue;
        }
        tx.execute(
            "DELETE FROM sku_official_param WHERE sku_model = ?1",
            rusqlite::params![sku_id],
        )
        .map_err(|e| format!("清理旧参数失败：{e}"))?;
        for (i, (cat, name, val)) in rows.iter().enumerate() {
            tx.execute(
                "INSERT OR REPLACE INTO sku_official_param
                 (sku_model, seq, category, param_name, param_value)
                 VALUES (?1,?2,?3,?4,?5)",
                rusqlite::params![sku_id, i as i64, cat, name, val],
            )
            .map_err(|e| format!("写入官网参数失败：{e}"))?;
        }
        covered += 1;
        total += rows.len();
    }
    tx.commit().map_err(|e| format!("提交官网参数失败：{e}"))?;
    Ok((covered, total))
}

/// 官网补参的实时进度（前端用于展示进度条与当前型号，不再只显示「正在抓取」）。
#[derive(Debug, Clone)]
pub struct BackfillProgress {
    /// fetch = 正在抓取；import = 正在写入参数库；done = 已结束。
    pub phase: &'static str,
    pub done: usize,
    pub total: usize,
    pub ok: usize,
    pub failed: usize,
    /// 官网查不到该型号或参数表为空（多为授权/配件/套包），不是网络或程序失败。
    pub missing: usize,
    pub current: String,
    pub message: String,
}

fn run_backfill_with(
    root: &Path,
    sku: &str,
    api_base: &str,
    options: &BackfillOptions,
) -> Result<String, String> {
    let mut no_progress = |_: &BackfillProgress| {};
    run_backfill_with_progress(root, sku, api_base, options, &mut no_progress)
}

fn run_backfill_with_progress(
    root: &Path,
    sku: &str,
    api_base: &str,
    options: &BackfillOptions,
    on_progress: &mut dyn FnMut(&BackfillProgress),
) -> Result<String, String> {
    let base = validate_base_url(api_base, root)?;
    let sku = sku.trim();
    let mut models: Vec<String> = if sku.is_empty() {
        let roles = root.join(".local/roles-266.csv");
        let evidence = root.join(".local/evidence.jsonl");
        load_models(&roles, &evidence, true)
    } else {
        vec![sku.to_string()]
    };
    if models.is_empty() {
        return Err("型号清单为空（缺少 .local/roles-266.csv）".into());
    }
    if sku.is_empty() {
        models.retain(|m| !dump_path_for(root, m).is_file());
    }
    let total_models = models.len();
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(options.timeout))
        .build();
    let agent: ureq::Agent = config.into();
    let mut ok = 0usize;
    let mut misses: Vec<(String, String, String, String)> = Vec::new();
    on_progress(&BackfillProgress {
        phase: "fetch",
        done: 0,
        total: total_models,
        ok: 0,
        failed: 0, missing: 0,
        current: String::new(),
        message: format!("已识别官网补参接口：{base}；准备抓取 {total_models} 个型号…"),
    });
    let mut consecutive_net_failures = 0usize;
    let mut abort_reason: Option<String> = None;
    for (idx, model) in models.iter().enumerate() {
        on_progress(&BackfillProgress {
            phase: "fetch",
            done: idx,
            total: total_models,
            ok,
            failed: misses.len(), missing: 0,
            current: model.clone(),
            message: format!(
                "正在抓取第 {}/{} 个：{}（已成功 {} · 失败 {}）",
                idx + 1,
                total_models,
                model,
                ok,
                misses.len()
            ),
        });
        match fetch_one(&agent, &base, model, options) {
            Ok(payload) => match write_dump(root, model, &payload) {
                Ok(_) => {
                    ok += 1;
                    consecutive_net_failures = 0;
                }
                Err(e) => {
                    misses.push((model.clone(), probe_name(model), String::new(), e));
                }
            },
            Err(e) => {
                let network_failure = !e.deterministic;
                let err_msg = e.message.clone();
                misses.push((model.clone(), probe_name(model), String::new(), err_msg.clone()));
                if network_failure {
                    consecutive_net_failures += 1;
                } else {
                    consecutive_net_failures = 0;
                }
                // 批量抓取时接口/网络明显不可用就立刻停：首个型号即失败，或连续 3 个请求失败，
                // 不再把剩余几百个型号逐个耗到超时。
                if sku.is_empty() && ((idx == 0 && network_failure) || consecutive_net_failures >= 3) {
                    abort_reason = Some(if idx == 0 {
                        format!(
                            "官网补参中止：第 1 个型号就抓取失败，接口地址可能不正确或网络不可用。接口：{base}；错误：{err_msg}。请到设置页检查「官网补参地址」"
                        )
                    } else {
                        format!(
                            "官网补参中止：连续 3 个型号请求失败，接口或网络可能不可用。接口：{base}；最后错误：{err_msg}；已成功 {ok}，失败 {}",
                            misses.len()
                        )
                    });
                    break;
                }
            }
        }
        on_progress(&BackfillProgress {
            phase: "fetch",
            done: idx + 1,
            total: total_models,
            ok,
            failed: misses.len(), missing: 0,
            current: model.clone(),
            message: format!(
                "已处理 {}/{}：成功 {} · 失败 {}{}",
                idx + 1,
                total_models,
                ok,
                misses.len(),
                if idx + 1 < total_models { format!("；下一个：{}", models[idx + 1]) } else { String::new() }
            ),
        });
    }
    if !misses.is_empty() {
        let misses_path = root.join(".local/spec-dump-misses.csv");
        if let Some(parent) = misses_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let existed = misses_path.is_file();
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&misses_path)
        {
            if !existed {
                let _ = writeln!(f, "model,probe_model,role,error");
            }
            for (m, pm, role, err) in &misses {
                let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
                let _ = writeln!(f, "{},{},{},{}", esc(m), esc(pm), esc(role), esc(err));
            }
        }
    }
    if abort_reason.is_none() {
        on_progress(&BackfillProgress {
            phase: "import",
            done: total_models,
            total: total_models,
            ok,
            failed: misses.len(), missing: 0,
            current: String::new(),
            message: format!("抓取结束（成功 {ok} · 失败 {}），正在写入官网参数库…", misses.len()),
        });
    }
    let main_db = main_db_path(root);
    let official_db = official_db_path(root);
    let (covered, total) = import_dumps(root, &main_db, &official_db, sku)?;
    if let Some(reason) = abort_reason {
        on_progress(&BackfillProgress {
            phase: "done",
            done: misses.len().min(total_models),
            total: total_models,
            ok,
            failed: misses.len(), missing: 0,
            current: String::new(),
            message: reason.clone(),
        });
        return Err(reason);
    }
    if !sku.is_empty() && ok == 0 {
        let err = misses
            .first()
            .map(|m| m.3.clone())
            .unwrap_or_else(|| "官网没有返回可用参数".into());
        return Err(format!("抓取失败：{err}"));
    }
    if sku.is_empty() {
        if ok == 0 && !misses.is_empty() {
            let err = misses
                .first()
                .map(|m| m.3.clone())
                .unwrap_or_else(|| "官网没有返回可用参数".into());
            return Err(format!(
                "抓取失败：{err}；已保留展示表原有参数（本次覆盖 {covered} 个型号，写入 {total} 条参数）"
            ));
        }
        let message = format!(
            "官网补参完成：抓取成功 {ok}，失败 {}；展示表覆盖 {covered} 个型号，写入 {total} 条参数",
            misses.len()
        );
        on_progress(&BackfillProgress {
            phase: "done", done: total_models, total: total_models, ok, failed: misses.len(), missing: 0,
            current: String::new(), message: message.clone(),
        });
        Ok(message)
    } else {
        let message = format!("官网补参完成：{sku} 已入库（{total} 条参数）");
        on_progress(&BackfillProgress {
            phase: "done", done: total_models, total: total_models, ok, failed: misses.len(), missing: 0,
            current: String::new(), message: message.clone(),
        });
        Ok(message)
    }
}

/// 抓取官网参数并写入本机展示边库。`sku` 为空时批量补未抓取成品型号。
pub fn run_backfill(root: &Path, sku: &str, api_base: &str) -> Result<String, String> {
    run_backfill_with(root, sku, api_base, &BackfillOptions::default())
}

/// 带实时进度的官网补参（Tauri 壳层订阅进度事件用）。
pub fn run_backfill_with_events(
    root: &Path,
    sku: &str,
    api_base: &str,
    on_progress: &mut dyn FnMut(&BackfillProgress),
) -> Result<String, String> {
    run_backfill_with_progress(root, sku, api_base, &BackfillOptions::default(), on_progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_match_script_contract() {
        assert_eq!(file_name("A/B:C*D?\"E<F>G|H"), "A_B_C_D__E_F_G_H");
        assert_eq!(probe_name(&format!("{}S3000-10GT", "NB")), format!("MODEL-{}S3000-10GT", "NB"));
        assert_eq!(probe_name("MODEL-0274"), "MODEL-0274");
        assert_eq!(
            join_url("https://x.test/api/", ENDPOINT_TABLE, &[("productModel", "A B/C"), ("software", "V1")]),
            "https://x.test/api/spec/specTable?productModel=A%20B%2FC&software=V1"
        );
        assert_eq!(split_csv_line("型号,建议角色,\"a,b\""), vec!["型号", "建议角色", "a,b"]);
    }

    #[test]
    fn BRAND_search_origin_gets_anno_api_path() {
        assert_eq!(
            normalize_api_base("https://BRAND.com").unwrap(),
            "https://BRAND.com/anno/api"
        );
        assert_eq!(
            normalize_api_base("https://BRAND.com/").unwrap(),
            "https://BRAND.com/anno/api"
        );
        assert_eq!(
            normalize_api_base("https://BRAND.com/anno/api/spec/productSoftware?productModel=MODEL-0620").unwrap(),
            "https://BRAND.com/anno/api"
        );
    }

    #[test]
    fn url_normalization_accepts_base_endpoint_and_bare_hosts() {
        assert_eq!(
            normalize_api_base("https://search.example.test/anno/api/").unwrap(),
            "https://search.example.test/anno/api"
        );
        assert_eq!(
            normalize_api_base("search.example.test/anno/api").unwrap(),
            "https://search.example.test/anno/api"
        );
        assert_eq!(
            normalize_api_base("  \"https://search.example.test/anno/api/spec/specTable?productModel=MODEL-0620&software=V1#top\"  ").unwrap(),
            "https://search.example.test/anno/api"
        );
        assert_eq!(
            normalize_api_base("https://search.example.test/anno/api/spec/productSoftware?productModel=MODEL-0620").unwrap(),
            "https://search.example.test/anno/api"
        );
        assert_eq!(
            normalize_api_base("https://search.example.test/anno/api/spec/").unwrap(),
            "https://search.example.test/anno/api"
        );
        assert_eq!(
            normalize_api_base("http://spec.example.test:8080/api").unwrap(),
            "http://spec.example.test:8080/api"
        );
        assert!(normalize_api_base("ftp://search.example.test/api").is_err());
        assert!(normalize_api_base("https:///api").is_err());
    }

    #[test]
    fn brand_domains_accept_full_urls_bare_hosts_and_mixed_separators() {
        assert_eq!(
            normalize_brand_domains("https://www.example.com/product/a, example.org；www.example.net/").unwrap(),
            "https://www.example.com, https://example.org, https://www.example.net"
        );
        assert_eq!(
            normalize_brand_domains("https://www.example.com, WWW.EXAMPLE.COM").unwrap(),
            "https://www.example.com"
        );
        assert_eq!(normalize_brand_domains("  ").unwrap(), "");
        assert!(normalize_brand_domains("not a host").is_err());
    }

    #[test]
    fn configured_source_reads_saved_before_env_and_normalizes() {
        let root = std::env::temp_dir().join(format!("ictwb-source-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".local")).unwrap();
        std::fs::write(
            root.join(".local/official-source.json"),
            r#"{"brand_domains":"https://www.example.com/x","api_base":"https://api.example.test/anno/api/spec/specTable?productModel=A"}"#,
        ).unwrap();
        let (domains, api) = configured_source(&root);
        assert_eq!(domains, "https://www.example.com");
        assert_eq!(api, "https://api.example.test/anno/api");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn match_sku_only_accepts_unique_normalized_candidate() {
        let skus = vec!["MODEL-0186/1SFP".to_string(), "OTHER".to_string()];
        assert_eq!(match_sku("MODEL_0186_1SFP", &skus).as_deref(), Some("MODEL-0186/1SFP"));
        let dup = vec!["A/B".to_string(), "A_B".to_string()];
        assert_eq!(match_sku("A_B", &dup).as_deref(), Some("A_B"));
    }

    fn seed_db_for_import(root: &Path, skus: &[&str]) -> (PathBuf, PathBuf) {
        let local = root.join(".local");
        std::fs::create_dir_all(&local).unwrap();
        let main = local.join("ictwb.db");
        let official = local.join("official-params.db");
        let c = Connection::open(&main).unwrap();
        c.execute_batch("CREATE TABLE sku (sku_id TEXT PRIMARY KEY);").unwrap();
        for sku in skus {
            c.execute("INSERT INTO sku(sku_id) VALUES (?1)", rusqlite::params![sku]).unwrap();
        }
        let oc = Connection::open(&official).unwrap();
        ensure_official_table(&oc).unwrap();
        for sku in skus {
            oc.execute(
                "INSERT INTO sku_official_param(sku_model,seq,category,param_name,param_value) VALUES (?1,0,'c','原参数','原值')",
                rusqlite::params![sku],
            )
            .unwrap();
        }
        (main, official)
    }

    #[test]
    fn import_dumps_no_cache_preserves_existing_table() {
        let root = std::env::temp_dir().join(format!("ictwb-backfill-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (main, official) = seed_db_for_import(&root, &["A", "B"]);
        let (covered, total) = import_dumps(&root, &main, &official, "").unwrap();
        assert_eq!((covered, total), (0, 0));
        let c = Connection::open(&official).unwrap();
        let rows: i64 = c.query_row("SELECT COUNT(*) FROM sku_official_param", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 2, "空 dump 目录不得清空随包展示表");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_dumps_updates_only_dumped_models() {
        let root = std::env::temp_dir().join(format!("ictwb-backfill-partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (main, official) = seed_db_for_import(&root, &["A", "B"]);
        std::fs::create_dir_all(dump_dir(&root)).unwrap();
        std::fs::write(
            dump_path_for(&root, "A"),
            r#"{"data":{"specItems":[{"spec1":"端口","title":"电口","val":"24"}]}}"#,
        )
        .unwrap();
        let (covered, total) = import_dumps(&root, &main, &official, "").unwrap();
        assert_eq!((covered, total), (1, 1));
        let c = Connection::open(&official).unwrap();
        let a: String = c.query_row("SELECT param_value FROM sku_official_param WHERE sku_model='A' AND seq=0", [], |r| r.get(0)).unwrap();
        let b: String = c.query_row("SELECT param_value FROM sku_official_param WHERE sku_model='B' AND seq=0", [], |r| r.get(0)).unwrap();
        assert_eq!(a, "24");
        assert_eq!(b, "原值", "未抓取的型号不得被清掉");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn validate_base_url_normalizes_full_endpoint() {
        let root = std::env::temp_dir().join("ictwb-nonexistent-root");
        let got = validate_base_url(
            "https://api.example.test/anno/api/spec/productSoftware?productModel=A",
            &root,
        );
        assert_eq!(got.unwrap(), "https://api.example.test/anno/api");
    }

    #[test]
    fn backfill_fails_fast_without_base_url() {
        let root = std::env::temp_dir().join(format!("ictwb-backfill-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&root);
        // 清空环境变量避免命中开发机配置；显式空字符串仍由 validate 拒绝。
        let old = std::env::var_os("SPEC_API_BASE");
        unsafe { std::env::remove_var("SPEC_API_BASE"); }
        let r = run_backfill_with(&root, "X", "", &BackfillOptions::default());
        if let Some(v) = old { unsafe { std::env::set_var("SPEC_API_BASE", v); } }
        let _ = std::fs::remove_dir_all(&root);
        assert!(r.is_err());
    }
}
