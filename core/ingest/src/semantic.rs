//! D-876：规则失败后的本地离线语义兜底（Qwen3.5-0.8B 4bit，随包、离线、无 Token）。
//!
//! 分工（与 D-767 同一原则，不变量更严）：
//! - 规则成功路径完全不调用本模块；内置最小改写器（D-767）先跑，仍失败才到这里；
//! - 本地模型只输出**固定候选字段**（intent / stores / cameras_per_store / cameras_total / cameras / wan_mbps / hq_display）；
//! - 必然过「原句核对」：门店数、每店摄像头数必须独立从原句找到且与候选一致，
//!   合计由本模块重算，模型编造的数字一律丢掉；
//! - 行结构、槽位、硬约束、价格、选型全部交给 `nlq::multi_site_cctv_demand_with_counts` 固定生成，
//!   模型不生成需求 JSON、不写业务行；
//! - 缺关键数字时不猜：返回明确追问文案；非相关需求回退原规则拒答。
//! - 运行时只调用随包本地可执行文件（llama-cli，MIT）与随包 GGUF 权重；无网络、无云端兜底。

use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// 随包模型清单里的固定标识。
pub const MODEL_VERSION: &str = "qwen3.5-0.8b-q4_k_m";
/// 随包 Qwen3.5-0.8B 窄域 LoRA Q4_K_M.gguf 的固定 SHA-256（D-893 接入，R-14 权重锁点）。
pub const MODEL_SHA256: &str = "4f1ef60bb186bb177b06a50191c4108d6cda6fb53d9f1d5eb57d31f7fe10bb93";
/// 随包文件名（vendor 脚本与 App Resources 用这个名字）。
pub const MODEL_GGUF_FILE: &str = "qwen3.5-0.8b-q4_k_m.gguf";
/// 本地推理可执行文件覆盖项（开发期 / 测试用）。
pub const MODEL_BIN_ENV: &str = "ICTWB_LOCAL_MODEL_BIN";
/// 本地 GGUF 权重覆盖项。
pub const MODEL_GGUF_ENV: &str = "ICTWB_LOCAL_MODEL_GGUF";

/// 单次语义抽取超时（本地小模型实测 1.5–2.5 秒；不设任意业务阈值，只防子进程挂死）。
pub const SEMANTIC_TIMEOUT: Duration = Duration::from_secs(30);
/// 固定解码上限：只输出一个短 JSON。
const MAX_TOKENS: &str = "120";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SemanticError {
    /// 找不到随包可执行文件 / 权重，或无法启动。
    Unavailable { detail: String },
    /// 权重 SHA-256 与清单不一致（R-14）。
    ModelHashMismatch { expected: String, actual: String },
    /// 本地推理超时，已终止子进程。
    Timeout { secs: u64 },
    /// 子进程返回非零。
    Failed { code: Option<i32>, detail: String },
    /// 输出里没有可解析的固定字段 JSON。
    InvalidOutput { detail: String },
}

impl fmt::Display for SemanticError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SemanticError::Unavailable { detail } => write!(f, "model_unavailable: {detail}"),
            SemanticError::ModelHashMismatch { expected, actual } => {
                write!(f, "model_hash_mismatch: 期望 {expected}，实际 {actual}")
            }
            SemanticError::Timeout { secs } => write!(f, "model_timeout: 超过 {secs} 秒"),
            SemanticError::Failed { code, detail } => write!(
                f,
                "model_failed: 退出码 {}，{detail}",
                code.map(|c| c.to_string()).unwrap_or_else(|| "信号终止".to_string())
            ),
            SemanticError::InvalidOutput { detail } => write!(f, "invalid_output: {detail}"),
        }
    }
}

impl std::error::Error for SemanticError {}

impl SemanticError {
    pub fn reason(&self) -> &'static str {
        match self {
            SemanticError::Unavailable { .. } => "model_unavailable",
            SemanticError::ModelHashMismatch { .. } => "model_hash_mismatch",
            SemanticError::Timeout { .. } => "model_timeout",
            SemanticError::Failed { .. } => "model_failed",
            SemanticError::InvalidOutput { .. } => "invalid_output",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalModelPaths {
    pub bin: PathBuf,
    pub model: PathBuf,
}

/// 壳层注入的随包模型根目录（目录下含 `bin/llama-cli` 与 `share/qwen...gguf`）。
/// 壳层用 `resource_dir()/local-model` 注入；仅保留旧的 `.app` 相对布局兼容。
static CONFIGURED_LOCAL_MODEL_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// 只写一次；环境变量仍优先于本目录。
pub fn configure_local_model_dir(dir: PathBuf) {
    let _ = CONFIGURED_LOCAL_MODEL_DIR.set(dir);
}

fn local_model_bin_in(dir: &Path) -> Option<PathBuf> {
    let w = dir.join("bin").join("llama-cli.exe");
    let b = dir.join("bin").join("llama-cli");
    let p = if w.is_file() { w } else if b.is_file() { b } else { return None };
    Some(std::fs::canonicalize(&p).unwrap_or(p))
}

/// 让随包 llama-cli 在 Linux/Windows 也能找到同目录 `lib/` 下的动态库。
/// macOS 上 dylib 依赖 @loader_path，这里同样兜底设置；不覆盖用户已有值。
fn configure_local_model_lib_env(cmd: &mut Command, bin: &Path) {
    let Some(root) = bin.parent().and_then(|p| p.parent()) else { return };
    let lib = root.join("lib");
    if !lib.is_dir() {
        return;
    }
    let var = if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else if cfg!(windows) {
        "PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let mut dirs: Vec<PathBuf> = vec![lib];
    if cfg!(windows) {
        if let Some(bindir) = bin.parent() {
            dirs.push(bindir.to_path_buf());
        }
    }
    if let Some(existing) = std::env::var_os(var) {
        dirs.extend(std::env::split_paths(&existing));
    }
    if let Ok(joined) = std::env::join_paths(dirs) {
        cmd.env(var, joined);
    }
}

/// 随包布局：`<Resources>/local-model/bin/llama-cli`。
/// - 壳层显式注入目录（Tauri setup：`resource_dir()/local-model`，覆盖 Windows/Linux）
/// - macOS `.app`：`Contents/MacOS/<exe>` → `../Resources/local-model/bin/llama-cli`
/// - 通用：`<exe_dir>/local-model/bin/llama-cli`
/// 不在仓库 `.local` 兜底：开发期用环境变量显式指定，避免本机模型污染自动化测试。
pub fn bundled_local_model_bin(exe_dir: &Path) -> Option<PathBuf> {
    let configured = CONFIGURED_LOCAL_MODEL_DIR.get().map(PathBuf::as_path);
    resolve_bundled_local_model_bin(configured, exe_dir)
}

fn resolve_bundled_local_model_bin(configured: Option<&Path>, exe_dir: &Path) -> Option<PathBuf> {
    if let Some(dir) = configured {
        if let Some(p) = local_model_bin_in(dir) {
            return Some(p);
        }
    }
    for candidate in [
        exe_dir.join("../Resources/local-model"),
        exe_dir.join("local-model"),
    ] {
        if let Some(p) = local_model_bin_in(&candidate) {
            return Some(p);
        }
    }
    None
}

/// 随包权重：`<bundle>/bin/llama-cli` → `<bundle>/share/model.gguf`。
pub fn bundled_local_model_gguf(bin: &Path) -> Option<PathBuf> {
    let root = bin.parent()?.parent()?;
    let p = root.join("share").join(MODEL_GGUF_FILE);
    if p.is_file() {
        Some(std::fs::canonicalize(&p).unwrap_or(p))
    } else {
        None
    }
}

pub fn choose_local_model_bin(env_val: Option<std::ffi::OsString>, bundled: Option<PathBuf>) -> Option<PathBuf> {
    match env_val {
        Some(v) if !v.is_empty() => Some(PathBuf::from(v)),
        _ => bundled,
    }
}

fn resolve_local_model_gguf(env_val: Option<std::ffi::OsString>, bin: &Path) -> Option<PathBuf> {
    match env_val {
        Some(v) if !v.is_empty() => Some(PathBuf::from(v)),
        _ => bundled_local_model_gguf(bin),
    }
}

/// 解析当前进程可用的本地模型：环境变量优先，其次 `.app` 随包布局。
pub fn resolve_local_model() -> Result<LocalModelPaths, SemanticError> {
    let bundled = std::env::current_exe().ok().and_then(|exe| {
        let dir = exe.parent()?.to_path_buf();
        bundled_local_model_bin(&dir)
    });
    let bin = choose_local_model_bin(std::env::var_os(MODEL_BIN_ENV), bundled)
        .ok_or_else(|| SemanticError::Unavailable {
            detail: format!(
                "未找到随包本地模型可执行文件（{MODEL_BIN_ENV} 或 Resources/local-model/bin/llama-cli[.exe]）"
            ),
        })?;
    let model = resolve_local_model_gguf(std::env::var_os(MODEL_GGUF_ENV), &bin)
        .ok_or_else(|| SemanticError::Unavailable {
            detail: format!(
                "未找到随包本地模型权重（{MODEL_GGUF_ENV} 或 Resources/local-model/share/{MODEL_GGUF_FILE}）"
            ),
        })?;
    Ok(LocalModelPaths { bin, model })
}

/// 生产 / 评测 / 训练共用的唯一提示词模板（占位符 `{{TEXT}}`）。
/// 改模板只改 `fixtures/semantic-runtime/prompt.txt`，Rust 编译期与 Python 评测脚本都读这一份。
const PROMPT_TEMPLATE: &str = include_str!("../../../fixtures/semantic-runtime/prompt.txt");
/// 固定输出 schema 的 7 个键（与产品模型契约、评测脚本共用同一口径）。
pub const SCHEMA_KEYS: [&str; 7] = [
    "intent",
    "stores",
    "cameras_per_store",
    "cameras_total",
    "cameras",
    "wan_mbps",
    "hq_display",
];

/// 固定提示词（与训练、MLX/llama.cpp 评测共用同一模板；不读用户历史、不读真实业务文本）。
pub fn build_prompt(text: &str) -> String {
    PROMPT_TEMPLATE.replace("{{TEXT}}", text.trim())
}

/// 模型固定字段候选（解析后的原始值；是否采用由原句核对决定）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticExtraction {
    pub intent: String,
    pub stores: Option<u32>,
    pub cameras_per_store: Option<u32>,
    pub cameras_total: Option<u32>,
    pub cameras: Option<u32>,
    pub wan_mbps: Option<u32>,
    pub hq_display: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticRun {
    pub extraction: SemanticExtraction,
    pub model_sha256: String,
    pub raw_output: String,
}

fn sha256_file(path: &Path) -> Result<(u64, String), SemanticError> {
    let mut f = std::fs::File::open(path).map_err(|e| SemanticError::Unavailable {
        detail: format!("权重读不了（{}）：{e}", path.display()),
    })?;
    let mut hasher = Sha256::new();
    // 堆上分配：部分平台工作线程栈较小，1MB 栈数组可能溢出。
    let mut buf = vec![0u8; 1024 * 1024];
    let mut len = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| SemanticError::Unavailable {
            detail: format!("权重读失败（{}）：{e}", path.display()),
        })?;
        if n == 0 {
            break;
        }
        len += n as u64;
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    Ok((len, hex))
}

/// 同一进程内按（路径、大小）缓存权重哈希，避免每次兜底都重读 500MB。
fn cached_sha256(path: &Path) -> Result<String, SemanticError> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (u64, String)>>> = OnceLock::new();
    let len = std::fs::metadata(path)
        .map_err(|e| SemanticError::Unavailable {
            detail: format!("权重读不了（{}）：{e}", path.display()),
        })?
        .len();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some((cached_len, hash)) = map.get(path) {
            if *cached_len == len {
                return Ok(hash.clone());
            }
        }
    }
    let (actual_len, hash) = sha256_file(path)?;
    if let Ok(mut map) = cache.lock() {
        map.insert(path.to_path_buf(), (actual_len, hash.clone()));
    }
    Ok(hash)
}

