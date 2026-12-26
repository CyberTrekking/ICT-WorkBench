//! D-908：接入本机大模型（OpenAI 兼容接口，覆盖 Ollama / LM Studio / llama.cpp /
//! vLLM / Jan / LocalAI 等本机或局域网推理服务）。
//!
//! 分工与外部 CLI / D-876 一致：模型只输出候选结构化结果（intent + 规范需求句 +
//! 原句证据 + 缺失项），本模块与 `external_cli::build_outcome` 做原句数字、证据与
//! 能力词核对，再交规则引擎 / 确定性建单入口生成需求 JSON。模型不写业务行、不选型、
//! 不报价。只访问用户配置的地址，不上传文件/附件/报价，不读取任何云端凭据。

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use serde_json::{json, Value};

use crate::external_cli::{self, ExternalOutcome};
use crate::nlq;

pub const CONFIG_ENV: &str = "ICTWB_LOCAL_LLM_CONFIG";
pub const API_KEY_ENV: &str = "ICTWB_LOCAL_LLM_API_KEY";
pub const PROVIDER_OLLAMA: &str = "ollama";
pub const PROVIDER_LMSTUDIO: &str = "lmstudio";
pub const PROVIDER_LLAMACPP: &str = "llamacpp";
pub const PROVIDER_VLLM: &str = "vllm";
pub const PROVIDER_CUSTOM: &str = "custom";

const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(60);

/// 设置页「本机大模型」方案预设；默认地址由宿主（core/fetch + FFI）提供，壳层源码不内置网址。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalLlmProviderPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub base_url: &'static str,
}

pub const PROVIDER_PRESETS: &[LocalLlmProviderPreset] = &[
    LocalLlmProviderPreset { id: PROVIDER_OLLAMA, label: "Ollama", base_url: "http://127.0.0.1:11434/v1" },
    LocalLlmProviderPreset { id: PROVIDER_LMSTUDIO, label: "LM Studio", base_url: "http://127.0.0.1:1234/v1" },
    LocalLlmProviderPreset { id: PROVIDER_LLAMACPP, label: "llama.cpp", base_url: "http://127.0.0.1:8080/v1" },
    LocalLlmProviderPreset { id: PROVIDER_VLLM, label: "vLLM", base_url: "http://127.0.0.1:8000/v1" },
    LocalLlmProviderPreset { id: PROVIDER_CUSTOM, label: "自定义", base_url: "" },
];

/// HTTP 传输由宿主注入（core/fetch 的 ureq 实现只在 FFI 层接线），解析层 core/ingest 自身不依赖网络客户端。
pub struct LlmHttpResponse {
    pub status: u16,
    pub body: String,
}

pub trait LlmHttpClient: Send + Sync {
    fn get(&self, url: &str, headers: &[(&str, &str)], timeout: Duration) -> Result<LlmHttpResponse, String>;
    fn post_json(&self, url: &str, headers: &[(&str, &str)], body: &str, timeout: Duration) -> Result<LlmHttpResponse, String>;
}

static GLOBAL_HTTP_CLIENT: OnceLock<RwLock<Option<Arc<dyn LlmHttpClient>>>> = OnceLock::new();

pub fn set_http_client(client: Arc<dyn LlmHttpClient>) {
    let lock = GLOBAL_HTTP_CLIENT.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = lock.write() {
        *guard = Some(client);
    }
}

fn current_http_client() -> Option<Arc<dyn LlmHttpClient>> {
    GLOBAL_HTTP_CLIENT
        .get()
        .and_then(|lock| lock.read().ok())
        .and_then(|guard| guard.clone())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalLlmConfig {
    pub enabled: bool,
    pub provider: String,
    pub base_url: String,
    pub model: String,
}

impl Default for LocalLlmConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: PROVIDER_OLLAMA.to_string(),
            base_url: "http://127.0.0.1:11434/v1".to_string(),
            model: String::new(),
        }
    }
}

impl LocalLlmConfig {
    pub fn active(&self) -> bool {
        self.enabled
            && !self.base_url.trim().is_empty()
            && !self.model.trim().is_empty()
            && normalize_base_url(&self.base_url).is_ok()
    }