/// 从模型 stdout 中提取固定 JSON 对象（容忍聊天横幅、前后说明与 Markdown 围栏）。
pub fn extract_json_object(stdout: &str) -> Result<SemanticExtraction, SemanticError> {
    let bytes = stdout.as_bytes();
    let mut starts = Vec::new();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'{' {
            starts.push(i);
        }
    }
    let mut last_err = "输出里没有任何 {…} 对象".to_string();
    // 优先选含 "intent" 的对象；从后往前找，避开提示词里打印的示例。
    for start in starts.into_iter().rev() {
        let mut depth = 0i32;
        let mut in_str = false;
        let mut esc = false;
        for (off, b) in bytes[start..].iter().enumerate() {
            if in_str {
                if esc {
                    esc = false;
                } else if *b == b'\\' {
                    esc = true;
                } else if *b == b'"' {
                    in_str = false;
                }
                continue;
            }
            match *b {
                b'"' => in_str = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        let cand = &stdout[start..start + off + 1];
                        if !cand.contains("\"intent\"") {
                            break;
                        }
                        match serde_json::from_str::<Value>(cand) {
                            Ok(v) => return parse_fields(&v),
                            Err(e) => {
                                last_err = format!("JSON 解析失败：{e}");
                                break;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Err(SemanticError::InvalidOutput { detail: last_err })
}

fn field_u32(v: &Value, key: &str) -> Result<Option<u32>, SemanticError> {
    match v.get(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .filter(|x| *x <= u32::MAX as u64)
            .map(|x| Some(x as u32))
            .ok_or_else(|| SemanticError::InvalidOutput {
                detail: format!("字段 {key} 不是非负整数：{n}"),
            }),
        Some(other) => Err(SemanticError::InvalidOutput {
            detail: format!("字段 {key} 必须是整数或 null，实际：{other}"),
        }),
        None => Err(SemanticError::InvalidOutput {
            detail: format!("缺少字段 {key}"),
        }),
    }
}

fn parse_fields(v: &Value) -> Result<SemanticExtraction, SemanticError> {
    let obj = v.as_object().ok_or_else(|| SemanticError::InvalidOutput {
        detail: "输出不是 JSON 对象".to_string(),
    })?;
    let missing: Vec<&str> = SCHEMA_KEYS
        .iter()
        .copied()
        .filter(|k| !obj.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        return Err(SemanticError::InvalidOutput {
            detail: format!("缺少固定字段：{}", missing.join(", ")),
        });
    }
    let extra: Vec<&str> = obj
        .keys()
        .map(String::as_str)
        .filter(|k| !SCHEMA_KEYS.contains(k))
        .collect();
    if !extra.is_empty() {
        return Err(SemanticError::InvalidOutput {
            detail: format!("存在额外字段：{}", extra.join(", ")),
        });
    }
    let intent = obj
        .get("intent")
        .and_then(Value::as_str)
        .ok_or_else(|| SemanticError::InvalidOutput {
            detail: "intent 必须是字符串".to_string(),
        })?
        .trim()
        .to_ascii_lowercase();
    if !matches!(intent.as_str(), "multi_site_cctv" | "cross_site_cctv" | "other" | "unclear") {
        return Err(SemanticError::InvalidOutput {
            detail: format!("intent 不在取值域：{intent}"),
        });
    }
    let hq_display = match obj.get("hq_display") {
        Some(Value::Bool(b)) => *b,
        Some(other) => {
            return Err(SemanticError::InvalidOutput {
                detail: format!("字段 hq_display 必须是 true/false，实际：{other}"),
            })
        }
        None => {
            return Err(SemanticError::InvalidOutput {
                detail: "缺少字段 hq_display".to_string(),
            })
        }
    };
    Ok(SemanticExtraction {
        intent,
        stores: field_u32(v, "stores")?,
        cameras_per_store: field_u32(v, "cameras_per_store")?,
        cameras_total: field_u32(v, "cameras_total")?,
        cameras: field_u32(v, "cameras")?,
        wan_mbps: field_u32(v, "wan_mbps")?,
        hq_display,
    })
}

/// 调用本地 llama-cli 跑一次固定抽取（不联网、无 Token）。
pub fn run_local_model(
    text: &str,
    paths: &LocalModelPaths,
    expected_sha256: Option<&str>,
    timeout: Duration,
) -> Result<SemanticRun, SemanticError> {
    if !paths.bin.is_file() {
        return Err(SemanticError::Unavailable {
            detail: format!("本地模型可执行文件不存在：{}", paths.bin.display()),
        });
    }
    if !paths.model.is_file() {
        return Err(SemanticError::Unavailable {
            detail: format!("本地模型权重不存在：{}", paths.model.display()),
        });
    }
    let actual_sha = cached_sha256(&paths.model)?;
    if let Some(expected) = expected_sha256 {
        if !actual_sha.eq_ignore_ascii_case(expected) {
            return Err(SemanticError::ModelHashMismatch {
                expected: expected.to_string(),
                actual: actual_sha,
            });
        }
    }
    let prompt = build_prompt(text);
    let mut cmd = Command::new(&paths.bin);
    configure_local_model_lib_env(&mut cmd, &paths.bin);
    cmd.arg("-m")
        .arg(&paths.model)
        .arg("-st")
        .arg("--jinja")
        .arg("--reasoning")
        .arg("off")
        .arg("--chat-template-kwargs")
        .arg("{\"enable_thinking\":false}")
        .arg("--no-display-prompt")
        .arg("--log-disable")
        .arg("-p")
        .arg(&prompt)
        .arg("-n")
        .arg(MAX_TOKENS)
        .arg("--temp")
        .arg("0")
        .arg("--top-k")
        .arg("1")
        .arg("-s")
        .arg("0")
        .arg("-ngl")
        .arg("99")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| SemanticError::Unavailable {
        detail: format!("无法启动 {}：{e}", paths.bin.display()),
    })?;
    let mut stdout_pipe = child.stdout.take().ok_or_else(|| SemanticError::Unavailable {
        detail: "无法读取本地模型 stdout".to_string(),
    })?;
    let mut stderr_pipe = child.stderr.take().ok_or_else(|| SemanticError::Unavailable {
        detail: "无法读取本地模型 stderr".to_string(),
    })?;
    let out_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });
    let err_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(SemanticError::Timeout {
                        secs: timeout.as_secs(),
                    });
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(SemanticError::Failed {
                    code: None,
                    detail: format!("等待子进程失败：{e}"),
                });
            }
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    if !status.success() {
        let detail = stderr.lines().last().unwrap_or("无 stderr 输出").trim().to_string();
        return Err(SemanticError::Failed {
            code: status.code(),
            detail,
        });
    }
    let extraction = match extract_json_object(&stdout) {
        Ok(extraction) => extraction,
        Err(err) => {
            // 可选调试落盘：R-30 复核要求保留失败原始输出（仅设置 ICTWB_SEMANTIC_RAW_DIR 时启用，生产不写盘）。
            if let Ok(dir) = std::env::var("ICTWB_SEMANTIC_RAW_DIR") {
                let dir = std::path::PathBuf::from(dir);
                let _ = std::fs::create_dir_all(&dir);
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let path = dir.join(format!("raw-{stamp}-{}.txt", std::process::id()));
                let body = format!(
                    "error={err}\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}\n"
                );
                let _ = std::fs::write(path, body);
            }
            return Err(err);
        }
    };
    Ok(SemanticRun {
        extraction,
        model_sha256: actual_sha,
        raw_output: stdout,
    })
}