    pub fn load_default() -> Self {
        Self::load_from(&config_path()).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        Some(Self {
            enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            provider: known_provider(
                v.get("provider").and_then(Value::as_str).unwrap_or(PROVIDER_CUSTOM),
            )
            .to_string(),
            base_url: v
                .get("base_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string(),
            model: v.get("model").and_then(Value::as_str).unwrap_or("").trim().to_string(),
        })
    }

    pub fn save_default(&self) -> Result<PathBuf, String> {
        self.save_to(&config_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<PathBuf, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("本机配置目录创建失败：{e}"))?;
        }
        let body = json!({
            "enabled": self.enabled,
            "provider": self.provider,
            "base_url": self.base_url,
            "model": self.model,
        })
        .to_string();
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body)
            .and_then(|_| std::fs::rename(&tmp, path))
            .map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("本机大模型设置写入失败：{e}")
            })?;
        Ok(path.to_path_buf())
    }
}

pub fn config_path() -> PathBuf {
    if let Some(v) = std::env::var_os(CONFIG_ENV) {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    let root = crate::paths::find_repo_root().unwrap_or_else(|| PathBuf::from("."));
    root.join(".local").join("local-llm.json")
}

pub fn known_provider(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        PROVIDER_OLLAMA => PROVIDER_OLLAMA,
        PROVIDER_LMSTUDIO => PROVIDER_LMSTUDIO,
        PROVIDER_LLAMACPP => PROVIDER_LLAMACPP,
        PROVIDER_VLLM => PROVIDER_VLLM,
        _ => PROVIDER_CUSTOM,
    }
}

/// 把用户填写的地址归一成 OpenAI 兼容的 `/chat/completions` 完整地址。
/// 支持：完整接口地址、`.../v1` 基地址、裸主机端口（自动补 `/v1`）。
/// 面向设置框展示的地址：去掉 `/chat/completions` 后缀，保留用户熟悉的 `/v1` 形式。
pub fn display_base_url(chat_url: &str) -> String {
    let t = chat_url.trim().trim_end_matches('/');
    t.strip_suffix("/chat/completions").unwrap_or(t).to_string()
}

pub fn normalize_base_url(input: &str) -> Result<String, String> {
    let t = input.trim().trim_end_matches('/');
    if t.is_empty() {
        return Err("请填写本机大模型地址".into());
    }
    let lower = t.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("地址需以 http:// 或 https:// 开头".into());
    }
    let after_scheme = &t[t.find("://").map(|i| i + 3).unwrap_or(0)..];
    if after_scheme.is_empty() || after_scheme.starts_with('/') {
        return Err("地址缺少主机名".into());
    }
    if after_scheme.chars().any(|c| c.is_whitespace()) {
        return Err("地址不能包含空格".into());
    }
    if lower.ends_with("/chat/completions") {
        return Ok(t.to_string());
    }
    let path_start = after_scheme.find('/');
    match path_start {
        None => Ok(format!("{t}/v1/chat/completions")),
        Some(i) if after_scheme[i..].trim_matches('/').is_empty() => {
            Ok(format!("{t}/v1/chat/completions"))
        }
        Some(i) if after_scheme[i..].to_ascii_lowercase().ends_with("/v1") => {
            Ok(format!("{t}/chat/completions"))
        }
        Some(_) => Ok(format!("{t}/chat/completions")),
    }
}

fn models_url(chat_url: &str) -> String {
    let base = chat_url
        .strip_suffix("/chat/completions")
        .unwrap_or(chat_url)
        .trim_end_matches('/');
    format!("{base}/models")
}

fn origin_url(chat_url: &str) -> String {
    let after = chat_url.find("://").map(|i| i + 3).unwrap_or(0);
    let rest = &chat_url[after..];
    let host_end = rest.find('/').unwrap_or(rest.len());
    chat_url[..after + host_end].to_string()
}

enum HttpGetError {
    Unreachable(String),
    Status(u16),
    BadBody(String),
}

fn http_get_json(client: &dyn LlmHttpClient, url: &str) -> Result<Value, HttpGetError> {
    let resp = client
        .get(url, &[("Accept", "application/json")], PROBE_TIMEOUT)
        .map_err(HttpGetError::Unreachable)?;
    if resp.status != 200 {
        return Err(HttpGetError::Status(resp.status));
    }
    serde_json::from_str::<Value>(&resp.body).map_err(|e| HttpGetError::BadBody(e.to_string()))
}

fn model_ids(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let push_unique = |list: &mut Vec<String>, id: String| {
        let id = id.trim().to_string();
        if !id.is_empty() && !list.contains(&id) {
            list.push(id);
        }
    };
    if let Some(arr) = v.get("data").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                push_unique(&mut out, id.to_string());
            }
        }
    }
    if let Some(arr) = v.get("models").and_then(Value::as_array) {
        for item in arr {
            let id = item
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| item.get("model").and_then(Value::as_str));
            if let Some(id) = id {
                push_unique(&mut out, id.to_string());
            }
        }
    }
    out
}

pub struct LocalLlmProbe {
    pub ok: bool,
    pub message: String,
    pub models: Vec<String>,
    pub endpoint: String,
}

/// 探测本机大模型服务：先查 OpenAI 兼容 `/models`，失败再兜底 Ollama 原生 `/api/tags`。
pub fn probe(base_url: &str) -> LocalLlmProbe {
    let Some(client) = current_http_client() else {
        return LocalLlmProbe {
            ok: false,
            message: "本机大模型连接组件未初始化".into(),
            models: Vec::new(),
            endpoint: String::new(),
        };
    };
    probe_with_client(base_url, client.as_ref())
}

pub fn probe_with_client(base_url: &str, client: &dyn LlmHttpClient) -> LocalLlmProbe {
    let chat_url = match normalize_base_url(base_url) {
        Ok(u) => u,
        Err(e) => {
            return LocalLlmProbe {
                ok: false,
                message: e,
                models: Vec::new(),
                endpoint: String::new(),
            };
        }
    };
    let primary = http_get_json(client, &models_url(&chat_url));
    let (models, fallback_note) = match primary {
        Ok(v) => (model_ids(&v), None),
        Err(HttpGetError::Unreachable(e)) => {
            return LocalLlmProbe {
                ok: false,
                message: format!("连接失败：{e}"),
                models: Vec::new(),
                endpoint: chat_url,
            };
        }
        Err(HttpGetError::Status(status)) => {
            let tags = format!("{}/api/tags", origin_url(&chat_url));
            match http_get_json(client, &tags) {
                Ok(v) => (model_ids(&v), None),
                Err(_) => {
                    return LocalLlmProbe {
                        ok: false,
                        message: format!("服务返回 HTTP {status}"),
                        models: Vec::new(),
                        endpoint: chat_url,
                    };
                }
            }
        }
        Err(HttpGetError::BadBody(e)) => (Vec::new(), Some(format!("模型列表解析失败：{e}"))),
    };
    let message = if let Some(note) = fallback_note {
        format!("已连接（{note}）")
    } else if models.is_empty() {
        "已连接，未发现模型".to_string()
    } else {
        format!("已连接，发现 {} 个模型", models.len())
    };
    LocalLlmProbe { ok: true, message, models, endpoint: chat_url }
}

fn extract_content(v: &Value) -> Option<String> {
    if let Some(s) = v
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(s.to_string());
    }
    if let Some(s) = v
        .pointer("/message/content")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return Some(s.to_string());
    }
    v.pointer("/choices/0/text")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

enum ChatError {
    Unreachable,
    Timeout,
    Status(u16),
    BadBody,
    NoContent,
}