// ---------- 原句核对（确定性、独立于模型输出） ----------

fn cn_digit(c: char) -> Option<u32> {
    match c {
        '零' | '〇' => Some(0),
        '一' => Some(1),
        '二' | '两' | '俩' => Some(2),
        '三' => Some(3),
        '四' => Some(4),
        '五' => Some(5),
        '六' => Some(6),
        '七' => Some(7),
        '八' => Some(8),
        '九' => Some(9),
        _ => None,
    }
}

fn is_cn_num_char(c: char) -> bool {
    cn_digit(c).is_some() || matches!(c, '十' | '百' | '千' | '万')
}

/// 中文数字 → u32（支持「两 / 十二 / 二十三 / 一百零五 / 一千二百」）。
pub fn parse_cn_number(s: &str) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    let mut total = 0u32;
    let mut section = 0u32;
    let mut digit: Option<u32> = None;
    for c in s.chars() {
        if let Some(d) = cn_digit(c) {
            if c == '零' || c == '〇' {
                if digit.is_some() {
                    section = section.checked_add(digit? * 10)?;
                }
                digit = Some(d);
            } else if let Some(prev) = digit.take() {
                // 连续数字（如「二三」）按拼接读：23
                digit = Some(prev.checked_mul(10)?.checked_add(d)?);
            } else {
                digit = Some(d);
            }
            continue;
        }
        let unit = match c {
            '十' => 10u32,
            '百' => 100,
            '千' => 1000,
            '万' => 10000,
            _ => return None,
        };
        if unit == 10000 {
            section = section.checked_add(digit.take().unwrap_or(0))?;
            if section == 0 {
                section = 1;
            }
            total = total.checked_add(section.checked_mul(10000)?)?;
            section = 0;
        } else {
            let d = digit.take().unwrap_or(1);
            section = section.checked_add(d.checked_mul(unit)?)?;
        }
    }
    total.checked_add(section)?.checked_add(digit.unwrap_or(0))
}

fn chars_match(chars: &[char], pos: usize, pat: &[char]) -> bool {
    pos + pat.len() <= chars.len() && chars[pos..pos + pat.len()] == *pat
}

fn parse_number_ending_at(chars: &[char], mut end: usize) -> Option<u32> {
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    // 去掉一个量词（家 / 个 / 间 / 处 / 所 / 座 / 条）
    if end > 0 && matches!(chars[end - 1], '家' | '个' | '间' | '处' | '所' | '座' | '条') {
        end -= 1;
        while end > 0 && chars[end - 1].is_whitespace() {
            end -= 1;
        }
    }
    if end == 0 {
        return None;
    }
    // 阿拉伯数字
    let mut start = end;
    while start > 0 && chars[start - 1].is_ascii_digit() {
        start -= 1;
    }
    if start < end {
        let s: String = chars[start..end].iter().collect();
        return s.parse::<u32>().ok().filter(|n| *n > 0);
    }
    // 中文数字
    let mut start = end;
    while start > 0 && is_cn_num_char(chars[start - 1]) {
        start -= 1;
    }
    if start < end {
        let s: String = chars[start..end].iter().collect();
        return parse_cn_number(&s).filter(|n| *n > 0);
    }
    None
}

fn parse_number_starting_at(chars: &[char], mut i: usize) -> Option<(u32, usize)> {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() {
        return None;
    }
    if chars[i].is_ascii_digit() {
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let s: String = chars[start..i].iter().collect();
        let n = s.parse::<u32>().ok().filter(|n| *n > 0)?;
        return Some((n, i));
    }
    if is_cn_num_char(chars[i]) {
        let start = i;
        while i < chars.len() && is_cn_num_char(chars[i]) {
            i += 1;
        }
        let s: String = chars[start..i].iter().collect();
        let n = parse_cn_number(&s).filter(|n| *n > 0)?;
        return Some((n, i));
    }
    None
}

fn find_all_chars(chars: &[char], pat: &str) -> Vec<usize> {
    let p: Vec<char> = pat.chars().collect();
    let mut out = Vec::new();
    if p.is_empty() || p.len() > chars.len() {
        return out;
    }
    for i in 0..=chars.len() - p.len() {
        if chars_match(chars, i, &p) {
            out.push(i);
        }
    }
    out
}

const STORE_NOUNS: &[&str] = &[
    "连锁门店", "连锁店", "营业网点", "营业点", "直营店", "便利店", "门店", "分店", "店铺",
    "店面", "网点", "分号",
];

/// 从原句独立找「门店数」：只认「数字 + 量词 + 门店名词」或「门店数 + 数字 + 家」。
pub fn grounded_store_count(text: &str) -> Option<u32> {
    let chars: Vec<char> = text.chars().collect();
    for kw in STORE_NOUNS {
        for pos in find_all_chars(&chars, kw) {
            if let Some(n) = parse_number_ending_at(&chars, pos) {
                return Some(n);
            }
        }
    }
    // 反向：「门店数量 7 家 / 门店 7 个」——必须带量词，避免把「门店 6 路」误当门店数。
    for kw in STORE_NOUNS {
        for pos in find_all_chars(&chars, kw) {
            let mut i = pos + kw.chars().count();
            let mut skipped = 0;
            while i < chars.len() && skipped < 4 && matches!(chars[i], ' ' | '数' | '量' | '共' | '有' | '为' | ':' | '：') {
                i += 1;
                skipped += 1;
            }
            if let Some((n, j)) = parse_number_starting_at(&chars, i) {
                let mut k = j;
                while k < chars.len() && chars[k].is_whitespace() {
                    k += 1;
                }
                if k < chars.len() && matches!(chars[k], '家' | '个' | '间' | '处' | '所' | '座') {
                    return Some(n);
                }
            }
        }
    }
    None
}

const PER_PREFIXES: &[&str] = &[
    "每一个门店", "每一家门店", "每一个分店", "每个营业网点", "每一个网点",
    "每家门店", "每个门店", "每个分店", "每家店", "每个店", "每间店",
    "每间门店", "每间分店", "每一个门店", "每一间门店",
    "每个地方", "每一个地方", "每个网点", "每个点", "每个铺面", "每一间", "每一家店",
    "每处分店", "每处门店", "每处连锁店", "每处营业网点", "每处直营店", "每处便利店",
    "每处网点", "每处店铺", "单店",
    "各个门店", "各个分店", "各门店", "各分店", "各店", "各点", "各个点", "各家", "各店",
    "每店", "每处", "每间", "每家", "每个", "每一家", "各",
];

const CAMERA_NOUNS: &[&str] = &["监控摄像头", "摄像头", "摄像机", "监控点", "探头", "监控"];

fn has_camera_word(chars: &[char], from: usize, window: usize) -> bool {
    let end = (from + window).min(chars.len());
    CAMERA_NOUNS.iter().any(|k| find_all_chars(&chars[from..end], k).into_iter().next().is_some())
}

fn parse_per_count_after(chars: &[char], start: usize) -> Option<u32> {
    let mut i = start;
    let mut skipped = 0;
    while i < chars.len() && skipped < 8 {
        let c = chars[i];
        if c.is_whitespace() || matches!(c, ':' | '：' | '，' | ',' | '的') {
            i += 1;
            skipped += 1;
            continue;
        }
        if matches!(c, '有' | '装' | '配' | '布' | '放' | '设' | '置' | '需' | '要' | '上' | '约' | '大' | '概' | '至' | '少' | '共' | '安' | '部' | '署') {
            i += 1;
            skipped += 1;
            continue;
        }
        break;
    }
    let (n, mut j) = parse_number_starting_at(chars, i)?;
    while j < chars.len() && chars[j].is_whitespace() {
        j += 1;
    }
    let mut is_route = false;
    if j < chars.len() && matches!(chars[j], '路' | '个' | '台' | '只' | '套' | '支' | '点' | '处' | '间' | '家' | '部') {
        is_route = chars[j] == '路';
        j += 1;
    }
    // 数量后面允许少量空格 /「的」/「监控」等；摄像头词在 12 字窗口内出现即认。
    if is_route || has_camera_word(chars, j, 12) {
        Some(n)
    } else {
        None
    }
}

/// 从原句独立找「每店摄像头数」：前缀 + 数字 + 量词 + 摄像头词（反向「摄像头每店 N 路」也认）。
pub fn grounded_per_store_camera_count(text: &str) -> Option<u32> {
    let chars: Vec<char> = text.chars().collect();
    let mut prefixes: Vec<Vec<char>> = PER_PREFIXES.iter().map(|p| p.chars().collect()).collect();
    prefixes.sort_by(|a, b| b.len().cmp(&a.len()));
    for pat in &prefixes {
        for pos in find_all_chars(&chars, &pat.iter().collect::<String>()) {
            if let Some(n) = parse_per_count_after(&chars, pos + pat.len()) {
                return Some(n);
            }
        }
    }
    // 反向：「摄像头每店 6 路」
    for cam in CAMERA_NOUNS {
        for pos in find_all_chars(&chars, cam) {
            let mut i = pos + cam.chars().count();
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            for pat in &prefixes {
                if chars_match(&chars, i, pat) {
                    if let Some(n) = parse_per_count_after(&chars, i + pat.len()) {
                        return Some(n);
                    }
                }
            }
        }
    }
    None
}

/// 数量词后是否在摄像头词之前先出现「门店 / 场所」名词——避免把「五个便利店要布监控」的 5 当摄像头路数。
fn has_camera_word_unless_place_first(chars: &[char], from: usize, window: usize) -> bool {
    const PLACE_BARRIERS: &[&str] = &[
        "分支", "机房", "仓库", "办公室", "总部", "营业厅", "房间", "楼层", "楼栋",
        "办公点", "办公区", "地点", "站点", "园区", "厂区", "校区", "场所",
        "城市", "网点",
    ];
    let end = (from + window).min(chars.len());
    let cam_min = CAMERA_NOUNS
        .iter()
        .filter_map(|k| find_all_chars(&chars[from..end], k).into_iter().next())
        .min();
    let place_min = STORE_NOUNS
        .iter()
        .chain(PLACE_BARRIERS.iter())
        .filter_map(|k| find_all_chars(&chars[from..end], k).into_iter().next())
        .min();
    match (cam_min, place_min) {
        (Some(c), Some(p)) => c < p,
        (Some(_), None) => true,
        _ => false,
    }
}

/// 从原句独立找「摄像头总路数」：数字 + 量词（个/路/台/只/套/支/点/处/部）+ 可选「多/余/来」+
/// 16 字内出现摄像头词；跳过前面带「每/各」的按店数量，避免把「每店 6 路」当总数。
/// 返回 (数字, 是否模糊量如「20多个」)。
pub fn grounded_total_camera_count(text: &str) -> Option<(u32, bool)> {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if !(chars[i].is_ascii_digit() || is_cn_num_char(chars[i])) {
            continue;
        }
        if i > 0 && (chars[i - 1].is_ascii_digit() || is_cn_num_char(chars[i - 1])) {
            continue;
        }
        let Some((n, mut j)) = parse_number_starting_at(&chars, i) else {
            continue;
        };
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        // 「20多个」= 数字 + 多/余/来 + 量词；也兼容「20个多」这种倒装。
        let mut fuzzy = false;
        if j < chars.len() && matches!(chars[j], '多' | '余' | '来') {
            fuzzy = true;
            j += 1;
        }
        if j >= chars.len() || !matches!(chars[j], '个' | '路' | '台' | '只' | '套' | '支' | '点' | '处' | '部') {
            continue;
        }
        j += 1;
        if j < chars.len() && matches!(chars[j], '多' | '余' | '来') {
            fuzzy = true;
            j += 1;
        }
        if !has_camera_word_unless_place_first(&chars, j, 16) {
            continue;
        }
        let back: String = chars[i.saturating_sub(6)..i].iter().collect();
        if back.contains('每') || back.contains('各') {
            continue;
        }
        return Some((n, fuzzy));
    }
    // 反向：「摄像头有 20 多个」「摄像头 20 路」
    for cam in CAMERA_NOUNS {
        for pos in find_all_chars(&chars, cam) {
            let mut i = pos + cam.chars().count();
            while i < chars.len()
                && (chars[i].is_whitespace()
                    || matches!(chars[i], '有' | '共' | '约' | '装' | '为' | '是' | '：' | ':' | ',' | '，'))
            {
                i += 1;
            }
            let Some((n, mut j)) = parse_number_starting_at(&chars, i) else {
                continue;
            };
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let mut fuzzy = false;
            if j < chars.len() && matches!(chars[j], '多' | '余' | '来') {
                fuzzy = true;
                j += 1;
            }
            if j < chars.len() && matches!(chars[j], '个' | '路' | '台' | '只' | '套' | '支' | '点' | '处' | '部') {
                j += 1;
                if j < chars.len() && matches!(chars[j], '多' | '余' | '来') {
                    fuzzy = true;
                }
                return Some((n, fuzzy));
            }
        }
    }
    None
}

/// 从原句独立找「宽带速率（Mbps）」：只认「宽带 / 专线 / 带宽」附近的数字 + M/Mbps/兆/G。
pub fn grounded_wan_mbps(text: &str) -> Option<u32> {
    let chars: Vec<char> = text.chars().collect();
    let rate_at = |i: usize| -> Option<(u32, char, usize)> {
        if i >= chars.len() || !chars[i].is_ascii_digit() {
            return None;
        }
        let mut j = i;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        let num: u32 = chars[i..j].iter().collect::<String>().parse().ok()?;
        let mut k = j;
        while k < chars.len() && chars[k].is_whitespace() {
            k += 1;
        }
        if k >= chars.len() {
            return None;
        }
        let unit = chars[k];
        match unit {
            'M' | 'm' | '兆' => Some((num, unit, k + 1)),
            'G' | 'g' => Some((num.saturating_mul(1000), unit, k + 1)),
            _ => None,
        }
    };
    for kw in ["宽带", "专线", "带宽"] {
        for pos in find_all_chars(&chars, kw) {
            let end = (pos + kw.chars().count() + 12).min(chars.len());
            let mut i = pos + kw.chars().count();
            while i < end {
                if let Some((n, _, _)) = rate_at(i) {
                    return Some(n);
                }
                i += 1;
            }
            // 反向：「1000M 宽带」
            let start = pos.saturating_sub(10);
            let mut i = start;
            while i < pos {
                if let Some((n, _, next)) = rate_at(i) {
                    if next <= pos || chars[next..pos].iter().all(|c| c.is_whitespace()) {
                        return Some(n);
                    }
                }
                i += 1;
            }
        }
    }
    None
}

/// 原句是否明确说「摄像头只在本店/本地用，不联网、不往外传」——这类句子不是多门店/跨城回传需求。
pub fn looks_like_local_only_cctv(text: &str) -> bool {
    if has_interrogative_cctv_transfer(text) {
        return false;
    }
    if has_external_cctv_intent(text) {
        return false;
    }
    if has_negated_cctv_transfer(text) {
        return true;
    }
    if has_vague_hq_view(text) && !has_explicit_local_exclusion(text) {
        return false;
    }
    const LOCAL_ONLY: &[&str] = &[
        "不传总部", "不传到", "不传过去", "不传外网", "不往外传", "不传", "不联网", "不上外网",
        "不接外网", "不连接外网", "不需要外网", "不需外网", "无需联网", "不需联网", "不用联网",
        "不用上传", "不需要上传", "不要上传", "无需上传", "不上传", "不回传", "不上云", "不汇总",
        "不集中", "不往总部", "不往外地", "不对外", "本地录像", "本地存储", "本地保存",
        "本地存档", "本地存着", "本地存", "本地看", "本地查看", "本地保存", "只存本地", "存本地",
        "只存本地一份", "存在本地", "只存在本地", "只保存在本地", "保存在本地", "只留在本地",
        "留在本地", "只留本地", "存到本地", "存在门店", "只保存在门店", "只保存门店", "保存在门店",
        "只留在门店", "留在门店", "留在各店", "留在店里", "留在本店", "留在店内", "各店保存",
        "各店保留", "各店留存", "各店本地", "只在本店", "只在各店", "只在店里", "只在店内",
        "就在各店", "就在店里", "就在店内", "仅在各店", "本机", "只在本机", "只做本地", "仅本地",
        "只本地", "就地存",
    ];
    LOCAL_ONLY.iter().any(|k| text.contains(k))
}