fn chat(
    client: &dyn LlmHttpClient,
    chat_url: &str,
    model: &str,
    prompt: &str,
) -> Result<String, ChatError> {
    let payload = json!({
        "model": model,
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0,
        "max_tokens": 400,
        "stream": false,
    });
    let api_key = std::env::var(API_KEY_ENV).ok().filter(|k| !k.trim().is_empty());
    let auth = api_key.as_ref().map(|k| format!("Bearer {}", k.trim()));
    let mut headers: Vec<(&str, &str)> = vec![
        ("Content-Type", "application/json"),
        ("Accept", "application/json"),
    ];
    if let Some(a) = auth.as_deref() {
        headers.push(("Authorization", a));
    }
    let resp = match client.post_json(chat_url, &headers, &payload.to_string(), EXTRACT_TIMEOUT) {
        Ok(r) => r,
        Err(msg) => {
            return Err(if msg.to_ascii_lowercase().contains("timeout") {
                ChatError::Timeout
            } else {
                ChatError::Unreachable
            });
        }
    };
    if resp.status != 200 {
        return Err(ChatError::Status(resp.status));
    }
    let v: Value = serde_json::from_str(&resp.body).map_err(|_| ChatError::BadBody)?;
    extract_content(&v).ok_or(ChatError::NoContent)
}

fn local_line(model: &str, result: &str, reason: &str) -> String {
    format!(
        "【本机大模型解析】结果={result} provider=local model={model} fallback_reason={reason}"
    )
}

/// 调用本机大模型抽取并复用外部 CLI 的原句核对/建单路径。
pub fn try_local_llm(
    text: &str,
    cap: &nlq::PortCapacity,
    config: &LocalLlmConfig,
) -> Option<ExternalOutcome> {
    let client = current_http_client()?;
    try_local_llm_with_client(text, cap, config, client.as_ref())
}