/// 疑问句「能不能传到 / 能否上传」实际在问可行方案，不按 local-only 否定处理。
fn has_interrogative_cctv_transfer(text: &str) -> bool {
    ["能不能传", "可不可以传", "能否传", "能不能上传", "能否上传", "能不能回传", "能否回传"]
        .iter()
        .any(|k| text.contains(k))
}

/// 模糊的总部查看诉求（不含具体传输动词）；单独出现时不算 local-only（如「本地存储，总部要看实时画面」）。
fn has_vague_hq_view(text: &str) -> bool {
    ["总部要看", "总部要查看", "总部查看", "总部实时查看", "总部看实时", "总部看画面"]
        .iter()
        .any(|k| text.contains(k))
}

/// 明确的排他性本地约束（与「总部要看/查看」同句出现时，按冲突句回退，不直接生成多门店整网）。
fn has_explicit_local_exclusion(text: &str) -> bool {
    [
        "不联网", "不接外网", "不上外网", "不需要外网", "只保存在本地", "只存本地", "只留在本地",
        "只保存在门店", "只在本店", "只在各店", "只在店里", "只在店内", "数据不出店", "不出店",
    ]
    .iter()
    .any(|k| text.contains(k))
}

fn is_clause_sep(c: char) -> bool {
    matches!(c, '，' | ',' | '。' | '.' | '；' | ';' | '！' | '!' | '？' | '?' | '、' | '\n')
}

fn has_clause_negation(chars: &[char], verb_index: usize) -> bool {
    if verb_index > chars.len() {
        return false;
    }
    let start = chars[..verb_index]
        .iter()
        .rposition(|c| is_clause_sep(*c))
        .map(|p| p + 1)
        .unwrap_or(0);
    let end = chars[verb_index..]
        .iter()
        .position(|c| is_clause_sep(*c))
        .map(|p| verb_index + p)
        .unwrap_or(chars.len());
    // 后置否定：「上传总部就不用了 / 没必要 / 就算了 / 免了 / 不用了」。只看同一分句内动词及其之后。
    // 「行不行」是正向征询（相当于「可不可以」），其中的「不行」不是后置否定。
    let post: String = chars[verb_index..end].iter().collect::<String>().replace("行不行", "");
    const POST_NEG: &[&str] = &[
        "就不用了", "就不传", "就不上传", "没必要", "免了", "就算了", "不用了", "不需要", "不用",
        "不必", "不行", "不好", "算了", "取消", "停止", "暂停", "禁止",
    ];
    for n in POST_NEG {
        if let Some(pos) = post.find(n) {
            // 「上传总部不需要本地存储」中「不需要」修饰的是本地存储，不是上传本身。
            let after = post[pos + n.len()..]
                .trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '做' | '再' | '在' | '把' | '去' | '弄')
                })
                .trim_start_matches("另外");
            let negates_local_storage_only = matches!(*n, "不需要" | "不用" | "不必")
                && [
                    "本地存储", "本地保存", "本地留存", "本地存", "本地录像", "本地录制",
                    "做本地", "做存储", "再存储", "再保存", "存本地", "保存本地", "存储",
                    "保存", "留存",
                ]
                .iter()
                .any(|k| after.starts_with(k));
            if !negates_local_storage_only {
                return true;
            }
        }
    }
    // 跨问号的后置否定：「上传总部？不用」。问号后紧跟否定短语也视为否定。
    if end < chars.len() && matches!(chars[end], '？' | '?') {
        let after: String = chars[end + 1..(end + 1 + 8).min(chars.len())].iter().collect();
        let after = after.trim_start();
        if ["不用", "没必要", "就算了", "不需要", "免了", "不必"].iter().any(|n| after.starts_with(n)) {
            return true;
        }
    }
    // 前置否定：同一分句内、动词前最多 24 字；按词/边界识别，避免「分别 / 免费 / 未来」误伤。
    let from = start.max(verb_index.saturating_sub(24));
    let prefix = &chars[from..verb_index];
    const NEG_MULTI: &[&str] = &[
        "不要", "不需要", "不用", "无需", "无须", "不需", "不必", "不得", "禁止", "取消", "停止",
        "暂停", "暂缓", "并没有", "不能", "没法", "无法", "拒绝", "避免",
    ];
    let mut last_neg_end: Option<usize> = None;
    let mut i = 0;
    while i < prefix.len() {
        let rest: String = prefix[i..].iter().take(3).collect();
        if let Some(tok) = NEG_MULTI.iter().find(|t| rest.starts_with(**t)) {
            last_neg_end = Some(i + tok.chars().count());
            i += tok.chars().count();
            continue;
        }
        let c = prefix[i];
        let neg_single = match c {
            '不' | '没' => true,
            '未' => prefix.get(i + 1) != Some(&'来'),
            '别' => {
                let prev = if i > 0 { Some(prefix[i - 1]) } else { None };
                !matches!(prev, Some('分' | '区' | '特' | '类' | '性' | '识' | '个' | '告' | '级' | '差'))
            }
            '免' => !matches!(prefix.get(i + 1), Some('费' | '税')),
            '勿' | '莫' => true,
            _ => false,
        };
        if neg_single {
            last_neg_end = Some(i + 1);
        }
        i += 1;
    }
    if let Some(pos) = last_neg_end {
        // 若否定词之后出现转折/递进连接词，则该否定修饰前面的动作，不修饰当前传输动词
        // （如「本地不存只上传总部」「不联网也要上传总部」「本地不保存直接上传总部」）。
        // 只有否定词先修饰「不联网 / 不存 / 不保存 / 不上云」这类前段状态/动作、后面再用
        // 连接词转去说传输时，才解除对当前传输动词的否定；「不要把录像也上传」的「也」仍在否定辖域内。
        let tail: String = prefix[pos..].iter().collect();
        const CONNECTORS: &[&str] = &["只", "也", "还", "但", "仍", "而", "直接", "全部", "同时", "就"];
        const LOCAL_STATES: &[&str] = &["联网", "外网", "存", "保存", "上云", "接外网", "连接外网"];
        if CONNECTORS.iter().any(|k| tail.contains(k))
            && LOCAL_STATES.iter().any(|k| tail.contains(k))
        {
            return false;
        }
        return true;
    }
    false
}

fn find_unnegated_term(chars: &[char], term: &str) -> bool {
    let needle: Vec<char> = term.chars().collect();
    if needle.is_empty() || chars.len() < needle.len() {
        return false;
    }
    for i in 0..=chars.len() - needle.len() {
        if chars[i..i + needle.len()] == needle[..] && !has_clause_negation(chars, i) {
            return true;
        }
    }
    false
}

/// 原句是否明显要「往回传 / 汇总 / 集中看」——混合句「本地也存一份，同时上传总部」不能被当成 local-only。
fn has_external_cctv_intent(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    const POSITIVE: &[&str] = &[
        "上传", "回传", "传到", "传回", "传至", "传往", "传给", "传去", "传", "汇总", "汇聚",
        "集中", "统一查看", "统一看", "统一调阅", "统一管理", "接入总部", "上墙", "联网集中",
        "送到总部", "送总部", "传总部", "走专线", "专线上传",
    ];
    POSITIVE.iter().any(|k| find_unnegated_term(&chars, k))
}

/// 是否存在“否定 + 传输动词”表达（如 不要把录像上传 / 不需要传到 / 禁止上传 / 取消上传 / 不传）。
fn has_negated_cctv_transfer(text: &str) -> bool {
    const VERBS: &[&str] = &["上传", "回传", "传到", "传回", "传至", "传往", "传给", "传去", "传", "汇总", "汇聚"];
    let chars: Vec<char> = text.chars().collect();
    for k in VERBS {
        let needle: Vec<char> = k.chars().collect();
        if needle.is_empty() || chars.len() < needle.len() {
            continue;
        }
        for i in 0..=chars.len() - needle.len() {
            if chars[i..i + needle.len()] == needle[..] && has_clause_negation(&chars, i) {
                return true;
            }
        }
    }
    false
}

/// 原句是否明显在说「多门店 + 摄像头 + 总部/异地组网」——用于决定缺数时追问还是拒答。
pub fn looks_like_multi_site_cctv(text: &str) -> bool {
    if looks_like_local_only_cctv(text) {
        return false;
    }
    let has_store = STORE_NOUNS.iter().any(|k| text.contains(k))
        || ["连锁", "多门店", "多个门店", "门店", "分店", "营业网点", "各店", "直营店"].iter().any(|k| text.contains(k));
    let has_camera = ["摄像头", "摄像机", "监控", "探头", "画面"].iter().any(|k| text.contains(k));
    let has_multi_or_hq = ["总部", "上墙", "回传", "传回", "汇总", "汇聚", "汇总到", "异地", "组网", "连锁", "统一查看", "统一看", "统一调阅", "统一管理", "统一平台", "集中查看", "集中看", "集中管理", "调阅", "接入总部", "总部平台"]
        .iter()
        .any(|k| text.contains(k));
    has_store && has_camera && has_multi_or_hq
}

/// 原句是否明显在说「单个分支 / 跨城异地组网 + 摄像头传到另一地」——用于决定缺数时追问还是拒答。
pub fn looks_like_cross_site_cctv(text: &str) -> bool {
    if looks_like_multi_site_cctv(text) || looks_like_local_only_cctv(text) {
        return false;
    }
    let has_camera = CAMERA_NOUNS.iter().any(|k| text.contains(k)) || text.contains("画面");
    let has_cross = [
        "异地组网", "异地", "跨城", "跨市", "跨地区", "跨地域", "传到", "传回", "回传", "传给", "传去",
        "传至", "传往", "网传", "送到", "送回", "连到", "汇总到", "上墙", "总部",
    ]
    .iter()
    .any(|k| text.contains(k));
    has_camera && has_cross
}

/// 原句核对结果：只有模型值与原句独立读数一致才保留；合计永远由引擎重算。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedFields {
    pub stores: Option<u32>,
    pub cameras_per_store: Option<u32>,
    pub cameras_total: Option<u32>,
    pub cross_site_cameras: Option<u32>,
    pub cross_site_cameras_fuzzy: bool,
    pub wan_mbps: Option<u32>,
    pub rejected: Vec<String>,
    pub model_total_mismatch: bool,
}