pub fn try_local_llm_with_client(
    text: &str,
    cap: &nlq::PortCapacity,
    config: &LocalLlmConfig,
    client: &dyn LlmHttpClient,
) -> Option<ExternalOutcome> {
    if !config.active() {
        return None;
    }
    let chat_url = match normalize_base_url(&config.base_url) {
        Ok(u) => u,
        Err(e) => {
            return Some(ExternalOutcome::Fallback {
                line: local_line(&config.model, "回退", &format!("invalid_endpoint:{e}")),
            });
        }
    };
    let (sanitized, redacted) = external_cli::sanitize_for_external(text);
    if sanitized.trim().is_empty() {
        return Some(ExternalOutcome::Fallback {
            line: local_line(&config.model, "回退", "empty_after_sanitize"),
        });
    }
    let prompt = external_cli::build_prompt(&sanitized);
    let content = match chat(client, &chat_url, &config.model, &prompt) {
        Ok(c) => c,
        Err(ChatError::Unreachable) => {
            return Some(ExternalOutcome::Fallback {
                line: local_line(&config.model, "回退", "local_llm_unreachable"),
            });
        }
        Err(ChatError::Timeout) => {
            return Some(ExternalOutcome::Fallback {
                line: local_line(&config.model, "回退", "local_llm_timeout"),
            });
        }
        Err(ChatError::Status(status)) => {
            return Some(ExternalOutcome::Fallback {
                line: local_line(&config.model, "回退", &format!("local_llm_http_{status}")),
            });
        }
        Err(ChatError::BadBody) | Err(ChatError::NoContent) => {
            return Some(ExternalOutcome::Fallback {
                line: local_line(&config.model, "回退", "local_llm_invalid_output"),
            });
        }
    };
    let ex = match external_cli::parse_outer_output(&content) {
        Ok(ex) => ex,
        Err(reason) => {
            return Some(ExternalOutcome::Fallback {
                line: local_line(&config.model, "回退", reason),
            });
        }
    };
    Some(external_cli::build_outcome(
        text,
        &sanitized,
        redacted,
        "local",
        &config.model,
        &ex,
        cap,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_base_url_accepts_common_local_forms() {
        assert_eq!(
            normalize_base_url("http://127.0.0.1:11434").unwrap(),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            normalize_base_url("http://127.0.0.1:11434/").unwrap(),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            normalize_base_url("http://127.0.0.1:11434/v1").unwrap(),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            normalize_base_url("http://127.0.0.1:11434/v1/chat/completions").unwrap(),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert_eq!(
            normalize_base_url("http://localhost:1234/v1").unwrap(),
            "http://localhost:1234/v1/chat/completions"
        );
        assert!(normalize_base_url("localhost:11434").is_err());
        assert!(normalize_base_url("").is_err());
        assert_eq!(
            display_base_url(&normalize_base_url("http://127.0.0.1:11434/v1").unwrap()),
            "http://127.0.0.1:11434/v1"
        );
    }

    #[test]
    fn config_round_trip_and_provider_normalization() {
        let dir = std::env::temp_dir().join(format!("ictwb-local-llm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("local-llm.json");
        let cfg = LocalLlmConfig {
            enabled: true,
            provider: known_provider("ollama").into(),
            base_url: "http://127.0.0.1:11434/v1/chat/completions".into(),
            model: "qwen2.5:7b".into(),
        };
        cfg.save_to(&path).unwrap();
        let loaded = LocalLlmConfig::load_from(&path).unwrap();
        assert_eq!(loaded, cfg);
        assert!(loaded.active());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
fn model_ids_support_openai_and_ollama_shapes() {
        let openai = json!({"data":[{"id":"qwen2.5:7b"},{"id":"llama3.1:8b"},{"id":"qwen2.5:7b"}]});
        assert_eq!(model_ids(&openai), vec!["qwen2.5:7b", "llama3.1:8b"]);
        let ollama = json!({"models":[{"name":"qwen2.5:7b","model":"qwen2.5:7b"}]});
        assert_eq!(model_ids(&ollama), vec!["qwen2.5:7b"]);
    }

    struct FakeLocalClient {
        model_reply: Value,
    }

    impl LlmHttpClient for FakeLocalClient {
        fn get(
            &self,
            url: &str,
            _headers: &[(&str, &str)],
            _timeout: Duration,
        ) -> Result<LlmHttpResponse, String> {
            if url.ends_with("/v1/models") {
                Ok(LlmHttpResponse {
                    status: 200,
                    body: json!({"data":[{"id":"mock-qwen"}]}).to_string(),
                })
            } else {
                Err("not found".into())
            }
        }

        fn post_json(
            &self,
            url: &str,
            _headers: &[(&str, &str)],
            body: &str,
            _timeout: Duration,
        ) -> Result<LlmHttpResponse, String> {
            if url.ends_with("/v1/chat/completions") && body.contains("mock-qwen") {
                Ok(LlmHttpResponse {
                    status: 200,
                    body: json!({"choices":[{"message":{"content": self.model_reply.to_string()}}]})
                        .to_string(),
                })
            } else {
                Ok(LlmHttpResponse { status: 404, body: "not found".into() })
            }
        }
    }

    #[test]
    fn probe_and_extract_via_openai_compatible_local_server() {
        let reply = json!({
            "intent": "general",
            "normalized_text": "3台接入交换机，24个千兆电口，网管，需PoE",
            "evidence": ["接电脑的交换机", "24个网口", "能网管", "带PoE", "一共3台"],
            "missing": []
        });
        let base = "http://127.0.0.1:11434/v1";
        let client = FakeLocalClient { model_reply: reply };
        let p = probe_with_client(base, &client);
        assert!(p.ok, "{}", p.message);
        assert_eq!(p.models, vec!["mock-qwen"]);
        assert_eq!(p.endpoint, format!("{base}/chat/completions"));
        let cfg = LocalLlmConfig {
            enabled: true,
            provider: PROVIDER_OLLAMA.into(),
            base_url: base.to_string(),
            model: "mock-qwen".into(),
        };
        let cap = nlq::PortCapacity::default();
        let out = try_local_llm_with_client(
            "公司要换几台接电脑的交换机，24个千兆网口，能网管，带PoE，一共3台",
            &cap,
            &cfg,
            &client,
        )
        .expect("active config must attempt local request");
        match out {
            ExternalOutcome::Parsed { line, demand, .. } => {
                assert!(line.contains("【本机大模型解析】结果=已采用"), "{line}");
                assert_eq!(demand["lines"].as_array().map(|a| a.len()), Some(1));
            }
            _ => panic!("expected parsed outcome from mock local model"),
        }
    }
}