pub fn verify_against_text(text: &str, ex: &SemanticExtraction) -> VerifiedFields {
    let g_stores = grounded_store_count(text);
    let g_per = grounded_per_store_camera_count(text);
    let mut rejected = Vec::new();

    let check = |name: &str,
                 model: Option<u32>,
                 grounded: Option<u32>,
                 rejected: &mut Vec<String>|
     -> Option<u32> {
        match (model, grounded) {
            (Some(m), Some(g)) if m == g => Some(g),
            (Some(m), Some(g)) => {
                rejected.push(format!("{name}:模型{m}≠原句{g}"));
                None
            }
            (Some(m), None) => {
                rejected.push(format!("{name}:模型{m}在原句找不到依据"));
                None
            }
            (None, _) => None,
        }
    };
    let stores = check("stores", ex.stores, g_stores, &mut rejected);
    let cameras_per_store = check("cameras_per_store", ex.cameras_per_store, g_per, &mut rejected);
    let (cameras_total, model_total_mismatch) = match (stores, cameras_per_store) {
        (Some(s), Some(p)) => {
            let total = s.saturating_mul(p);
            let mismatch = ex.cameras_total.is_some_and(|m| m != total);
            (Some(total), mismatch)
        }
        _ => (None, false),
    };
    // cross_site_cctv：总路数与宽带速率也走同一套原句核对；模型填错或原句找不到依据即丢弃。
    let grounded_total = grounded_total_camera_count(text);
    let cross_site_cameras = check(
        "cameras",
        ex.cameras,
        grounded_total.map(|(n, _)| n),
        &mut rejected,
    );
    let cross_site_cameras_fuzzy = cross_site_cameras.is_some()
        && grounded_total.map(|(_, fuzzy)| fuzzy).unwrap_or(false);
    let wan_mbps = check("wan_mbps", ex.wan_mbps, grounded_wan_mbps(text), &mut rejected);
    VerifiedFields {
        stores,
        cameras_per_store,
        cameras_total,
        cross_site_cameras,
        cross_site_cameras_fuzzy,
        wan_mbps,
        rejected,
        model_total_mismatch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_model_bin_prefers_configured_dir_then_exe_relative_layout() {
        let base = std::env::temp_dir().join(format!(
            "ictwb-semantic-model-dir-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let configured = base.join("configured");
        let exe_dir = base.join("app/Contents/MacOS");
        let relative = base.join("app/Contents/Resources/local-model");
        for root in [&configured, &relative] {
            std::fs::create_dir_all(root.join("bin")).unwrap();
            std::fs::write(root.join("bin/llama-cli"), b"fake").unwrap();
        }
        std::fs::create_dir_all(&exe_dir).unwrap();

        let want_configured = std::fs::canonicalize(configured.join("bin/llama-cli")).unwrap();
        assert_eq!(
            resolve_bundled_local_model_bin(Some(&configured), &exe_dir),
            Some(want_configured),
            "壳层配置的 resource_dir/local-model 必须优先"
        );
        let want_relative = std::fs::canonicalize(relative.join("bin/llama-cli")).unwrap();
        assert_eq!(
            resolve_bundled_local_model_bin(None, &exe_dir),
            Some(want_relative),
            "未配置目录时保持 macOS .app 相对布局"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn cn_numbers_parse_common_forms() {
        assert_eq!(parse_cn_number("七"), Some(7));
        assert_eq!(parse_cn_number("两"), Some(2));
        assert_eq!(parse_cn_number("十"), Some(10));
        assert_eq!(parse_cn_number("十二"), Some(12));
        assert_eq!(parse_cn_number("二十三"), Some(23));
        assert_eq!(parse_cn_number("一百零五"), Some(105));
        assert_eq!(parse_cn_number("一千二百"), Some(1200));
        assert_eq!(parse_cn_number("乱七八糟"), None);
    }

    #[test]
    fn grounders_read_store_and_per_store_counts() {
        assert_eq!(grounded_store_count("7家连锁门店，每店6路摄像头需要传回总部上墙"), Some(7));
        assert_eq!(grounded_per_store_camera_count("7家连锁门店，每店6路摄像头需要传回总部上墙"), Some(6));
        assert_eq!(grounded_store_count("七家连锁店，每家门店装十二路摄像头，画面回传总部"), Some(7));
        assert_eq!(grounded_per_store_camera_count("七家连锁店，每家门店装十二路摄像头，画面回传总部"), Some(12));
        assert_eq!(grounded_store_count("3家分店，各点装4台摄像头"), Some(3));
        assert_eq!(grounded_per_store_camera_count("3家分店，各点装4台摄像头"), Some(4));
        assert_eq!(grounded_store_count("12个营业网点，每个网点8个摄像机"), Some(12));
        assert_eq!(grounded_per_store_camera_count("12个营业网点，每个网点8个摄像机"), Some(8));
        assert_eq!(grounded_per_store_camera_count("6间门店，每间装3台摄像头"), Some(3));
        assert_eq!(grounded_per_store_camera_count("5家直营店，单店4路监控"), Some(4));
        assert_eq!(grounded_per_store_camera_count("9家便利店，各家装6个探头"), Some(6));
        assert_eq!(grounded_store_count("办公楼需要2台24口交换机"), None);
        assert_eq!(grounded_per_store_camera_count("办公楼需要2台24口交换机"), None);
        assert_eq!(grounded_store_count("酒店有120个房间需要无线覆盖"), None);
        assert_eq!(grounded_store_count("门店数量 10 家，每店 4 路摄像头"), Some(10));
    }

    fn ex(intent: &str, s: Option<u32>, p: Option<u32>, t: Option<u32>) -> SemanticExtraction {
        SemanticExtraction {
            intent: intent.to_string(),
            stores: s,
            cameras_per_store: p,
            cameras_total: t,
            cameras: None,
            wan_mbps: None,
            hq_display: true,
        }
    }

    #[test]
    fn verifier_rejects_hallucinated_numbers_and_recomputes_total() {
        let text = "7家连锁门店，每店6路摄像头需要传回总部上墙";
        let good = verify_against_text(text, &ex("multi_site_cctv", Some(7), Some(6), Some(42)));
        assert_eq!((good.stores, good.cameras_per_store, good.cameras_total), (Some(7), Some(6), Some(42)));
        assert!(good.rejected.is_empty());

        // 模型算错合计 -> 引擎重算，不信模型合计
        let bad_total = verify_against_text(text, &ex("multi_site_cctv", Some(7), Some(6), Some(90)));
        assert_eq!(bad_total.cameras_total, Some(42));
        assert!(bad_total.model_total_mismatch);

        // 模型编数 -> 原句核对不过，字段丢弃
        let halluc = verify_against_text("几家门店需要摄像头回传总部", &ex("unclear", Some(5), Some(4), Some(20)));
        assert_eq!((halluc.stores, halluc.cameras_per_store, halluc.cameras_total), (None, None, None));
        assert!(halluc.rejected.len() >= 2);

        // 模型报的数和原句不一致 -> 字段丢弃，转追问（绝不按模型数字出单）
        let mismatch = verify_against_text(text, &ex("multi_site_cctv", Some(8), Some(6), Some(48)));
        assert_eq!(mismatch.stores, None);
        assert_eq!(mismatch.cameras_per_store, Some(6));
        assert!(mismatch.rejected.iter().any(|r| r.contains("stores")));
    }

    #[test]
    fn cross_site_grounders_read_camera_count_and_broadband() {
        let t = "客户异地组网，汕头宽带1000M，有20多个400万全彩摄像头，要网传到深圳";
        assert_eq!(grounded_total_camera_count(t), Some((20, true)));
        assert_eq!(grounded_wan_mbps(t), Some(1000));
        assert_eq!(grounded_total_camera_count("30路摄像头传到深圳"), Some((30, false)));
        assert_eq!(grounded_total_camera_count("深圳和北京两个办公点要组网，摄像头20路要回总部上墙"), Some((20, false)));
        assert_eq!(grounded_total_camera_count("深圳和北京两个办公点要组网，共有20路摄像头要回总部上墙"), Some((20, false)));
        assert_eq!(grounded_total_camera_count("两个办公点，摄像头20路回总部"), Some((20, false)));
        assert_eq!(grounded_total_camera_count("两个城市要组网，摄像头20路要回总部上墙"), Some((20, false)));
        assert_eq!(grounded_total_camera_count("多地点要组网，摄像头20路要回总部上墙"), Some((20, false)));
        assert_eq!(grounded_total_camera_count("两个网点要组网，摄像头20路要回总部上墙"), Some((20, false)));
        assert_eq!(grounded_wan_mbps("1000M宽带，30路摄像头传到深圳"), Some(1000));
        assert_eq!(grounded_wan_mbps("30路摄像头传到深圳"), None);
        assert_eq!(grounded_total_camera_count("7家门店，每店6路摄像头传回总部"), None, "每店数量不是总路数");
        assert!(looks_like_cross_site_cctv(t));
        assert!(!looks_like_cross_site_cctv("办公室有30个人，需要做WiFi覆盖"));
    }

    #[test]
    fn cross_site_verifier_rejects_hallucinations_and_marks_fuzzy_lower_bound() {
        let t = "客户异地组网，汕头宽带1000M，有20多个400万全彩摄像头，要网传到深圳";
        let ex_cross = SemanticExtraction {
            intent: "cross_site_cctv".into(),
            stores: None,
            cameras_per_store: None,
            cameras_total: Some(20),
            cameras: Some(20),
            wan_mbps: Some(1000),
            hq_display: false,
        };
        let good = verify_against_text(t, &ex_cross);
        assert_eq!(good.cross_site_cameras, Some(20));
        assert!(good.cross_site_cameras_fuzzy);
        assert_eq!(good.wan_mbps, Some(1000));
        assert!(good.rejected.is_empty(), "{:?}", good.rejected);

        let bad = SemanticExtraction { cameras: Some(30), wan_mbps: Some(2000), ..ex_cross.clone() };
        let v = verify_against_text(t, &bad);
        assert_eq!(v.cross_site_cameras, None);
        assert_eq!(v.wan_mbps, None);
        assert_eq!(v.rejected.len(), 2, "{:?}", v.rejected);
    }

    #[test]
    fn multiline_prompt_json_extraction_picks_last_intent_object() {
        let out = "banner\n{\"intent\":\"other\",...}\n{\"intent\":\"multi_site_cctv\",\"stores\":7,\"cameras_per_store\":6,\"cameras_total\":42,\"cameras\":null,\"wan_mbps\":null,\"hq_display\":true}\n[ Prompt ]";
        let e = extract_json_object(out).unwrap();
        assert_eq!(e.intent, "multi_site_cctv");
        assert_eq!(e.stores, Some(7));
        assert_eq!(e.cameras_total, Some(42));
        assert!(extract_json_object("no json here").is_err());
    }

    #[test]
    fn canonical_prompt_is_shared_template_and_flat_schema_is_strict() {
        let p = build_prompt("7家连锁门店，每店6路摄像头");
        assert!(p.starts_with("你是网络需求结构化抽取器"));
        assert!(p.contains("7家连锁门店，每店6路摄像头"));
        assert!(!p.contains("{{TEXT}}"));
        assert!(p.contains("\"intent\":\"multi_site_cctv|cross_site_cctv|other|unclear\""));

        let ok = extract_json_object(
            r#"{"intent":"multi_site_cctv","stores":7,"cameras_per_store":6,"cameras_total":42,"cameras":null,"wan_mbps":null,"hq_display":true}"#,
        )
        .unwrap();
        assert_eq!(ok.stores, Some(7));
        // 缺固定键（旧版允许省略 null 字段）→ 明确拒绝
        let missing = extract_json_object(
            r#"{"intent":"multi_site_cctv","stores":7,"cameras_per_store":6,"cameras_total":42,"hq_display":true}"#,
        );
        assert!(matches!(missing, Err(SemanticError::InvalidOutput { .. })), "{missing:?}");
        // 嵌套 fields / 额外键 → 拒绝
        let nested = extract_json_object(
            r#"{"intent":"multi_site_cctv","fields":{"stores":7,"cameras_per_store":6}}"#,
        );
        assert!(matches!(nested, Err(SemanticError::InvalidOutput { .. })), "{nested:?}");
        let extra = extract_json_object(
            r#"{"intent":"other","stores":null,"cameras_per_store":null,"cameras_total":null,"cameras":null,"wan_mbps":null,"hq_display":false,"note":"x"}"#,
        );
        assert!(matches!(extra, Err(SemanticError::InvalidOutput { .. })), "{extra:?}");
        // 数字必须是 JSON 整数或 null；hq_display 必须是布尔值
        let string_num = extract_json_object(
            r#"{"intent":"other","stores":"7","cameras_per_store":null,"cameras_total":null,"cameras":null,"wan_mbps":null,"hq_display":false}"#,
        );
        assert!(matches!(string_num, Err(SemanticError::InvalidOutput { .. })), "{string_num:?}");
        let null_bool = extract_json_object(
            r#"{"intent":"other","stores":null,"cameras_per_store":null,"cameras_total":null,"cameras":null,"wan_mbps":null,"hq_display":null}"#,
        );
        assert!(matches!(null_bool, Err(SemanticError::InvalidOutput { .. })), "{null_bool:?}");
    }

    #[test]
    fn blind_set_edge_phrasings_are_grounded_without_false_accepts() {
        let t = "12家便利店需要视频联网，每处分店五个视频监控，全部汇总回总部上墙。";
        assert_eq!(grounded_store_count(t), Some(12));
        assert_eq!(grounded_per_store_camera_count(t), Some(5));
        assert!(looks_like_multi_site_cctv(t));

        let clarify = "6家直营店想把本地画面汇总到总部，每店多少路没写。";
        assert!(looks_like_multi_site_cctv(clarify));
        assert_eq!(grounded_store_count(clarify), Some(6));
        assert_eq!(grounded_per_store_camera_count(clarify), None);

        let local_only = "单店想装20路监控，就在店里看，不传总部。";
        assert!(!looks_like_multi_site_cctv(local_only));
        assert!(!looks_like_cross_site_cctv(local_only));

        // R-30 反例：多门店 + 否定词（只本地/不联网/不传总部）不得当多门店或跨城回传。
        for neg in [
            "一共5家便利店，每家装3个摄像头，只用本地存储，不联网。",
            "6家门店每家装4个摄像头，录像只在本地看，不传总部。",
            "5家门店每家3个摄像头，录像只在各店本地看，不上传总部。",
            "5家门店每家3个摄像头，只在各店查看，不回传总部。",
            "5家门店每家3个摄像头，数据不上云，只保存在门店。",
            "5家门店每家3个摄像头，不需要传到总部，就在各店看。",
            "5家门店每家3个摄像头，总部要看，录像不用上传，本地存着就行。",
            "客户统计了5家门店，每家装3个摄像头，录像只在各店保存，不上传总部。",
            "一共有5家门店，每家3个摄像头，监控画面留在各店，不回传总部。",
            "这次的5家门店每家3个摄像头，录像仅在各店留存，不需要传到总部。",
            "5家直营店，每家3个摄像头，录像只在各店保存，不上传总部。",
            "5家便利店，每家3个摄像头，录像只在各店保存，不上传总部。",
            "5家门店每家3个摄像头，不要把录像上传到总部，只保存在本地。",
            "5家门店每家3个摄像头，不需要把监控上传到总部，只保存在本地。",
            "5家门店每家3个摄像头，不用把录像回传到总部，本地存着就行。",
            "5家门店每家3个摄像头，不需要将画面上传到总部，只留在门店。",
            "5家门店每家3个摄像头，别把监控上传总部，本地存着。",
            "5家门店每家3个摄像头，不得把画面上传到总部，只保存在本地。",
            "5家门店每家3个摄像头，并没有把画面上传到总部，只保存在本地。",
            "5家门店每家3个摄像头，禁止上传总部，只本地保存。",
            "5家门店每家3个摄像头，取消上传总部，只保存在本地。",
            "5家门店每家3个摄像头，停止上传总部，只保存在本地。",
            "5家门店每家3个摄像头，暂停上传总部，只保存在本地。",
            "5家门店每家3个摄像头，无需把录像汇总到总部，只保存在本地。",
            // R-30 第三轮反例：后置否定。
            "5家门店每家3个摄像头，录像上传总部就不用了，只保存在本地。",
            "5家门店每家3个摄像头，传总部没必要，本地保存就行。",
            "5家门店每家3个摄像头，汇总到总部就算了，只在各店看。",
            "5家门店每家3个摄像头，上传总部？不用，只保存本地。",
            "5家门店每家3个摄像头，上传总部就免了，只保存在本地。",
            "5家门店每家3个摄像头，总部说上传不用了，只保存在本地。",
            // 显式不联网/只保存在本地与「总部要看」冲突，不得直接生成多门店整网。
            "5家门店每家3个摄像头，总部要看，但不联网，只保存在本地。",
            "5家门店每家3个摄像头，总部要看，录像只保存在本地，不联网。",
            // R-30 第四轮反例：否定辖域内的「也/还/同时」不能把否定解除。
            "5家门店每家3个摄像头，不要把录像也上传到总部，只保存在本地。",
            "5家门店每家3个摄像头，不需要把监控同时上传总部，只保存在本地。",
            "5家门店每家3个摄像头，不用把录像也回传总部，只保存在本地。",
            "5家门店每家3个摄像头，不要把录像还传到总部，本地存着就行。",
            // 「不行」真否定仍不得误放行。
            "5家门店每家3个摄像头，上传总部不行，只保存在本地。",
        ] {
            assert!(looks_like_local_only_cctv(neg), "{neg}");
            assert!(!looks_like_multi_site_cctv(neg), "{neg}");
            assert!(!looks_like_cross_site_cctv(neg), "{neg}");
        }
        // 混合/正向句：本地留一份同时回传总部、或因要走专线而提「不联网」，不得误判成 local-only。
        for pos in [
            "5家门店每家3个摄像头，本地存储录像，同时上传总部查看。",
            "5家门店每家3个摄像头，录像本地保存，同时回传总部。",
            "5家门店每家3个摄像头，录像存本地一份，同时回传总部。",
            "5家门店每家3个摄像头，不联网就没法回传总部，所以要走专线。",
            "5家便利店，每家3个摄像头，需要统一查看。",
            "5家门店每家3个摄像头，本地存储，总部要看实时画面。",
            "5家门店每家3个摄像头，本地保存，总部要查看。",
            // 宽前缀匹配不得误杀：分别/免费/未来/前段动作否定后转折上传。
            "5家门店每家3个摄像头，分别上传到总部。",
            "5家门店每家3个摄像头，分别汇总到总部。",
            "5家门店每家3个摄像头，本地不存只上传总部。",
            "5家门店每家3个摄像头，本地不保存直接上传总部。",
            "5家门店每家3个摄像头，不联网也要上传总部。",
            "5家门店每家3个摄像头，免费上传总部查看。",
            "5家门店每家3个摄像头，未来要把画面上传总部。",
            // R-30 第四轮附带的两条保守误杀：后置否定修饰本地存储 / 「行不行」是正向征询。
            "5家门店每家3个摄像头，上传总部不需要本地存储。",
            "5家门店每家3个摄像头，上传总部行不行？",
        ] {
            assert!(!looks_like_local_only_cctv(pos), "{pos}");
            assert!(looks_like_multi_site_cctv(pos), "{pos}");
        }
        // 门店数后面的「个」不得被当作摄像头总数；多门店按店计数的句子没有独立总路数。
        assert_eq!(
            grounded_total_camera_count("一共五个便利店要布监控，每个网点2个视频监控，总部值班室要集中看。"),
            None
        );
    }

    #[test]
    fn flat_training_fixtures_match_production_grounding() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let files = [
            repo.join("fixtures/semantic-flat-training/train_sft.jsonl"),
            repo.join("fixtures/semantic-flat-training/dev_sft.jsonl"),
            repo.join("fixtures/semantic-flat-training-v2/train_sft.jsonl"),
            repo.join("fixtures/semantic-flat-training-v2/dev_sft.jsonl"),
            repo.join("fixtures/semantic-flat-training-v3/train_sft.jsonl"),
            repo.join("fixtures/semantic-flat-training-v3/dev_sft.jsonl"),
            repo.join("fixtures/semantic-blind-v2/test.jsonl"),
            repo.join("fixtures/semantic-blind-v3/test.jsonl"),
            repo.join("fixtures/semantic-blind-v4/test.jsonl"),
            repo.join("fixtures/semantic-blind-v5/test.jsonl"),
        ];
        for path in files {
            let content = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            for line in content.lines().filter(|l| !l.trim().is_empty()) {
                let row: Value = serde_json::from_str(line).unwrap();
                let text = row["text"].as_str().unwrap();
                let gold = &row["gold"];
                let intent = gold["intent"].as_str().unwrap();
                match intent {
                    "multi_site_cctv" => {
                        assert!(looks_like_multi_site_cctv(text), "multi not recognized: {text}");
                        assert_eq!(grounded_store_count(text), gold["stores"].as_u64().map(|n| n as u32), "{text}");
                        assert_eq!(
                            grounded_per_store_camera_count(text),
                            gold["cameras_per_store"].as_u64().map(|n| n as u32),
                            "{text}"
                        );
                    }
                    "cross_site_cctv" => {
                        assert!(looks_like_cross_site_cctv(text), "cross not recognized: {text}");
                        assert!(!looks_like_multi_site_cctv(text), "cross misread as multi: {text}");
                        assert_eq!(
                            grounded_total_camera_count(text).map(|(n, _)| n),
                            gold["cameras"].as_u64().map(|n| n as u32),
                            "{text}"
                        );
                        assert_eq!(
                            grounded_wan_mbps(text),
                            gold["wan_mbps"].as_u64().map(|n| n as u32),
                            "{text}"
                        );
                    }
                    "unclear" => {
                        assert!(
                            looks_like_multi_site_cctv(text) || looks_like_cross_site_cctv(text),
                            "clarify row would fall back: {text}"
                        );
                    }
                    "other" => {
                        assert!(!looks_like_multi_site_cctv(text), "other misread as multi: {text}");
                        assert!(!looks_like_cross_site_cctv(text), "other misread as cross: {text}");
                    }
                    other => panic!("unexpected intent {other}: {text}"),
                }
            }
        }
    }

    #[cfg(unix)]
    fn fake_bin(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        let mut perm = std::fs::metadata(&p).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&p, perm).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn fake_runtime_runs_and_hash_mismatch_is_explicit() {
        let base = std::env::temp_dir().join(format!(
            "ictwb-sem-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let model = base.join("model.gguf");
        std::fs::write(&model, b"fake-weight-bytes").unwrap();
        let bin = fake_bin(
            &base,
            "fake-llama",
            "#!/bin/sh\nprintf '%s\\n' '{\"intent\":\"multi_site_cctv\",\"stores\":7,\"cameras_per_store\":6,\"cameras_total\":42,\"cameras\":null,\"wan_mbps\":null,\"hq_display\":true}'\n",
        );
        let paths = LocalModelPaths { bin: bin.clone(), model: model.clone() };
        let run = run_local_model("7家连锁门店，每店6路摄像头", &paths, None, Duration::from_secs(5)).unwrap();
        assert_eq!(run.extraction.stores, Some(7));
        assert!(!run.model_sha256.is_empty());

        let err = run_local_model("x", &paths, Some("deadbeef"), Duration::from_secs(5)).unwrap_err();
        assert!(matches!(err, SemanticError::ModelHashMismatch { .. }));

        let slow = fake_bin(&base, "slow-llama", "#!/bin/sh\nsleep 2\necho '{}'\n");
        let err = run_local_model("x", &LocalModelPaths { bin: slow, model }, None, Duration::from_millis(150)).unwrap_err();
        assert!(matches!(err, SemanticError::Timeout { .. }));
        let _ = std::fs::remove_dir_all(&base);
    }
}
