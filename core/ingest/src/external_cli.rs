//! 外部 Agent CLI 语义解析（豆包 CLI / WorkBuddy CLI，默认关闭、需用户明确同意）。
//!
//! 分工与 D-876 一致：外部 CLI 只把任意说法抽取成**候选结构化结果**（intent +
//! 规范需求句 + 原句证据 + 缺失项），本地代码必须做原句数字核对与证据校验，
//! 再交规则引擎 / 确定性建单入口生成需求 JSON；模型不写业务行、不选型、不报价。
//! WorkBench 不读取、不保存任何 CLI 登录凭据；登录状态由 CLI 自己保存。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::nlq;
use crate::semantic;

pub const PROVIDER_DOUBAO: &str = "doubao";
pub const PROVIDER_WORKBUDDY: &str = "workbuddy";
pub const CONFIG_ENV: &str = "ICTWB_EXTERNAL_CLI_CONFIG";
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(45);
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalCliConfig {
    pub enabled: bool,
    pub consent: bool,
    pub provider: String,
}

impl Default for ExternalCliConfig {
    fn default() -> Self {
        Self { enabled: false, consent: false, provider: PROVIDER_DOUBAO.to_string() }
    }
}

impl ExternalCliConfig {
    pub fn active(&self) -> bool {
        self.enabled
            && self.consent
            && matches!(self.provider.as_str(), PROVIDER_DOUBAO | PROVIDER_WORKBUDDY)
    }

    pub fn load_default() -> Self {
        Self::load_from(&config_path()).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        let provider = v
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or(PROVIDER_DOUBAO)
            .trim()
            .to_string();
        Some(Self {
            enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            consent: v.get("consent").and_then(Value::as_bool).unwrap_or(false),
            provider: if matches!(provider.as_str(), PROVIDER_DOUBAO | PROVIDER_WORKBUDDY) {
                provider
            } else {
                PROVIDER_DOUBAO.to_string()
            },
        })
    }

    pub fn save_default(&self) -> Result<PathBuf, String> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("本机配置目录创建失败：{e}"))?;
        }
        let body = json!({
            "enabled": self.enabled,
            "consent": self.consent,
            "provider": self.provider,
        })
        .to_string();
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body)
            .and_then(|_| std::fs::rename(&tmp, &path))
            .map_err(|e| {
                let _ = std::fs::remove_file(&tmp);
                format!("外部 CLI 设置写入失败：{e}")
            })?;
        Ok(path)
    }
}

pub fn config_path() -> PathBuf {
    if let Some(v) = std::env::var_os(CONFIG_ENV) {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    let root = crate::paths::find_repo_root().unwrap_or_else(|| PathBuf::from("."));
    root.join(".local").join("external-cli.json")
}

fn home_dir() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("HOME") {
        if !h.is_empty() {
            return Some(PathBuf::from(h));
        }
    }
    if let Some(h) = std::env::var_os("USERPROFILE") {
        if !h.is_empty() {
            return Some(PathBuf::from(h));
        }
    }
    None
}

fn app_cli_root() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        return home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support/ICTWorkBench/cli");
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .or_else(home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        return base.join("ICTWorkBench").join("cli");
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("ICTWorkBench").join("cli")
    }
}

/// Windows 上的 npm 全局命令是 `.cmd`，先查 `.cmd/.exe` 再查原名。
fn command_names(base: &str) -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let mut v = vec![format!("{base}.cmd"), format!("{base}.exe"), base.to_string()];
        if let Some(exts) = std::env::var_os("PATHEXT") {
            for ext in std::env::split_paths(&exts) {
                let e = ext.to_string_lossy().to_string();
                if !e.is_empty() {
                    let item = format!("{base}{e}");
                    if !v.contains(&item) {
                        v.push(item);
                    }
                }
            }
        }
        v
    }
    #[cfg(not(target_os = "windows"))]
    {
        vec![base.to_string()]
    }
}

fn find_in_dir(dir: &Path, base: &str) -> Option<PathBuf> {
    for name in command_names(base) {
        let cand = dir.join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn nvm_node_bins() -> Vec<PathBuf> {
    let Some(home) = home_dir() else { return Vec::new() };
    let bases = [
        home.join(".nvm/versions/node"),
        home.join(".fnm/node-versions"),
        home.join(".local/share/fnm/node-versions"),
        home.join("AppData/Roaming/nvm"),
    ];
    let mut out = Vec::new();
    for base in bases {
        if let Ok(entries) = std::fs::read_dir(&base) {
            let mut dirs: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            dirs.sort();
            for d in dirs.into_iter().rev() {
                out.push(d.join("bin"));
                out.push(d.clone());
                out.push(d.join("installation/bin"));
            }
        }
    }
    out
}

/// GUI 应用由 Finder / 资源管理器启动时 PATH 很窄；把常见 node / npm 目录补进去。
fn enriched_path() -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = vec![
        app_cli_root().join("node_modules/.bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
    ];
    if cfg!(target_os = "windows") {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            dirs.push(PathBuf::from(pf).join("nodejs"));
        }
        if let Some(la) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(la).join("Programs").join("nodejs"));
        }
    }
    if let Some(home) = home_dir() {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".volta/bin"));
        dirs.push(home.join(".npm-global/bin"));
    }
    dirs.extend(nvm_node_bins());
    if let Some(existing) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&existing) {
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

fn find_npm() -> Option<PathBuf> {
    if let Some(p) = find_in_path("npm") {
        return Some(p);
    }
    let home = home_dir();
    let mut cands = vec![
        PathBuf::from("/opt/homebrew/bin/npm"),
        PathBuf::from("/usr/local/bin/npm"),
        PathBuf::from("/usr/bin/npm"),
    ];
    if cfg!(target_os = "windows") {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            cands.push(PathBuf::from(pf).join("nodejs/npm.cmd"));
        }
        if let Some(ad) = std::env::var_os("APPDATA") {
            cands.push(PathBuf::from(ad).join("npm/npm.cmd"));
        }
    }
    if let Some(h) = home {
        cands.push(h.join(".volta/bin/npm"));
        cands.push(h.join(".local/bin/npm"));
        cands.push(h.join("AppData/Roaming/npm/npm.cmd"));
    }
    cands.into_iter().find(|p| p.is_file()).or_else(|| {
        nvm_node_bins().into_iter().find_map(|d| find_in_dir(&d, "npm"))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderStatus {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub path: String,
    pub version: String,
    pub logged_in: bool,
    pub status_text: String,
    pub login_hint: String,
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        if let Some(p) = find_in_dir(&dir, name) {
            return Some(p);
        }
    }
    None
}

pub fn doubao_bin() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("ICTWB_DOUBAO_CLI_BIN") {
        if !v.is_empty() {
            let p = PathBuf::from(v);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    // 应用自己安装/更新的副本优先于系统全局安装，保证点「更新」后 WorkBench 立刻用新版本。
    if let Some(p) = find_in_dir(&app_cli_root().join("node_modules/.bin"), "doubao") {
        return Some(p);
    }
    if let Some(p) = find_in_path("doubao") {
        return Some(p);
    }
    let home = home_dir();
    let mut cands = vec![
        PathBuf::from("/opt/homebrew/bin/doubao"),
        PathBuf::from("/usr/local/bin/doubao"),
        PathBuf::from("/usr/bin/doubao"),
    ];
    if let Some(h) = home {
        cands.push(h.join(".local/bin/doubao"));
        cands.push(h.join(".npm-global/bin/doubao"));
        cands.push(h.join("AppData/Roaming/npm/doubao.cmd"));
        cands.push(h.join("AppData/Roaming/npm/doubao"));
    }
    cands.into_iter().find(|p| p.is_file())
}

pub fn workbuddy_bin() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("ICTWB_WORKBUDDY_CLI_BIN") {
        if !v.is_empty() {
            let p = PathBuf::from(v);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    // 应用自己安装/更新的副本优先于系统全局安装，保证点「更新」后 WorkBench 立刻用新版本。
    if let Some(p) = find_in_dir(&app_cli_root().join("node_modules/.bin"), "codebuddy") {
        return Some(p);
    }
    if let Some(p) = find_in_path("codebuddy") {
        return Some(p);
    }
    let home = home_dir();
    let mut cands = vec![
        PathBuf::from("/opt/homebrew/bin/codebuddy"),
        PathBuf::from("/usr/local/bin/codebuddy"),
        PathBuf::from("/usr/bin/codebuddy"),
    ];
    if let Some(h) = home {
        cands.push(h.join(".local/bin/codebuddy"));
        cands.push(h.join(".npm-global/bin/codebuddy"));
        cands.push(h.join("AppData/Roaming/npm/codebuddy.cmd"));
        cands.push(h.join("AppData/Roaming/npm/codebuddy"));
    }
    cands.into_iter().find(|p| p.is_file())
}

/// Windows 上 `.cmd`/`.bat` 需要通过 cmd.exe 执行；其它平台直接启动。
fn command_for(bin: &Path) -> Command {
    #[cfg(target_os = "windows")]
    {
        let ext = bin.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if ext == "cmd" || ext == "bat" {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(bin);
            return c;
        }
    }
    Command::new(bin)
}

struct CmdOut {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl CmdOut {
    fn ok(&self) -> bool {
        self.code == Some(0)
    }
    fn combined(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }
}

fn run_capture(
    bin: &Path,
    args: &[String],
    envs: &[(&str, &str)],
    cwd: Option<&Path>,
    timeout: Duration,
) -> Result<CmdOut, &'static str> {
    let mut cmd = command_for(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    cmd.env("PATH", enriched_path());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().map_err(|_| "spawn_failed")?;
    let mut out_pipe = child.stdout.take().ok_or("spawn_failed")?;
    let mut err_pipe = child.stderr.take().ok_or("spawn_failed")?;
    let out_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out_pipe.read_to_string(&mut s);
        s
    });
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err_pipe.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("timeout");
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(_) => {
                let _ = child.kill();
                return Err("spawn_failed");
            }
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let stderr = err_thread.join().unwrap_or_default();
    Ok(CmdOut { code, stdout, stderr })
}

fn version_of(bin: &Path) -> String {
    match run_capture(bin, &["--version".to_string()], &[], None, Duration::from_secs(5)) {
        Ok(o) if o.ok() => o.stdout.trim().lines().next().unwrap_or("").trim().to_string(),
        _ => String::new(),
    }
}

fn doubao_logged_in(bin: &Path) -> bool {
    let args = vec![
        "auth".to_string(),
        "status".to_string(),
        "--verify".to_string(),
    ];
    match run_capture(bin, &args, &[], None, AUTH_TIMEOUT) {
        Ok(o) => {
            let text = o.combined();
            o.ok() && (text.contains("登录成功") || text.contains("已验证") || text.contains("已登录"))
                && !text.contains("未登录")
        }
        Err(_) => false,
    }
}

/// WorkBuddy CLI 没有独立 auth status；用一次最小空工具请求探测是否已登录。
/// 未登录会立即返回 Authentication required；已登录会消耗一次极小请求。
fn workbuddy_logged_in(bin: &Path, timeout: Duration) -> Result<bool, &'static str> {
    let args = vec![
        "-p".to_string(),
        "ping".to_string(),
        "--output-format".to_string(),
        "json".to_string(),
        "--tools".to_string(),
        String::new(),
        "--max-turns".to_string(),
        "1".to_string(),
        "--effort".to_string(),
        "minimal".to_string(),
        "--permission-mode".to_string(),
        "default".to_string(),
        "--no-session-persistence".to_string(),
    ];
    let o = run_capture(bin, &args, &[], None, timeout)?;
    let text = o.combined();
    if text.contains("Authentication required") || text.contains("Please use /login") {
        return Ok(false);
    }
    Ok(text.contains("\"subtype\"") || text.contains("\"result\"") || o.ok())
}

pub fn provider_status(provider: &str, probe_workbuddy: bool) -> ProviderStatus {
    match provider {
        PROVIDER_WORKBUDDY => {
            let name = "WorkBuddy CLI".to_string();
            let hint = "点「登录」打开终端，输入 /login 完成浏览器授权，再点「检测登录状态」。".to_string();
            match workbuddy_bin() {
                None => ProviderStatus {
                    id: PROVIDER_WORKBUDDY.into(),
                    name,
                    installed: false,
                    path: String::new(),
                    version: String::new(),
                    logged_in: false,
                    status_text: "未安装".into(),
                    login_hint: hint,
                },
                Some(bin) => {
                    let version = version_of(&bin);
                    let (logged_in, status_text) = if probe_workbuddy {
                        match workbuddy_logged_in(&bin, PROBE_TIMEOUT) {
                            Ok(true) => (true, "已登录".to_string()),
                            Ok(false) => (false, "未登录".to_string()),
                            Err("timeout") => (false, "登录状态检测超时（点「检测登录状态」重试）".to_string()),
                            Err(_) => (false, "登录状态检测失败（点「检测登录状态」重试）".to_string()),
                        }
                    } else {
                        (false, "已安装".to_string())
                    };
                    ProviderStatus {
                        id: PROVIDER_WORKBUDDY.into(),
                        name,
                        installed: true,
                        path: bin.to_string_lossy().to_string(),
                        version,
                        logged_in,
                        status_text,
                        login_hint: hint,
                    }
                }
            }
        }
        _ => {
            let name = "豆包 CLI".to_string();
            let hint = "点「登录」会打开终端显示二维码；扫码成功后回本页点「检测登录状态」。".to_string();
            match doubao_bin() {
                None => ProviderStatus {
                    id: PROVIDER_DOUBAO.into(),
                    name,
                    installed: false,
                    path: String::new(),
                    version: String::new(),
                    logged_in: false,
                    status_text: "未安装".into(),
                    login_hint: hint,
                },
                Some(bin) => {
                    let version = version_of(&bin);
                    let logged_in = doubao_logged_in(&bin);
                    ProviderStatus {
                        id: PROVIDER_DOUBAO.into(),
                        name,
                        installed: true,
                        path: bin.to_string_lossy().to_string(),
                        version,
                        logged_in,
                        status_text: if logged_in { "已登录".into() } else { "未登录".into() },
                        login_hint: hint,
                    }
                }
            }
        }
    }
}

pub fn all_provider_statuses(probe_workbuddy: bool) -> Vec<ProviderStatus> {
    vec![
        provider_status(PROVIDER_DOUBAO, false),
        provider_status(PROVIDER_WORKBUDDY, probe_workbuddy),
    ]
}

/// 登录命令（供壳层在终端里执行；WorkBench 不接触登录凭据）。
pub fn login_command(provider: &str) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    let quote = |s: &str| format!("\"{}\"", s.replace('"', "\\\""));
    #[cfg(not(target_os = "windows"))]
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    match provider {
        PROVIDER_DOUBAO => {
            let bin = doubao_bin().ok_or_else(|| "未检测到豆包 CLI".to_string())?;
            Ok(format!("{} login --qr=full", quote(&bin.to_string_lossy())))
        }
        PROVIDER_WORKBUDDY => {
            let bin = workbuddy_bin().ok_or_else(|| "未检测到 WorkBuddy CLI".to_string())?;
            #[cfg(target_os = "windows")]
            let cd = "cd /d \"%TEMP%\"";
            #[cfg(not(target_os = "windows"))]
            let cd = "cd /tmp";
            Ok(format!("{cd} && {}", quote(&bin.to_string_lossy())))
        }
        other => Err(format!("未知的外部 CLI：{other}")),
    }
}

pub fn logout_provider(provider: &str) -> Result<String, String> {
    match provider {
        PROVIDER_DOUBAO => {
            let bin = doubao_bin().ok_or_else(|| "未检测到豆包 CLI".to_string())?;
            let args = vec!["logout".to_string()];
            match run_capture(&bin, &args, &[], None, AUTH_TIMEOUT) {
                Ok(o) if o.ok() => Ok("豆包 CLI 已退出登录".to_string()),
                Ok(o) => Err(format!("豆包 CLI 退出失败（退出码 {:?}）", o.code)),
                Err(e) => Err(format!("豆包 CLI 退出失败：{e}")),
            }
        }
        PROVIDER_WORKBUDDY => Err(
            "WorkBuddy CLI 没有独立 logout 子命令：请在 WorkBuddy 终端里输入 /logout 退出".to_string(),
        ),
        other => Err(format!("未知的外部 CLI：{other}")),
    }
}

/// 外部 CLI 统一用 npm 装到应用自己的目录（不碰系统全局目录）；每次安装/更新取 `@latest`。
const DOUBAO_PACKAGE: &str = "@bytedance/doubao-cli";
const WORKBUDDY_PACKAGE: &str = "@tencent-ai/codebuddy-code";

/// 一键安装外部 CLI：已安装时直接返回，不重复下载。
pub fn install_provider(provider: &str) -> Result<String, String> {
    match provider {
        PROVIDER_DOUBAO => install_npm_cli(PROVIDER_DOUBAO, DOUBAO_PACKAGE, "豆包 CLI", false),
        PROVIDER_WORKBUDDY => install_npm_cli(PROVIDER_WORKBUDDY, WORKBUDDY_PACKAGE, "WorkBuddy CLI", false),
        other => Err(format!("未知的外部 CLI：{other}")),
    }
}

/// 更新外部 CLI 到 npm 最新版（即使系统里另有全局安装，也装/更新到应用目录并优先使用）。
pub fn update_provider(provider: &str) -> Result<String, String> {
    match provider {
        PROVIDER_DOUBAO => install_npm_cli(PROVIDER_DOUBAO, DOUBAO_PACKAGE, "豆包 CLI", true),
        PROVIDER_WORKBUDDY => install_npm_cli(PROVIDER_WORKBUDDY, WORKBUDDY_PACKAGE, "WorkBuddy CLI", true),
        other => Err(format!("未知的外部 CLI：{other}")),
    }
}

fn npm_install_args(root: &Path, package: &str) -> Vec<String> {
    vec![
        "install".to_string(),
        "--prefix".to_string(),
        root.to_string_lossy().to_string(),
        "--no-audit".to_string(),
        "--no-fund".to_string(),
        format!("{package}@latest"),
    ]
}

fn install_npm_cli(
    provider: &str,
    package: &str,
    label: &str,
    force_update: bool,
) -> Result<String, String> {
    let existing = match provider {
        PROVIDER_DOUBAO => doubao_bin(),
        _ => workbuddy_bin(),
    };
    if existing.is_some() && !force_update {
        return Ok(format!("{label} 已安装"));
    }
    let npm = find_npm().ok_or_else(|| format!("未检测到 npm，无法{} {label}", if force_update { "更新" } else { "安装" }))?;
    let root = app_cli_root();
    std::fs::create_dir_all(&root).map_err(|e| format!("安装目录创建失败：{e}"))?;
    let args = npm_install_args(&root, package);
    let out = run_capture(&npm, &args, &[], Some(&root), Duration::from_secs(300))
        .map_err(|e| match e {
            "timeout" => format!("{label} {}超时", if force_update { "更新" } else { "安装" }),
            "spawn_failed" => "无法启动 npm".to_string(),
            other => format!("{label} {}失败：{other}", if force_update { "更新" } else { "安装" }),
        })?;
    if !out.ok() {
        let tail: String = out.combined().chars().rev().take(160).collect::<String>().chars().rev().collect();
        return Err(format!(
            "{label} {}失败{}",
            if force_update { "更新" } else { "安装" },
            if tail.trim().is_empty() { String::new() } else { format!("：{}", tail.trim()) }
        ));
    }
    let bin = match provider {
        PROVIDER_DOUBAO => doubao_bin(),
        _ => workbuddy_bin(),
    };
    if bin.is_none() {
        return Err(format!("{label} {}后仍未找到可执行文件", if force_update { "更新" } else { "安装" }));
    }
    let version = bin.as_deref().map(version_of).unwrap_or_default();
    let version_text = if version.is_empty() { String::new() } else { format!("（{version}）") };
    if force_update {
        Ok(format!("{label} 已更新到最新版{version_text}"))
    } else {
        Ok(format!("{label} 已安装{version_text}"))
    }
}

pub fn build_prompt(text: &str) -> String {
    format!(
        r#"你是网络需求结构化抽取器。只输出一个 JSON 对象，不要解释、不要 Markdown、不要调用任何工具。
输出字段固定：
{{"intent":"multi_site_cctv|cross_site_cctv|general|other|unclear","normalized_text":"...","evidence":["..."],"missing":["..."]}}
规则：
1. intent=general 时，把原话改写成规则引擎认识的规范句子；多个设备用分号分隔；保留原句用词：
   - 交换机：写「N台接入交换机」「N台核心交换机」「N台汇聚交换机」，后接「N个千兆电口」「N个千兆光口」「N个万兆光口」「需PoE」「整机PoE功率≥XW」「支持三层」「带机量N」「网管」等原句有的要求。
   - 无线：写「N台无线AP」，可写「吸顶」「面板」「WiFi6」「千兆」；按房间写「N间客房无线覆盖」或「N间办公室无线覆盖」。
   - 出口网关：写「N台出口网关」，可写「N条宽带每条X Mbps」「带机量N人」「需SD-WAN」「支持IPsec VPN」。
   - 防火墙：写「N台防火墙」，可写「吞吐量X Gbps」。
   - 全光：写「N台OLT」「N台ONU」「N个分光器」。
2. 原句的数字、台数、端口数、速率、功率必须原样保留；单位不要换算（4Gbps 仍写 4Gbps，1000M 仍写 1000M，十多台 仍写 十多台）；原句没写台数/端口/默认值就不要补。
3. evidence 必须是原句里的连续片段（逐字摘录），至少 1 条；每个设备名和数字都要能在 evidence 里找到。
4. 多个门店/分店/网点且每店有摄像头回传总部或上墙，intent=multi_site_cctv；两个地点之间异地组网传摄像头，intent=cross_site_cctv；这两种 normalized_text 写规范句子，如「7家连锁门店，每店6路摄像头回传总部上墙」。与网络设备无关或完全不清楚要配什么，intent=unclear 并在 missing 写缺什么；闲聊或知识提问 intent=other。
5. 严禁编造原句没有的事实（原句没写的速率、PoE、光口/电口、层位、无线形态、电源/工业级等都不得补）；缺关键数量/规格就写进 missing，normalized_text 可为空串。
示例1：
需求：公司要换几台接电脑的交换机，24个千兆网口，能网管，带PoE，一共3台
输出：{{"intent":"general","normalized_text":"3台接入交换机，24个千兆电口，网管，需PoE","evidence":["接电脑的交换机","24个网口","能网管","带PoE","一共3台"],"missing":[]}}
示例2：
需求：7家连锁门店，每店6路摄像头需要传回总部上墙
输出：{{"intent":"multi_site_cctv","normalized_text":"7家连锁门店，每店6路摄像头回传总部上墙","evidence":["7家连锁门店","每店6路摄像头","传回总部上墙"],"missing":[]}}
示例3：
需求：明天天气怎么样
输出：{{"intent":"other","normalized_text":"","evidence":["明天天气怎么样"],"missing":[]}}
需求：{text}
输出："#,
        text = text.trim()
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalExtraction {
    pub intent: String,
    pub normalized_text: String,
    pub evidence: Vec<String>,
    pub missing: Vec<String>,
}

fn find_nearest_json_object(text: &str) -> Option<Value> {
    let bytes = text.as_bytes();
    let starts: Vec<usize> = bytes.iter().enumerate().filter(|(_, b)| **b == b'{').map(|(i, _)| i).collect();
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
                        let cand = &text[start..start + off + 1];
                        if !cand.contains("\"intent\"") {
                            break;
                        }
                        if let Ok(v) = serde_json::from_str::<Value>(cand) {
                            if v.get("intent").is_some() {
                                return Some(v);
                            }
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn find_model_text(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) => {
            if m.get("intent").is_some() {
                return serde_json::to_string(v).ok();
            }
            for key in ["content", "result", "text"] {
                if let Some(inner) = m.get(key) {
                    if let Some(s) = find_model_text(inner) {
                        return Some(s);
                    }
                }
            }
            m.values().find_map(find_model_text)
        }
        Value::Array(a) => a.iter().rev().find_map(find_model_text),
        Value::String(s) if s.contains("\"intent\"") => Some(s.clone()),
        _ => None,
    }
}

pub fn parse_outer_output(stdout: &str) -> Result<ExternalExtraction, &'static str> {
    let model_text = match serde_json::from_str::<Value>(stdout) {
        Ok(v) => find_model_text(&v).unwrap_or_else(|| stdout.to_string()),
        Err(_) => stdout.to_string(),
    };
    let obj = find_nearest_json_object(&model_text).ok_or("invalid_output")?;
    let intent = obj
        .get("intent")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !matches!(intent.as_str(), "multi_site_cctv" | "cross_site_cctv" | "general" | "other" | "unclear") {
        return Err("invalid_output");
    }
    let normalized_text = obj
        .get("normalized_text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let str_array = |key: &str| -> Vec<String> {
        obj.get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(ExternalExtraction {
        intent,
        normalized_text,
        evidence: str_array("evidence"),
        missing: str_array("missing"),
    })
}

/// 出机脱敏：去掉电话（含分隔符）、邮箱、证件号（含末位 X）、金额（¥/元/块/万元/中文数字）；
/// 不改设备、端口、台数等需求事实。显式带标签的客户名称/联系人值也会被遮蔽。
pub fn sanitize_for_external(text: &str) -> (String, bool) {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut changed = false;
    let is_email_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '%' | '+' | '-');
    let is_cn_num = |c: char| matches!(c, '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万' | '亿');
    let skip_spaces = |mut j: usize| -> usize {
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        j
    };
    // 带分隔符的手机号：138-1234-5678 / 138 1234 5678（连续 11 位由下面统一处理）。
    let match_phone = |start: usize| -> Option<usize> {
        if chars[start] != '1' || start + 1 >= chars.len() || !matches!(chars[start + 1], '3'..='9') {
            return None;
        }
        let mut j = start;
        let mut digits = 0usize;
        let mut seps = 0usize;
        while j < chars.len() && digits < 11 {
            if chars[j].is_ascii_digit() {
                digits += 1;
                j += 1;
            } else if matches!(chars[j], '-' | ' ') && digits > 0 && j + 1 < chars.len() && chars[j + 1].is_ascii_digit() {
                seps += 1;
                if seps > 2 {
                    return None;
                }
                j += 1;
            } else {
                break;
            }
        }
        if digits != 11 {
            return None;
        }
        if j < chars.len() && (chars[j].is_ascii_digit() || (matches!(chars[j], '-' | ' ') && j + 1 < chars.len() && chars[j + 1].is_ascii_digit())) {
            return None;
        }
        Some(j)
    };
    // 18 位证件（末位可为 X/x，也兼容纯 18 位数字）或 15 位旧证件。
    let match_id = |start: usize| -> Option<usize> {
        if !chars[start].is_ascii_digit() {
            return None;
        }
        if start + 18 <= chars.len()
            && chars[start..start + 17].iter().all(|c| c.is_ascii_digit())
            && (chars[start + 17].is_ascii_digit() || matches!(chars[start + 17], 'X' | 'x'))
            && (start + 18 == chars.len() || !chars[start + 18].is_ascii_alphanumeric())
        {
            return Some(start + 18);
        }
        if start + 15 <= chars.len()
            && chars[start..start + 15].iter().all(|c| c.is_ascii_digit())
            && (start + 15 == chars.len() || !chars[start + 15].is_ascii_alphanumeric())
        {
            return Some(start + 15);
        }
        None
    };
    // 金额语境：在数量前最近一小段（遇逗号/句号截断）识别预算/报价/合同价等，排除带机量/像素等设备语境；人民币金额直接视为金额。
    let amount_context = |end_idx: usize| -> bool {
        // 不再用固定 120 字符回看窗口：同一句（句号/分号前）预算关键词前置多远都要生效。
        let mut hard_start = 0usize;
        for idx in (0..end_idx).rev() {
            if matches!(chars[idx], '。' | '；' | ';' | '\n' | '\r' | '！' | '!' | '？' | '?') {
                hard_start = idx + 1;
                break;
            }
        }
        let mut clause_start = hard_start;
        for idx in (hard_start..end_idx).rev() {
            if matches!(chars[idx], '，' | ',') {
                clause_start = idx + 1;
                break;
            }
        }
        let compact: String = chars[clause_start..end_idx].iter().filter(|c| !c.is_whitespace()).collect();
        let keywords = ["预算", "报价", "总价", "单价", "成本价", "成本", "售价", "价格", "合同价", "金额", "费用", "要花", "总花费"];
        let has_keyword = |part: &str| -> bool {
            if let Some((pos, kw)) = keywords
                .iter()
                .filter_map(|k| part.rfind(k).map(|p| (p, *k)))
                .max_by_key(|(p, _)| *p)
            {
                let after = &part[pos + kw.len()..];
                if !["带机量", "像素", "台", "口", "路", "家", "个", "层", "间", "摄像头", "摄像", "监控", "交换机", "网关", "路由", "设备", "电脑", "门禁", "服务器"]
                    .iter()
                    .any(|d| after.contains(d))
                {
                    return true;
                }
            }
            part.ends_with("人民币")
        };
        if has_keyword(&compact) {
            return true;
        }
        // 跨分句/多金额：同一句（句号/分号前）任意前序分句含金额关键词且该分句关键词后无设备/容量词，
        // 则后续分句里的金额都沿用该预算语境（支持但/不过/听说/封顶/去年今年/多笔金额）。
        let mut seg = hard_start;
        while seg < clause_start {
            let mut seg_end = seg;
            while seg_end < clause_start && !matches!(chars[seg_end], '，' | ',') {
                seg_end += 1;
            }
            let part: String = chars[seg..seg_end].iter().filter(|c| !c.is_whitespace()).collect();
            if has_keyword(&part) {
                return true;
            }
            seg = seg_end + 1;
        }
        false
    };
    // 设备/容量事实：容量词后允许系词/冒号/空格/约数/达到/超过等修饰词，不依赖紧贴前缀。
    let device_context_before = |start_idx: usize| -> bool {
        let lo = start_idx.saturating_sub(24);
        let mut prefix: String = chars[lo..start_idx].iter().filter(|c| !c.is_whitespace()).collect();
        let terms = ["带机量", "带机", "并发", "连接数", "会话数", "终端数", "用户数", "接入数", "客户端数", "带宽", "像素"];
        let connectors = ["至少等于", "最多等于", "大于等于", "小于等于", "不低于", "不大于", "不小于", "不超过", "不高于", "不少于", "不多于", "大约", "达到", "高达", "至少", "最多", "超过", "可达", "支持", "大概", "最低", "最少", "不到", "不足", "多于", "少于", "接近", "高于", "低于", "大于", "小于", "最高", "等于", "现在", "是", "为", "：", ":", "约", "达", "在", "超", "有", "=", "≥", "≤", "≈", ">=", "<=", ">", "<"];
        // M51 类级判据：同分句数字前 24 字符内出现容量词，且容量词与数字之间不含金额词，即容量事实；
        // 不再只靠逐词追加 connectors（高于/低于/不少于/不多于/至少等于/最多等于/现在 等一并覆盖）。
        let clause_prefix = prefix
            .rsplit(|ch| matches!(ch, '，' | ',' | '。' | '；' | ';'))
            .next()
            .unwrap_or("");
        let amount_words = ["预算", "总价", "单价", "报价", "价格", "费用", "成本", "合同", "金额"];
        if terms.iter().any(|term| {
            clause_prefix.rfind(term).is_some_and(|pos| {
                let between = &clause_prefix[pos + term.len()..];
                !amount_words.iter().any(|w| between.contains(w))
            })
        }) {
            return true;
        }
        loop {
            if terms.iter().any(|k| prefix.ends_with(k)) {
                return true;
            }
            if let Some(c) = connectors.iter().find(|c| prefix.ends_with(**c)) {
                let n = prefix.len() - c.len();
                prefix.truncate(n);
                continue;
            }
            return false;
        }
    };
    // 金额区间尾巴：10万到20万 / 10万-20万 / 十万到二十万；返回区间结束位置。
    let amount_range_tail = |after: usize| -> Option<usize> {
        let mut p = skip_spaces(after);
        if p >= chars.len() || !matches!(chars[p], '到' | '至' | '-' | '~' | '～' | '—' | '–' | '－' | '〜') {
            return None;
        }
        p = skip_spaces(p + 1);
        let mut has = false;
        while p < chars.len() && (chars[p].is_ascii_digit() || matches!(chars[p], '.' | ',')) {
            p += 1;
            has = true;
        }
        if !has {
            while p < chars.len() && (is_cn_num(chars[p]) || chars[p] == '点') {
                p += 1;
                has = true;
            }
        }
        if !has {
            return None;
        }
        p = skip_spaces(p);
        if p < chars.len() && chars[p] == '万' {
            p = skip_spaces(p + 1);
        }
        if p < chars.len() && matches!(chars[p], '元' | '块') {
            p += 1;
        }
        Some(p)
    };
    let labeled_names = ["客户名称", "公司名称", "单位名称", "项目名称", "联系人", "用户单位", "采购方", "建设单位", "甲方", "乙方", "客户"];
    let company_suffix_at = |idx: usize| -> Option<usize> {
        let suffixes = ["股份有限公司", "有限责任公司", "集团有限公司", "有限公司", "分公司", "分行", "支行", "营业部", "办事处", "子公司", "公司", "集团", "银行", "信用社", "研究院", "设计院", "医院", "大学", "学院", "政府", "管理局", "委员会", "事务所", "工厂"];
        for suf in suffixes {
            let n = suf.chars().count();
            if idx + n <= chars.len() && suf.chars().enumerate().all(|(off, c)| chars[idx + off] == c) {
                if suf == "公司" {
                    let prev2: String = chars[idx.saturating_sub(2)..idx].iter().collect();
                    if prev2.ends_with("我们") || prev2.ends_with("我司") || prev2.ends_with('贵') || prev2.ends_with('本') {
                        continue;
                    }
                }
                return Some(n);
            }
        }
        None
    };
    let unit_followed_by_demand = |measure_idx: usize| -> bool {
        let mut k = measure_idx + 1;
        while k < chars.len() && chars[k].is_whitespace() {
            k += 1;
        }
        if k >= chars.len() || matches!(chars[k], '，' | ',' | '。' | '；' | ';' | '\n' | '\r' | '！' | '!' | '？' | '?') {
            return true;
        }
        if chars[k].is_ascii_digit() || is_cn_num(chars[k]) {
            return true;
        }
        let tail: String = chars[k..].iter().take(12).collect::<String>().to_lowercase();
        ["交换机", "无线", "路由", "网关", "防火墙", "面板", "机柜", "摄像头", "摄像", "监控", "ap", "电脑", "终端", "电视", "电话", "服务器", "存储", "光猫", "onu", "olt", "网络", "办公", "门店", "接入", "组网", "poe", "千兆", "万兆", "百兆", "2.5g", "10g", "ge", "sfp", "网管", "管理", "三层", "二层", "要", "需要", "用于", "做", "的"]
            .iter()
            .any(|w| tail.starts_with(w))
    };
    // 复合需求动词结构化识别：计划/口语前缀 + 动作动词，且后面必须跟数量或设备词。
    // 覆盖「要加/想加/打算加/准备加/打算安装/要换/要新增/要扩容…」等组合，避免靠穷举漏词。
    let demand_verb_end = |start: usize| -> Option<usize> {
        let mut p = start;
        let mut consumed = false;
        let prefixes = [
            "帮我配", "帮忙配", "帮我们配", "帮我们", "帮忙", "帮我", "帮配", "请帮", "打算", "准备", "计划", "想要", "我想",
            "我们想", "我司想", "我们", "我司", "我", "需要", "求购", "订购", "定购", "还要", "要再", "还", "再", "又", "也", "要", "想",
        ];
        for _ in 0..4 {
            let hi = chars.len().min(p + 10);
            let tail: String = chars[p.min(chars.len())..hi].iter().collect();
            if let Some(pre) = prefixes.iter().find(|w| tail.starts_with(**w)) {
                p += pre.chars().count();
                consumed = true;
            } else {
                break;
            }
        }
        let hi = chars.len().min(p + 10);
        let tail: String = chars[p.min(chars.len())..hi].iter().collect();
        let actions = [
            "采购", "购买", "配置", "部署", "安装", "增加", "新购", "添置", "加购", "新增", "扩容", "增配", "升级", "更换", "替换", "买", "装", "上", "配", "加", "换", "来", "选", "做", "建",
        ];
        let mut act_len = 0usize;
        if let Some(act) = actions.iter().find(|w| tail.starts_with(**w)) {
            act_len = act.chars().count();
            p += act_len;
            consumed = true;
        }
        if !consumed {
            return None;
        }
        let q = skip_spaces(p);
        if q >= chars.len() {
            return None;
        }
        if chars[q].is_ascii_digit() || is_cn_num(chars[q]) {
            return Some(p);
        }
        let dt: String = chars[q..].iter().take(12).collect::<String>().to_lowercase();
        if ["交换机", "无线", "路由", "网关", "防火墙", "面板", "机柜", "摄像头", "摄像", "监控", "ap", "电脑", "终端", "电视", "电话", "服务器", "存储", "光猫", "onu", "olt", "网络", "办公", "门店", "接入", "组网", "poe", "千兆", "万兆", "百兆", "2.5g", "10g", "ge", "sfp", "网管", "管理", "三层", "二层"]
            .iter()
            .any(|w| dt.starts_with(w))
        {
            return Some(p);
        }
        // 无数量/无设备名但已消费需求前缀+动作（如「要换腾讯科技有限公司的交换机」）也按需求句处理，
        // 避免把动词吞进客户名；单字动作且无前缀不单独起跳，避免误伤「上海…」等公司名。
        let has_prefix = p.saturating_sub(start) > act_len;
        if act_len > 0 && (has_prefix || act_len >= 2) {
            return Some(p);
        }
        None
    };
    // 判断 idx 起是否是需求句/数量开头（而不是公司名/人名）。
    let demand_at = |idx: usize| -> bool {
        let mut k = idx;
        while k < chars.len() && chars[k].is_whitespace() {
            k += 1;
        }
        let Some(&ch) = chars.get(k) else { return true; };
        if k > 0 && (chars[k - 1].is_ascii_digit() || chars[k - 1] == '.') && (ch.is_ascii_digit() || is_cn_num(ch)) {
            return false;
        }
        let measure = |c: char| matches!(c, '台' | '个' | '口' | '路' | '家' | '套' | '栋' | '层' | '条' | '只' | '对' | '根' | '块' | '点' | '位');
        if ch.is_ascii_digit() {
            let mut d = k;
            while d < chars.len() && (chars[d].is_ascii_digit() || chars[d] == '.') {
                d += 1;
            }
            while d < chars.len() && chars[d].is_whitespace() {
                d += 1;
            }
            return d < chars.len() && measure(chars[d]) && unit_followed_by_demand(d);
        }
        if is_cn_num(ch) {
            let mut d = k;
            while d < chars.len() && is_cn_num(chars[d]) {
                d += 1;
            }
            while d < chars.len() && chars[d].is_whitespace() {
                d += 1;
            }
            if d < chars.len() && measure(chars[d]) && unit_followed_by_demand(d) {
                return true;
            }
        }
        let tail: String = chars[k..].iter().take(10).collect();
        let strong = ["帮我配", "帮忙配", "帮我们", "帮忙", "帮配", "请帮", "需要", "要部署", "要安装", "要配置", "要采购", "要买", "要装", "要上", "打算部署", "打算采购", "打算配置", "打算买", "打算装", "打算上", "打算配", "准备部署", "准备采购", "准备配置", "准备买", "准备装", "准备上", "想部署", "想配置", "想采购", "想买", "想装", "想上", "计划部署", "计划配置", "计划采购", "计划买", "计划装", "计划上", "求购", "订购", "定购", "我想", "预算", "采购", "购买", "配置", "部署", "安装", "新增", "扩容"];
        if strong.iter().any(|w| tail.starts_with(w)) {
            return true;
        }
        if demand_verb_end(k).is_some() {
            return true;
        }
        // 单字动词（要/买/来/配/装/上/选/加）：只有后面跟数量或设备词时才算需求开头，
        // 避免把「上海…/来伊份…」等公司名前缀误当需求。
        let single = ["要", "买", "来", "配", "装", "上", "选", "加"];
        if let Some(tok) = single.iter().find(|w| tail.starts_with(**w)) {
            let q = skip_spaces(k + tok.chars().count());
            if q < chars.len() {
                if chars[q].is_ascii_digit() || is_cn_num(chars[q]) {
                    let mut d = q;
                    while d < chars.len() && (chars[d].is_ascii_digit() || chars[d] == '.' || is_cn_num(chars[d])) {
                        d += 1;
                    }
                    let m = skip_spaces(d);
                    if m < chars.len() && measure(chars[m]) {
                        return true;
                    }
                }
                let dt: String = chars[q..].iter().take(12).collect::<String>().to_lowercase();
                if ["交换机", "无线", "路由", "网关", "防火墙", "面板", "机柜", "摄像头", "摄像", "监控", "ap", "电脑", "终端", "电视", "电话", "服务器", "存储", "光猫", "onu", "olt", "网络", "办公", "门店", "接入", "组网"]
                    .iter()
                    .any(|w| dt.starts_with(w))
                {
                    return true;
                }
            }
        }
        false
    };
    while i < chars.len() {
        let c = chars[i];
        // 显式「标签：值」形式的客户标识（仅在有冒号/空白分隔时遮蔽，避免误伤普通句子）。
        let rest: String = chars[i..].iter().take(4).collect();
        if let Some(kw) = labeled_names.iter().find(|k| rest.starts_with(**k)) {
            let klen = kw.chars().count();
            let mut j = i + klen;
            let has_sep = j < chars.len() && (matches!(chars[j], ':' | '：') || chars[j].is_whitespace());
            if has_sep {
                let sep_start = j;
                while j < chars.len() && (matches!(chars[j], ':' | '：') || chars[j].is_whitespace()) {
                    j += 1;
                }
                let val_start = j;
                let demand_at_start = demand_at(val_start);
                // 逗号可能分隔客户公司列表（腾讯科技有限公司，华为技术有限公司，要2台）；
                // 标签值先按句级硬标点取上限，公司链扫描可跨逗号，但只在公司后缀处落遮罩终点。
                let mut hard_limit = val_start;
                while hard_limit < chars.len() && !matches!(chars[hard_limit], '。' | '；' | ';' | '\n' | '\r') {
                    hard_limit += 1;
                }
                let mut value_limit = val_start;
                while value_limit < hard_limit && !matches!(chars[value_limit], '，' | ',') {
                    value_limit += 1;
                }
                let mut first_suffix_start = None;
                let mut scan = val_start;
                while scan < hard_limit {
                    if company_suffix_at(scan).is_some() {
                        first_suffix_start = Some(scan);
                        break;
                    }
                    scan += 1;
                }
                if let Some(first_k) = first_suffix_start {
                    // 连续公司段/分支/多公司：一直扫到该标签值内的最后一个公司后缀，再整体遮。
                    let mut last_end = first_k;
                    let mut s_idx = first_k;
                    while s_idx < hard_limit {
                        if let Some(sl) = company_suffix_at(s_idx) {
                            last_end = s_idx + sl;
                            s_idx += sl;
                            continue;
                        }
                        if s_idx > first_k && demand_at(s_idx) {
                            break;
                        }
                        s_idx += 1;
                    }
                    let mask_start = if demand_at_start {
                        // 需求句里夹带厂商名：保留「要2台/需要2台/帮忙配」前缀，只遮公司名。
                        let mut p = val_start;
                        let mut seen_quantity = false;
                        let measure = |c: char| matches!(c, '台' | '个' | '口' | '路' | '家' | '套' | '栋' | '层' | '条' | '只' | '对' | '根' | '块' | '点' | '位');
                        loop {
                            while p < hard_limit && chars[p].is_whitespace() {
                                p += 1;
                            }
                            let tail: String = chars[p..hard_limit.min(p + 10)].iter().collect();
                            // 先走结构化复合动词（含 还要/要再/还需要/打算再 等副词前缀），再走固定词表，
                            // 避免固定词表先吃掉「要」后把「换」/动作留在客户名里。
                            if let Some(vend) = demand_verb_end(p) {
                                let seg: String = chars[p..vend].iter().collect();
                                let weak_single = seg.chars().count() == 1 && matches!(seg.as_str(), "要" | "配" | "买" | "来" | "装" | "上" | "选" | "加" | "换");
                                if !(weak_single && seen_quantity) {
                                    p = vend.min(hard_limit);
                                    continue;
                                }
                            }
                            let mut advanced = false;
                            for tok in ["帮我配", "帮忙配", "帮我们", "帮忙", "帮配", "请帮", "需要", "要部署", "要安装", "要配置", "要采购", "要买", "要装", "要上", "打算部署", "打算采购", "打算配置", "打算买", "打算装", "打算上", "打算配", "准备部署", "准备采购", "准备配置", "准备买", "准备装", "准备上", "想部署", "想配置", "想采购", "想买", "想装", "想上", "计划部署", "计划配置", "计划采购", "计划买", "计划装", "计划上", "求购", "订购", "定购", "我想", "预算", "采购", "购买", "配置", "部署", "安装", "新增", "扩容", "要", "配", "买"] {
                                if tail.starts_with(tok) {
                                    let weak = matches!(tok, "要" | "配" | "买" | "来" | "装" | "上" | "选" | "加");
                                    if weak && seen_quantity {
                                        continue;
                                    }
                                    p += tok.chars().count();
                                    advanced = true;
                                    break;
                                }
                            }
                            if advanced {
                                continue;
                            }
                            if !seen_quantity {
                                let weak_tail: String = chars[p..hard_limit.min(p + 2)].iter().collect();
                                if let Some(tok) = ["来", "装", "上", "选", "加"].iter().find(|w| weak_tail.starts_with(**w)) {
                                    p += tok.chars().count();
                                    continue;
                                }
                            }
                            // 只跳“数量+量词”（如 2台/三台），不跳公司名前缀的裸数字/中文数字
                            //（360科技/58同城/三一重工/一汽/万达/百果园/四方）。
                            if p < hard_limit {
                                let ch = chars[p];
                                if ch.is_ascii_digit() {
                                    let mut d = p;
                                    while d < hard_limit && (chars[d].is_ascii_digit() || chars[d] == '.') {
                                        d += 1;
                                    }
                                    let mut q = d;
                                    while q < hard_limit && chars[q].is_whitespace() { q += 1; }
                                    if q < hard_limit && measure(chars[q]) {
                                        p = q + 1;
                                        seen_quantity = true;
                                        continue;
                                    }
                                } else if is_cn_num(ch) {
                                    let mut d = p;
                                    while d < hard_limit && is_cn_num(chars[d]) {
                                        d += 1;
                                    }
                                    let mut q = d;
                                    while q < hard_limit && chars[q].is_whitespace() { q += 1; }
                                    if q < hard_limit && measure(chars[q]) {
                                        p = q + 1;
                                        seen_quantity = true;
                                        continue;
                                    }
                                }
                            }
                            break;
                        }
                        let mut start = p.min(first_k);
                        // 需求后面再用逗号补公司名（客户：要2台交换机，360科技有限公司）：只遮逗号后的公司段，保留交换机。
                        if let Some(cut) = chars[start..first_k]
                            .iter()
                            .enumerate()
                            .filter(|(_, ch)| matches!(ch, '，' | ',' | '、' | '：' | ':' | '；' | ';'))
                            .map(|(off, _)| start + off + 1)
                            .last()
                        {
                            let mut q = cut;
                            while q < first_k && chars[q].is_whitespace() {
                                q += 1;
                            }
                            start = q;
                        }
                        start
                    } else {
                        val_start
                    };
                    if mask_start < last_end {
                        out.extend(&chars[i..mask_start]);
                        out.push_str("[客户]");
                        i = last_end;
                        changed = true;
                        continue;
                    }
                }
                if !demand_at_start {
                    let mut plain_end = val_start;
                    while plain_end < value_limit && !demand_at(plain_end) {
                        plain_end += 1;
                    }
                    if plain_end > val_start {
                        out.extend(&chars[i..sep_start]);
                        out.extend(&chars[sep_start..val_start]);
                        out.push_str("[客户]");
                        i = plain_end;
                        changed = true;
                        continue;
                    }
                }
                let _ = sep_start;
            }
        }
        // 邮箱
        if is_email_char(c) {
            let mut at = None;
            let mut j = i;
            while j < chars.len() && is_email_char(chars[j]) {
                if chars[j] == '@' {
                    at = Some(j);
                }
                j += 1;
            }
            if let Some(atpos) = at {
                if atpos > i && atpos + 1 < j && chars[atpos + 1..j].iter().any(|x| *x == '.') {
                    out.push_str("[邮箱]");
                    i = j;
                    changed = true;
                    continue;
                }
            }
        }
        // 金额：¥123 / ￥123
        if c == '¥' || c == '￥' {
            let mut j = i + 1;
            let mut k = j;
            while k < chars.len() && (chars[k].is_ascii_digit() || matches!(chars[k], '.' | ',')) {
                k += 1;
            }
            j = skip_spaces(k);
            let cn_amount = j < chars.len() && (chars[j] == '元' || chars[j] == '块');
            if k > i + 1 {
                out.push_str("[金额]");
                i = if cn_amount { j + 1 } else { k };
                changed = true;
                continue;
            }
        }
        // 带国际区号的手机号：+8613812345678 / +86 138-1234-5678
        if c == '+' && i + 2 < chars.len() && chars[i + 1] == '8' && chars[i + 2] == '6' {
            let mut j = i + 3;
            while j < chars.len() && matches!(chars[j], '-' | ' ') {
                j += 1;
            }
            if let Some(end) = match_phone(j) {
                out.push_str("[电话]");
                i = end;
                changed = true;
                continue;
            }
        }
        if c.is_ascii_digit() {
            // 18/15 位证件优先于手机号，避免把末位 X 的证件切碎。
            if let Some(end) = match_id(i) {
                out.push_str("[证件]");
                i = end;
                changed = true;
                continue;
            }
            if let Some(end) = match_phone(i) {
                out.push_str("[电话]");
                i = end;
                changed = true;
                continue;
            }
            // ASCII 金额：12000元 / 12000 元 / 1.2万元 / 12000块
            let mut k = i;
            while k < chars.len() && (chars[k].is_ascii_digit() || matches!(chars[k], '.' | ',')) {
                k += 1;
            }
            if k > i {
                let m = skip_spaces(k);
                let maybe_wan = if m < chars.len() && matches!(chars[m], '多' | '余') { skip_spaces(m + 1) } else { m };
                let is_wan = maybe_wan < chars.len() && chars[maybe_wan] == '万';
                if is_wan {
                    let m = maybe_wan;
                    let after_wan = skip_spaces(m + 1);
                    let has_unit = after_wan < chars.len() && matches!(chars[after_wan], '元' | '块');
                    let after_wan_device = {
                        let tail: String = chars[after_wan..].iter().take(6).collect();
                        ["像素", "台", "口", "路", "家", "个", "层", "间", "支", "只", "套", "栋", "人", "张", "把", "件", "箱", "瓶", "辆", "兆"]
                            .iter()
                            .any(|w| tail.starts_with(w))
                            || ["条并发", "条连接", "条会话", "条路由"].iter().any(|w| tail.starts_with(w))
                    };
                    let before_budget = amount_context(i);
                    let device_before = device_context_before(i);
                    if has_unit {
                        let mut end = after_wan + 1;
                        if let Some(r) = amount_range_tail(end) {
                            end = r;
                        }
                        out.push_str("[金额]");
                        i = end;
                        changed = true;
                        continue;
                    }
                    if before_budget && (after_wan_device || device_before) {
                        // 预算1000万像素 / 预算10万带机量10万 / 万兆 等设备/容量事实：整段保留，避免只遮万或只遮数字。
                        out.extend(&chars[i..=m]);
                        i = m + 1;
                        continue;
                    }
                    if before_budget {
                        let mut end = m + 1;
                        if end < chars.len() && chars[end] == '多' {
                            end += 1;
                        }
                        let t = skip_spaces(end);
                        if t < chars.len() && (chars[t].is_ascii_digit() || is_cn_num(chars[t])) {
                            let mut u = t;
                            while u < chars.len() && (chars[u].is_ascii_digit() || chars[u] == '.' || is_cn_num(chars[u])) {
                                u += 1;
                            }
                            let v = skip_spaces(u);
                            end = if v < chars.len() && matches!(chars[v], '元' | '块') { v + 1 } else { u };
                        } else if t < chars.len() && matches!(chars[t], '元' | '块') {
                            end = t + 1;
                        } else if let Some(r) = amount_range_tail(end) {
                            end = r;
                        }
                        if end == m + 1 {
                            if let Some(r) = amount_range_tail(end) {
                                end = r;
                            }
                        }
                        out.push_str("[金额]");
                        i = end;
                        changed = true;
                        continue;
                    }
                    // 设备/容量事实（带机量10万、10万台、1000万像素）保持原样。
                    out.extend(&chars[i..k]);
                    i = k;
                    continue;
                }
                if let Some(r) = amount_range_tail(k) {
                    if amount_context(i) {
                        out.push_str("[金额]");
                        i = r;
                        changed = true;
                        continue;
                    }
                }
                if m < chars.len() && matches!(chars[m], '元' | '块') {
                    let mut end = m + 1;
                    if let Some(r) = amount_range_tail(end) {
                        end = r;
                    }
                    out.push_str("[金额]");
                    i = end;
                    changed = true;
                    continue;
                }
                // 普通数字（台/口/路等需求事实）原样保留，但跳过整段数字避免中间误判。
                out.extend(&chars[i..k]);
                i = k;
                continue;
            }
        }
        // 中文数字金额：两千元 / 五千块 / 两万元
        if is_cn_num(c) {
            let mut k = i;
            while k < chars.len() && (is_cn_num(chars[k]) || chars[k] == '点') {
                k += 1;
            }
            // 「二十多万」：多 在 万 前，把 多+万 一起并入同一金额块，避免拆成两个 [金额]。
            if k < chars.len() && matches!(chars[k], '多' | '余') {
                let w = skip_spaces(k + 1);
                if w < chars.len() && chars[w] == '万' {
                    k = w + 1;
                }
            }
            let m = skip_spaces(k);
            let cn_device_tail = {
                let tail: String = chars[m.min(chars.len())..].iter().take(6).collect();
                ["像素", "台", "口", "路", "家", "个", "层", "间", "支", "只", "套", "栋", "人", "张", "把", "件", "箱", "瓶", "辆", "兆"]
                    .iter()
                    .any(|w| tail.starts_with(w))
                    || ["条并发", "条连接", "条会话", "条路由"].iter().any(|w| tail.starts_with(w))
            };
            let before_budget = amount_context(i);
            let device_before = device_context_before(i);
            if before_budget && !cn_device_tail && !device_before {
                let mut end = k;
                if m < chars.len() && chars[m] == '万' {
                    end = m + 1;
                    let n = skip_spaces(end);
                    if n < chars.len() && matches!(chars[n], '元' | '块') {
                        end = n + 1;
                    }
                } else if m < chars.len() && matches!(chars[m], '元' | '块') {
                    end = m + 1;
                }
                if end < chars.len() && chars[end] == '多' {
                    end += 1;
                    let n = skip_spaces(end);
                    if n < chars.len() && matches!(chars[n], '元' | '块') {
                        end = n + 1;
                    }
                }
                if let Some(r) = amount_range_tail(end) {
                    end = r;
                }
                out.push_str("[金额]");
                i = end;
                changed = true;
                continue;
            }
            if m < chars.len() && (chars[m] == '元' || chars[m] == '块' || chars[m] == '万') {
                let mut end = m + 1;
                if chars[m] == '万' {
                    let n = skip_spaces(end);
                    if n < chars.len() && matches!(chars[n], '元' | '块') {
                        end = n + 1;
                    }
                }
                out.push_str("[金额]");
                i = end;
                changed = true;
                continue;
            }
            out.extend(&chars[i..k]);
            i = k;
            continue;
        }
        out.push(c);
        i += 1;
    }
    (out, changed)
}

fn parse_ascii_number(s: &str) -> Option<f64> {
    s.parse::<f64>().ok()
}

fn extract_number_values(text: &str) -> Vec<(String, f64)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    let is_cn = |c: char| matches!(c, '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万');
    let measure = |c: char| matches!(c, '台' | '个' | '间' | '层' | '条' | '口' | '路' | '家' | '人' | '栋' | '套' | '块' | '根' | '组' | '对' | '只' | '点' | '位');
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())) {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            if let Some(n) = parse_ascii_number(&raw) {
                out.push((raw, n));
            }
            continue;
        }
        if is_cn(chars[i]) && (i == 0 || chars[i - 1] != '第') {
            let start = i;
            while i < chars.len() && is_cn(chars[i]) {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            let next = chars.get(i).copied();
            let after_multi = if next == Some('多') { chars.get(i + 1).copied() } else { next };
            if after_multi.is_some_and(measure) {
                if let Some(n) = semantic::parse_cn_number(&raw) {
                    out.push((raw, n as f64));
                }
            }
            continue;
        }
        i += 1;
    }
    out
}

fn implicit_gateway_two(original: &str, candidate: &str) -> bool {
    // 出口网关请求句可默认补 2 台（原句只写回传/上墙/组网、未写网关台数）；豁免仅消费一次，
    // 候选里其他 2 台/数字 2 绑定仍须由原句背书（M53/M59）。
    // 原句若已出现显式「2 台」绑定，则默认网关不能再额外生成一处 2 台，否则同一处 2 台会被重复背书。
    let orig_compact = compact(original);
    let cand_compact = compact(candidate);
    cand_compact.contains("2台出口网关")
        && ["组网", "回传", "上墙"].iter().any(|k| orig_compact.contains(k))
        && !orig_compact.contains("台出口网关")
        && !extract_number_bindings(&orig_compact)
            .iter()
            .any(|(n, u)| u == "台" && (*n - 2.0).abs() < 1e-6)
}

pub fn ungrounded_numbers(original: &str, candidate: &str) -> Vec<String> {
    let orig = extract_number_values(original);
    let mut implicit_two_left = if implicit_gateway_two(original, candidate) { 1 } else { 0 };
    extract_number_values(candidate)
        .into_iter()
        .filter(|(raw, n)| {
            if orig.iter().any(|(_, o)| (o - n).abs() < 1e-6) {
                return false;
            }
            if implicit_two_left > 0 && raw == "2" && (*n - 2.0).abs() < 1e-6 {
                implicit_two_left -= 1;
                return false;
            }
            true
        })
        .map(|(raw, _)| raw)
        .collect()
}

fn extract_number_bindings(text: &str) -> Vec<(f64, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<(f64, String)> = Vec::new();
    let is_cn = |c: char| matches!(c, '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万');
    let unit_of = |idx: usize| -> Option<String> {
        let mut j = idx;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        let c = *chars.get(j)?;
        let u = match c {
            '台' => "台".to_string(),
            '口' => "port".to_string(),
            '路' => "路".to_string(),
            '家' => "家".to_string(),
            '间' => "间".to_string(),
            '层' => "层".to_string(),
            '条' => "条".to_string(),
            '人' => "人".to_string(),
            '栋' => "栋".to_string(),
            '套' => "套".to_string(),
            '块' => "块".to_string(),
            '根' => "根".to_string(),
            '组' => "组".to_string(),
            '对' => "对".to_string(),
            '只' => "只".to_string(),
            '个' => {
                let mut k = j + 1;
                while k < chars.len() && chars[k].is_whitespace() {
                    k += 1;
                }
                let mut tail: String = chars[k..].iter().take(12).collect::<String>().to_lowercase();
                for rate in ["1000m", "gigabit", "2.5g", "百兆", "千兆", "万兆", "40g", "25g", "10g", "1g"] {
                    if let Some(rest) = tail.strip_prefix(rate) {
                        tail = rest.to_string();
                        break;
                    }
                }
                let mut port_rest: &str = tail.as_str();
                for p in ["千兆电口", "千兆光口", "万兆电口", "百兆电口", "电口", "光口", "网口", "ge口", "sfp口", "sfp", "rj45", "口"] {
                    if let Some(rest) = port_rest.strip_prefix(p) {
                        port_rest = rest;
                        break;
                    }
                }
                let rest_after_port = port_rest.trim_start();
                let device_after_kou = ["交换机", "ap", "路由器", "网关", "防火墙", "面板", "机框", "olt", "服务器", "存储", "网桥"]
                    .iter()
                    .any(|d| rest_after_port.starts_with(d));
                let preceded_by_count_unit = {
                    let mut s = idx;
                    while s > 0 && (chars[s - 1].is_ascii_digit() || chars[s - 1] == '.') {
                        s -= 1;
                    }
                    if s == idx {
                        while s > 0 && is_cn(chars[s - 1]) {
                            s -= 1;
                        }
                    }
                    let mut p = s;
                    while p > 0 && chars[p - 1].is_whitespace() {
                        p -= 1;
                    }
                    p > 0 && matches!(chars[p - 1], '台' | '间' | '家' | '套' | '组' | '层' | '栋' | '条')
                };
                let port_type = ["电口", "光口", "网口", "口", "sfp", "ge口", "rj45"].iter().any(|p| tail.starts_with(p));
                let kou_is_count = port_type && device_after_kou && !preceded_by_count_unit;
                let is_port = port_type && !kou_is_count;
                if is_port { "port".to_string() } else { "台".to_string() }
            }
            _ => return None,
        };
        Some(u)
    };
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())) {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            if let (Some(n), Some(u)) = (parse_ascii_number(&raw), unit_of(i)) {
                out.push((n, u));
            }
            continue;
        }
        if is_cn(chars[i]) {
            let start = i;
            while i < chars.len() && is_cn(chars[i]) {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            if let (Some(n), Some(u)) = (semantic::parse_cn_number(&raw).map(|x| x as f64), unit_of(i)) {
                out.push((n, u));
            }
            continue;
        }
        i += 1;
    }
    out
}

/// 数字与量词角色核对：`2台24口`→`24台2口`、`7家×6路`→`6家×7路` 必须拦下。
pub fn ungrounded_number_bindings(original: &str, candidate: &str) -> Vec<String> {
    let orig = extract_number_bindings(original);
    let mut orig_used = vec![false; orig.len()];
    let mut implicit_two_left = if implicit_gateway_two(original, candidate) { 1 } else { 0 };
    let mut bad = Vec::new();
    for (n, u) in extract_number_bindings(candidate) {
        // M59：按原句出现次数逐项消费，不能把同一处原句「2 台」重复背书给多个候选数量。
        if let Some((idx, _)) = orig
            .iter()
            .enumerate()
            .find(|(i, (o, ou))| !orig_used[*i] && ou == &u && (o - n).abs() < 1e-6)
        {
            orig_used[idx] = true;
            continue;
        }
        if implicit_two_left > 0 && u == "台" && (n - 2.0).abs() < 1e-6 {
            implicit_two_left -= 1;
            continue;
        }
        bad.push(format!("{}={}", u, n));
    }
    bad
}

const GROUNDED_TERM_GROUPS: &[(&str, &[&str])] = &[
    ("PoE", &["poe"]),
    ("千兆", &["千兆", "gigabit", "ge口", "1000m"]),
    ("万兆", &["万兆", "10g", "10ge"]),
    ("百兆", &["百兆", "100m"]),
    ("2.5G", &["2.5g", "2.5吉"]),
    ("25G", &["25g", "25吉"]),
    ("40G", &["40g", "40吉"]),
    ("100G", &["100g", "100吉"]),
    ("三层", &["三层", "layer3", "l3"]),
    ("二层", &["二层", "layer2", "l2"]),
    ("网管", &["网管", "管理型", "可管理", "管理交换机"]),
    ("托管", &["托管"]),
    ("光口", &["光口", "sfp", "光纤口"]),
    ("电口", &["电口", "网口", "rj45", "ge口", "千兆", "gigabit"]),
    ("面板", &["面板"]),
    ("吸顶", &["吸顶"]),
    ("室外", &["室外", "户外"]),
    ("工业级", &["工业级", "工业"]),
    ("双电源", &["双电源", "冗余电源"]),
    ("AC控制器", &["ac控制器", "ac控制", "无线控制器"]),
    ("ONU", &["onu"]),
    ("OLT", &["olt"]),
    ("SD-WAN", &["sd-wan", "sdwan"]),
    ("防火墙", &["防火墙"]),
    ("堆叠", &["堆叠"]),
];

/// 原句里的 `AC` 是设备（如 `1台AC`/`N个AC`），而不是 `WiFi AC`、`ACL` 等。
fn has_ac_device_context(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i + 1 < chars.len() {
        if chars[i] == 'a' && chars[i + 1] == 'c' {
            let prev_alpha = i > 0 && chars[i - 1].is_ascii_alphabetic();
            let next_alpha = i + 2 < chars.len() && chars[i + 2].is_ascii_alphabetic();
            if prev_alpha || next_alpha {
                i += 2;
                continue;
            }
            let prev = i.checked_sub(1).and_then(|k| chars.get(k)).copied();
            if prev.is_some_and(|c| c.is_ascii_digit() || matches!(c, '台' | '套' | '组' | '个')) {
                return true;
            }
            let after: String = chars[i + 2..].iter().take(4).collect();
            if after.starts_with("控制器") || after.starts_with("控制") {
                return true;
            }
            // AC 在前、数量在后：AC 2台 / AC：2台 / AC共2台 / AC一共2台 / AC共有2台 / AC有2台 / AC一台
            let mut k = i + 2;
            loop {
                while k < chars.len() && (chars[k].is_whitespace() || matches!(chars[k], ':' | '：')) {
                    k += 1;
                }
                let tail: String = chars[k..].iter().take(3).collect();
                let mut advanced = false;
                for prefix in ["一共", "共有", "总共", "需要", "共", "有", "要", "需", "带", "含"] {
                    if tail.starts_with(prefix) {
                        k += prefix.chars().count();
                        advanced = true;
                        break;
                    }
                }
                if !advanced {
                    break;
                }
            }
            let mut d = k;
            if d < chars.len() && chars[d].is_ascii_digit() {
                while d < chars.len() && (chars[d].is_ascii_digit() || chars[d] == '.') {
                    d += 1;
                }
            } else if d < chars.len() && matches!(chars[d], '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万') {
                while d < chars.len() && matches!(chars[d], '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千' | '万') {
                    d += 1;
                }
            }
            while d < chars.len() && chars[d].is_whitespace() {
                d += 1;
            }
            if d < chars.len() && matches!(chars[d], '台' | '套' | '组' | '个') {
                return true;
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    false
}

/// 监控后紧接业务/地点中心（监控中心、监控指挥中心、监控调度中心等）时，
/// 该处是地点/业务中心而非摄像头数量业务词，不触发回传/上墙兜底（M55/M58）。
fn consume_quantity_prefix(s: &str) -> Option<&str> {
    let mut end = 0;
    for (i, ch) in s.char_indices() {
        if ch.is_ascii_digit() || "一二三四五六七八九十百千万零两几".contains(ch) {
            end = i + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    let mut rest = &s[end..];
    if let Some(t) = rest.strip_prefix('多').or_else(|| rest.strip_prefix('余')) {
        rest = t;
    }
    for unit in ["台", "路", "个", "套"] {
        if let Some(t) = rest.strip_prefix(unit) {
            return Some(t);
        }
    }
    None
}

// 摄像头/监控业务主体短语（M66/M68/M70/M73/M80）：只允许业务名词、数量+单位、常见状态修饰与并列连接词；
// 通用名词（信息/数据/信号/系统/设备/平台/主机/服务器/存储）必须由摄像头/监控/画面/视频等业务词限定，
// 不能仅凭「数量词 + 连接词 + 通用名词」就当作摄像头业务（M80）。场景/场所/楼宇/工单等一律不接受。
fn business_phrase_qualified_ok(text: &str, allow_connectors: bool, allow_leading_generic: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    let business_tokens = [
        "摄像头", "摄像机", "视频流", "监控画面", "画面", "视频", "图像", "图片", "录像", "回放", "摄像",
        "电视墙", "球机", "枪机", "预览", "探头", "IPC", "ipc", "NVR", "nvr", "面板", "监控", "码流",
    ];
    let generic_tokens = ["信息", "数据", "信号", "系统", "设备", "平台", "主机", "服务器", "存储"];
    let other_tokens = [
        "实时", "高清", "超清", "标清", "远程", "现场", "大屏",
        "扩容", "升级", "改造", "更新", "新建", "迁移", "重建", "完成", "完毕", "日常", "一期", "二期", "之后", "后",
        "可以", "可", "已经", "已", "能够", "支持", "计划", "准备", "打算", "想", "必须", "能", "会",
    ];
    let mut s = text;
    let mut any = false;
    let mut prev_business = false;
    while !s.is_empty() {
        if let Some(t) = consume_quantity_prefix(s) {
            any = true;
            prev_business = false;
            s = t;
            continue;
        }
        let mut matched = false;
        for tok in business_tokens {
            if let Some(t) = s.strip_prefix(tok) {
                any = true;
                prev_business = true;
                s = t;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        for tok in generic_tokens {
            if let Some(t) = s.strip_prefix(tok) {
                if !(prev_business || (allow_leading_generic && !any)) {
                    return false;
                }
                any = true;
                prev_business = false;
                s = t;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        for tok in other_tokens {
            if let Some(t) = s.strip_prefix(tok) {
                any = true;
                prev_business = false;
                s = t;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        if allow_connectors {
            let mut conn = false;
            for tok in ["以及", "然后", "并", "再", "先", "也", "还", "又", "且"] {
                if let Some(t) = s.strip_prefix(tok) {
                    s = t;
                    conn = true;
                    matched = true;
                    break;
                }
            }
            if !conn {
                if let Some(ch) = s.chars().next() {
                    if matches!(ch, '和' | '与' | '及' | '、') {
                        s = &s[ch.len_utf8()..];
                        matched = true;
                    }
                }
            }
        } else if let Some(ch) = s.chars().next() {
            if matches!(ch, '和' | '与' | '及' | '、') {
                s = &s[ch.len_utf8()..];
                matched = true;
            }
        }
        if matched {
            prev_business = false;
            continue;
        }
        return false;
    }
    any || text.is_empty()
}

fn business_phrase_ok(text: &str) -> bool {
    business_phrase_qualified_ok(text, false, false)
}

fn business_phrase_ok_with_leading(text: &str) -> bool {
    business_phrase_qualified_ok(text, false, true)
}

fn business_phrase_with_connectors_ok(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    business_phrase_qualified_ok(text, true, true)
}

// 回传/上墙动作之前除主语外的需求脚手架（M72）：只允许数量、监控业务词与「要/需要/组网/并/回总部」等
// 连接/请求词；整段必须完整消费，裸「工单/库存表/考勤表/订单」等外物不能被放过。
fn relay_scaffold_ok(text: &str) -> bool {
    let mut s = text;
    while !s.is_empty() {
        if let Some(t) = consume_quantity_prefix(s) {
            s = t;
            continue;
        }
        let mut matched = false;
        for tok in [
            "摄像头", "摄像机", "视频流", "监控画面", "画面", "视频", "图像", "图片", "录像", "回放", "摄像",
            "电视墙", "球机", "枪机", "预览", "探头", "IPC", "ipc", "NVR", "nvr", "面板", "监控", "码流", "系统", "设备", "平台", "主机", "服务器", "存储", "数据", "信息", "信号",
            "实时", "高清", "超清", "标清", "远程", "现场", "大屏",
            "扩容", "升级", "改造", "更新", "新建", "迁移", "重建", "完成", "完毕", "日常", "一期", "二期", "之后", "后",
            "需要", "必须", "要", "需", "想", "打算", "准备", "计划", "拟", "可以", "可", "能够", "能", "会", "已", "已经", "支持",
            "组网", "联网", "互联", "连接", "接入", "上联", "下联", "并", "再", "先", "也", "还", "又",
            "回", "传", "到", "至", "总部", "公司",
        ] {
            if let Some(t) = s.strip_prefix(tok) {
                s = t;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        if let Some(t) = s.strip_prefix(|ch| matches!(ch, '和' | '与' | '及' | '、')) {
            s = t;
            continue;
        }
        return false;
    }
    true
}

fn relay_marker_prefix_ok(text: &str) -> bool {
    if !relay_scaffold_ok(text) {
        return false;
    }
    let business = ["摄像头", "摄像机", "视频流", "监控画面", "画面", "视频", "图像", "图片", "录像", "回放", "摄像", "电视墙", "球机", "枪机", "预览", "探头", "IPC", "ipc", "NVR", "nvr", "面板", "监控", "码流"];
    let generic = ["信息", "数据", "信号", "系统", "设备", "平台", "主机", "服务器", "存储"];
    let scaffold = [
        "实时", "高清", "超清", "标清", "远程", "现场", "大屏",
        "扩容", "升级", "改造", "更新", "新建", "迁移", "重建", "完成", "完毕", "日常", "一期", "二期", "之后", "后",
        "需要", "必须", "要", "需", "想", "打算", "准备", "计划", "拟", "可以", "可", "能够", "能", "会", "已", "已经", "支持",
        "组网", "联网", "互联", "连接", "接入", "上联", "下联", "并", "再", "先", "也", "还", "又",
        "回", "传", "到", "至", "总部", "公司",
    ];
    // 与裸主语 M79 第一层一致：公司/总部之后任意位置出现通用名词即拒绝，防止公司+监控系统绕开紧邻校验。
    for loc in ["公司", "总部"] {
        for (idx, _) in text.match_indices(loc) {
            let rest = &text[idx + loc.len()..];
            if generic.iter().any(|g| rest.contains(g)) {
                return false;
            }
        }
    }
    let mut s = text;
    let mut any = false;
    let mut prev_business = false;
    while !s.is_empty() {
        if let Some(t) = consume_quantity_prefix(s) {
            s = t;
            prev_business = false;
            any = true;
            continue;
        }
        let mut matched = false;
        for tok in business {
            if let Some(t) = s.strip_prefix(tok) {
                s = t;
                prev_business = true;
                any = true;
                matched = true;
                break;
            }
        }
        if matched { continue; }
        for tok in generic {
            if let Some(t) = s.strip_prefix(tok) {
                // M82：标记前通用名词只能由紧邻业务词限定（如「监控系统」）；
                // 「20台要公司信息」「20台要信息」等数量/要/回后裸通用名词一律拒绝。
                if !(prev_business || !any) {
                    return false;
                }
                s = t;
                prev_business = false;
                any = true;
                matched = true;
                break;
            }
        }
        if matched { continue; }
        for tok in scaffold {
            if let Some(t) = s.strip_prefix(tok) {
                s = t;
                prev_business = false;
                any = true;
                matched = true;
                break;
            }
        }
        if matched { continue; }
        if let Some(t) = s.strip_prefix(|ch| matches!(ch, '和' | '与' | '及' | '、')) {
            s = t;
            prev_business = false;
            any = true;
            continue;
        }
        return false;
    }
    true
}

// 第二十三轮 M76 / 第二十四轮 M78 / 第二十五轮 M79：无介词/无处置标记的裸主语路径不能只靠开放词表拼接。
// 1) 「公司/总部」之后不得再出现信息/数据/系统/设备/平台/主机/服务器/存储等通用名词，
//    无论中间隔着连接词、动作字（回/传）、数量词还是 pivot（M76/M78/M79）；
// 2) pivot 分段校验必须覆盖首个 pivot 之前的文本；无 pivot 时校验整段（M79）；
// 3) 每段只允许监控业务短语或连接/状态/去向词，不能因「并」等边界跳过后续外物。
fn relay_bare_subject_ok(text: &str) -> bool {
    if !relay_scaffold_ok(text) {
        return false;
    }
    let generic = ["信息", "数据", "信号", "系统", "设备", "平台", "主机", "服务器", "存储"];
    let locs = ["公司", "总部"];
    // 第一层（M79）：从每个「公司/总部」一直扫到文本末尾，不再遇未知字静默 break；
    // 只要后面出现任意通用名词即拒绝，覆盖「公司回信息 / 公司也要信息 / 公司之后信息 / 公司监控信息」。
    for loc in locs {
        for (idx, _) in text.match_indices(loc) {
            let rest = &text[idx + loc.len()..];
            if generic.iter().any(|g| rest.contains(g)) {
                return false;
            }
        }
    }
    let pivots = ["必须", "支持", "计划", "准备", "打算", "需要", "可以", "已经", "能够", "组网", "联网", "互联", "连接", "接入", "上联", "下联", "想", "要", "需", "拟", "能", "会", "可", "已"];
    let tail_tokens = ["之后", "以后", "然后", "以及", "和", "与", "及", "、", "后", "再", "并", "先", "也", "还", "又", "且", "到", "至", "回", "去", "往", "总部", "公司", "实时", "立即", "马上", "尽快", "及时", "定时", "自动", "完成", "完毕"];
    let mut positions: Vec<(usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < text.len() {
        let rest = &text[i..];
        let mut found = None;
        for p in pivots {
            if rest.starts_with(p) {
                found = Some(p);
                break;
            }
        }
        if let Some(p) = found {
            positions.push((i, i + p.len()));
            i += p.len();
        } else {
            i += rest.chars().next().map(|ch| ch.len_utf8()).unwrap_or(0);
        }
    }
    let tail_segment_ok = |seg: &str| -> bool {
        let mut tail = seg;
        while !tail.is_empty() {
            let mut next = None;
            for tok in tail_tokens {
                if let Some(t) = tail.strip_prefix(tok) {
                    next = Some(t);
                    break;
                }
            }
            match next {
                Some(t) => tail = t,
                None => return false,
            }
        }
        true
    };
    if positions.is_empty() {
        return business_phrase_with_connectors_ok(text);
    }
    // 第二层（M79）：首个 pivot 之前的文本也必须校验；之后每两个 pivot 之间及最后一个 pivot 之后
    // 只允许连接/状态/去向词，避免尾部再补「要」把前面的外物残留重置掉。
    if !business_phrase_with_connectors_ok(&text[..positions[0].0]) {
        return false;
    }
    for (idx, (_, end)) in positions.iter().enumerate() {
        let seg_end = positions.get(idx + 1).map(|(s, _)| *s).unwrap_or(text.len());
        if !tail_segment_ok(&text[*end..seg_end]) {
            return false;
        }
    }
    true
}

// 承载通道「通过/使用/经过 + 可选设备修饰（PoE/千兆/接入…）+ 交换机」允许出现在回传/上墙前，
// 但只剥离到「交换机」为止，后续宾语仍要经过业务短语校验（M63/M69/M71/M73）。
fn carrier_qualifier_ok(q: &str) -> bool {
    let mut s = q;
    while !s.is_empty() {
        let mut matched = false;
        for tok in ["poe", "2.5g", "10g", "5g", "1g", "ge", "sfp", "千兆", "万兆", "百兆", "接入", "汇聚", "核心", "楼层", "弱电", "网络", "级联", "上行", "下行", "企业级", "全光", "层"] {
            if let Some(t) = s.strip_prefix(tok) {
                s = t;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        if let Some(ch) = s.chars().next() {
            if ch.is_ascii_alphanumeric() {
                s = &s[ch.len_utf8()..];
                continue;
            }
        }
        return false;
    }
    true
}

fn strip_carrier_phrases(input: &str) -> String {
    let mut s = input.to_string();
    loop {
        let Some(sw_pos) = s.find("交换机") else { break; };
        let mut best: Option<usize> = None;
        for m in ["通过", "经过", "经由", "使用", "采用", "应用", "经", "用", "走", "由"] {
            let mut scan = 0usize;
            while let Some(rel) = s[scan..sw_pos].find(m) {
                let p = scan + rel;
                if carrier_qualifier_ok(&s[p + m.len()..sw_pos]) && best.map(|b| p < b).unwrap_or(true) {
                    best = Some(p);
                }
                scan = p + m.len();
            }
        }
        if let Some(p) = best {
            s.replace_range(p..sw_pos + "交换机".len(), "");
        } else {
            break;
        }
    }
    s
}

fn monitor_center_tail(tail: &str) -> bool {
    if ["指挥中心", "调度中心", "管理中心", "运营中心", "数据中心", "监控大厅", "值班室", "展厅"].iter().any(|k| tail.starts_with(k)) {
        return true;
    }
    // 判断「监控」后到动作/需求词前的主体是否不是摄像头/监控业务（M58/M62/M66/M68/M70）：
    // 空主体（监控要上墙/监控回传）、数量主体（20台/20路/20台设备）和业务主体短语
    // （系统/系统升级后/平台扩容后/视频流/码流/画面/摄像头20路等）算业务；
    // 其余主体（中心/室/机房/大厅/展厅/楼/办公楼/展示区/入口/门口/工单/1楼/一号楼大厅等）按非业务场所排除。
    // M79：`并` 不再作为截断边界，避免「监控20台并公司回信息…」只看到「20台」就把
    // `并` 后的外物忽略；仅剥离尾部悬挂的连接词，让「监控20台并回传」仍算业务主体。
    let head_raw: String = tail
        .chars()
        .take_while(|ch| !matches!(ch, '要' | '需' | '回' | '上' | '组' | '联' | '互' | '，' | ',' | '。' | '；' | ';' | '通' | '把' | '将'))
        .collect();
    let mut head = head_raw.as_str();
    loop {
        let mut trimmed = false;
        for tok in ["以及", "然后", "之后", "以后", "并", "再", "和", "与", "及", "、", "先", "也", "还", "又", "且"] {
            if let Some(t) = head.strip_suffix(tok) {
                head = t;
                trimmed = true;
                break;
            }
        }
        if !trimmed {
            break;
        }
    }
    if head.is_empty() {
        return false;
    }
    !business_phrase_ok_with_leading(head)
}
/// 只有跨城/多地点，或总部+分支同时出现时，泛「组网」才可作为 SD-WAN 依据。

/// M87：多地点/总部分支关键字前的地点片段必须经过与 M84 同口径的封闭校验，
/// 防止 `日志分公司`、`库存表异地` 之类前缀借裸关键字短路绕过 site_like。
fn location_segment_ok(part: &str) -> bool {
    let t = part.trim();
    if t.is_empty() {
        return false;
    }
    if matches!(t, "公司总部" | "我们总部" | "我司总部" | "各" | "所有" | "各个" | "全部") {
        return true;
    }
    if let Some(rest) = consume_quantity_prefix(t) {
        if rest.is_empty() || location_segment_ok(rest) {
            return true;
        }
    }
    if t.strip_suffix('家').is_some_and(|n| !n.is_empty() && n.chars().all(|ch| ch.is_ascii_digit() || "一二三四五六七八九十百千两".contains(ch))) {
        return true;
    }
    if matches!(t, "两个地点" | "两个城市" | "多个地点" | "多地点" | "多门店" | "连锁门店" | "各个门店" | "各门店" | "各地" | "多地" | "异地" | "跨城") {
        return true;
    }
    let role_words = ["负责人", "代理", "经理", "主管", "老板", "员工", "人员", "主任", "总监", "部门", "同事"];
    if role_words.iter().any(|w| t.contains(w)) {
        return false;
    }
    let lower = t.to_lowercase();
    if lower != "分公司" && lower.contains("公司") {
        return false;
    }
    let non_site = ["监控", "摄像", "门禁", "电脑", "收银", "设备", "终端", "电话", "打印", "服务器", "网络", "wifi", "wi-fi", "无线", "电视", "空调", "投影", "ap", "网关", "路由", "交换", "手机", "平板", "考勤", "门铃", "扫描", "椅子", "桌子", "沙发", "茶几", "电梯", "家具", "衣柜", "货架", "经销商", "代理商", "分销商", "渠道商", "工单", "库存表", "订单", "文件", "报表", "台账", "值班表", "视频会议", "信息", "数据", "信号", "系统", "平台", "主机", "存储"];
    if non_site.iter().any(|d| lower.contains(d)) {
        return false;
    }
    let cities = ["深圳", "北京", "上海", "广州", "杭州", "南京", "苏州", "成都", "重庆", "武汉", "西安", "天津", "青岛", "厦门", "福州", "长沙", "郑州", "济南", "合肥", "昆明", "南昌", "贵阳", "南宁", "海口", "太原", "石家庄", "沈阳", "大连", "长春", "哈尔滨", "兰州", "银川", "西宁", "乌鲁木齐", "呼和浩特", "拉萨", "香港", "澳门", "台北", "东莞", "佛山", "珠海", "中山", "惠州", "宁波", "无锡", "常州", "温州", "泉州", "烟台", "潍坊", "徐州", "洛阳"];
    let site_words = ["总部", "办公区", "办公室", "办公点", "仓库", "库房", "门店", "分店", "分公司", "分支", "办事处", "营业厅", "网点", "站点", "基地", "厂区", "园区", "机房", "机场", "城市", "地点", "大厦"];
    let business_centers = ["研发中心", "客服中心", "数据中心", "运营中心", "服务中心", "调度中心", "控制中心", "培训中心", "会议中心", "测试中心", "实验中心", "管理中心", "监控中心", "指挥中心", "结算中心", "办公区域", "生产区域", "仓储区域"];
    let center_mods = ["生产", "运维", "研发", "测试", "实验", "会议", "培训", "仓储", "办公", "综合", "主", "备用", "新", "老", "总部", "分支", "分公司"];
    let site_mods = ["生产", "仓储", "办公", "综合", "主", "备用", "新", "老", "临时"];
    if business_centers.iter().any(|w| t.strip_suffix(w).is_some_and(|rem| rem.is_empty() || center_mods.iter().any(|m| rem == *m) || cities.iter().any(|c| rem == *c))) {
        return true;
    }
    if t == "中心" || t == "区域" {
        return true;
    }
    if let Some(rem) = site_words.iter().find_map(|w| t.strip_suffix(w)) {
        if rem.is_empty() || site_mods.iter().any(|m| rem == *m) {
            return true;
        }
        if cities.iter().any(|c| rem == *c || rem.strip_prefix(c).is_some_and(|r| matches!(r, "一个" | "两个" | "1个" | "2个" | "的"))) {
            return true;
        }
    }
    let safe_suffix = ["市", "省", "县", "镇", "乡", "村", "路", "街", "大道", "新区", "开发区", "高新区", "保税区"];
    if cities.iter().any(|c| t == *c || safe_suffix.iter().any(|suf| t == format!("{c}{suf}"))) {
        return true;
    }
    if safe_suffix.iter().any(|x| t.ends_with(x)) {
        if let Some(rem) = safe_suffix.iter().find_map(|x| t.strip_suffix(x)) {
            if cities.iter().any(|c| rem == *c) || site_mods.iter().any(|m| rem == *m) {
                return true;
            }
        }
    }
    false
}

// M90：地点表达式可以由多个白名单地点原子紧邻组成（如「总部跨城」「7家连锁门店」），
// 但每个原子都必须来自封闭白名单，不能整段从未知外物开头。
fn location_segment_atoms_ok(seg: &str) -> bool {
    let s = seg.trim();
    if s.is_empty() {
        return false;
    }
    if location_segment_ok(s) {
        return true;
    }
    for (idx, _) in s.char_indices().skip(1) {
        if location_segment_ok(&s[..idx]) && location_segment_atoms_ok(&s[idx..]) {
            return true;
        }
    }
    false
}

// M89/M90/M91：地点表达式必须由连接词连接的白名单地点原子组成；
// 可选主语脚手架（客户/我们/我司/我 + 有/在/是/的）只附着在紧随其后的地点词上，
// 不能单独充当完整地点，也不能吞掉后面的外物。
fn location_expression_ok(expr: &str, allow_scaffold_only: bool) -> bool {
    let is_connector = |ch: char| matches!(ch, '和' | '与' | '到' | '至' | '及' | '跟' | '同' | '、' | '，' | ',' | '；' | ';' | '。');
    let trimmed = expr.trim_matches(|ch: char| ch.is_whitespace() || is_connector(ch));
    if trimmed.is_empty() {
        return true;
    }
    let normalized = trimmed.replace("以及", "和");
    let mut has_location = false;
    let mut has_scaffold_only = false;
    for part in normalized.split(is_connector) {
        let mut seg = part.trim();
        if seg.is_empty() {
            continue;
        }
        let mut had_scaffold = false;
        for lead in ["客户", "我们", "我司", "我"] {
            if let Some(rest) = seg.strip_prefix(lead) {
                seg = rest.trim();
                had_scaffold = true;
                break;
            }
        }
        let mut had_aux = false;
        if had_scaffold {
            for p in ["有", "在", "是", "的"] {
                if let Some(r) = seg.strip_prefix(p) {
                    seg = r.trim();
                    had_aux = true;
                    break;
                }
            }
        } else {
            for p in ["在", "从"] {
                if let Some(r) = seg.strip_prefix(p) {
                    seg = r.trim();
                    had_aux = true;
                    break;
                }
            }
        }
        if seg.is_empty() {
            if had_scaffold || had_aux {
                has_scaffold_only = true;
                continue;
            }
            continue;
        }
        if location_segment_atoms_ok(seg) {
            has_location = true;
        } else {
            return false;
        }
    }
    if has_scaffold_only && has_location {
        return false;
    }
    has_location || (allow_scaffold_only && has_scaffold_only)
}

fn location_expression_prefix_ok(prefix: &str) -> bool {
    location_expression_ok(prefix, true)
}

fn location_expression_suffix_ok(suffix: &str) -> bool {
    location_expression_ok(suffix, false)
}

// M92/M93/M94：SD-WAN 语境剩余文本的封闭白名单。只允许按整词语法消费的地点词/多地点关键字、
// 监控摄像业务词、回传上墙、组网动作、数量与需求脚手架、出口网关请求与通用需求动词；任何白名单外的
// 名词（日志/工单/邮件/合同/预算/发票/文档/表格/清单/库存/账单/记录/资料/考勤表/视频会议/订单/报表/
// 台账/值班表/文件/椅子/空调…）都按外物拒绝——不能借「跨城/分公司」短路为无依据的 SD-WAN 背书。
// M93：危险单字 token（平/台/后/家/人/主/路/米/新/老/个/每/各）不再进入词表；数量+单位只由
// take_quantity 在「数字 + 单位」紧邻时消费；其余单字功能词（我/有/在/是/要/需/并/再/也/还/且/把/将/
// 可/已/能/会/到/去/往/用/回/传/买/加/换）与单字行政区后缀只在对应语法状态下消费，不能跨词界拼接。
// M94：白名单词元不是可任意相邻拼接的集合，按整词类别与状态机消费：地点词后只允许「地点+多地点关键字」
// 或「城市+业务中心/行政区后缀」两类明确复合；公司前缀后不得直接接业务对象/业务中心；客户前缀只接具体
// 地点；业务中心/面板/动作/请求动词各有固定状态转移，禁止「公司+研发中心」「客户+公司/中心」「控制/管理/
// 配置/展示/远程+面板」等跨词界复合词被拼出。
fn sdwan_clause_tail_ok(text: &str) -> bool {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum K {
        LocMulti,
        LocSite,
        LocCenter,
        LocCity,
        LocAdmin,
        Obj,
        RelayAct,
        NetAct,
        DeployAct,
        ReqVerb,
        Scaf,
        Prefix,
        Aux,
        Prep,
        Poe,
        Dev,
        Protocol,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum St {
        Start,
        AfterLoc,
        AfterObj,
        AfterDev,
        AfterRelayAct,
        AfterAct,
        AfterVerb,
        AfterPrep,
        AfterPoe,
        AfterPrefix,
        AfterPrefixAux,
        AfterCustomerPrefix,
        AfterCustomerAux,
        AfterCustomerModal,
    }
    // M96（第三十四轮复核 P1-F40）：公司/客户前缀限制必须跨 `的`、标点与 SCAF 保持，
    // 不能因分隔符把 st 重置回 Start 就重新获得业务中心/业务对象消费权。
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Guard {
        None,
        Company,
        CustomerStrict,
        CustomerModal,
    }
    const LOC_MULTI: &[&str] = &[
        "多个地点", "多地点",
        "多地", "不同城市", "两个城市", "两座城市", "多个城市", "多城市", "两个网点", "多个网点",
        "两个办公区", "两个办公点", "两个办公地点",
        "两地", "各地", "跨城", "异地", "跨市", "跨省", "跨区域", "多门店", "连锁门店", "连锁",
    ];
    const LOC_SITE: &[&str] = &[
        "公司总部", "生产基地", "生产厂区", "分公司", "分支", "总部", "办公区", "办公室", "办公点",
        "办公大楼", "办公楼", "办公场所", "仓库", "库房", "门店", "分店", "办事处", "营业厅",
        "网点", "站点", "基地", "厂区", "园区", "机房", "机场", "城市", "地点", "大厦", "公司",
    ];
    const LOC_CENTER: &[&str] = &[
        "生产监控中心", "运维监控中心", "研发中心", "客服中心", "数据中心", "运营中心", "服务中心",
        "调度中心", "控制中心", "培训中心", "会议中心", "测试中心", "实验中心", "管理中心", "监控中心",
        "指挥中心", "结算中心", "办公区域", "生产区域", "仓储区域", "中心", "区域",
    ];
    const LOC_CITY: &[&str] = &[
        "乌鲁木齐", "呼和浩特", "石家庄", "哈尔滨", "深圳", "北京", "上海", "广州", "杭州", "南京", "苏州",
        "成都", "重庆", "武汉", "西安", "天津", "青岛", "厦门", "福州", "长沙", "郑州", "济南", "合肥",
        "昆明", "南昌", "贵阳", "南宁", "海口", "太原", "沈阳", "大连", "长春", "兰州", "银川", "西宁",
        "拉萨", "香港", "澳门", "台北", "东莞", "佛山", "珠海", "中山", "惠州", "宁波", "无锡", "常州",
        "温州", "泉州", "烟台", "潍坊", "徐州", "洛阳",
    ];
    const LOC_ADMIN: &[&str] = &[
        "新区", "开发区", "高新区", "保税区", "大道", "市", "省", "县", "镇", "乡", "村", "街",
    ];
    const OBJ: &[&str] = &[
        "视频监控系统", "视频监控平台", "视频监控画面",
        "监控摄像头", "监控视频流", "监控码流", "监控画面", "监控录像", "监控回放",
        "监控电视墙", "监控球机", "监控枪机", "监控预览", "监控大屏",
        "监控系统", "监控设备", "监控平台", "监控面板", "监控nvr", "监控探头", "监控ipc",
        "摄像头", "摄像机", "视频监控", "录像回放", "探头", "监控", "摄像", "ipc", "nvr",
        "面板", "画面", "视频流", "视频", "图像", "图片", "录像", "回放", "电视墙", "球机", "枪机",
        "预览", "大屏", "码流",
    ];
    const RELAY_ACT: &[&str] = &["回传", "上墙", "展示", "上传", "回", "传"];
    const NET_ACT: &[&str] = &["组网", "联网", "互联", "连接", "接入", "上联", "下联", "上网", "网传"];
    const DEPLOY_ACT: &[&str] = &["扩容", "升级", "改造", "迁移", "新增", "加装", "覆盖"];
    const REQ_VERB: &[&str] = &["采购", "购买", "配置", "部署", "安装", "买", "加", "换"];
    const SCAF: &[&str] = &[
        "各门店", "每店", "每家", "每层", "每栋", "每间", "每个", "各个", "各店", "所有", "全部", "同时",
        "需要", "要", "需", "后再", "之后", "以后", "完成", "完毕", "实时", "高清", "超清", "现场",
        "扩容后", "升级后", "改造后", "迁移后", "新增后", "上线后", "部署后", "安装后", "配置后", "调试后",
        "切换后", "割接后", "建成后", "恢复后",
        "并", "再", "先", "也", "还", "又", "且", "可以", "可", "已经", "已", "能够", "支持", "必须",
        "能", "会", "计划", "准备", "打算", "想", "拟", "用",
    ];
    const PREFIX: &[&str] = &["我们", "我司", "客户", "咱们", "我"];
    const AUX: &[&str] = &["有", "在", "是"];
    const PREP: &[&str] = &[
        "通过", "经过", "经由", "使用", "采用", "应用", "按照", "根据", "依据", "把", "将",
        "拿", "借", "经", "凭", "靠", "由", "以", "走", "到", "至", "去", "往",
    ];
    const POE: &[&str] = &["poe"];
    const DEV: &[&str] = &["出口网关", "无线ap", "网关", "路由器", "路由", "交换机", "光模块", "ap"];
    const PROTOCOL: &[&str] = &["sd-wan", "sdwan", "vpn", "ipsec"];
    let lists: &[(&[&str], K)] = &[
        (LOC_MULTI, K::LocMulti),
        (LOC_SITE, K::LocSite),
        (LOC_CENTER, K::LocCenter),
        (LOC_CITY, K::LocCity),
        (LOC_ADMIN, K::LocAdmin),
        (OBJ, K::Obj),
        (RELAY_ACT, K::RelayAct),
        (NET_ACT, K::NetAct),
        (DEPLOY_ACT, K::DeployAct),
        (REQ_VERB, K::ReqVerb),
        (SCAF, K::Scaf),
        (PREFIX, K::Prefix),
        (AUX, K::Aux),
        (PREP, K::Prep),
        (POE, K::Poe),
        (DEV, K::Dev),
        (PROTOCOL, K::Protocol),
    ];
    // M94：整词最长匹配；不在词表里的词素不会因为被拆成相邻短 token 而被消费。
    let classify = |s: &str| -> Option<(K, usize)> {
        let mut best: Option<(K, usize)> = None;
        for (list, kind) in lists {
            for &tok in *list {
                if s.starts_with(tok) && best.map_or(true, |(_, len)| tok.len() > len) {
                    best = Some((*kind, tok.len()));
                }
            }
        }
        best
    };
    // 地点词后只接受监控/摄像业务对象；裸「面板/大屏」等必须带「监控」整词前缀才可作为业务对象。
    let obj_after_loc_ok = |tok: &str| -> bool {
        tok.starts_with("监控")
            || tok.starts_with("视频监控")
            || matches!(tok, "摄像头" | "摄像机" | "摄像" | "探头" | "ipc" | "nvr" | "录像回放")
    };
    // 把/将/使用/通过 后的业务宾语只认监控摄像画面，不认裸面板/回放/电视墙。
    let obj_after_prep_ok = |tok: &str| -> bool {
        tok.starts_with("监控")
            || tok.starts_with("视频监控")
            || matches!(
                tok,
                "摄像头" | "摄像机" | "摄像" | "画面" | "视频" | "视频流" | "图像" | "图片"
                    | "录像" | "录像回放" | "探头" | "ipc" | "nvr"
            )
    };
    // M97（第三十五轮复核 P1-F41）：「公司总部」与「公司」同为公司前缀语义，必须置 Guard::Company；
    // 客户前缀只认具体站点/城市，任何公司前缀 token（分公司除外）与中心/区域都不得当具体站点。
    let is_company_prefix = |tok: &str| matches!(tok, "公司" | "公司总部");
    let concrete_site = |tok: &str| -> bool {
        let is_company = tok.contains("公司") && tok != "分公司";
        !is_company && !matches!(tok, "中心" | "区域")
    };
    // M93：只在数字（阿拉伯/中文）后紧跟单位时消费数量短语；单位不是独立 token，不能跨词界拼出外物。
    let take_quantity = |s: &str| -> Option<usize> {
        let mut end = 0;
        let mut scale_tail = false;
        for (i, ch) in s.char_indices() {
            if ch.is_ascii_digit() || "一二三四五六七八九十百千万零两几".contains(ch) {
                end = i + ch.len_utf8();
                scale_tail = matches!(ch, '万' | '千' | '百' | '十');
            } else {
                break;
            }
        }
        if end == 0 {
            return None;
        }
        let mut rest = &s[end..];
        let mut extra = 0usize;
        if let Some(t) = rest.strip_prefix('多').or_else(|| rest.strip_prefix('余')) {
            extra += rest.len() - t.len();
            rest = t;
        }
        for unit in ["平方米", "平方", "平米", "mbps", "gbps", "台", "路", "个", "套", "只", "层", "间", "栋", "人", "米", "平", "㎡", "口", "家", "m", "g", "k"] {
            if rest.starts_with(unit) {
                return Some(end + extra + unit.len());
            }
        }
        if scale_tail {
            return Some(end + extra);
        }
        None
    };
    let clause_sep = |ch: char| matches!(ch, '，' | ',' | '。' | '；' | ';' | '、' | '和' | '与' | '及' | '跟' | '同' | '（' | '(' | '）' | ')' | '的' | '了' | '：' | ':' | ' ');
    let mut st = St::Start;
    let mut guard = Guard::None;
    let mut company_action_seen = false;
    let mut last_was_city = false;
    let mut last_loc_company = false;
    let mut s = text;
    while !s.is_empty() {
        if let Some((kind, len)) = classify(s) {
            let tok = &s[..len];
            let ok = match kind {
                K::Prefix => {
                    if st == St::Start && guard == Guard::None {
                        if tok == "客户" {
                            st = St::AfterCustomerPrefix;
                            guard = Guard::CustomerStrict;
                        } else {
                            st = St::AfterPrefix;
                        }
                        last_was_city = false;
                        last_loc_company = false;
                        true
                    } else {
                        false
                    }
                }
                K::Aux => match st {
                    St::AfterPrefix => {
                        st = St::AfterPrefixAux;
                        last_was_city = false;
                        last_loc_company = false;
                        true
                    }
                    St::AfterCustomerPrefix => {
                        st = St::AfterCustomerAux;
                        last_was_city = false;
                        last_loc_company = false;
                        true
                    }
                    St::Start | St::AfterLoc | St::AfterObj | St::AfterDev | St::AfterAct | St::AfterRelayAct => {
                        st = St::Start;
                        last_was_city = false;
                        last_loc_company = false;
                        true
                    }
                    _ => false,
                },
                K::Scaf => match st {
                    St::AfterCustomerAux | St::AfterPrefixAux | St::AfterPoe => false,
                    St::AfterCustomerPrefix | St::AfterCustomerModal => {
                        guard = Guard::CustomerModal;
                        st = St::AfterCustomerModal;
                        last_was_city = false;
                        last_loc_company = false;
                        true
                    }
                    _ => {
                        if guard == Guard::CustomerStrict {
                            guard = Guard::CustomerModal;
                            st = St::AfterCustomerModal;
                        } else if guard == Guard::CustomerModal {
                            st = St::AfterCustomerModal;
                        } else {
                            // guard == Company 跨 SCAF 保持，不清公司前缀限制。
                            st = St::Start;
                            last_was_city = false;
                            last_loc_company = false;
                        }
                        true
                    }
                },
                K::LocMulti | K::LocSite | K::LocCenter | K::LocCity | K::LocAdmin => {
                    let is_admin = kind == K::LocAdmin;
                    let is_multi = kind == K::LocMulti;
                    let is_city = kind == K::LocCity;
                    let is_site = kind == K::LocSite;
                    if matches!(kind, K::LocCenter | K::LocAdmin) && guard != Guard::None {
                        // M96：公司/客户前缀限制跨 `的`、标点、SCAF 后仍禁止业务中心与行政区继续消费。
                        false
                    } else {
                        match st {
                            St::Start | St::AfterPrefix | St::AfterPrefixAux => {
                                if guard == Guard::CustomerStrict || guard == Guard::CustomerModal {
                                    let allowed = (is_site && concrete_site(tok)) || is_city;
                                    if allowed {
                                        st = St::AfterLoc;
                                        last_was_city = is_city;
                                        last_loc_company = false;
                                        guard = Guard::None;
                                        true
                                    } else {
                                        false
                                    }
                                } else if is_admin {
                                    false
                                } else {
                                    st = St::AfterLoc;
                                    last_was_city = is_city;
                                    last_loc_company = is_site && is_company_prefix(tok);
                                    if last_loc_company {
                                        guard = Guard::Company;
                                    }
                                    true
                                }
                            }
                            St::AfterLoc => {
                                if is_multi {
                                    st = St::AfterLoc;
                                    last_was_city = false;
                                    last_loc_company = false;
                                    true
                                } else if last_was_city
                                    && matches!(kind, K::LocSite | K::LocCenter | K::LocAdmin)
                                {
                                    st = St::AfterLoc;
                                    last_was_city = false;
                                    last_loc_company = is_site && is_company_prefix(tok);
                                    if last_loc_company {
                                        guard = Guard::Company;
                                    }
                                    true
                                } else {
                                    false
                                }
                            }
                            St::AfterCustomerPrefix | St::AfterCustomerAux | St::AfterCustomerModal => {
                                let allowed = (is_site && concrete_site(tok)) || is_city;
                                if allowed {
                                    st = St::AfterLoc;
                                    last_was_city = is_city;
                                    last_loc_company = false;
                                    guard = Guard::None;
                                    true
                                } else {
                                    false
                                }
                            }
                            St::AfterRelayAct | St::AfterPrep => {
                                if is_admin {
                                    false
                                } else {
                                    st = St::AfterLoc;
                                    last_was_city = is_city;
                                    last_loc_company = is_site && is_company_prefix(tok);
                                    if last_loc_company {
                                        guard = Guard::Company;
                                    }
                                    true
                                }
                            }
                            _ => false,
                        }
                    }
                }
                K::Obj => {
                    if guard == Guard::Company {
                        // 公司前缀后默认不得消费业务对象；仅当已出现组网/回传/部署等独立动作后，
                        // 允许后续分句出现监控/摄像头业务对象（旧正例「公司组网用，摄像头20路回传」）。
                        if company_action_seen && obj_after_loc_ok(tok) {
                            st = St::AfterObj;
                            true
                        } else {
                            false
                        }
                    } else if guard == Guard::CustomerStrict {
                        // M96：客户前缀在具体地点/情态之前不得消费业务对象。
                        false
                    } else {
                        match st {
                            St::Start => {
                                if guard == Guard::CustomerModal && !obj_after_loc_ok(tok) {
                                    false
                                } else {
                                    st = St::AfterObj;
                                    true
                                }
                            }
                            St::AfterLoc => {
                                if !last_loc_company && obj_after_loc_ok(tok) {
                                    st = St::AfterObj;
                                    true
                                } else {
                                    false
                                }
                            }
                            St::AfterPrep => {
                                if obj_after_prep_ok(tok) {
                                    st = St::AfterObj;
                                    true
                                } else {
                                    false
                                }
                            }
                            St::AfterCustomerModal => {
                                if obj_after_loc_ok(tok) {
                                    st = St::AfterObj;
                                    true
                                } else {
                                    false
                                }
                            }
                            _ => false,
                        }
                    }
                }
                K::RelayAct => match st {
                    St::Start
                    | St::AfterLoc
                    | St::AfterObj
                    | St::AfterDev
                    | St::AfterAct
                    | St::AfterRelayAct
                    | St::AfterCustomerModal => {
                        if guard == Guard::Company {
                            company_action_seen = true;
                        }
                        st = St::AfterRelayAct;
                        true
                    }
                    _ => false,
                },
                K::NetAct | K::DeployAct => match st {
                    St::Start
                    | St::AfterLoc
                    | St::AfterObj
                    | St::AfterDev
                    | St::AfterAct
                    | St::AfterRelayAct
                    | St::AfterCustomerModal => {
                        if guard == Guard::Company {
                            company_action_seen = true;
                        }
                        st = St::AfterAct;
                        true
                    }
                    _ => false,
                },
                K::ReqVerb => match st {
                    St::Start | St::AfterLoc | St::AfterObj | St::AfterDev | St::AfterCustomerModal => {
                        st = St::AfterVerb;
                        true
                    }
                    _ => false,
                },
                K::Prep => match st {
                    St::Start | St::AfterLoc | St::AfterObj | St::AfterDev => {
                        st = St::AfterPrep;
                        true
                    }
                    _ => false,
                },
                K::Poe => match st {
                    St::Start | St::AfterPrep | St::AfterVerb | St::AfterCustomerModal => {
                        st = St::AfterPoe;
                        true
                    }
                    _ => false,
                },
                K::Dev => match st {
                    St::Start
                    | St::AfterVerb
                    | St::AfterAct
                    | St::AfterPrep
                    | St::AfterPoe
                    | St::AfterCustomerModal => {
                        st = St::AfterDev;
                        true
                    }
                    _ => false,
                },
                K::Protocol => match st {
                    St::Start
                    | St::AfterLoc
                    | St::AfterObj
                    | St::AfterDev
                    | St::AfterAct
                    | St::AfterRelayAct
                    | St::AfterCustomerModal => {
                        st = St::AfterObj;
                        true
                    }
                    _ => false,
                },
            };
            if !ok {
                return false;
            }
            s = &s[len..];
            continue;
        }
        if let Some(n) = take_quantity(s) {
            s = &s[n..];
            continue;
        }
        let ch = s.chars().next().unwrap_or('\0');
        if ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+') {
            s = &s[ch.len_utf8()..];
            continue;
        }
        if clause_sep(ch) {
            // M96：分隔符只重置语法状态，不重置 guard；公司/客户前缀限制跨 `的`、标点保持。
            st = St::Start;
            last_was_city = false;
            last_loc_company = false;
            s = &s[ch.len_utf8()..];
            continue;
        }
        return false;
    }
    true
}

fn has_sdwan_context(s: &str) -> bool {
    let c = compact(s);
    let multi_keywords = ["跨城", "异地", "两个办公", "两地", "各地", "多个地点", "多地点", "多地", "不同城市", "两个城市", "两座城市", "多个城市", "多城市", "两个网点", "多个网点", "跨市", "跨省", "跨区域", "多门店", "连锁"];
    // M97：`公司总部` 是合法地点复合词，`总部` 前的前缀若是 `公司` 应按复合词整体校验；
    // 不能把 `公司` 当独立地点片段而误拒 `公司总部和分公司要组网`（外物前缀仍由同一表达式校验拒绝）。
    let prefix_ok = |idx: usize, kw: &str| -> bool {
        if kw == "总部" && c[..idx].ends_with("公司") {
            let base = &c[..idx - "公司".len()];
            return location_expression_prefix_ok(&format!("{base}公司总部"));
        }
        location_expression_prefix_ok(&c[..idx])
    };
    // M90：关键字之后到业务动作/监控/组网之前的地点后缀也必须封闭校验，
    // 不能只查关键字前的前缀而把「跨城日志监控」「分公司工单监控」里的外物跳过。
    let suffix_end = |from: usize| -> usize {
        let mut best = c.len();
        for ch in ['，', ',', '。', '；', ';', '（', '('] {
            if let Some(rel) = c[from..].find(ch) {
                best = best.min(from + rel);
            }
        }
        for tok in ["摄像头", "视频监控", "监控", "摄像", "组网", "联网", "互联", "回传", "上墙", "要", "需"] {
            let hit = c[from..].match_indices(tok).find(|(rel, _)| {
                tok != "监控" || !monitor_center_tail(&c[from + rel + tok.len()..])
            });
            if let Some((rel, _)) = hit {
                best = best.min(from + rel);
            }
        }
        best
    };
    let suffix_ok = |idx: usize, kw: &str| -> bool {
        let mut from = idx + kw.len();
        if kw == "两个办公" {
            for ext in ["区域", "区", "点"] {
                if c[from..].starts_with(ext) {
                    from += ext.len();
                    break;
                }
            }
        }
        let end = suffix_end(from);
        location_expression_suffix_ok(&c[from..end])
    };
    let multi_site = multi_keywords.iter().any(|k| {
        c.match_indices(k).any(|(idx, _)| prefix_ok(idx, k) && suffix_ok(idx, k))
    });
    let hub_branch = c.contains("总部")
        && (c.contains("分支") || c.contains("分公司"))
        && c.match_indices("总部").all(|(idx, _)| prefix_ok(idx, "总部") && suffix_ok(idx, "总部"))
        && ["分支", "分公司"].iter().all(|kw| {
            c.match_indices(kw).all(|(idx, _)| prefix_ok(idx, kw) && suffix_ok(idx, kw))
        });
    // 业务回传/上墙只认同一分句（或紧随逗号的需求续句「，需要/要/需/回传/上墙/把/将」），
    // 避免「监控20台要组网，交换机日志要回传」这类无关尾句把 SD-WAN 洗白（M54/M55）。
    let relay_follows = |text: &str| -> bool {
        let clause_end = |t: &str| t.find(|ch| matches!(ch, '，' | ',' | '。' | '；' | ';')).unwrap_or(t.len());
        // 回传/上墙是摄像头业务的动作时，后面只能接动作/目的串（上墙、组网、联网、互联、展示、要/需、并），
        // 必须完整消费整个剩余片段；出现「的报表」「的交换机日志」「组网台账」等外物宾语即拒绝（M57/M61）。
        let continuation_ok = |after_action: &str| -> bool {
            let rest = after_action.strip_prefix("总部").unwrap_or(after_action);
            if ["的报表", "的交换机日志", "的日志", "的台账", "台账", "报表", "日志", "文件", "视频会议", "值班表"]
                .iter()
                .any(|k| rest.contains(k))
            {
                return false;
            }
            let mut s = rest.strip_prefix("要2台出口网关").unwrap_or(rest);
            if s.len() == rest.len() {
                s = rest;
            }
            while !s.is_empty() {
                let mut next = None;
                for tok in ["上墙", "组网", "联网", "互联", "展示", "并", "再", "后", "要", "需"] {
                    if let Some(t) = s.strip_prefix(tok) {
                        next = Some(t);
                        break;
                    }
                }
                match next {
                    Some(t) => s = t,
                    None => return false,
                }
            }
            true
        };
        // 同一分句里动作前若出现外物主语/宾语（日志/文件/报表/上传文件等），不是摄像头回传；
        // 「通过交换机」允许作为承载通道，单独的「并」允许连接摄像头主语（M57/M63）；
        // 「将/把」后的宾语只允许摄像头/画面/视频/图像/图片/录像等业务对象，否则按外物处理（M65）。
        let foreign_subject = |prefix: &str| -> bool {
            // 「可以/已经」里的「以/经」不是介词标记，先归一为情态/时态单字，避免被误当 marker（M75）。
            let cleaned = strip_carrier_phrases(&prefix.to_lowercase())
                .replace("可以", "能")
                .replace("已经", "已");
            // 介词/处置标记（含使用/采用/应用，不得整词删除对象）后的整段宾语必须全部是摄像头/画面业务短语；
            // 标记前只允许需求脚手架；无标记时整段也必须完整消费，裸「工单/库存表/考勤表/订单」按外物处理（M65/M69/M71/M72）。
            let mut marker: Option<(usize, usize)> = None;
            for m in ["通过", "按照", "根据", "依据", "使用", "采用", "应用", "将", "把", "用", "拿", "以", "借", "经", "凭", "靠", "由"] {
                if let Some(pos) = cleaned.find(m) {
                    if marker.map(|(p, _)| pos < p).unwrap_or(true) {
                        marker = Some((pos, m.len()));
                    }
                }
            }
            if let Some((pos, len)) = marker {
                if !relay_marker_prefix_ok(&cleaned[..pos]) || !business_phrase_ok(&cleaned[pos + len..]) {
                    return true;
                }
            } else if !relay_bare_subject_ok(&cleaned) {
                return true;
            }
            ["日志", "文件", "报表", "台账", "值班表", "视频会议", "上传", "下载", "交换机"]
                .iter()
                .any(|k| cleaned.contains(k))
        };
        let first_end = clause_end(text);
        let first = &text[..first_end];
        if let Some(pos) = ["回传", "上墙"].iter().filter_map(|k| first.find(k)).min() {
            let after = &first[pos..];
            let rest = after
                .strip_prefix("回传")
                .or_else(|| after.strip_prefix("上墙"))
                .unwrap_or(after);
            if !foreign_subject(&first[..pos]) && continuation_ok(rest) {
                return true;
            }
        }
        if first_end < text.len() {
            let mut rest = &text[first_end..];
            if let Some(ch) = rest.chars().next() {
                if matches!(ch, '，' | ',') {
                    rest = &rest[ch.len_utf8()..];
                    let next_end = clause_end(rest);
                    let seg = &rest[..next_end];
                    let mut trimmed = seg.trim_start();
                    for p in ["需要", "要", "需"] {
                        if let Some(t) = trimmed.strip_prefix(p) {
                            trimmed = t.trim_start();
                            break;
                        }
                    }
                    if let Some(after) = trimmed
                        .strip_prefix("回传总部")
                        .or_else(|| trimmed.strip_prefix("上墙总部"))
                    {
                        // 逗号续句也必须先校验逗号前首分句：外物主语不得借裸「，回传总部」洗白（M74）。
                        if !foreign_subject(first) && continuation_ok(after) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    };
    let has_business_relay = ["摄像头", "视频监控", "摄像", "监控"].iter().any(|w| {
        c.match_indices(w).any(|(i, _)| {
            let tail = &c[i + w.len()..];
            // 「监控中心/监控室/监控机房」及复合监控中心（监控指挥中心/调度中心等）是地点/业务中心，
            // 不当作摄像头数量业务词触发裸上墙兜底（M55/M58）。
            if monitor_center_tail(tail) {
                return false;
            }
            relay_follows(tail)
        })
    });
    let net_pos = ["组网", "联网", "互联"]
        .iter()
        .filter_map(|k| c.find(k))
        .min()
        .or_else(|| {
            if has_business_relay {
                ["回传", "上墙"].iter().filter_map(|k| c.find(k)).min()
            } else {
                None
            }
        });
    let cross_pair = if let Some(pos) = net_pos {
        let head = &c[..pos];
        let pair_at = ['和', '与', '到', '至']
            .iter()
            .filter_map(|ch| head.rfind(*ch))
            .max();
        if let Some(p) = pair_at {
            let left_start = head[..p]
                .char_indices()
                .rev()
                .take_while(|(_, ch)| !matches!(ch, '，' | ',' | '。' | '；' | ';' | '要' | '需'))
                .last()
                .map(|(i, _)| i)
                .unwrap_or(0);
            let left = &head[left_start..p];
            let right_end = p + head[p..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(0);
            let right_full = &head[right_end..];
            // 地点主体前后紧跟的「摄像头/监控 N 路回传/上墙」属于业务分句，不当作地点主体或能力词；
            // 只有地点主体非空时才剥离，避免把「总部和监控」这种纯设备主体洗白。
            // M50：先对完整 right_full 做业务分句裁剪，再按需求词截断，避免「需要/要/需 + 回传/上墙」被截掉。
            let business_cut = |part: &str| -> String {
                for w in ["摄像头", "视频监控", "摄像", "监控"] {
                    if let Some(pos) = part.find(w) {
                        if pos > 0 {
                            let after = &part[pos + w.len()..];
                            let global_after = c.find(w).map(|g| &c[g + w.len()..]).unwrap_or("");
                            if !monitor_center_tail(after)
                                && !monitor_center_tail(global_after)
                                && (relay_follows(after) || relay_follows(global_after))
                            {
                                return part[..pos].to_string();
                            }
                        }
                    }
                }
                part.to_string()
            };
            let right_clean: String = business_cut(right_full)
                .chars()
                .take_while(|ch| !matches!(ch, '要' | '需' | '，' | ',' | '。' | '；' | ';'))
                .collect();
            // 请求设备（出口网关/路由等）出现在「要2台出口网关，公司组网用」里是合法 SD-WAN 请求句，
            // 因此地点主体只检查 right_clean（不含「要…」之后内容）；能力词只检查紧邻「组网」的同一分句，
            // 同样使用已剥离业务分句的 right_full，不因有无逗号或要/需位置误拒（M39/M44/M50）。
            let last_clause = |text: &str| -> String {
                let mut start = 0usize;
                for (idx, ch) in text.char_indices() {
                    if matches!(ch, '，' | ',' | '；' | ';') {
                        start = idx + ch.len_utf8();
                    }
                }
                text[start..].to_string()
            };
            let capability_words = ["wifi", "wi-fi", "无线", "电视", "空调", "投影", "监控", "摄像", "门禁", "电脑", "收银", "手机", "平板", "考勤", "门铃", "扫描", "打印"];
            // 设备/能力词一旦出现在地点主体里就不是地点对（不把裸「办公」当设备词，办公区/办公室/仓库可放行）。
            let non_site = ["监控", "摄像", "门禁", "电脑", "收银", "设备", "终端", "电话", "打印", "服务器", "网络", "wifi", "wi-fi", "无线", "电视", "空调", "投影", "ap", "网关", "路由", "交换", "手机", "平板", "考勤", "门铃", "扫描", "椅子", "桌子", "沙发", "茶几", "电梯", "家具", "衣柜", "货架", "经销商", "代理商", "分销商", "渠道商", "工单", "库存表", "订单", "文件", "报表", "台账", "值班表", "视频会议", "信息", "数据", "信号", "系统", "平台", "主机", "存储"];
            let role_words = ["负责人", "代理", "经理", "主管", "老板", "员工", "人员", "主任", "总监", "部门", "同事"];
            let right_site = right_clean;
            let clause_clean = business_cut(&last_clause(right_full));
            // 地点判定封闭：先用角色/人员词排掉「中心负责人/区域代理」，业务中心明确词先于 non_site 的「监控」，
            // 再认完整地点词或「城市名 + 行政后缀」（烟台市/烟台开发区/台北市不因城市名自带 台/机 被设备后缀误杀），
            // 最后才收明确行政/道路后缀；中心/区域仅收完整词或业务中心明确词，不用裸 contains 收任意前缀。
            let site_words = ["总部", "办公区", "办公室", "办公点", "仓库", "库房", "门店", "分店", "分公司", "分支", "办事处", "营业厅", "网点", "站点", "基地", "厂区", "园区", "机房", "机场", "城市", "地点", "大厦"];
            let business_centers = ["研发中心", "客服中心", "数据中心", "运营中心", "服务中心", "调度中心", "控制中心", "培训中心", "会议中心", "测试中心", "实验中心", "管理中心", "监控中心", "指挥中心", "结算中心", "办公区域", "生产区域", "仓储区域"];
            // M84：业务中心前缀改为封闭白名单（空/明确业务修饰/城市），不再只查 non_site 黑名单；
            // 公司前缀一律排除，且先于 is_business_center 生效，避免「公司研发中心」洗白地点对。
            let cities = ["深圳", "北京", "上海", "广州", "杭州", "南京", "苏州", "成都", "重庆", "武汉", "西安", "天津", "青岛", "厦门", "福州", "长沙", "郑州", "济南", "合肥", "昆明", "南昌", "贵阳", "南宁", "海口", "太原", "石家庄", "沈阳", "大连", "长春", "哈尔滨", "兰州", "银川", "西宁", "乌鲁木齐", "呼和浩特", "拉萨", "香港", "澳门", "台北", "东莞", "佛山", "珠海", "中山", "惠州", "宁波", "无锡", "常州", "温州", "泉州", "烟台", "潍坊", "徐州", "洛阳"];
            let center_mods = ["生产", "运维", "研发", "测试", "实验", "会议", "培训", "仓储", "办公", "综合", "主", "备用", "新", "老", "总部", "分支", "分公司"];
            let center_prefix_ok = |rem: &str| -> bool {
                if rem.is_empty() {
                    return true;
                }
                let rl = rem.to_lowercase();
                if rl.contains("公司") || role_words.iter().any(|r| rl.contains(r)) || non_site.iter().any(|d| rl.contains(d)) {
                    return false;
                }
                if center_mods.iter().any(|m| rem == *m) {
                    return true;
                }
                cities.iter().any(|c| rem == *c)
            };
            let is_business_center = |part: &str| -> bool {
                business_centers.iter().any(|w| {
                    part.strip_suffix(w).is_some_and(|rem| center_prefix_ok(rem))
                })
            };
            let right_center = is_business_center(&right_site);
            let capability_after = !right_center && capability_words.iter().any(|d| clause_clean.to_lowercase().contains(d));
            let device_pair = (!is_business_center(left) && non_site.iter().any(|d| left.to_lowercase().contains(d)))
                || (!right_center && non_site.iter().any(|d| right_site.to_lowercase().contains(d)))
                || capability_after;
            let device_suffix = ["机", "板", "仪", "线", "表", "器", "屏", "盒", "铃", "台", "柜", "箱", "灯", "锁", "卡", "码", "端", "系统", "设备", "网络"];
            let safe_suffix = ["市", "省", "县", "镇", "乡", "村", "路", "街", "大道", "新区", "开发区", "高新区", "保税区"];
            let site_mods = ["生产", "仓储", "办公", "综合", "主", "备用", "新", "老", "临时"];
            let site_like = |part: &str| -> bool {
                let t = part.trim();
                if t.is_empty() {
                    return false;
                }
                let lower = t.to_lowercase();
                if role_words.iter().any(|w| lower.contains(w)) {
                    return false;
                }
                // M83/M84：公司前缀必须在业务中心判断之前排除（仅裸「分公司」例外）。
                if lower != "分公司" && lower.contains("公司") {
                    return false;
                }
                if is_business_center(t) {
                    return true;
                }
                if t == "中心" || t == "区域" {
                    return true;
                }
                // 普通地点词只允许裸词、明确业务修饰 + 地点词、城市 + 地点词（北京两个办公区/上海仓库）。
                let site_tail = site_words.iter().find_map(|w| t.strip_suffix(w));
                if let Some(rem) = site_tail {
                    if rem.is_empty() || site_mods.iter().any(|m| rem == *m) {
                        return true;
                    }
                    if cities.iter().any(|c| {
                        rem == *c || rem.strip_prefix(c).is_some_and(|r| matches!(r, "一个" | "两个" | "1个" | "2个" | "的"))
                    }) {
                        return true;
                    }
                }
                // 城市或「城市 + 行政区/道路后缀」；或明确业务修饰 + 行政后缀。
                if cities.iter().any(|c| t == *c || safe_suffix.iter().any(|suf| t == format!("{c}{suf}"))) {
                    return true;
                }
                if safe_suffix.iter().any(|x| t.ends_with(x)) {
                    if let Some(rem) = safe_suffix.iter().find_map(|x| t.strip_suffix(x)) {
                        if cities.iter().any(|c| rem == *c) || site_mods.iter().any(|m| rem == *m) {
                            return true;
                        }
                    }
                }
                false
            };
            !left.is_empty() && !right_site.is_empty() && !device_pair && site_like(left) && site_like(&right_site)
        } else {
            false
        }
    } else {
        false
    };
    // M92：任一路径命中后，整句仍必须能按需求句封闭白名单完整消费——关键字/地名两侧或「要/需/，」之后
    // 夹带外物（日志/工单/邮件/合同/预算/…）一样拒绝，不能靠 multi_site/hub_branch/cross_pair 短路背书 SD-WAN。
    (multi_site || hub_branch || cross_pair) && sdwan_clause_tail_ok(&c)
}

/// 非数字事实核对：规范句里出现原句没有的固定能力/速率/介质词项即视为模型新增，必须回退。
pub fn ungrounded_terms(original: &str, candidate: &str) -> Vec<String> {
    let orig = compact(original);
    let cand = compact(candidate);
    GROUNDED_TERM_GROUPS
        .iter()
        .filter(|(label, variants)| {
            let cand_hit = variants.iter().any(|v| cand.contains(v));
            if !cand_hit {
                return false;
            }
            let orig_hit = variants.iter().any(|v| orig.contains(v))
                || (*label == "AC控制器" && has_ac_device_context(&orig))
                || (*label == "SD-WAN" && has_sdwan_context(&orig));
            !orig_hit
        })
        .map(|(label, _)| (*label).to_string())
        .collect()
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase()
}

fn evidence_matches(original: &str, evidence: &[String]) -> (Vec<String>, usize) {
    let orig = compact(original);
    let mut kept = Vec::new();
    for e in evidence {
        let c = compact(e);
        if !c.is_empty() && orig.contains(&c) {
            kept.push(e.clone());
        }
    }
    (kept, evidence.len())
}

fn extract_model_text_via_bin(
    provider: &str,
    bin: &Path,
    prompt: &str,
) -> Result<String, &'static str> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let workdir = std::env::temp_dir().join(format!("ictwb-ext-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&workdir).map_err(|_| "temp_dir_failed")?;
    let result = (|| -> Result<String, &'static str> {
        let (args, envs): (Vec<String>, Vec<(&str, &str)>) = match provider {
            PROVIDER_DOUBAO => (
                vec![
                    "-C".into(),
                    workdir.to_string_lossy().to_string(),
                    "-p".into(),
                    prompt.to_string(),
                    "--output-format".into(),
                    "json".into(),
                    "--effort".into(),
                    "low".into(),
                    "--permission-mode".into(),
                    "ask_always".into(),
                ],
                Vec::new(),
            ),
            PROVIDER_WORKBUDDY => (
                vec![
                    "-p".into(),
                    prompt.to_string(),
                    "--output-format".into(),
                    "json".into(),
                    "--tools".into(),
                    String::new(),
                    "--max-turns".into(),
                    "1".into(),
                    "--effort".into(),
                    "minimal".into(),
                    "--permission-mode".into(),
                    "default".into(),
                    "--no-session-persistence".into(),
                ],
                Vec::new(),
            ),
            _ => return Err("unknown_provider"),
        };
        let o = run_capture(bin, &args, &envs, Some(&workdir), EXTRACT_TIMEOUT)?;
        let text = o.combined();
        if text.contains("Authentication required") || text.contains("Please use /login") {
            return Err("not_logged_in");
        }
        if !o.ok() {
            return Err("cli_failed");
        }
        Ok(o.stdout)
    })();
    let _ = std::fs::remove_dir_all(&workdir);
    result
}

pub enum ExternalOutcome {
    Parsed {
        human: String,
        demand: Value,
        profile: Value,
        line: String,
    },
    Clarify {
        human: String,
        line: String,
        error: String,
    },
    Fallback {
        line: String,
    },
}

fn line_for(provider: &str, version: &str, result: &str, reason: &str) -> String {
    let version_key = if is_local_provider(provider) { "model" } else { "cli_version" };
    format!(
        "{}结果={result} provider={} {version_key}={version} fallback_reason={reason}",
        parse_tag(provider),
        provider_label(provider),
    )
}

fn is_local_provider(provider: &str) -> bool {
    provider == "local"
}

fn parse_tag(provider: &str) -> &'static str {
    if is_local_provider(provider) {
        "【本机大模型解析】"
    } else {
        "【外部CLI解析】"
    }
}

fn parser_name(provider: &str) -> &'static str {
    if is_local_provider(provider) {
        "本机大模型"
    } else {
        "外部 CLI"
    }
}

fn human_title(provider: &str) -> &'static str {
    if is_local_provider(provider) {
        "【本机大模型解析】"
    } else {
        "【外部 CLI 解析】"
    }
}

fn profile_for_scenario(text: &str) -> Value {
    let n = nlq::digest(text);
    json!({
        "scene": n.scene.clone(),
        "rooms": n.rooms,
        "aps": n.aps,
        "ap_is_panel": n.ap_is_panel,
        "wifi": n.wifi,
        "poe": n.poe,
        "outdoor": n.outdoor,
        "cameras": n.cameras,
        "people": n.people,
        "ports": n.ports,
        "units": n.units,
    })
}

fn provider_label(provider: &str) -> &'static str {
    match provider {
        PROVIDER_WORKBUDDY => "workbuddy",
        "local" => "local",
        _ => "doubao",
    }
}

/// 规范句里出现但规则解析未生成对应设备行的片段，显式记录为「未接入文本」（M59 观察项）。
fn unattached_device_segments(normalized: &str, demand: &Value) -> Vec<String> {
    let lines = demand
        .get("lines")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let attached: String = lines
        .iter()
        .map(|l| {
            format!(
                "{} {} {}",
                l.get("class").and_then(Value::as_str).unwrap_or(""),
                l.get("label").and_then(Value::as_str).unwrap_or(""),
                l.get("name").and_then(Value::as_str).unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let devices = ["核心交换机", "接入交换机", "交换机", "路由器", "防火墙", "网关", "无线ap", "ap", "ac控制器", "服务器", "存储"];
    let covered = |d: &str| {
        attached.contains(d)
            || (d.ends_with("交换机") && attached.contains("交换机"))
            || (d.ends_with("网关") && attached.contains("网关"))
            || (d.ends_with("ap") && attached.contains("ap"))
    };
    normalized
        .split(|c: char| c.is_whitespace() || matches!(c, '，' | ',' | '。' | '；' | ';' | '\n' | '、'))
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .filter(|seg| {
            let lower = seg.to_lowercase();
            devices.iter().any(|d| lower.contains(d) && !covered(d))
        })
        .map(str::to_string)
        .collect()
}

pub(crate) fn build_outcome(
    original: &str,
    sanitized: &str,
    redacted: bool,
    provider: &str,
    version: &str,
    ex: &ExternalExtraction,
    cap: &nlq::PortCapacity,
) -> ExternalOutcome {
    let (kept_evidence, _) = evidence_matches(sanitized, &ex.evidence);
    let mut rejected: Vec<String> = Vec::new();
    if ex.evidence.len() != kept_evidence.len() {
        rejected.push(format!("evidence_not_in_original:{}", ex.evidence.len() - kept_evidence.len()));
    }
    let plabel = provider_label(provider);
    let vk = if is_local_provider(provider) { "model" } else { "cli_version" };

    // 统一前置校验（所有分支共用，不再只挡 general）：证据至少 1 条可核对、
    // normalized_text 的数字与能力词项都必须能在脱敏原句找到。
    if kept_evidence.is_empty() {
        return ExternalOutcome::Fallback {
            line: line_for(plabel, version, "回退", "evidence_not_grounded"),
        };
    }
    let bad_numbers = ungrounded_numbers(sanitized, &ex.normalized_text);
    if !bad_numbers.is_empty() {
        return ExternalOutcome::Fallback {
            line: line_for(plabel, version, "回退", "ungrounded_number"),
        };
    }
    let bad_bindings = ungrounded_number_bindings(sanitized, &ex.normalized_text);
    if !bad_bindings.is_empty() {
        return ExternalOutcome::Fallback {
            line: line_for(plabel, version, "回退", &format!("ungrounded_number_binding:{}", bad_bindings.join("|"))),
        };
    }
    let bad_terms = ungrounded_terms(sanitized, &ex.normalized_text);
    if !bad_terms.is_empty() {
        return ExternalOutcome::Fallback {
            line: line_for(plabel, version, "回退", &format!("ungrounded_term:{}", bad_terms.join("|"))),
        };
    }

    // 1) 多门店摄像头回传：用原句独立核对门店数 / 每店摄像头数，不采信模型给的数量。
    if ex.intent == "multi_site_cctv" {
        if let (Some(stores), Some(per)) = (
            semantic::grounded_store_count(sanitized),
            semantic::grounded_per_store_camera_count(sanitized),
        ) {
            if stores > 0 && per > 0 {
            if let Some(m) = nlq::multi_site_cctv_demand_with_counts(original, stores, per) {
                let total = m.total_cameras;
                let mut demand = m.demand;
                demand["external_agent"] = json!({
                    "provider": provider,
                    "cli_version": version,
                    "model_intent": ex.intent,
                    "normalized_text": ex.normalized_text,
                    "evidence": kept_evidence,
                    "missing": ex.missing,
                    "model_rejected": rejected,
                    "redacted": redacted,
                    "rule_result": "external_verified_ok",
                    "fallback_reason": Value::Null,
                });
                let mut profile = profile_for_scenario(original);
                profile["cameras"] = json!(total);
                profile["stores"] = json!(stores);
                profile["cameras_per_store"] = json!(per);
                return ExternalOutcome::Parsed {
                    human: m.human,
                    demand,
                    profile,
                    line: format!(
                        "{}结果=已采用 provider={} {vk}={version} rule_result=multi_site_cctv_verified_ok 门店={stores} 每店摄像头={per} 合计={total} 原句核对=通过 脱敏={redacted}",
                        parse_tag(provider),
                        provider_label(provider),
                    ),
                };
            }
        }
        }
    }

    // 2) 单分支异地组网摄像头回传：同样只认原句核对过的摄像头数与宽带速率。
    if ex.intent == "cross_site_cctv" && semantic::looks_like_cross_site_cctv(sanitized) {
        if let Some((cameras, fuzzy)) = semantic::grounded_total_camera_count(sanitized) {
            let wan = semantic::grounded_wan_mbps(sanitized);
            if let Some(m) = nlq::cross_site_cctv_demand_with_counts(original, cameras, wan, fuzzy) {
                let mut demand = m.demand;
                demand["external_agent"] = json!({
                    "provider": provider,
                    "cli_version": version,
                    "model_intent": ex.intent,
                    "normalized_text": ex.normalized_text,
                    "evidence": kept_evidence,
                    "missing": ex.missing,
                    "model_rejected": rejected,
                    "redacted": redacted,
                    "rule_result": "external_verified_ok",
                    "fallback_reason": Value::Null,
                });
                let mut profile = profile_for_scenario(original);
                profile["cameras"] = json!(cameras);
                profile["cross_site_cctv"] = json!(true);
                if fuzzy {
                    profile["cameras_fuzzy_lower_bound"] = json!(true);
                }
                let wan_note = wan.map(|w| format!("{w} Mbps")).unwrap_or_else(|| "未写".into());
                return ExternalOutcome::Parsed {
                    human: m.human,
                    demand,
                    profile,
                    line: format!(
                        "{}结果=已采用 provider={} {vk}={version} rule_result=cross_site_cctv_verified_ok 摄像头={cameras} 宽带={wan_note} 原句核对=通过 脱敏={redacted}",
                        parse_tag(provider),
                        provider_label(provider),
                    ),
                };
            }
        }
    }

    // 3) 通用需求：规范句必须通过原句数字核对与证据校验，再交给现有规则解析器。
    if ex.intent == "general" && !ex.normalized_text.is_empty() {
        if ex.normalized_text.chars().count() > 2000 {
            return ExternalOutcome::Fallback {
                line: line_for(provider_label(provider), version, "回退", "normalized_too_long"),
            };
        }
        if kept_evidence.is_empty() {
            return ExternalOutcome::Fallback {
                line: line_for(provider_label(provider), version, "回退", "evidence_not_grounded"),
            };
        }
        let bad = ungrounded_numbers(sanitized, &ex.normalized_text);
        if !bad.is_empty() {
            return ExternalOutcome::Fallback {
                line: line_for(provider_label(provider), version, "回退", "ungrounded_number"),
            };
        }
        let normalized_for_rule = ex.normalized_text.replace('\n', "；");
        let parsed = crate::text_request::parse_rule(&normalized_for_rule, cap);
        match parsed.kind {
            crate::text_request::ParsedKind::Success => {
                let mut demand = parsed.obj.expect("success parsed must carry obj");
                let unattached = unattached_device_segments(&ex.normalized_text, &demand);
                demand["title"] = json!(original.trim());
                if !unattached.is_empty() {
                    demand["unattached_text"] = json!(unattached);
                }
                demand["external_agent"] = json!({
                    "provider": provider,
                    "cli_version": version,
                    "model_intent": ex.intent,
                    "normalized_text": ex.normalized_text,
                    "evidence": kept_evidence,
                    "missing": ex.missing,
                    "model_rejected": rejected,
                    "redacted": redacted,
                    "rule_result": "external_rule_reparse_ok",
                    "fallback_reason": Value::Null,
                    "unattached_text": unattached,
                });
                let human = format!(
                    "{}{}\n\n{}",
                    human_title(provider),
                    ex.normalized_text,
                    parsed.human.trim_end()
                );
                return ExternalOutcome::Parsed {
                    human,
                    demand,
                    profile: parsed.profile,
                    line: format!(
                        "{}结果=已采用 provider={} {vk}={version} rule_result=external_rule_reparse_ok 原句核对=通过 脱敏={redacted}",
                        parse_tag(provider),
                        provider_label(provider),
                    ),
                };
            }
            crate::text_request::ParsedKind::Refused(reason) => {
                if !ex.missing.is_empty() {
                    let missing_text = ex.missing.join("；");
                    let human = format!(
                        "【需要补充】{} 识别到需求，但还缺：{missing_text}\n请补充后再解析，或到「完善需求」里填写。\n",
                        parser_name(provider),
                    );
                    return ExternalOutcome::Clarify {
                        human,
                        line: format!(
                            "{}结果=追问 provider={} {vk}={version} fallback_reason=missing_fields 缺失={missing_text} 脱敏={redacted}",
                            parse_tag(provider),
                            provider_label(provider),
                        ),
                        error: reason,
                    };
                }
                return ExternalOutcome::Fallback {
                    line: line_for(provider_label(provider), version, "回退", "rule_reparse_failed"),
                };
            }
        }
    }

    if ex.intent == "unclear" && !ex.missing.is_empty() {
        let missing_text = ex.missing.join("；");
        return ExternalOutcome::Clarify {
            human: format!(
                "【需要补充】{} 暂时不能确定要配什么，缺少：{missing_text}\n请把需求说得更具体些，或到「完善需求」里填写。\n",
                parser_name(provider),
            ),
            line: format!(
                "{}结果=追问 provider={} {vk}={version} fallback_reason=missing_fields 缺失={missing_text} 脱敏={redacted}",
                parse_tag(provider),
                provider_label(provider),
            ),
            error: "missing_fields".into(),
        };
    }

    ExternalOutcome::Fallback {
        line: line_for(provider_label(provider), version, "回退", "not_a_demand"),
    }
}

/// 运行外部 CLI 抽取并做本地校验。`force` 只决定调用方是否在规则成功时也调用；
/// 无论是否 force，都必须 enabled + consent 才会出机。
pub fn try_external(
    text: &str,
    cap: &nlq::PortCapacity,
    config: &ExternalCliConfig,
    force: bool,
) -> Option<ExternalOutcome> {
    if !config.active() {
        return None;
    }
    let provider = config.provider.as_str();
    let bin = match provider {
        PROVIDER_DOUBAO => doubao_bin(),
        PROVIDER_WORKBUDDY => workbuddy_bin(),
        _ => None,
    };
    let Some(bin) = bin else {
        return Some(ExternalOutcome::Fallback {
            line: line_for(provider_label(provider), "", "回退", "cli_not_installed"),
        });
    };
    let version = version_of(&bin);
    if provider == PROVIDER_DOUBAO && !doubao_logged_in(&bin) {
        return Some(ExternalOutcome::Fallback {
            line: line_for(provider_label(provider), &version, "回退", "not_logged_in"),
        });
    }
    // WorkBuddy 没有独立 auth status：抽取前先用最小 ping 探测，未登录不发起抽取请求。
    if provider == PROVIDER_WORKBUDDY {
        match workbuddy_logged_in(&bin, PROBE_TIMEOUT) {
            Ok(true) => {}
            Ok(false) => {
                return Some(ExternalOutcome::Fallback {
                    line: line_for(provider_label(provider), &version, "回退", "not_logged_in"),
                });
            }
            Err(reason) => {
                return Some(ExternalOutcome::Fallback {
                    line: line_for(provider_label(provider), &version, "回退", reason),
                });
            }
        }
    }
    let _ = force;
    let (sanitized, redacted) = sanitize_for_external(text);
    if sanitized.trim().is_empty() {
        return Some(ExternalOutcome::Fallback {
            line: line_for(provider_label(provider), &version, "回退", "empty_after_sanitize"),
        });
    }
    let prompt = build_prompt(&sanitized);
    let stdout = match extract_model_text_via_bin(provider, &bin, &prompt) {
        Ok(s) => s,
        Err(reason) => {
            return Some(ExternalOutcome::Fallback {
                line: line_for(provider_label(provider), &version, "回退", reason),
            });
        }
    };
    let ex = match parse_outer_output(&stdout) {
        Ok(ex) => ex,
        Err(reason) => {
            return Some(ExternalOutcome::Fallback {
                line: line_for(provider_label(provider), &version, "回退", reason),
            });
        }
    };
    Some(build_outcome(text, &sanitized, redacted, provider, &version, &ex, cap))
}

/// 测试 / 调试：显式指定 binary 与 provider，跳过全局配置和登录预检。
pub fn try_external_with_binary(
    text: &str,
    cap: &nlq::PortCapacity,
    provider: &str,
    bin: &Path,
) -> ExternalOutcome {
    let (sanitized, redacted) = sanitize_for_external(text);
    let version = version_of(bin);
    let prompt = build_prompt(&sanitized);
    let stdout = match extract_model_text_via_bin(provider, bin, &prompt) {
        Ok(s) => s,
        Err(reason) => {
            return ExternalOutcome::Fallback {
                line: line_for(provider_label(provider), &version, "回退", reason),
            };
        }
    };
    match parse_outer_output(&stdout) {
        Ok(ex) => build_outcome(text, &sanitized, redacted, provider, &version, &ex, cap),
        Err(reason) => ExternalOutcome::Fallback {
            line: line_for(provider_label(provider), &version, "回退", reason),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_removes_phone_email_id_and_money_but_keeps_device_numbers() {
        let (s, changed) = sanitize_for_external(
            "联系人13812345678 邮箱a.b@example.com 身份证440301199001011234 预算¥12000 两千元 2台24口交换机",
        );
        assert!(changed);
        assert!(!s.contains("13812345678"));
        assert!(!s.contains("a.b@example.com"));
        assert!(!s.contains("440301199001011234"));
        assert!(!s.contains("12000"));
        assert!(!s.contains("两千"));
        assert!(s.contains("2台24口交换机"));
    }

    #[test]
    fn sanitize_covers_review_p0_examples_without_touching_device_numbers() {
        let input = "预算两千元 预算1.2万元 预算12000 元 电话138-1234-5678 电话138 1234 5678 身份证44030119900101123X 2台24口交换机";
        let (s, changed) = sanitize_for_external(input);
        assert!(changed);
        for bad in ["两千", "万元", "12000", "138", "440301", "X"] {
            assert!(!s.contains(bad), "残留 {bad}: {s}");
        }
        assert!(s.contains("2台24口交换机"), "{s}");
        assert!(s.contains("[金额]") && s.contains("[电话]") && s.contains("[证件]"), "{s}");
        // 显式标签的客户名称/联系人值被遮蔽
        let (named, _) = sanitize_for_external("客户名称：深圳某科技有限公司 联系人：张三 2台交换机");
        assert!(!named.contains("深圳某科技有限公司"));
        assert!(!named.contains("张三"));
        assert!(named.contains("2台交换机"));
    }

    #[test]
    fn sanitize_covers_second_review_n1_boundaries_without_eating_device_facts() {
        let input = "电话+8613812345678 客户：腾讯科技（深圳）有限公司，要2台交换机 客户名称：腾讯科技（深圳）有限公司 公司名称：腾讯科技 深圳 有限公司 预算十万 预算两万 带机量10万 10万台 1000万像素 2台24口交换机";
        let (s, changed) = sanitize_for_external(input);
        assert!(changed);
        for bad in ["+8613812345678", "腾讯科技", "（深圳）有限公司", "深圳 有限公司", "预算十万", "预算两万"] {
            assert!(!s.contains(bad), "N1 残留 {bad}: {s}");
        }
        for keep in ["带机量10万", "10万台", "1000万像素", "2台24口交换机"] {
            assert!(s.contains(keep), "N1 误吞 {keep}: {s}");
        }
        assert!(s.contains("[电话]") && s.contains("[客户]") && s.contains("[金额]"), "{s}");
    }

    #[test]
    fn ungrounded_terms_accepts_grounded_review_aliases() {
        assert!(ungrounded_terms("要2台24口千兆交换机", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_terms("要2台24个千兆口交换机", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_terms("要2台GE口交换机", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_terms("要1台AC", "1台AC控制器").is_empty());
        assert!(ungrounded_terms("深圳和北京两个办公点要组网，摄像头20路要回总部上墙", "两个地点异地组网（SD-WAN），20路摄像头回传总部上墙").is_empty());
    }

    #[test]
    fn ungrounded_number_bindings_rejects_role_swap_and_accepts_normalized_units() {
        assert!(ungrounded_number_bindings("要2台24口交换机", "2台接入交换机，24个千兆电口").is_empty());
        assert!(!ungrounded_number_bindings("要2台24口交换机", "24台2口交换机").is_empty());
        assert!(!ungrounded_number_bindings("7家连锁门店，每店6路摄像头", "6家连锁门店，每店7路摄像头").is_empty());
    }

    #[test]
    fn ungrounded_terms_rejects_new_capability_words_but_accepts_grounded_ones() {
        assert!(ungrounded_terms("要两台24口交换机", "2台接入交换机，24个千兆电口，需PoE").contains(&"千兆".to_string()));
        assert!(ungrounded_terms("要两台24口交换机", "2台接入交换机，24个千兆电口，需PoE").contains(&"PoE".to_string()));
        assert!(ungrounded_terms("要两台24口千兆网口网管PoE交换机", "2台接入交换机，24个千兆电口，网管，需PoE").is_empty());
    }

    #[test]
    fn build_outcome_rejects_non_numeric_hallucination() {
        let original = "要两台24口交换机";
        let ex = ExternalExtraction {
            intent: "general".into(),
            normalized_text: "2台接入交换机，24个千兆电口，需PoE".into(),
            evidence: vec!["两台24口交换机".into()],
            missing: vec![],
        };
        let out = build_outcome(original, original, false, PROVIDER_DOUBAO, "test", &ex, &nlq::PortCapacity::default());
        match out {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term"), "{line}"),
            _ => panic!("应回退"),
        }
    }

    #[test]
    fn build_outcome_multi_site_rejects_unjustified_or_fabricated_evidence_and_numbers() {
        let original = "7家连锁门店，每店6路摄像头需要传回总部上墙";
        let cap = nlq::PortCapacity::default();
        let bad_ev = ExternalExtraction {
            intent: "multi_site_cctv".into(),
            normalized_text: "7家连锁门店，每店6路摄像头回传总部上墙".into(),
            evidence: vec!["完全编造的句子".into()],
            missing: vec![],
        };
        match build_outcome(original, original, false, PROVIDER_DOUBAO, "test", &bad_ev, &cap) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("evidence_not_grounded"), "{line}"),
            _ => panic!("伪造 evidence 必须回退"),
        }
        let empty_ev = ExternalExtraction {
            intent: "other".into(),
            normalized_text: String::new(),
            evidence: vec![],
            missing: vec![],
        };
        match build_outcome(original, original, false, PROVIDER_DOUBAO, "test", &empty_ev, &cap) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("evidence_not_grounded"), "{line}"),
            _ => panic!("空 evidence 必须回退"),
        }
        let bad_numbers = ExternalExtraction {
            intent: "multi_site_cctv".into(),
            normalized_text: "70家门店，每店60路摄像头".into(),
            evidence: vec!["7家连锁门店".into()],
            missing: vec![],
        };
        match build_outcome(original, original, false, PROVIDER_DOUBAO, "test", &bad_numbers, &cap) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_number"), "{line}"),
            _ => panic!("编造数量必须回退"),
        }
    }

    #[test]
    fn grounded_numbers_accept_arabic_and_chinese_numeral_quantities() {
        assert!(ungrounded_numbers("两台24口交换机，共3台", "2台24口交换机，共3台").is_empty());
        assert!(ungrounded_numbers("两栋7层每层6间", "2栋7层每层6间").is_empty());
        assert!(!ungrounded_numbers("两台交换机", "3台交换机").is_empty());
        assert!(!ungrounded_numbers("两台交换机", "2台24口交换机").is_empty());
        assert!(!ungrounded_numbers("一起组网，两台交换机", "1台交换机").is_empty(), "一起 的一 不应被当数量");
    }

    #[test]
    fn parses_doubao_and_workbuddy_outer_shapes() {
        let inner = r#"{"intent":"general","normalized_text":"2台接入交换机","evidence":["两台交换机"],"missing":[]}"#;
        let doubao = json!({"result":{"type":"text","content":inner}}).to_string();
        assert_eq!(parse_outer_output(&doubao).unwrap().normalized_text, "2台接入交换机");
        let inner_escaped = inner.replace('"', "\\\"");
        let wb = format!(r#"[{{"type":"result","result":"{inner_escaped}"}}]"#);
        assert_eq!(parse_outer_output(&wb).unwrap().intent, "general");
    }

    #[test]
    fn fake_cli_end_to_end_general_and_multi_site() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ictwb-fake-ext-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("fake.sh");
        let body = r#"#!/bin/sh
printf '%s\n' '{"type":"result","result":{"type":"text","content":"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口，网管，需PoE\",\"evidence\":[\"两台能插24个电口的网管交换机\",\"带PoE\"],\"missing\":[]}"}}'
"#;
        std::fs::write(&script, body).unwrap();
        let mut perms = std::fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).unwrap();
        let cap = nlq::PortCapacity::default();
        let out = try_external_with_binary("要两台能插24个千兆电口的网管交换机，带PoE", &cap, PROVIDER_DOUBAO, &script);
        match out {
            ExternalOutcome::Parsed { demand, line, .. } => {
                assert!(line.contains("external_rule_reparse_ok"), "{line}");
                assert!(demand.get("lines").and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
            }
            _ => panic!("应解析成功"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_covers_third_review_p0b_amounts_and_labels() {
        for raw in [
            "报价10万，要2台交换机",
            "报价十万，要2台交换机",
            "报价：10万，要2台交换机",
            "报价：十万，要2台交换机",
            "报价 10 万，要2台交换机",
            "总价50万，要2台交换机",
            "价格十万，要2台交换机",
            "合同金额10万，要2台交换机",
            "预算：十万，要2台交换机",
            "预算：10万，要2台交换机",
            "预算为10万，要2台交换机",
            "预算金额10万，要2台交换机",
            "预算:10万，要2台交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "P0-B 未脱敏：{raw} -> {out}");
            for bad in ["10万", "十万", "50万"] {
                assert!(!out.contains(bad), "P0-B 残留 {bad}：{raw} -> {out}");
            }
            assert!(out.contains("2台交换机"), "P0-B 需求丢失：{raw} -> {out}");
        }
        for raw in ["甲方：腾讯科技有限公司，要2台交换机", "采购方：腾讯科技有限公司，要2台交换机", "用户单位：腾讯科技有限公司，要2台交换机"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && !out.contains("腾讯") && out.contains("2台交换机"), "P0-B 标签客户名未遮：{raw} -> {out}");
        }
        let (company, _) = sanitize_for_external("公司名称：腾讯科技 深圳 有限公司，要2台交换机");
        assert!(!company.contains("腾讯") && !company.contains("有限公司") && company.contains("2台交换机"), "{company}");
        let keep = "带机量10万 10万台 1000万像素 2台24口交换机";
        let (kept, _) = sanitize_for_external(keep);
        assert_eq!(kept, keep);
    }

    #[test]
    fn sanitize_does_not_eat_demand_after_customer_label() {
        for raw in [
            "客户 要2台交换机，预算两千元",
            "客户 需要2台交换机",
            "客户：要2台交换机",
            "客户：需要2台交换机",
            "联系人：要2台交换机",
        ] {
            let (out, _) = sanitize_for_external(raw);
            assert!(out.contains("2台交换机"), "P1-E 需求被吞：{raw} -> {out}");
        }
        let (spaced, _) = sanitize_for_external("客户 要 2 台交换机");
        assert!(spaced.contains("2 台交换机"), "P1-E 空格需求被吞：{spaced}");
        let (masked, changed) = sanitize_for_external("客户：腾讯科技（深圳）有限公司");
        assert!(changed && masked.contains("[客户]") && !masked.contains("腾讯"), "{masked}");
    }

    #[test]
    fn terms_do_not_misflag_wifi_ac_or_generic_networking() {
        assert!(ungrounded_terms("要4台无线AP，WiFi5", "4台无线AP，支持WiFi AC").is_empty());
        assert!(!ungrounded_terms("要2台出口网关，公司组网用", "2台出口网关，需SD-WAN").is_empty());
        assert!(ungrounded_terms("要1台AC", "1台AC控制器").is_empty());
        assert!(ungrounded_terms("要2台24口千兆交换机", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_terms("深圳和北京两个办公点要组网，摄像头20路要回总部上墙", "两个地点异地组网（SD-WAN），20路摄像头回传总部上墙").is_empty());
    }

    #[test]
    fn number_bindings_accept_ge_as_count_but_reject_role_swap() {
        assert!(ungrounded_number_bindings("要2个千兆交换机，24口", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_number_bindings("要3个千兆AP", "3台无线AP").is_empty());
        assert!(!ungrounded_number_bindings("要2台24口交换机", "24台2口交换机").is_empty());
        assert!(!ungrounded_number_bindings("7家连锁门店，每店6路摄像头", "6家连锁门店，每店7路摄像头").is_empty());
    }


    #[test]
    fn sanitize_covers_fourth_review_m7_to_m9() {
        // M7：数字/中文数字/动词前缀公司名必须遮，prompt 不含公司名；客户：2台交换机 保留需求
        for (raw, needle) in [
            ("客户：一汽大众汽车有限公司，要2台交换机", "一汽"),
            ("甲方：三一重工股份有限公司，要2台交换机", "三一"),
            ("客户：360科技有限公司，要2台交换机", "360"),
            ("公司名称：58同城信息技术有限公司，要2台交换机", "58"),
            ("采购方：万达集团有限公司，要2台交换机", "万达"),
            ("用户单位：百果园集团有限公司，要2台交换机", "百果园"),
            ("客户：四方科技股份有限公司，要2台交换机", "四方"),
            ("客户：用友网络科技股份有限公司，要2台交换机", "用友"),
            ("客户：建设银行，要2台交换机", "建设银行"),
            ("客户：有友食品股份有限公司，要2台交换机", "有友"),
            ("客户：共进电子股份有限公司，要2台交换机", "共进"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M7 未脱敏：{raw} -> {out}");
            assert!(!out.contains(needle), "M7 残留 {needle}：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(!prompt.contains(needle), "M7 prompt 残留 {needle}：{raw} -> {out}");
            assert!(prompt.contains("2台交换机"), "M7 prompt 需求丢失：{raw} -> {out}");
        }
        let (keep_demand, _) = sanitize_for_external("客户：2台交换机");
        assert!(keep_demand.contains("2台交换机"), "M7 客户：2台交换机 需求丢失：{keep_demand}");
        let (keep_yao, _) = sanitize_for_external("客户：要2台交换机");
        assert!(keep_yao.contains("2台交换机"), "M7 客户：要2台交换机 需求丢失：{keep_yao}");

        // M9：无标点公司/姓名/帮忙/我们公司后保留需求；括号公司名仍全遮
        for raw in [
            "客户：腾讯科技有限公司要2台交换机",
            "客户：腾讯科技有限公司需要2台交换机",
            "甲方：腾讯科技有限公司要2台交换机",
            "客户：张三要2台交换机",
            "联系人：张三要2台交换机",
            "客户：帮忙配2台交换机",
            "客户 帮我们配2台交换机",
            "客户 我们公司要2台交换机",
            "公司名称：腾讯科技 深圳 有限公司要2台交换机",
        ] {
            let (out, _) = sanitize_for_external(raw);
            assert!(out.contains("2台交换机"), "M9 需求被吞：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(prompt.contains("2台交换机"), "M9 prompt 需求丢失：{raw} -> {out}");
        }
        let (full_mask, changed) = sanitize_for_external("客户：腾讯科技（深圳）有限公司，要2台交换机");
        assert!(changed && full_mask.contains("[客户]") && !full_mask.contains("腾讯") && full_mask.contains("2台交换机"), "M9 括号公司名：{full_mask}");
        let (name_mask, changed_name) = sanitize_for_external("客户：张三要2台交换机");
        assert!(changed_name && !name_mask.contains("张三") && name_mask.contains("[客户]") && name_mask.contains("2台交换机"), "M9 张三：{name_mask}");
    }

    #[test]
    fn sanitize_covers_fourth_review_m8_amount_modifiers() {
        for raw in [
            "预算约10万，要2台交换机",
            "报价约10万，要2台交换机",
            "报价不超过10万，要2台交换机",
            "预算大概十万，要2台交换机",
            "预算为人民币10万，要2台交换机",
            "总预算约10万，要2台交换机",
            "合同价10万，要2台交换机",
            "预算：约十万，要2台交换机",
            "项目预算约10万，要2台交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M8 未脱敏：{raw} -> {out}");
            for bad in ["10万", "十万", "50万"] {
                assert!(!out.contains(bad), "M8 残留 {bad}：{raw} -> {out}");
            }
            let prompt = build_prompt(&out);
            assert!(!prompt.contains("10万") && !prompt.contains("十万"), "M8 prompt 残留金额：{raw} -> {out}");
            assert!(prompt.contains("2台交换机"), "M8 prompt 需求丢失：{raw} -> {out}");
        }
    }

    #[test]
    fn terms_cover_fourth_review_m10_and_m11() {
        // M10：AC 在前带数量/冒号/共/中文数量均视为设备语境；WiFi AC 不误报
        for raw in ["要AC 2台", "AC：2台", "AC共2台", "要AC一台", "要AC 1台", "要1台AC"] {
            assert!(ungrounded_terms(raw, "2台AC控制器").is_empty(), "M10 AC 误回退：{raw}");
        }
        assert!(ungrounded_terms("要4台无线AP，WiFi5", "4台无线AP，支持WiFi AC").is_empty());
        // SD-WAN：总部/分公司单点不得背书；无“总部”的跨城必须放行
        for raw in ["总部要2台出口网关，公司组网用", "分公司要2台出口网关，公司组网用", "要2台出口网关，公司组网用"] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M10 单点 SD-WAN 应回退：{raw} -> {u:?}");
        }
        assert!(ungrounded_terms("深圳和北京两个办公区要组网，摄像头20路要回传", "两个地点异地组网（SD-WAN），20路摄像头回传总部上墙").is_empty(), "M10 跨城无序章 SD-WAN 被拒");
        // M11：个千兆口交换机按台；24个千兆电口仍按端口；旧角色互换仍拒
        assert!(ungrounded_number_bindings("要2个千兆口交换机，24口", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_number_bindings("要2个千兆口交换机", "2台接入交换机").is_empty());
        assert!(ungrounded_number_bindings("要2台24个千兆电口交换机", "2台接入交换机，24个千兆电口").is_empty());
        assert!(!ungrounded_number_bindings("要2台24口交换机", "24台2口交换机").is_empty());
        assert!(!ungrounded_number_bindings("7家连锁门店，每店6路摄像头", "6家连锁门店，每店7路摄像头").is_empty());
        // M11：乙方/建设单位标签脱敏
        for raw in ["乙方：腾讯科技有限公司，要2台交换机", "建设单位：腾讯科技有限公司，要2台交换机"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && !out.contains("腾讯") && out.contains("2台交换机"), "M11 标签未脱敏：{raw} -> {out}");
        }
    }


    #[test]
    fn sanitize_covers_fifth_review_m12_customer_and_m13_amount() {
        // M12：标签值以数字+量词或 我们/我司/打算/计划/采购 开头时仍要遮公司名
        for (raw, needle) in [
            ("客户：三只松鼠股份有限公司，要2台交换机", "三只松鼠"),
            ("客户：三只松鼠，预算约10万，要2台交换机", "三只松鼠"),
            ("客户：360路桥有限公司，要2台交换机", "360路桥"),
            ("客户：我们公司是腾讯科技有限公司，要2台交换机", "腾讯科技"),
            ("客户：我司是腾讯科技有限公司，要2台交换机", "腾讯科技"),
            ("客户：我们公司叫一汽大众汽车有限公司，要2台交换机", "一汽大众"),
            ("客户：打算采购腾讯科技有限公司的设备，要2台交换机", "腾讯科技"),
            ("客户：计划上腾讯科技有限公司的交换机2台", "腾讯科技"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M12 未脱敏：{raw} -> {out}");
            assert!(!out.contains(needle), "M12 残留 {needle}：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(!prompt.contains(needle), "M12 prompt 残留 {needle}：{raw} -> {out}");
        }
        for raw in ["客户：2台交换机", "客户：要2台交换机"] {
            let (out, _) = sanitize_for_external(raw);
            assert!(out.contains("2台交换机"), "M12 误吞需求：{raw} -> {out}");
        }

        // M13：报价/预算句式与 1万5 尾巴、人民币金额
        for raw in [
            "报价不高于10万，要2台交换机",
            "报价在10万左右，要2台交换机",
            "预算控制在10万，要2台交换机",
            "报价在十万以内，要2台交换机",
            "预算最多10万，要2台交换机",
            "报价封顶10万，要2台交换机",
            "人民币10万，要2台交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M13 未脱敏：{raw} -> {out}");
            assert!(!out.contains("10万") && !out.contains("十万"), "M13 残留金额：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(!prompt.contains("10万") && !prompt.contains("十万"), "M13 prompt 残留金额：{raw} -> {out}");
            assert!(prompt.contains("2台交换机"), "M13 prompt 需求丢失：{raw} -> {out}");
        }
        for raw in ["预算1万5", "预算1万5千"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M13 未脱敏：{raw} -> {out}");
            let tail: String = out.chars().rev().take(1).collect();
            assert!(!out.ends_with('5') && !out.contains("5千"), "M13 尾巴残留：{raw} -> {out}");
            let _ = tail;
        }
        let keep = "带机量10万 10万台 1000万像素 2台24口交换机";
        let (kept, _) = sanitize_for_external(keep);
        assert_eq!(kept, keep);
    }

    #[test]
    fn terms_and_bindings_cover_fifth_review_m14_m15() {
        // M14：跨城地点对/城市/多地点放行；单点总部/分司/泛组网仍拒；AC要2台放行
        for raw in [
            "深圳和北京要组网，摄像头20路要回总部上墙",
            "北京和上海要组网，摄像头20路要回总部上墙",
            "两个城市要组网，摄像头20路要回总部上墙",
            "多地点要组网，摄像头20路要回总部上墙",
        ] {
            assert!(ungrounded_terms(raw, "异地组网（SD-WAN），20路摄像头回传总部上墙").is_empty(), "M14 跨城被误拒：{raw}");
        }
        for raw in ["总部要2台出口网关，公司组网用", "分公司要2台出口网关，公司组网用", "要2台出口网关，公司组网用"] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M14 单点仍放行：{raw} -> {u:?}");
        }
        assert!(ungrounded_terms("AC要2台", "2台AC控制器").is_empty(), "M14 AC要2台 被误拒");
        assert!(ungrounded_terms("要AC 2台", "2台AC控制器").is_empty());
        assert!(ungrounded_terms("要4台无线AP，WiFi5", "4台无线AP，支持WiFi AC").is_empty());

        // M15：GE口/千兆电口/SFP口 + 交换机按台；纯端口仍按端口
        assert!(ungrounded_number_bindings("要2个GE口交换机，24口", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_number_bindings("要2个千兆电口交换机，24口", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_number_bindings("要2个SFP口交换机，24口", "2台接入交换机，24个千兆电口").is_empty());
        assert!(ungrounded_number_bindings("要2个千兆口", "2个千兆电口").is_empty());
        assert!(ungrounded_number_bindings("要2个GE口", "2个千兆电口").is_empty());
        assert!(!ungrounded_number_bindings("要2台24口交换机", "24台2口交换机").is_empty());
        assert!(!ungrounded_number_bindings("7家连锁门店，每店6路摄像头", "6家连锁门店，每店7路摄像头").is_empty());
    }


    #[test]
    fn sanitize_covers_sixth_review_m16_m19() {
        // M16 多段公司名/分支/多公司连续脱敏
        for (raw, needles) in [
            ("客户：中国移动通信集团广东有限公司，要2台交换机", vec!["中国移动", "广东有限公司"]),
            ("客户：中国移动通信集团广东有限公司要2台交换机", vec!["中国移动", "广东有限公司"]),
            ("客户：腾讯科技（深圳）有限公司东莞分公司，要2台交换机", vec!["腾讯科技", "东莞分公司"]),
            ("客户：腾讯科技有限公司（深圳）有限公司，要2台交换机", vec!["腾讯科技", "（深圳）有限公司"]),
            ("客户：中国银行股份有限公司广东省分行，要2台交换机", vec!["中国银行", "广东省分行"]),
            ("客户：中国电信集团有限公司广东分公司，要2台交换机", vec!["中国电信", "广东分公司"]),
            ("客户：腾讯科技有限公司与华为技术有限公司合作，要2台交换机", vec!["腾讯科技", "华为技术"]),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M16 未脱敏：{raw} -> {out}");
            for n in &needles {
                assert!(!out.contains(n), "M16 残留 {n}：{raw} -> {out}");
            }
            assert!(out.contains("2台交换机"), "M16 吞需求：{raw} -> {out}");
            let prompt = build_prompt(&out);
            for n in &needles {
                assert!(!prompt.contains(n), "M16 prompt 残留 {n}：{raw} -> {out}");
            }
            assert!(prompt.contains("2台交换机"), "M16 prompt 吞需求：{raw} -> {out}");
        }
        // M19 需求中的厂商名保留台数
        for (raw, tail) in [
            ("客户：要2台腾讯科技有限公司的交换机", "要2台"),
            ("客户：需要2台华为技术有限公司的交换机", "需要2台"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M19 未脱敏：{raw} -> {out}");
            assert!(out.contains(tail), "M19 丢台数：{raw} -> {out}");
            assert!(!out.contains("腾讯科技") && !out.contains("华为技术"), "M19 残留厂商：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(prompt.contains(tail) && prompt.contains("交换机"), "M19 prompt 需求缺失：{raw} -> {out}");
        }
        // M19 跨分句金额与设备事实
        for raw in [
            "预算不清楚，大概10万，要2台交换机",
            "预算还没定，约10万",
            "报价还没出，大概10万",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M19 金额未脱敏：{raw} -> {out}");
            assert!(!out.contains("10万"), "M19 金额残留：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(!prompt.contains("10万"), "M19 prompt 金额残留：{raw} -> {out}");
            if raw.contains("2台交换机") {
                assert!(prompt.contains("2台交换机"), "M19 prompt 丢需求：{raw} -> {out}");
            }
        }
        let (keep, _) = sanitize_for_external("预算1000万像素摄像头2台");
        assert!(keep.contains("1000万像素") && keep.contains("2台"), "M19 设备事实过遮：{keep}");
    }

    #[test]
    fn sanitize_covers_seventh_review_m21_m23() {
        // M21 需求前缀 + 数字/中文数字公司名：只跳数量+量词，公司名前缀不得残留。
        for (raw, needles, tail) in [
            ("客户：要2台360科技有限公司的交换机", vec!["360"], "要2台"),
            ("客户：需要2台360科技有限公司的交换机", vec!["360"], "需要2台"),
            ("客户：要2台58同城信息技术有限公司的交换机", vec!["58"], "要2台"),
            ("客户：要2台三一重工股份有限公司的交换机", vec!["三一"], "要2台"),
            ("客户：帮我们配2台三一重工股份有限公司的交换机", vec!["三一"], "2台"),
            ("客户：请帮配2台360科技有限公司的交换机", vec!["360"], "2台"),
            ("客户：要2台一汽大众汽车有限公司的交换机", vec!["一汽"], "要2台"),
            ("客户：要2台万达集团有限公司的交换机", vec!["万达"], "要2台"),
            ("客户：要2台百果园集团有限公司的交换机", vec!["百果园"], "要2台"),
            ("客户：要2台四方科技股份有限公司的交换机", vec!["四方"], "要2台"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M21 未脱敏：{raw} -> {out}");
            for n in &needles {
                assert!(!out.contains(n), "M21 残留 {n}：{raw} -> {out}");
            }
            assert!(out.contains(tail) && out.contains("交换机"), "M21 吞需求：{raw} -> {out}");
            let prompt = build_prompt(&out);
            for n in &needles {
                assert!(!prompt.contains(n), "M21 prompt 残留 {n}：{raw} -> {out}");
            }
            assert!(prompt.contains(tail) && prompt.contains("交换机"), "M21 prompt 吞需求：{raw} -> {out}");
        }
        // M22 逗号公司列表与 想买/打算买/我想买/准备采购。
        for raw in [
            "客户：腾讯科技有限公司，华为技术有限公司，要2台交换机",
            "客户：腾讯科技有限公司，华为技术有限公司",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M22 未脱敏：{raw} -> {out}");
            for n in ["腾讯科技", "华为技术", "有限公司"] {
                assert!(!out.contains(n), "M22 残留 {n}：{raw} -> {out}");
            }
            let prompt = build_prompt(&out);
            for n in ["腾讯科技", "华为技术", "有限公司"] {
                assert!(!prompt.contains(n), "M22 prompt 残留 {n}：{raw} -> {out}");
            }
            if raw.contains("2台交换机") {
                assert!(out.contains("2台交换机") && prompt.contains("2台交换机"), "M22 吞需求：{raw} -> {out}");
            }
        }
        for raw in [
            "客户：想买2台腾讯科技有限公司的交换机",
            "客户：打算买2台腾讯科技有限公司的交换机",
            "客户：我想买2台腾讯科技有限公司的交换机",
            "客户：准备采购2台腾讯科技有限公司的交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M22 未脱敏：{raw} -> {out}");
            assert!(out.contains("2台") && out.contains("交换机"), "M22 吞台数：{raw} -> {out}");
            assert!(!out.contains("腾讯科技"), "M22 残留厂商：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(prompt.contains("2台") && prompt.contains("交换机"), "M22 prompt 丢需求：{raw} -> {out}");
            assert!(!prompt.contains("腾讯科技"), "M22 prompt 残留厂商：{raw} -> {out}");
        }
        for raw in ["客户：2台交换机", "客户：要2台交换机", "客户：需要2台交换机", "客户：帮忙配2台交换机"] {
            let (out, _) = sanitize_for_external(raw);
            assert!(out.contains("2台交换机"), "M22 误吞需求：{raw} -> {out}");
        }
        // M23 跨分句直接金额（含后置左右、中文数字）与设备事实保护。
        for raw in [
            "预算还没定，10万，要2台交换机",
            "预算不清楚，10万，要2台交换机",
            "报价还没出，10万，要2台交换机",
            "预算还没定，10万左右，要2台交换机",
            "预算还没定，十万，要2台交换机",
            "预算还没定，10万",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M23 金额未脱敏：{raw} -> {out}");
            assert!(!out.contains("10万") && !out.contains("十万"), "M23 金额残留：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(!prompt.contains("10万") && !prompt.contains("十万"), "M23 prompt 金额残留：{raw} -> {out}");
            if raw.contains("2台交换机") {
                assert!(prompt.contains("2台交换机"), "M23 prompt 丢需求：{raw} -> {out}");
            }
        }
        for raw in ["预算1000万像素摄像头2台", "预算带机量10万", "预算带机量10万台", "10万像素摄像头2台"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(!changed, "M23 设备事实被过遮：{raw} -> {out}");
        }
    }

    #[test]
    fn sanitize_covers_eighth_review_m25_m28() {
        // M25 金额修饰词、区间上限、多逗号插入语；中文设备事实不得过遮。
        for raw in [
            "预算还没定，说是10万",
            "预算还没定，好像10万",
            "预算还没定，预计10万",
            "预算还没定，暂定10万",
            "预算还没定，10万到20万",
            "预算还没定，10万-20万",
            "预算还没定，十万到二十万",
            "预算还没定，10到20万",
            "预算还没定，跟去年一样，10万",
            "预算还没定，10万到20万，要2台交换机",
            "预算还没定，说是10万，要2台交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M25 金额未脱敏：{raw} -> {out}");
            for bad in ["10万", "20万", "十万", "二十万"] {
                assert!(!out.contains(bad), "M25 金额残留 {bad}：{raw} -> {out}");
            }
            let prompt = build_prompt(&out);
            for bad in ["10万", "20万", "十万", "二十万"] {
                assert!(!prompt.contains(bad), "M25 prompt 金额残留 {bad}：{raw} -> {out}");
            }
            if raw.contains("2台交换机") {
                assert!(prompt.contains("2台交换机"), "M25 prompt 丢需求：{raw} -> {out}");
            }
        }
        for raw in ["预算还没定，十万台交换机", "两万台交换机", "十万像素摄像头2台", "十万个摄像头"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(!changed, "M25 中文设备事实被过遮：{raw} -> {out}");
            assert!(!out.contains("[金额]"), "M25 中文设备事实变[金额]：{raw} -> {out}");
            assert!(out.contains("十万台") || out.contains("两万台") || out.contains("十万像素") || out.contains("十万个"), "M25 中文设备事实丢失：{raw} -> {out}");
        }
        for raw in ["10万元", "10万块", "预算约10万", "预算先按10万", "预算暂按10万", "预算1000万像素摄像头2台", "预算带机量10万台", "10万台交换机", "10万像素摄像头", "10万个摄像头"] {
            let (out, changed) = sanitize_for_external(raw);
            if raw == "10万元" || raw == "10万块" || raw.starts_with("预算约") || raw.starts_with("预算先按") || raw.starts_with("预算暂按") {
                assert!(changed && !out.contains("10万"), "M25 旧金额回归：{raw} -> {out}");
            } else {
                assert!(!changed && !out.contains("[金额]"), "M25 旧设备事实回归：{raw} -> {out}");
            }
        }
        // M26 需求动词覆盖；无客户公司时不得伪装 [客户]。
        for (raw, needle) in [
            ("客户：采购2台腾讯科技有限公司的交换机", "腾讯科技"),
            ("客户：购买2台腾讯科技有限公司的交换机", "腾讯科技"),
            ("客户：配置2台腾讯科技有限公司的交换机", "腾讯科技"),
            ("客户：部署2台腾讯科技有限公司的交换机", "腾讯科技"),
            ("客户：帮我配2台腾讯科技有限公司的交换机", "腾讯科技"),
            ("客户：配2台腾讯科技有限公司的交换机", "腾讯科技"),
            ("客户：来2台腾讯科技有限公司的交换机", "腾讯科技"),
            ("客户：帮我配2台一汽大众汽车有限公司的交换机", "一汽"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M26 未脱敏：{raw} -> {out}");
            assert!(!out.contains(needle), "M26 残留 {needle}：{raw} -> {out}");
            assert!(out.contains("2台") && out.contains("交换机"), "M26 吞需求：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(prompt.contains("2台") && prompt.contains("交换机"), "M26 prompt 丢需求：{raw} -> {out}");
            assert!(!prompt.contains(needle), "M26 prompt 残留厂商：{raw} -> {out}");
        }
        for raw in [
            "客户：采购2台交换机",
            "客户：购买2台交换机",
            "客户：配置2台交换机",
            "客户：部署2台交换机",
            "客户：帮我配2台交换机",
            "客户：配2台交换机",
            "客户：来2台交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(!changed || !out.contains("[客户]"), "M26 无公司需求被假脱敏：{raw} -> {out}");
            assert!(!out.contains("[客户]"), "M26 误产 [客户]：{raw} -> {out}");
            assert!(out.contains("2台交换机"), "M26 无公司需求被吞：{raw} -> {out}");
        }
        // M28 逗号后补公司名不得吞掉需求设备。
        let (tail_company, changed) = sanitize_for_external("客户：要2台交换机，360科技有限公司");
        assert!(changed, "M28 未脱敏：{tail_company}");
        assert!(!tail_company.contains("360"), "M28 残留 360：{tail_company}");
        assert!(tail_company.contains("2台交换机"), "M28 吞交换机：{tail_company}");
        let prompt = build_prompt(&tail_company);
        assert!(!prompt.contains("360") && prompt.contains("2台交换机"), "M28 prompt 异常：{tail_company}");
        // 公司名前缀不得被弱动词误吞：要2台 + 上海/来伊份 仍按公司前缀整体遮。
        for (raw, needle) in [("客户：要2台上海科技有限公司的交换机", "上海"), ("客户：要2台来伊份股份有限公司的交换机", "来伊份")] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && !out.contains(needle) && out.contains("2台"), "M28 公司名前缀泄漏：{raw} -> {out}");
        }
    }

    #[test]
    fn sanitize_covers_ninth_review_m29_m30() {
        // M29 金额自然修饰/续报/多金额/X多；原 M23/M25 设备事实不过遮。
        for raw in [
            "预算还没定，但大概10万",
            "预算还没定，不过10万左右",
            "预算还没定，听说10万",
            "预算还没定，听说是10万",
            "预算还没定，额度大概10万",
            "预算还没定，最高不超过20万",
            "预算还没定，至多20万",
            "预算还没定，最高20万",
            "预算还没定，20多万",
            "预算还没定，大概20多万",
            "预算还没定，二十多万",
            "预算还没定，10万左右，封顶20万",
            "预算还没定，5万到10万，最高不超过20万",
            "预算还没定，去年是10万，今年20万",
            "预算还没定，去年10万，今年大概20万",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M29 金额未脱敏：{raw} -> {out}");
            let prompt = build_prompt(&out);
            for bad in ["10万", "20万", "十万", "二十万", "20多"] {
                assert!(!out.contains(bad), "M29 金额残留 {bad}：{raw} -> {out}");
                assert!(!prompt.contains(bad), "M29 prompt 金额残留 {bad}：{raw} -> {out}");
            }
        }
        for raw in [
            "预算还没定，十万台交换机",
            "两万台交换机",
            "十万像素摄像头2台",
            "十万个摄像头",
            "十万口交换机",
            "两万套设备",
            "二十万人",
            "预算还没定，十万张桌子",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(!changed, "M29 设备事实被过遮：{raw} -> {out}");
            assert!(!out.contains("[金额]"), "M29 设备事实变[金额]：{raw} -> {out}");
        }
        // M30 复合需求动词：有公司保留原动词+2台+交换机；无公司不得改写或伪造 [客户]。
        for (raw, needle, verb) in [
            ("客户：要买2台腾讯科技有限公司的交换机", "腾讯科技", "要买"),
            ("客户：要采购2台腾讯科技有限公司的交换机", "腾讯科技", "要采购"),
            ("客户：要配置2台腾讯科技有限公司的交换机", "腾讯科技", "要配置"),
            ("客户：打算上2台腾讯科技有限公司的交换机", "腾讯科技", "打算上"),
            ("客户：准备上2台腾讯科技有限公司的交换机", "腾讯科技", "准备上"),
            ("客户：准备装2台腾讯科技有限公司的交换机", "腾讯科技", "准备装"),
            ("客户：准备部署2台腾讯科技有限公司的交换机", "腾讯科技", "准备部署"),
            ("客户：想配置2台腾讯科技有限公司的交换机", "腾讯科技", "想配置"),
            ("客户：计划部署2台腾讯科技有限公司的交换机", "腾讯科技", "计划部署"),
            ("客户：打算配2台腾讯科技有限公司的交换机", "腾讯科技", "打算配"),
            ("客户：求购2台腾讯科技有限公司的交换机", "腾讯科技", "求购"),
            ("客户：订购2台腾讯科技有限公司的交换机", "腾讯科技", "订购"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M30 未脱敏：{raw} -> {out}");
            assert!(!out.contains(needle), "M30 残留公司 {needle}：{raw} -> {out}");
            assert!(out.contains(&format!("{verb}2台")) && out.contains("交换机"), "M30 吞需求/动词：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(!prompt.contains(needle) && prompt.contains("2台") && prompt.contains("交换机"), "M30 prompt 异常：{raw} -> {out}");
        }
        for raw in [
            "客户：要买2台交换机",
            "客户：要采购2台交换机",
            "客户：要配置2台交换机",
            "客户：打算上2台交换机",
            "客户：准备上2台交换机",
            "客户：准备装2台交换机",
            "客户：准备部署2台交换机",
            "客户：想配置2台交换机",
            "客户：计划部署2台交换机",
            "客户：打算配2台交换机",
            "客户：求购2台交换机",
            "客户：订购2台交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(!changed && !out.contains("[客户]"), "M30 无公司需求被假脱敏：{raw} -> {out}");
            assert!(out.contains("2台交换机"), "M30 无公司需求被吞：{raw} -> {out}");
        }
    }

    #[test]
    fn terms_cover_ninth_review_m31() {
        for raw in [
            "总部和手机要组网",
            "总部和平板要组网",
            "总部和考勤机要组网",
            "总部和门铃要组网",
            "办公室和扫描仪要组网",
            "总部和生产线要组网",
            "总部和椅子要组网",
            "总部和桌子要组网",
            "总部和电梯要组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M31 设备并列仍放行：{raw} -> {u:?}");
        }
        for raw in [
            "总部和手机要2台出口网关，公司组网用",
            "总部和平板要2台出口网关，公司组网用",
            "总部和考勤机要2台出口网关，公司组网用",
            "办公室和扫描仪要2台出口网关，公司组网用",
            "总部和生产线要2台出口网关，公司组网用",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M31 设备并列网关句仍放行：{raw} -> {u:?}");
        }
        for raw in [
            "深圳和北京要组网，摄像头20路要回总部上墙",
            "北京和上海要组网，摄像头20路要回总部上墙",
            "两个城市要组网，摄像头20路要回总部上墙",
            "多地点要组网，摄像头20路要回总部上墙",
            "两个办公区要组网，摄像头20路要回总部上墙",
            "多门店要组网，摄像头20路要回总部上墙",
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "总部和办公区要组网，摄像头20路回传",
            "办公室和仓库要组网，摄像头20路回传",
            "深圳到北京要组网",
        ] {
            let u = ungrounded_terms(raw, "异地组网（SD-WAN），20路摄像头回传总部上墙");
            assert!(!u.iter().any(|x| x.contains("SD-WAN")), "M31 跨地点被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn terms_cover_sixth_review_m18() {
        for raw in [
            "总部要2台出口网关，公司组网用，办公和监控回传",
            "总部要2台出口网关，公司组网用，摄像头和门禁回传",
            "仓库需要组网，摄像头和门禁回传",
            "办公室要组网，电脑和摄像头回传",
            "门店要组网，收银和摄像头回传",
            "总部和WiFi要组网",
            "总部办公和无线要组网",
            "总部和门店要WiFi组网",
            "办公室和电视要组网",
            "总部和空调要组网",
            "总部和WiFi要2台出口网关，公司组网用",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M18 单场所仍放行：{raw} -> {u:?}");
        }
        for raw in [
            "深圳和北京要组网，摄像头20路要回总部上墙",
            "多地点要组网，摄像头20路要回总部上墙",
            "两个城市要组网，摄像头20路要回总部上墙",
            "两个办公区要组网，摄像头20路要回总部上墙",
            "多门店要组网，摄像头20路要回总部上墙",
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "总部和办公区要组网，摄像头20路回传",
            "办公室和仓库要组网，摄像头20路回传",
            "深圳到北京要组网",
        ] {
            let u = ungrounded_terms(raw, "异地组网（SD-WAN），20路摄像头回传总部上墙");
            assert!(!u.iter().any(|x| x.contains("SD-WAN")), "M18 跨地点被误拒：{raw} -> {u:?}");
        }
        for raw in ["AC一共2台", "AC共有2台", "AC有2台"] {
            assert!(ungrounded_terms(raw, "2台AC控制器").is_empty(), "M18 {raw} 被误拒");
        }
    }

    #[test]
    fn sanitize_covers_tenth_review_m33_m34() {
        // M33 金额语境不得过遮设备/容量事实（万兆/带机量/条并发），也不得漏遮单价与超长前序句。
        for (raw, must_keep) in [
            ("预算10万，要2台万兆交换机", "要2台万兆交换机"),
            ("预算10万，要2台万兆光口交换机", "要2台万兆光口交换机"),
            ("预算10万，要万兆交换机", "要万兆交换机"),
            ("预算还没定，要2台万兆交换机", "要2台万兆交换机"),
            ("报价10万，含3年维保，要2台万兆交换机", "要2台万兆交换机"),
            ("预算10万，要2个万兆口", "要2个万兆口"),
            ("预算10万，带机量10万", "带机量10万"),
            ("预算10万，需要1台带机量10万的出口网关", "带机量10万"),
            ("预算10万，带机量10万用户", "带机量10万用户"),
            ("预算还没定，要1台带机量10万的网关", "带机量10万"),
            ("预算10万，支持10万条并发", "支持10万条并发"),
        ] {
            let (out, _changed) = sanitize_for_external(raw);
            assert!(out.contains(must_keep), "M33 设备/容量事实被过遮：{raw} -> {out}");
            assert!(!out.contains("[金额]兆"), "M33 万兆被遮成金额：{raw} -> {out}");
            assert!(!out.contains("带机量[金额]"), "M33 带机量被遮成金额：{raw} -> {out}");
            assert!(!out.contains("支持[金额]条并发"), "M33 并发被遮成金额：{raw} -> {out}");
        }
        let (unit_price, changed) = sanitize_for_external("单价3万，预算还没定，总价30万");
        assert!(changed && !unit_price.contains("3万") && !unit_price.contains("30万"), "M33 单价/总价漏遮：{unit_price}");
        assert!(unit_price.contains("单价[金额]") && unit_price.contains("总价[金额]"), "M33 金额块异常：{unit_price}");
        let long_raw = format!("预算还没定,{}，10万", "说".repeat(140));
        let (long_out, long_changed) = sanitize_for_external(&long_raw);
        assert!(long_changed && !long_out.contains("10万") && long_out.contains("[金额]"), "M33 超长前序句漏遮：{long_out}");
        let (cn_multi, cn_changed) = sanitize_for_external("预算还没定，二十多万");
        assert!(cn_changed && !cn_multi.contains("[金额][金额]"), "M36 二十多万被拆成两个金额：{cn_multi}");
        assert_eq!(cn_multi, "预算还没定，[金额]", "M36 二十多万应整体金额块：{cn_multi}");

        // M34 复合需求动词：有公司保留原动词+2台+交换机；无公司不得改写或伪造 [客户]。
        for (raw, verb) in [
            ("客户：要加2台腾讯科技有限公司的交换机", "要加"),
            ("客户：想加2台腾讯科技有限公司的交换机", "想加"),
            ("客户：打算加2台腾讯科技有限公司的交换机", "打算加"),
            ("客户：准备加2台腾讯科技有限公司的交换机", "准备加"),
            ("客户：打算安装2台腾讯科技有限公司的交换机", "打算安装"),
            ("客户：准备安装2台腾讯科技有限公司的交换机", "准备安装"),
            ("客户：想安装2台腾讯科技有限公司的交换机", "想安装"),
            ("客户：计划安装2台腾讯科技有限公司的交换机", "计划安装"),
            ("客户：要换2台腾讯科技有限公司的交换机", "要换"),
            ("客户：打算换2台腾讯科技有限公司的交换机", "打算换"),
            ("客户：准备换2台腾讯科技有限公司的交换机", "准备换"),
            ("客户：要新增2台腾讯科技有限公司的交换机", "要新增"),
            ("客户：要扩容2台腾讯科技有限公司的交换机", "要扩容"),
            ("客户：打算扩容2台腾讯科技有限公司的交换机", "打算扩容"),
            ("客户：准备新增2台腾讯科技有限公司的交换机", "准备新增"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && !out.contains("腾讯科技"), "M34 未脱敏/残留：{raw} -> {out}");
            assert!(out.contains(&format!("{verb}2台")) && out.contains("交换机"), "M34 吞需求/动词：{raw} -> {out}");
            let prompt = build_prompt(&out);
            assert!(!prompt.contains("腾讯科技") && prompt.contains("2台") && prompt.contains("交换机"), "M34 prompt 异常：{raw} -> {out}");
        }
        for verb in [
            "要加", "想加", "打算加", "准备加", "打算安装", "准备安装", "想安装", "计划安装", "要换", "打算换", "准备换", "要新增", "要扩容", "打算扩容", "准备新增",
        ] {
            let raw = format!("客户：{verb}2台交换机");
            let (out, changed) = sanitize_for_external(&raw);
            assert!(!changed && !out.contains("[客户]"), "M34 无公司需求被假脱敏：{raw} -> {out}");
            assert!(out.contains(&format!("{verb}2台交换机")), "M34 无公司需求被吞：{raw} -> {out}");
        }
    }

    #[test]
    fn terms_cover_tenth_review_m35() {
        // M35 非地点旁路不得背书 SD-WAN（椅子区/桌子区/电梯区/椅子广场/区域代理/中心负责人）。
        for raw in [
            "总部和椅子区要组网，2台出口网关",
            "总部和桌子区要组网，2台出口网关",
            "总部和电梯区要组网，2台出口网关",
            "总部和椅子广场要组网，要2台出口网关",
            "总部和区域代理要组网，要2台出口网关，公司组网用",
            "总部和中心负责人要组网，要2台出口网关，公司组网用",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M35 非地点旁路仍放行：{raw} -> {u:?}");
        }
        // 合法地点对 + 出口网关请求句，以及城市/机房/机场/生产基地等合法地点不得误拒。
        for raw in [
            "总部和办公区要2台出口网关，公司组网用，摄像头20路回传",
            "办公室和仓库要2台出口网关，公司组网用",
            "深圳和北京要2台出口网关，公司组网用",
            "深圳到北京要2台出口网关，公司组网用",
            "深圳和烟台要组网",
            "北京和烟台要组网",
            "深圳和台北要组网",
            "总部和机房要组网",
            "总部和机场要组网",
            "总部和生产基地要组网",
            "总部和生产厂区要组网",
        ] {
            let u = ungrounded_terms(raw, "异地组网（SD-WAN），2台出口网关，20路摄像头回传总部上墙");
            assert!(!u.iter().any(|x| x.contains("SD-WAN")), "M35 合法地点/网关句被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn sanitize_covers_eleventh_review_m37_m38() {
        // M37 容量事实允许系词/冒号/空格/约数/达到/超过 等前缀，不得把带机量/带宽/并发/像素当金额遮掉。
        for raw in [
            "预算10万，带机量是10万",
            "预算10万，带机量：10万",
            "预算10万，带机量 10万",
            "预算10万，带机量约10万",
            "预算10万，带机量为10万",
            "预算10万，带机量达10万",
            "预算10万，带机量达到10万",
            "预算10万，带机量最高10万",
            "预算10万，带机量超过10万",
            "预算10万，并发是10万",
            "预算10万，带宽是10万",
            "预算10万，带宽：10万",
            "预算10万，像素是1000万",
            "预算10万，像素为1000万",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M37 预算金额应被遮：{raw} -> {out}");
            assert!(out.starts_with("预算[金额]，"), "M37 前序预算漏遮/串遮：{raw} -> {out}");
            let fact = raw.split('，').nth(1).expect("M37 句式应含逗号");
            assert!(out.contains(fact), "M37 容量事实被遮：{raw} -> {out}");
            assert!(!out.contains("带机量[金额]") && !out.contains("带宽[金额]") && !out.contains("并发[金额]") && !out.contains("像素[金额]"), "M37 容量词被遮：{raw} -> {out}");
        }
        // M38 副词前缀复合需求：有公司保留副词+动词+2台+交换机；无公司/无数量不得伪造 [客户] 或吞动词。
        for (raw, need) in [
            ("客户：还要买2台腾讯科技有限公司的交换机", "还要买2台"),
            ("客户：要再买2台腾讯科技有限公司的交换机", "要再买2台"),
            ("客户：还要加2台腾讯科技有限公司的交换机", "还要加2台"),
            ("客户：还要换2台腾讯科技有限公司的交换机", "还要换2台"),
            ("客户：还要2台腾讯科技有限公司的交换机", "还要2台"),
            ("客户：还需要2台腾讯科技有限公司的交换机", "还需要2台"),
            ("客户：想再配2台腾讯科技有限公司的交换机", "想再配2台"),
            ("客户：准备再采购2台腾讯科技有限公司的交换机", "准备再采购2台"),
            ("客户：打算再买2台腾讯科技有限公司的交换机", "打算再买2台"),
            ("客户：要换腾讯科技有限公司的交换机", "要换"),
            ("客户：要加腾讯科技有限公司的交换机", "要加"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && !out.contains("腾讯科技"), "M38 未脱敏/残留：{raw} -> {out}");
            assert!(out.contains(need) && out.contains("交换机"), "M38 吞副词/动词：{raw} -> {out}");
        }
        for raw in [
            "客户：还要买2台交换机",
            "客户：要再买2台交换机",
            "客户：还要加2台交换机",
            "客户：还要换2台交换机",
            "客户：还要2台交换机",
            "客户：还需要2台交换机",
            "客户：想再配2台交换机",
            "客户：准备再采购2台交换机",
            "客户：打算再买2台交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(!changed && !out.contains("[客户]"), "M38 无公司需求被假脱敏：{raw} -> {out}");
            assert_eq!(out, raw, "M38 无公司需求被改写：{raw} -> {out}");
        }
    }

    #[test]
    fn terms_cover_eleventh_review_m39_m40() {
        // M39 摄像头回传分句不因语序被误当设备并列；M40 行政后缀城市放行、家具/销售对象封闭拒绝。
        for raw in [
            "总部和办公区要2台出口网关，摄像头20路回传，需要组网",
            "总部和办公区摄像头20路回传，要2台出口网关组网",
            "深圳和北京要2台出口网关，摄像头20路回传，需要组网",
            "总部和办公区要2台出口网关，公司组网用，摄像头20路回传",
            "深圳和烟台市要组网",
            "深圳市和烟台市要组网",
            "深圳和台北市要组网",
            "总部和烟台市要组网",
            "深圳和烟台要组网",
            "深圳和台北要组网",
            "总部和机房要组网",
            "总部和机场要组网",
            "总部和生产基地要组网",
            "总部和生产厂区要组网",
            "总部和研发中心要组网",
            "总部和客服中心要组网",
            "总部和办公区要2台出口网关，公司组网用",
            "办公室和仓库要2台出口网关，公司组网用",
            "深圳和北京要2台出口网关，公司组网用",
            "深圳到北京要2台出口网关，公司组网用",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(!u.iter().any(|x| x.contains("SD-WAN")), "M39/M40 合法地点/摄像头语序被误拒：{raw} -> {u:?}");
        }
        for raw in [
            "总部和椅子中心要组网，2台出口网关",
            "总部和桌子中心要组网，2台出口网关",
            "总部和电梯区域要组网，2台出口网关",
            "总部和椅子区域要组网，2台出口网关",
            "总部和区域经销商要组网，要2台出口网关，公司组网用",
            "总部和WiFi要组网",
            "总部办公室和无线要组网",
            "总部和门店要WiFi组网",
            "办公室和电视要组网",
            "总部和空调要组网",
            "总部和监控要组网",
            "总部和椅子区要组网",
            "中心负责人和总部要组网",
            "区域代理和总部要组网",
            "总部和椅子广场要组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M39/M40 非地点/家具/销售对象仍放行：{raw} -> {u:?}");
        }
    }

    #[test]
    fn sanitize_covers_twelfth_review_m42_m43() {
        // M42 容量限定词：connectors 最长优先，可达/不低于/不小于/高达/≥/≈ 等不截断，预算仍遮。
        for (raw, fact) in [
            ("预算10万，带机量可达10万", "带机量可达10万"),
            ("预算10万，带机量不低于10万", "带机量不低于10万"),
            ("预算10万，带机量不小于10万", "带机量不小于10万"),
            ("预算10万，带机量高达10万", "带机量高达10万"),
            ("预算10万，带机量≥10万", "带机量≥10万"),
            ("预算10万，带机量≥ 10万", "带机量≥ 10万"),
            ("预算10万，带机量≈10万", "带机量≈10万"),
            ("预算10万，带宽不低于10万", "带宽不低于10万"),
            ("预算10万，像素不低于1000万", "像素不低于1000万"),
            ("预算10万，像素高达1000万", "像素高达1000万"),
            ("预算10万，带机量最低10万", "带机量最低10万"),
            ("预算10万，带机量最少10万", "带机量最少10万"),
            ("预算10万，带机量大于等于10万", "带机量大于等于10万"),
            ("预算10万，带机量小于等于10万", "带机量小于等于10万"),
            ("预算10万，带机量不到10万", "带机量不到10万"),
            ("预算10万，带机量不足10万", "带机量不足10万"),
            ("预算10万，带机量多于10万", "带机量多于10万"),
            ("预算10万，带机量少于10万", "带机量少于10万"),
            ("预算10万，带机量大于10万", "带机量大于10万"),
            ("预算10万，带机量小于10万", "带机量小于10万"),
            ("预算10万，带机量=10万", "带机量=10万"),
            ("预算10万，带机量在10万以上", "带机量在10万以上"),
            ("预算10万，带机量接近10万", "带机量接近10万"),
            ("预算10万，像素不到1000万", "像素不到1000万"),
            ("预算10万，带宽不到1000M", "带宽不到1000M"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed, "M42 预算金额应被遮：{raw} -> {out}");
            assert!(out.starts_with("预算[金额]，"), "M42 前序预算漏遮/串遮：{raw} -> {out}");
            assert!(out.contains(fact), "M42 容量限定词事实被遮：{raw} -> {out}");
        }
        for raw in ["预算10万，总价20万", "预算10万，单价3万", "预算10万，成本价2万"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && out.starts_with("预算[金额]，"), "M47 非容量金额被漏遮：{raw} -> {out}");
            assert!(!out.contains("20万") && !out.contains("3万") && !out.contains("2万"), "M47 非容量金额仍泄漏：{raw} -> {out}");
        }
        // M43 我们/我司/我 + 增加/新购/添置/加购 前缀：有公司保留原代词/动词 + 2台 + [客户]。
        for (raw, need) in [
            ("客户：我们还要买2台腾讯科技有限公司的交换机", "我们还要买2台"),
            ("客户：我司还需要2台腾讯科技有限公司的交换机", "我司还需要2台"),
            ("客户：我们需要2台腾讯科技有限公司的交换机", "我们需要2台"),
            ("客户：我要买2台腾讯科技有限公司的交换机", "我要买2台"),
            ("客户：要增加2台腾讯科技有限公司的交换机", "要增加2台"),
            ("客户：要新购2台腾讯科技有限公司的交换机", "要新购2台"),
            ("客户：要添置2台腾讯科技有限公司的交换机", "要添置2台"),
            ("客户：要加购2台腾讯科技有限公司的交换机", "要加购2台"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && !out.contains("腾讯科技"), "M43 未脱敏/残留：{raw} -> {out}");
            assert!(out.contains(need) && out.contains("[客户]") && out.contains("交换机"), "M43 吞代词/动词或伪造/合并客户：{raw} -> {out}");
        }
        for raw in [
            "客户：我们还要买2台交换机",
            "客户：我们需要2台交换机",
            "客户：要增加2台交换机",
            "客户：要新购2台交换机",
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(!changed && !out.contains("[客户]"), "M43 无公司需求被假脱敏：{raw} -> {out}");
            assert_eq!(out, raw, "M43 无公司需求被改写：{raw} -> {out}");
        }
        // 不把普通公司名前缀误判为需求代词。
        for raw in ["客户：上海某某科技有限公司要2台交换机", "客户：我们科技有限公司要2台交换机"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && out.contains("[客户]") && !out.contains("科技有限公司"), "M43 公司名漏遮：{raw} -> {out}");
            assert!(out.contains("2台交换机"), "M43 吞需求：{raw} -> {out}");
        }
    }

    #[test]
    fn terms_cover_twelfth_review_m44_m46() {
        // M44 无逗号摄像头/监控回传前置句同样剥离业务分句，不误拒 SD-WAN。
        for raw in [
            "总部和办公区摄像头20路回传要2台出口网关组网",
            "总部和办公区监控回传要2台出口网关组网",
            "总部和办公区摄像头20路回传要组网",
            "总部和办公区监控回传要组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M44 无逗号业务分句误拒：{raw} -> {u:?}");
        }
        for raw in [
            "总部和监控要组网，2台出口网关",
            "总部和摄像头要组网，2台出口网关",
            "总部和WiFi要组网，2台出口网关",
            "总部和门店要WiFi组网，2台出口网关",
            "总部和门店要WiFi组网",
            "总部和沙发大厦要组网",
            "总部和沙发基地要组网",
            "总部和办公区监控20台要组网",
            "总部和办公区摄像头20台要组网",
            "总部和办公区监控20台要2台出口网关组网",
            "总部和办公区摄像头20台要2台出口网关组网",
            "总部和办公区监控20台要组网，公司组网用",
            "办公区和总部监控20台要组网",
            "总部和沙发监控中心要组网",
            "总部和椅子研发中心要组网",
            "总部和WiFi监控中心要组网",
            "总部和空调监控中心要组网",
            "总部和桌子客服中心要组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M44/M46 负例仍放行：{raw} -> {u:?}");
        }
        // M46 烟台开发区与监控中心为地点，不因“台/监控”被误拒。
        for raw in ["总部和烟台开发区要组网", "总部和监控中心要组网", "总部和上海研发中心要组网"] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M46 合法地点被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_fifteenth_review_m50_m51() {
        // M50：业务词在需要/要/需之后时仍先按完整 right_full 剥离业务分句；纯设备数量句仍拒。
        for raw in [
            "总部和办公区摄像头20路需要回传总部组网",
            "总部和办公区摄像头20路需要回传总部上墙",
            "总部和办公区摄像头20路需要回传总部上墙组网",
            "总部和办公区摄像头20路要回传总部组网",
            "总部和办公区摄像头20路要上墙组网",
            "总部和办公区摄像头20路需回传总部组网",
            "总部和办公区摄像头20路需上墙组网",
            "总部和办公区监控20台需要回传总部组网",
            "总部和办公区监控20台需要上墙组网",
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和办公区摄像头20路需将画面上墙组网",
            "总部和办公区摄像头20路，需要回传总部组网",
            "总部和办公区摄像头20路回传要2台出口网关组网",
            "总部和办公区监控回传要2台出口网关组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M50 业务分句被误拒：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要组网",
            "总部和办公区摄像头20台要组网",
            "总部和办公区监控20台要2台出口网关组网",
            "总部和办公区摄像头20台要2台出口网关组网",
            "总部和办公区监控20台要组网，公司组网用",
            "总部和办公区摄像头20路要2台出口网关组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M50 纯设备数量仍放行：{raw} -> {u:?}");
        }
        // M51：容量词与数字之间无金额词即容量事实（高/低/不少于/不多于/至少等于/最多等于/现在等均可）。
        for (raw, fact) in [
            ("预算10万，带机量高于10万", "带机量高于10万"),
            ("预算10万，带机量低于10万", "带机量低于10万"),
            ("预算10万，带机量不少于10万", "带机量不少于10万"),
            ("预算10万，带机量不多于10万", "带机量不多于10万"),
            ("预算10万，带宽高于10万", "带宽高于10万"),
            ("预算10万，带宽低于10万", "带宽低于10万"),
            ("预算10万，像素高于1000万", "像素高于1000万"),
            ("预算10万，像素低于1000万", "像素低于1000万"),
            ("预算10万，带机量至少等于10万", "带机量至少等于10万"),
            ("预算10万，带机量最多等于10万", "带机量最多等于10万"),
            ("预算10万，带宽现在10万", "带宽现在10万"),
        ] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && out.starts_with("预算[金额]，"), "M51 前序预算漏遮：{raw} -> {out}");
            let after_capacity = out.find("带机量").or_else(|| out.find("带宽")).or_else(|| out.find("像素")).unwrap_or(out.len());
            assert!(!out[after_capacity..].contains("[金额]"), "M51 容量事实被遮：{raw} -> {out}");
            assert!(out.contains(fact), "M51 容量限定词事实缺失：{raw} -> {out}");
        }
        for raw in ["预算10万，总价20万", "预算10万，单价3万"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && out.starts_with("预算[金额]，"), "M51 非容量预算漏遮：{raw} -> {out}");
            assert!(!out.contains("20万") && !out.contains("3万"), "M51 非容量金额泄漏：{raw} -> {out}");
        }
    }

    #[test]
    fn covers_sixteenth_review_m53_m56() {
        // M53：默认 2 台出口网关只豁免一次，其他 2 台设备仍回退。
        for cand in [
            "2台出口网关，2台核心交换机，需SD-WAN",
            "2台出口网关，另加2台接入交换机，需SD-WAN",
            "2台出口网关，2台路由器，需SD-WAN",
            "2台出口网关，2台服务器，需SD-WAN",
        ] {
            let raw = "总部和办公区要组网";
            assert!(
                !ungrounded_numbers(raw, cand).is_empty() || !ungrounded_number_bindings(raw, cand).is_empty(),
                "M53 额外数量绑定漏判：{raw} + {cand}"
            );
        }
        assert!(ungrounded_numbers("总部和办公区要2台出口网关组网", "2台出口网关，需SD-WAN").is_empty());
        assert!(ungrounded_terms("总部和办公区要2台出口网关组网", "2台出口网关，需SD-WAN").is_empty());
        // M54：回传/上墙只在同分句（或需求续句）里构成业务语境，不跨分句。
        for raw in [
            "总部和办公区监控20台要组网，交换机日志要回传总部",
            "总部和办公区监控20台要组网，文件回传总部",
            "总部和办公区监控20台要组网，值班表要回传",
            "总部和办公区摄像头20台要组网，视频会议回传总部",
            "总部和办公区摄像头20台要组网，运维报表要上墙",
            "总部和办公区监控20台要组网，需要日志回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M54 跨分句回传仍放行：{raw} -> {u:?}");
        }
        // M55：裸上墙/裸回传不构成 SD-WAN；摄像头/监控回传仍放行。
        for raw in ["总部和办公区要上墙展示", "总部和办公区要上墙", "总部和办公区要回传", "总部和监控中心要上墙展示"] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M55 裸动作仍放行：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区摄像头20路需要回传总部上墙",
            "总部和办公区摄像头20路需要回传总部组网",
            "总部和办公区监控20台需要回传总部组网",
            "总部和办公区摄像头20路回传要2台出口网关组网",
            "总部和办公区要2台出口网关，公司组网用",
            "深圳和北京要2台出口网关，公司组网用",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M55 合法业务/组网句被误拒：{raw} -> {u:?}");
        }
        // M56：裸成本/费用/要花/总花费均脱敏。
        for raw in ["成本10万", "费用10万", "费用约10万", "要花10万", "总花费10万"] {
            let (out, changed) = sanitize_for_external(raw);
            assert!(changed && !out.contains("10万"), "M56 裸金额漏遮：{raw} -> {out}");
        }
    }

    #[test]
    fn covers_seventeenth_review_m57_m60() {
        // M57：回传/上墙必须真是摄像头/监控业务动作；「的交换机日志」「日志」「并将…」等外物主语不得洗白 SD-WAN。
        for raw in [
            "总部和办公区监控20台要组网，需要回传总部的交换机日志",
            "总部和办公区监控20台要组网，需要回传总部的文件",
            "总部和办公区摄像头20台要组网，上墙总部的报表",
            "总部和办公区监控20台要组网，需要回传总部日志",
            "总部和办公区监控20台要组网，要回传总部日志",
            "总部和办公区监控20台要组网，回传总部日志",
            "总部和办公区监控20台要组网并将交换机日志回传总部",
            "总部和办公区摄像头20台要组网并上传文件回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M57 外物主语仍放行 SD-WAN：{raw} -> {u:?}");
        }
        // M57 回归：M50 业务句、M44 无逗号句仍放行；M54 跨分句仍拒。
        for raw in [
            "总部和办公区摄像头20路需要回传总部上墙",
            "总部和办公区摄像头20路需要回传总部组网",
            "总部和办公区摄像头20路需要回传总部上墙组网",
            "总部和办公区摄像头20路要回传总部组网",
            "总部和办公区摄像头20路需上墙组网",
            "总部和办公区监控20台需要回传总部组网",
            "总部和办公区监控20台需要上墙组网",
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和办公区摄像头20路，需要回传总部组网",
            "总部和办公区摄像头20路回传要2台出口网关组网",
            "总部和办公区监控回传要2台出口网关组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M57 合法业务句被误拒：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要组网，交换机日志要回传总部",
            "总部和办公区监控20台要组网，文件回传总部",
            "总部和办公区监控20台要组网，值班表要回传",
            "总部和办公区摄像头20台要组网，视频会议回传总部",
            "总部和办公区摄像头20台要组网，运维报表要上墙",
            "总部和办公区监控20台要组网，需要日志回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M57 M54 跨分句回归放行：{raw} -> {u:?}");
        }
        // M58：复合监控中心是地点/业务中心，不触发裸上墙 SD-WAN。
        for raw in [
            "总部和办公区监控指挥中心要上墙展示",
            "总部和办公区监控调度中心要上墙展示",
            "总部和办公区监控管理中心要上墙展示",
            "总部和办公区监控运营中心要上墙展示",
            "总部和办公区监控数据中心要上墙展示",
            "总部和监控中心要上墙展示",
            "监控中心要上墙",
            "监控室要上墙",
            "监控机房要上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M58 监控中心仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in ["总部和办公区摄像头要上墙", "总部和办公区监控系统要上墙"] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M58 原列正例被误拒：{raw} -> {u:?}");
        }
        // M59：数量绑定按原句出现次数逐项消费，同一处原句 2 台不能重复背书网关+核心交换机。
        for cand in [
            "2台出口网关，2台核心交换机，需SD-WAN",
            "2台核心交换机，2台出口网关，需SD-WAN",
        ] {
            let raw = "总部和办公区要2台接入交换机组网";
            let binds = ungrounded_number_bindings(raw, cand);
            assert!(!binds.is_empty(), "M59 原句单处 2 台被重复背书：{raw} + {cand} -> {binds:?}");
        }
        assert!(ungrounded_number_bindings("总部和办公区要2台接入交换机组网", "2台出口网关，需SD-WAN").is_empty());
        assert!(ungrounded_number_bindings("总部和办公区要2台出口网关组网", "2台出口网关，需SD-WAN").is_empty());
        assert!(ungrounded_number_bindings("总部和办公区要组网", "2台出口网关，需SD-WAN").is_empty());
        // M60：视频监控是业务词，视频监控中心仍是地点中心。
        assert!(ungrounded_terms("总部和办公区视频监控要上墙展示", "2台出口网关，需SD-WAN").is_empty());
        let u = ungrounded_terms("总部和办公区视频监控中心要上墙展示", "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M60 视频监控中心应拒：{u:?}");
        for raw in ["总部和办公区摄像头要上墙", "总部和办公区监控系统要上墙"] {
            assert!(ungrounded_terms(raw, "2台出口网关，需SD-WAN").is_empty(), "M60 原正例被污染：{raw}");
        }
    }

    #[test]
    fn covers_eighteenth_review_m61_m64() {
        // M61：动作后续挂「的+外物」或台账，不能反向洗白为摄像头业务回传。
        for raw in [
            "总部和办公区监控20台要组网，需要回传总部上墙的报表",
            "总部和办公区监控20台要组网，需要上墙总部展示的报表",
            "总部和办公区监控20台要组网，需要回传总部要看的报表",
            "总部和办公区监控20台要组网，需要回传总部展示的报表",
            "总部和办公区监控20台要组网，需要回传总部组网台账",
            "总部和办公区监控20台要组网，需要上墙总部展示的交换机日志",
            "总部和办公区监控20台要组网回传总部上墙的报表",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M61 动作后续外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区摄像头20路需要回传总部上墙组网",
            "总部和办公区摄像头20路需要回传总部并上墙",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M61 业务正例被误拒：{raw} -> {u:?}");
        }
        // M62：监控场所后缀（大厅/展厅/值班室/总中心/总控中心）是地点，不触发监控业务上墙。
        for raw in [
            "总部和办公区监控大厅要上墙展示",
            "总部和办公区监控指挥大厅要上墙展示",
            "总部和办公区监控总中心要上墙展示",
            "总部和办公区监控总控中心要上墙展示",
            "总部和办公区监控值班室要上墙展示",
            "总部和办公区监控展厅要上墙展示",
            "总部和办公区视频监控大厅要上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert_eq!(u, vec!["SD-WAN".to_string()], "M62 监控场所应只拒 SD-WAN：{raw} -> {u:?}");
        }
        for raw in ["总部和办公区摄像头要上墙", "总部和办公区监控系统要上墙", "总部和办公区视频监控要上墙展示"] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M62 业务正例被误拒：{raw} -> {u:?}");
        }
        // M63：摄像头回传变体（并/通过交换机）是业务回传；交换机日志/上传文件仍拒。
        for raw in [
            "总部和办公区摄像头20路需要回传总部并上墙",
            "总部和办公区摄像头20路需要回传总部并上墙组网",
            "总部和办公区摄像头20路并回传总部组网",
            "总部和办公区摄像头20路通过交换机回传总部组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M63 摄像头业务回传变体仍被误拒：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要组网并将交换机日志回传总部",
            "总部和办公区摄像头20台要组网并上传文件回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M63 外物回传仍被放行：{raw} -> {u:?}");
        }
        // M64：顿号/空白分隔的无数量设备也必须记录为未接入文本。
        for cand in [
            "2台出口网关、核心交换机、需SD-WAN",
            "2台出口网关、新增核心交换机、需SD-WAN",
            "2台出口网关 核心交换机 需SD-WAN",
        ] {
            let out = build_outcome(
                "总部和办公区要组网",
                "总部和办公区要组网",
                false,
                "doubao",
                "test",
                &ExternalExtraction { intent: "general".into(), normalized_text: cand.into(), evidence: vec!["总部和办公区要组网".into()], missing: vec![] },
                &nlq::PortCapacity::default(),
            );
            match out {
                ExternalOutcome::Parsed { demand, .. } => {
                    let unattached = demand["unattached_text"].as_array().cloned().unwrap_or_default();
                    assert!(unattached.iter().any(|v| v.as_str().map(|x| x.contains("核心交换机")).unwrap_or(false)), "M64 顿号/空格分隔漏记：{cand} -> {demand}");
                    assert!(demand["external_agent"]["unattached_text"].as_array().map(|a| !a.is_empty()).unwrap_or(false), "M64 external_agent 漏记：{cand} -> {demand}");
                }
                ExternalOutcome::Fallback { line } => panic!("M64 无数量核心交换机不应回退：{cand} -> {line}"),
                _ => panic!("M64 无数量核心交换机应记录未接入文本：{cand}"),
            }
        }
    }

    #[test]
    fn covers_nineteenth_review_m65_m67() {
        // M65：将/把后的宾语只允许摄像头/画面/视频等业务对象；工单/库存表/考勤表/订单一律不当业务回传。
        for raw in [
            "总部和办公区监控20台要组网并将工单回传总部",
            "总部和办公区监控20台要组网并将库存表回传总部",
            "总部和办公区监控20台要组网并将考勤表回传总部",
            "总部和办公区监控20台要组网并将订单回传总部",
            "总部和办公区监控20台要组网并把工单回传总部",
            "总部和办公区监控20台要组网将工单上墙展示",
            "总部和办公区摄像头20路通过交换机将工单回传总部",
            "总部和办公区摄像头20路通过交换机把库存表回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M65 将/把外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        // M65 回归：摄像头业务对象（把画面）与 M50/M63 业务句仍放行。
        for raw in [
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和办公区摄像头20路通过交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要回传总部并上墙",
            "总部和办公区摄像头20路通过交换机回传总部组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M65 摄像头业务对象被误拒：{raw} -> {u:?}");
        }
        // M66：监控后的非业务主体（任意场所/工单）不触发裸上墙 SD-WAN；业务主体系统/设备仍放行。
        for raw in [
            "总部和办公区监控楼要上墙展示",
            "总部和办公区监控办公楼要上墙展示",
            "总部和办公区监控大厅展示区要上墙展示",
            "总部和办公区监控大厅入口要上墙展示",
            "总部和办公区监控展厅门口要上墙展示",
            "总部和办公区监控工单要上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert_eq!(u, vec!["SD-WAN".to_string()], "M66 非业务场所应只拒 SD-WAN：{raw} -> {u:?}");
        }
        for raw in ["总部和办公区摄像头要上墙", "总部和办公区监控系统要上墙", "总部和办公区监控设备要上墙", "总部和办公区视频监控要上墙展示"] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M66 业务主体被误拒：{raw} -> {u:?}");
        }
        // M67：摄像头业务回传后再/后上墙是同一业务动作。
        for raw in [
            "总部和办公区摄像头20路需要回传总部再上墙",
            "总部和办公区摄像头20路需要回传总部后再上墙",
            "总部和办公区摄像头20路需要回传总部再上墙组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M67 摄像头业务变体被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twentieth_review_m68_m70() {
        // M68：带编号的监控场所不能按数字开头误判为摄像头数量。
        for raw in [
            "总部和办公区监控1楼要上墙展示",
            "总部和办公区监控一楼要上墙展示",
            "总部和办公区监控二号楼要上墙展示",
            "总部和办公区监控十楼要上墙展示",
            "总部和办公区监控1号楼大厅要上墙展示",
            "总部和办公区监控一号楼大厅入口要上墙展示",
            "总部和办公区监控二楼大厅要上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert_eq!(u, vec!["SD-WAN".to_string()], "M68 编号监控场所应只拒 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要上墙组网",
            "总部和办公区监控20路要上墙组网",
            "总部和办公区摄像头要上墙",
            "总部和办公区监控系统要上墙",
            "总部和办公区监控设备要上墙",
            "总部和办公区视频监控要上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M68 业务数量/业务主体被误拒：{raw} -> {u:?}");
        }
        // M69：混合宾语与其他介词后的非业务对象一律按外物拒绝。
        for raw in [
            "总部和办公区监控20台要组网并将工单和画面回传总部",
            "总部和办公区监控20台要组网并把库存表和视频回传总部",
            "总部和办公区监控20台要组网将工单与画面回传总部",
            "总部和办公区监控20台要组网将库存表和监控画面回传总部",
            "总部和办公区监控20台要组网通过工单回传总部",
            "总部和办公区监控20台要组网用工单回传总部",
            "总部和办公区监控20台要组网拿考勤表回传总部",
            "总部和办公区监控20台要组网以库存表回传总部",
            "总部和办公区监控20台要组网借订单回传总部",
            "总部和办公区监控20台要组网经工单回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M69 混合宾语/其他介词仍放行 SD-WAN：{raw} -> {u:?}");
        }
        // M70：业务派生词与状态修饰不应被白名单 ends_with 误拒。
        for raw in [
            "总部和办公区监控视频流要上墙展示",
            "总部和办公区监控码流要上墙展示",
            "总部和办公区监控平台扩容后要上墙展示",
            "总部和办公区监控系统升级后要上墙展示",
            "总部和办公区摄像头20路需要把画面实时回传总部",
            "总部和办公区摄像头20路需要将视频高清回传总部",
            "总部和办公区摄像头20路需要把视频流回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M70 业务派生词/修饰被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twenty_first_review_m71_m73() {
        // M71：使用/采用/应用后的非业务对象不得被整词剥离洗白 SD-WAN。
        for raw in [
            "总部和办公区监控20台要组网使用工单回传总部",
            "总部和办公区监控20台要组网采用工单回传总部",
            "总部和办公区监控20台要组网应用工单回传总部",
            "总部和办公区监控20台要组网使用工单系统回传总部",
            "总部和办公区监控20台要组网采用工单系统回传总部",
            "总部和办公区监控20台要组网使用库存表和画面回传总部",
            "总部和办公区监控20台要组网使用考勤表回传总部",
            "总部和办公区监控20台要组网通过交换机使用工单回传总部",
            "总部和办公区监控20台要组网使用库存表回传总部",
            "总部和办公区监控20台要组网采用订单回传总部",
            "总部和办公区监控20台要组网使用画面以及工单回传总部",
            "总部和办公区监控20台要组网通过交换机使用画面以及工单回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M71 使用/采用/应用外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        // M71 回归：经/使用 带承载交换机仍放行（含摄像头/画面业务）。
        for raw in [
            "总部和办公区摄像头20路需要使用交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要经过交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要经由交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要走交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要由交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和办公区摄像头20路通过交换机将画面回传总部组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M71 业务承载句被误拒：{raw} -> {u:?}");
        }
        // M72：无介词的裸外物主语必须进入完整脚手架校验；摄像头业务句回归放行。
        for raw in [
            "总部和办公区监控20台要组网工单回传总部",
            "总部和办公区监控20台要组网库存表回传总部",
            "总部和办公区监控20台要组网考勤表回传总部",
            "总部和办公区监控20台要组网订单回传总部",
            "总部和办公区监控20台要组网工单上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M72 裸外物主语仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要组网，工单回传总部",
            "总部和办公区监控20台要组网，库存表回传总部",
            "总部和办公区监控20台要组网",
            "总部和办公区摄像头20路需要回传总部组网",
            "总部和办公区监控20台需要回传总部组网",
            "总部和办公区监控20台要上墙组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            if raw.contains("，") || raw.ends_with("要组网") {
                assert!(u.iter().any(|x| x.contains("SD-WAN")), "M72 负例回归被放行：{raw} -> {u:?}");
            } else {
                assert!(u.is_empty(), "M72 业务正例被误拒：{raw} -> {u:?}");
            }
        }
        // M73：PoE 承载通道、监控电视墙/球机/枪机/预览、录像回放均属监控业务。
        for raw in [
            "总部和办公区摄像头20路需要通过PoE交换机将画面回传总部组网",
            "总部和办公区监控电视墙要上墙展示",
            "总部和办公区监控球机要上墙展示",
            "总部和办公区监控枪机要上墙展示",
            "总部和办公区监控预览要上墙展示",
            "总部和办公区摄像头20路需要将录像回放回传总部组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M73 监控业务被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twenty_second_review_m74_m75() {
        // M74：逗号前裸外物主语不得借裸「，回传/上墙总部」洗白 SD-WAN。
        for raw in [
            "总部和办公区监控20台要组网工单，回传总部",
            "总部和办公区监控20台要组网库存表，回传总部",
            "总部和办公区监控20台要组网考勤表，回传总部",
            "总部和办公区监控20台要组网订单，回传总部",
            "总部和办公区监控20台要组网使用工单，回传总部",
            "总部和办公区监控20台要组网文件，回传总部",
            "总部和办公区监控20台要组网报表，回传总部",
            "总部和办公区摄像头20路需要工单，回传总部",
            "总部和办公区监控20台要组网工单，需要回传总部",
            "总部和办公区监控20台要组网工单，上墙总部展示",
            "总部和办公区监控20台要组网工单，回传总部组网",
            "总部和办公区摄像头20路需要工单，回传总部组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M74 逗号前外物主语仍放行 SD-WAN：{raw} -> {u:?}");
        }
        // M74 对照：逗号后外物拒、合法业务续句与无逗号业务句放行。
        for raw in [
            "总部和办公区监控20台要组网，工单回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M74 逗号后外物被放行：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要组网，回传总部",
            "总部和办公区摄像头20路需要回传总部组网",
            "总部和办公区监控20台需要回传总部组网",
            "总部和办公区监控20台要上墙组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M74 合法业务续句被误拒：{raw} -> {u:?}");
        }
        // M75：时态/情态词与探头/IPC 属监控业务；外物+时态仍拒。
        for raw in [
            "总部和办公区摄像头20路可以回传总部组网",
            "总部和办公区摄像头20路已经回传总部组网",
            "总部和办公区摄像头20路可回传总部组网",
            "总部和办公区摄像头20路已回传总部组网",
            "总部和办公区监控探头要上墙展示",
            "总部和办公区监控IPC要上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M75 监控业务被误拒：{raw} -> {u:?}");
        }
        let u = ungrounded_terms("总部和办公区监控20台要组网工单可以回传总部", "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M75 外物+时态仍放行 SD-WAN：{u:?}");
    }

    #[test]
    fn covers_twenty_third_review_m76_m77() {
        // M76：无介词/无处置标记的裸主语不得用「公司/总部 + 信息/数据」拼成外物主语洗白 SD-WAN。
        for raw in [
            "总部和办公区监控20台要组网公司信息回传总部",
            "总部和办公区监控20台要组网公司数据回传总部",
            "总部和办公区监控20台要组网总部信息回传总部",
            "总部和办公区监控20台要组网总部数据回传总部",
            "总部和办公区摄像头20路需要公司信息回传总部",
            "总部和办公区摄像头20路需要公司信息，回传总部",
            "总部和办公区摄像头20路需要公司信息，上墙总部展示",
            "总部和办公区摄像头20路需要公司信息、总部数据回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M76 无 marker 拼接外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        // M76 对照：有 marker 的同类外物仍拒，合法需求与业务句仍放行。
        for raw in [
            "总部和办公区监控20台要组网将公司信息回传总部",
            "总部和办公区监控20台要组网使用公司信息回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M76 有 marker 外物回归：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区摄像头20路需要回传总部组网",
            "总部和办公区监控20台要组网，回传总部",
            "总部和办公区监控20台要上墙组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M76 合法业务句被误拒：{raw} -> {u:?}");
        }
        // M77：时态/情态词与监控面板/NVR 属监控业务。
        for raw in [
            "总部和办公区摄像头20路能够回传总部组网",
            "总部和办公区摄像头20路支持回传总部组网",
            "总部和办公区摄像头20路计划回传总部组网",
            "总部和办公区摄像头20路准备回传总部组网",
            "总部和办公区摄像头20路打算回传总部组网",
            "总部和办公区摄像头20路想回传总部组网",
            "总部和办公区摄像头20路必须回传总部组网",
            "总部和办公区摄像头20路需要支持回传总部组网",
            "总部和办公区监控面板要上墙展示",
            "总部和办公区监控NVR要上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M77 监控业务被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twenty_fourth_review_m78() {
        // M78：连接词插在公司/总部与通用名词之间，且动作前再补一个尾部「要」，不得重置 pivot 校验。
        for raw in [
            "总部和办公区监控20台要组网公司和信息要回传总部",
            "总部和办公区监控20台要组网公司及数据要回传总部",
            "总部和办公区监控20台要组网公司、信息要回传总部",
            "总部和办公区监控20台要组网公司再信息要回传总部",
            "总部和办公区监控20台要组网公司之后信息要回传总部",
            "总部和办公区监控20台要组网总部和信息要回传总部",
            "总部和办公区监控20台要组网总部、数据要回传总部",
            "总部和办公区监控20台要组网公司也要信息要回传总部",
            "总部和办公区监控20台要组网公司与数据要回传总部",
            "总部和办公区监控20台要组网公司监控信息回传总部",
            "总部和办公区监控20台要组网公司的系统回传总部",
            "总部和办公区监控20台公司升级信息要组网回传总部",
            "总部和办公区监控20台公司监控升级信息要组网回传总部",
            "总部和办公区监控20台公司20台数据要组网回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M78 连接词拆分外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        // M78 对照：原 M76 直拼/连接词变体仍拒，合法业务正例与 M77 情态正例仍放行。
        for raw in [
            "总部和办公区监控20台要组网公司信息回传总部",
            "总部和办公区监控20台要组网公司和信息回传总部",
            "总部和办公区监控20台要组网公司与信息回传总部",
            "总部和办公区监控20台要组网公司将公司信息回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M78 对照外物回归：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区摄像头20路需要回传总部组网",
            "总部和办公区监控20台要组网，回传总部",
            "总部和办公区监控20台要上墙组网",
            "总部和办公区摄像头20路需要实时回传总部组网",
            "总部和办公区监控20台要组网并回传总部",
            "总部和办公区监控20台要组网和回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M78 合法业务句被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twenty_fifth_review_m79() {
        let bases = [
            "总部和办公区监控20台并公司回信息",
            "总部和办公区监控20台并公司回数据",
            "总部和办公区监控20台并公司回系统",
            "总部和办公区监控20台并公司回设备",
            "总部和办公区监控20台并公司传信息",
            "总部和办公区监控20台并总部回信息",
            "总部和办公区监控20台并公司回平台",
            "总部和办公区监控20台并公司回服务器",
            "总部和办公区摄像头20路并公司回信息",
            "总部和办公区监控20台并公司回信息",
        ];
        for base in bases {
            for (suffix, label) in [("回传总部", "无要"), ("要回传总部", "有要")] {
                // 第 10 条使用上墙展示
                let raw = if base.ends_with("并公司回信息") && base.contains("监控20台") && label == "有要" && base == bases[9] {
                    format!("{base}要上墙展示")
                } else {
                    format!("{base}{suffix}")
                };
                let u = ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                assert!(u.iter().any(|x| x.contains("SD-WAN")), "M79 并+回/传打断仍放行 SD-WAN：{raw} -> {u:?}");
            }
        }
        // 第 10 条无「要」的上墙版本
        let raw10 = "总部和办公区监控20台并公司回信息上墙展示";
        let u10 = ungrounded_terms(raw10, "2台出口网关，需SD-WAN");
        assert!(u10.iter().any(|x| x.contains("SD-WAN")), "M79 上墙仍放行 SD-WAN：{raw10} -> {u10:?}");
        // M79 对照
        for raw in [
            "总部和办公区监控20台并公司信息要回传总部",
            "总部和办公区监控20台并公司信息回传总部",
            "总部和办公区监控20台回公司信息要回传总部",
            "总部和办公区监控20台要组网公司回信息要回传总部",
            "总部和办公区监控20台公司到信息回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M79 对照外物回归：{raw} -> {u:?}");
        }
        // M79 正例回归
        for raw in [
            "总部和办公区摄像头20路需要实时回传总部组网",
            "总部和办公区监控20台要组网并回传总部",
            "总部和办公区监控20台要组网和回传总部",
            "总部和办公区监控20台并回传总部",
            "总部和办公区监控系统要上墙展示",
            "总部和办公区监控20台要组网，回传总部",
            "总部和办公区监控面板要上墙展示",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M79 合法业务句被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twenty_sixth_review_m80() {
        let m80 = [
            "总部和办公区监控20台及信息要回传总部",
            "总部和办公区监控20台及数据要回传总部",
            "总部和办公区监控20台及系统要回传总部",
            "总部和办公区监控20台及设备要回传总部",
            "总部和办公区监控20台及平台要回传总部",
            "总部和办公区监控20台及服务器要回传总部",
            "总部和办公区监控20台及信号要回传总部",
            "总部和办公区监控20台及存储要回传总部",
            "总部和办公区监控20台及主机要回传总部",
            "总部和办公区监控20台及信息回传总部",
            "总部和办公区监控20台、信息要回传总部",
            "总部和办公区监控20台、数据回传总部",
            "总部和办公区监控20台及信息要上墙展示",
            "总部和办公区摄像头20路及信息回传总部",
            "总部和办公区监控20台及信息回传总部组网",
            "总部和办公区监控20台及信息、数据回传总部",
        ];
        for raw in m80 {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M80 及/顿号挂通用名词仍放行 SD-WAN：{raw} -> {u:?}");
        }
        // M80 对照与正例回归
        for raw in [
            "总部和办公区监控20台及信息回传总部",
            "总部和办公区监控20台、数据回传总部",
            "总部和办公区摄像头20路及数据回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M80 对照外物回归：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台及回传总部",
            "总部和办公区监控系统要上墙展示",
            "总部和办公区监控20台及监控系统要回传总部",
            "总部和办公区摄像头20路及信息回传总部组网",
            "总部和办公区摄像头20路需要实时回传总部组网",
            "总部和办公区监控20台要组网并回传总部",
            "总部和办公区监控20台要组网和回传总部",
        ] {
            // 监控系统业务正例应通过；带摄像头20路及信息组网的业务句按新规则仍应拒绝（业务依据仅信息）
            if raw.contains("摄像头20路及信息") {
                let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
                assert!(u.iter().any(|x| x.contains("SD-WAN")), "M80 及信息不得借组网放行：{raw} -> {u:?}");
                continue;
            }
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M80 合法业务被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twenty_seventh_review_m82() {
        let m82 = [
            "总部和办公区监控20台回公司信息把画面回传总部",
            "总部和办公区监控20台回公司数据把画面回传总部",
            "总部和办公区监控20台回总部系统把画面回传总部",
            "总部和办公区监控20台回公司设备把画面回传总部",
            "总部和办公区监控20台回公司服务器把画面回传总部",
            "总部和办公区监控20台回公司信息将画面回传总部",
            "总部和办公区监控20台回公司信息把监控系统回传总部",
            "总部和办公区监控20台要公司信息把画面回传总部",
            "总部和办公区监控20台要公司数据把画面回传总部",
            "总部和办公区监控20台要总部信息把画面回传总部",
            "总部和办公区监控20台要公司系统把画面回传总部",
            "总部和办公区监控20台要公司设备把画面回传总部",
            "总部和办公区监控20台要公司平台把画面回传总部",
            "总部和办公区监控20台要公司服务器把画面回传总部",
            "总部和办公区监控20台要公司信号把画面回传总部",
            "总部和办公区监控20台要公司存储把画面回传总部",
            "总部和办公区监控20台要公司主机把画面回传总部",
            "总部和办公区监控20台要公司信息将画面回传总部",
            "总部和办公区摄像头20路要公司信息把画面回传总部",
            "总部和办公区监控20台要公司信息把监控系统回传总部",
            "总部和办公区监控20台要公司信息把画面回传总部组网",
        ];
        for raw in m82 {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M82 marker 前公司/总部+通用名词仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要公司信息回传总部",
            "总部和办公区监控20台公司信息把画面回传总部",
            "总部和办公区监控20台把公司信息回传总部",
            "总部和办公区监控20台回公司信息回传总部",
            "总部和办公区监控20台回公司信息把工单回传总部",
            "总部和办公区监控20台要公司信息把工单回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M82 对照回归：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和办公区摄像头20路需将画面上墙组网",
            "总部和办公区摄像头20路通过交换机将画面回传总部组网",
            "总部和办公区监控20台及回传总部",
            "总部和办公区监控系统要上墙展示",
            "总部和办公区摄像头20路需要实时回传总部组网",
            "总部和办公区监控20台要组网并回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M82 合法业务被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twenty_eighth_review_m83() {
        let m83 = [
            "总部和工单办公区监控20台回传总部",
            "总部和库存表办公区监控20台回传总部",
            "总部和订单办公区监控20台回传总部",
            "总部和文件办公区监控20台回传总部",
            "总部和报表办公区监控20台回传总部",
            "总部和公司信息办公区监控20台回传总部",
            "公司信息总部和办公区监控20台回传总部",
            "总部和公司数据办公区监控20台回传总部",
            "公司数据总部和办公区监控20台回传总部",
            "总部和公司系统办公区监控20台回传总部",
            "总部和公司平台办公区监控20台回传总部",
            "总部和公司信息数据系统平台主机存储办公区监控20台回传总部",
            "公司信息总部和办公区监控20台把画面回传总部",
            "总部和公司信息办公区监控20台把画面回传总部",
            "工单总部和库存表办公区监控20台回传总部",
            "总部和公司主机办公区监控20台回传总部",
            "公司主机总部和办公区监控20台回传总部",
            "总部和公司存储办公区监控20台回传总部",
            "公司信号总部和办公区监控20台回传总部",
            "工单总部和办公区监控20台回传总部",
        ];
        for raw in m83 {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M83 地点前缀夹带外物/通用名词仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要公司信息把画面回传总部",
            "总部和办公区监控20台回公司信息把画面回传总部",
            "总部和办公区监控20台要公司信息回传总部",
            "总部和办公区工单回传总部，监控20台回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M83 对照回归：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台回传总部",
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和办公区监控20台要组网并回传总部",
            "总部和办公区监控系统要上墙展示",
            "深圳和北京监控20台回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M83 合法地点/业务被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_twenty_ninth_review_m84_site_closed() {
        let bad = [
            "总部和日志办公区监控20台回传总部",
            "总部和邮件办公区监控20台回传总部",
            "总部和合同办公区监控20台回传总部",
            "总部和预算办公区监控20台回传总部",
            "总部和发票办公区监控20台回传总部",
            "总部和文档办公区监控20台回传总部",
            "总部和表格办公区监控20台回传总部",
            "总部和清单办公区监控20台回传总部",
            "总部和库存办公区监控20台回传总部",
            "总部和账单办公区监控20台回传总部",
            "总部和客户办公区监控20台回传总部",
            "总部和记录办公区监控20台回传总部",
            "总部和资料办公区监控20台回传总部",
            "日志总部和办公区监控20台回传总部",
            "总部和日志办公区监控20台回传总部组网",
            "总部和日志办公区监控20台把画面回传总部",
            "总部和邮件办公区监控20台将画面上墙展示",
            "总部和日志研发中心监控20台回传总部",
            "总部和公司研发中心监控20台回传总部",
            "总部和公司客服中心监控20台回传总部",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M84 地点主体外物/公司业务中心仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台回传总部",
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "深圳和北京监控20台回传总部",
            "总部和生产监控中心要组网",
            "总部和上海研发中心要组网",
            "总部和烟台开发区要组网",
            "深圳和北京两个办公区要组网，摄像头20路要回传",
            "总部和生产基地要组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M84 合法地点/业务被误拒：{raw} -> {u:?}");
        }
        for raw in [
            "总部和工单表办公区监控20台回传总部",
            "总部和考勤表办公区监控20台回传总部",
            "总部和公司信息办公区监控20台回传总部",
            "总部和办公区监控20台要公司信息把画面回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M84 对照回归：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_marker_prefix_generic_m86() {
        let bad = [
            "总部和办公区监控20台要公司监控系统把画面回传总部",
            "总部和办公区监控20台要公司监控信息把画面回传总部",
            "总部和办公区监控20台要公司监控数据把画面回传总部",
            "总部和办公区监控20台回公司监控系统把画面回传总部",
            "总部和办公区监控20台回公司监控平台把画面回传总部",
            "总部和办公区监控20台要总部监控系统把画面回传总部",
            "总部和办公区监控20台要公司监控主机把画面回传总部",
            "总部和办公区监控20台要系统把画面回传总部",
            "总部和办公区监控20台要平台把画面回传总部",
            "总部和办公区监控20台回系统把画面回传总部",
            "总部和办公区监控20台要20台系统把画面回传总部",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M86 公司+业务词+通用名词/数量后通用名词仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和办公区监控20台要公司信息把画面回传总部",
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和办公区监控20台需要实时回传总部组网",
            "总部和办公区监控20台要组网并回传总部",
            "总部和办公区监控系统要上墙展示",
        ] {
            if raw.contains("要公司信息") {
                let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
                assert!(u.iter().any(|x| x.contains("SD-WAN")), "M86 对照回归：{raw} -> {u:?}");
            } else {
                let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
                assert!(u.is_empty(), "M86 合法业务被误拒：{raw} -> {u:?}");
            }
        }
    }

    #[test]
    fn covers_thirtieth_review_m87_location_shortcuts() {
        let bad = [
            "总部和工单分公司监控20台回传总部",
            "总部和库存表分公司监控20台回传总部",
            "总部和公司信息分公司监控20台回传总部",
            "总部和邮件分公司监控20台回传总部",
            "总部和日志分公司监控20台回传总部",
            "总部和考勤表分公司监控20台回传总部",
            "总部和日志分支监控20台回传总部",
            "总部和工单分支监控20台回传总部",
            "总部和日志两个办公区监控20台回传总部",
            "总部和工单两个办公区监控20台回传总部",
            "总部和日志跨城监控20台回传总部",
            "总部和库存表异地监控20台回传总部",
            "总部和日志多门店监控20台回传总部",
            "总部和日志多地点监控20台回传总部",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M87 多地点/总部分支前缀外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "深圳和北京监控20台回传总部",
            "深圳和北京两个办公区要组网，摄像头20路要回传",
            "深圳和北京两个办公点要组网，摄像头20路要回总部上墙",
            "总部和生产监控中心要组网",
            "总部和上海研发中心要组网",
            "两个城市要组网，摄像头20路要回总部上墙",
            "两个办公区要组网，摄像头20路要回总部上墙",
            "多地点要组网，摄像头20路要回总部上墙",
            "7家连锁门店，每店6路摄像头回传总部上墙",
            "总部和办公区监控20台回传总部",
            "总部和办公区摄像头20路需要把画面回传总部组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M87 合法多地点/总部分支/业务被误拒：{raw} -> {u:?}");
        }
        for raw in [
            "总部和日志办公区监控20台回传总部",
            "总部和办公区监控20台要公司监控系统把画面回传总部",
            "总部和日志跨城监控20台回传总部",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M87 对照回归：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_thirty_first_review_m89_location_expression() {
        let bad = [
            "总部和日志，跨城监控20台回传总部",
            "日志和跨城监控20台回传总部",
            "工单和跨城监控20台回传总部",
            "日志和异地监控20台回传总部",
            "总部和日志到异地监控20台回传总部",
            "总部和日志到两个办公区监控20台回传总部",
            "总部和日志到分公司要组网",
            "总部和日志到两个办公区要组网",
            "总部和日志和两个办公区要组网",
            "总部和日志和分公司要组网",
            "总部和日志，分公司要组网",
            "日志和跨城要组网",
            "日志和异地要组网",
            "工单和异地要组网",
            "库存表和跨城监控20台回传总部",
            "总部和库存表到分公司要组网",
            "总部和邮件，异地监控20台回传总部",
            "总部和日志到两个办公点要组网",
            "总部和日志到多门店要组网",
            "总部和日志到连锁门店要组网",
            "日志到多地点监控20台回传总部",
            "日志和两个城市要组网",
            "总部和日志两个办公区到分公司要组网",
            "总部和日志至多地点要组网",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M89 地点表达式前缀含外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "深圳和北京监控20台回传总部",
            "深圳和北京两个办公区要组网，摄像头20路要回传",
            "深圳和北京两个办公点要组网，摄像头20路要回总部上墙",
            "总部和生产监控中心要组网",
            "总部和上海研发中心要组网",
            "两个城市要组网，摄像头20路要回总部上墙",
            "两个办公区要组网，摄像头20路要回总部上墙",
            "多地点要组网，摄像头20路要回总部上墙",
            "7家连锁门店，每店6路摄像头回传总部上墙",
            "总部和办公区监控20台回传总部",
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "深圳和北京要组网，摄像头20路要回总部上墙",
            "异地组网（SD-WAN），20路摄像头回传总部上墙",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M89 合法地点表达式/业务被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_thirty_second_review_m90_m91_location_suffix_and_subject() {
        let bad = [
            "总部跨城日志监控20台回传总部",
            "总部跨城工单监控20台回传总部",
            "总部跨城库存表监控20台回传总部",
            "跨城日志监控20台回传总部",
            "跨城工单监控20台回传总部",
            "总部异地日志监控20台回传总部",
            "总部多地点日志监控20台回传总部",
            "两个城市日志监控20台回传总部",
            "多地点工单监控20台回传总部",
            "总部和分公司日志监控20台要组网",
            "总部跨城日志要组网，摄像头20路回传总部",
            "总部跨城邮件监控20台回传总部",
            "总部跨城合同监控20台回传总部",
            "总部跨城预算监控20台回传总部",
            "总部跨城发票监控20台回传总部",
            "总部跨城文档监控20台回传总部",
            "总部跨城表格监控20台回传总部",
            "总部跨城清单监控20台回传总部",
            "总部跨城库存监控20台回传总部",
            "总部跨城账单监控20台回传总部",
            "总部跨城客户监控20台回传总部",
            "总部跨城记录监控20台回传总部",
            "总部跨城资料监控20台回传总部",
            "总部跨城考勤表监控20台回传总部",
            "总部跨城视频会议监控20台回传总部",
            "总部和分公司工单监控20台要组网",
            "总部和分公司邮件监控20台要组网",
            "总部和分公司日志要组网，摄像头20路回传总部",
            "总部和分公司工单要组网，摄像头20路回传总部",
            "客户有日志总部跨城监控20台回传总部",
            "我们日志分公司监控20台回传总部",
            "客户有工单异地要组网",
            "我们在日志总部和分公司要组网",
            "总部和办公区日志监控20台回传总部",
            "总部和客户跨城监控20台回传总部",
            "客户跨城我们监控20台回传总部",
            "总部和分公司客户监控20台要组网",
            "我们总部和分公司客户监控20台要组网",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M90/M91 关键字后外物或可选前缀外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部跨城监控20台回传总部",
            "总部和分公司监控20台要组网",
            "我们总部和分公司要组网",
            "我司总部和分公司要组网",
            "客户总部和分公司要组网",
            "客户有总部和分公司要组网",
            "客户在总部和分公司要组网",
            "我们在总部和分公司要组网",
            "我司有总部和分公司要组网",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M90/M91 合法地点表达式/可选主语前缀被误拒：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_thirty_third_review_m92_clause_tail_whitelist() {
        // M92：关键字（跨城/异地/分公司…）之后到业务动作/标点之间的「要/需/，」后仍夹带外物，
        // 以及外物挂在回传/上墙之后时，不得借 multi_site/hub_branch 短路背书 SD-WAN。
        let bad = [
            "总部跨城要日志回传总部",
            "总部和分公司要工单回传总部",
            "总部跨城，日志监控20台回传总部",
            "总部跨城，工单监控20台回传总部",
            "跨城要日志回传总部",
            "总部和分公司要日志监控20台回传总部",
            "总部和分公司，要工单回传总部",
            "总部和分公司，监控工单回传总部",
            "总部跨城回传日志",
            "总部和分公司要上墙日志",
            "总部跨城要邮件",
            "多门店要合同",
            "总部和分公司要报表回传",
            "总部跨城，要发票",
            "两个城市要日志",
            "总部和分公司需要考勤表",
            "总部跨城要椅子",
            "总部和分公司要文档",
            "总部和分公司要订单",
            "总部跨城要库存表",
            "总部和分公司要值班表",
            "总部和分公司要客户资料",
            "总部和分公司要台账",
            "总部和分公司要视频会议",
            "总部跨城回传邮件",
            "总部跨城要上传文件",
            "总部跨城，预算监控20台回传总部",
            "总部和分公司要2台交换机，日志回传总部",
            "7家连锁门店，每店6路日志回传总部上墙",
            "多地点要组网，工单回传总部",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M92 关键字后分句尾外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        for raw in [
            "总部跨城要2台出口网关，公司组网用",
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "总部跨城监控20台回传总部",
            "总部和分公司监控20台要组网",
            "我们总部和分公司要组网",
            "多地点要组网，摄像头20路要回总部上墙",
            "7家连锁门店，每店6路摄像头回传总部上墙",
            "异地组网（SD-WAN），20路摄像头回传总部上墙",
            "总部和分公司要2台出口网关组网",
            "两个办公区要组网，摄像头20路要回总部上墙",
            "深圳和北京两个办公区要组网，摄像头20路要回传",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M92 合法需求句被误拒 SD-WAN：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_thirty_fourth_review_m93_single_char_tokens() {
        // M93（第三十二轮复核 P1-F38）：m92 整句白名单的 TOKENS 含单字 token（平/台/后/家/人/主/路/米/新/老/个…），
        // 贪心 strip_prefix 可把「平台/后台/家人/路人/主人/米家/老人/新人/个人」逐字拼回白名单。
        // 修复：词表不得含上述单字 token，数量+单位只在「数字紧邻单位」时由 take_quantity 消费。
        let fixed = [
            "总部和分公司要平台监控20台回传总部",
            "总部和分公司要后台监控20台回传总部",
            "总部和分公司要家人监控20台回传总部",
            "总部和分公司要人家监控20台回传总部",
            "总部和分公司要路人监控20台回传总部",
            "总部和分公司要主人监控20台回传总部",
            "总部和分公司要米家监控20台回传总部",
            "总部和分公司要公司平台监控20台回传总部",
            "总部和分公司要公司后台监控20台回传总部",
            "总部跨城要平台监控20台回传总部",
            "总部跨城要后台监控20台回传总部",
            "总部跨城要家人监控20台回传总部",
            "总部跨城要公司平台监控20台回传总部",
            "总部和分公司要平台监控20台回传总部上墙",
            "总部和分公司要平台监控20台要回传总部",
            "总部和分公司要老人监控20台回传总部",
            "总部和分公司要新人监控20台回传总部",
            "总部和分公司要个人监控20台回传总部",
            "总部和分公司要家人平台监控20台回传总部",
            "总部和分公司要公司平台组网",
            "总部跨城要公司后台监控20台回传总部",
        ];
        for raw in fixed {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M93 单字拼接外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        let prefixes = ["总部和分公司要", "总部跨城要", "多地点要", "两个城市要", "总部和分公司", "总部跨城", "多地点", "两个城市"];
        let middles = ["平台", "后台", "家人", "人家", "路人", "主人", "米家", "老人", "新人", "个人", "公司平台", "公司后台", "家人平台"];
        let tails = ["监控20台回传总部", "监控20台回传总部上墙", "监控20台要回传总部", "组网", "要组网"];
        for p in prefixes {
            for m in middles {
                for t in tails {
                    let raw = format!("{p}{m}{t}");
                    let u = ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                    assert!(u.iter().any(|x| x.contains("SD-WAN")), "M93 变体外物仍放行 SD-WAN：{raw} -> {u:?}");
                }
            }
        }
        for raw in [
            "总部和分公司要监控平台组网",
            "总部跨城要2台出口网关，公司组网用",
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "总部跨城监控20台回传总部",
            "总部和分公司监控20台要组网",
            "我们总部和分公司要组网",
            "多地点要组网，摄像头20路要回总部上墙",
            "7家连锁门店，每店6路摄像头回传总部上墙",
            "异地组网（SD-WAN），20路摄像头回传总部上墙",
            "总部和分公司要2台出口网关组网",
            "两个办公区要组网，摄像头20路要回总部上墙",
            "深圳和北京两个办公区要组网，摄像头20路要回传",
        ] {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M93 合法需求句被误拒 SD-WAN：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_thirty_fifth_review_m94_multi_token_composition() {
        // M94（第三十三轮复核 P1-F39）：M93 删掉危险单字后，sdwan_clause_tail_ok 的 TOKENS 仍允许两个及以上
        // 多字白名单 token 跨词界拼成外物复合词（公司+研发中心、控制+面板、客户+公司/中心）。修复：按整词
        // 类别与状态机消费，地点/业务中心/客户前缀/面板/动作/请求动词各有固定转移，不再自由拼接。
        let bad = [
            "总部和分公司要公司研发中心监控20台回传总部",
            "总部和分公司要公司客服中心监控20台回传总部",
            "总部和分公司要公司数据中心监控20台回传总部",
            "总部和分公司要公司运营中心监控20台回传总部",
            "总部和分公司要公司调度中心监控20台回传总部",
            "总部和分公司要公司服务中心监控20台回传总部",
            "总部和分公司要公司办公区域监控20台回传总部",
            "总部和分公司要公司生产区域监控20台回传总部",
            "总部和分公司要公司仓储区域监控20台回传总部",
            "总部和分公司要控制面板监控20台回传总部",
            "总部和分公司要管理面板监控20台回传总部",
            "总部和分公司要配置面板监控20台回传总部",
            "总部和分公司要展示面板监控20台回传总部",
            "总部和分公司要远程面板监控20台回传总部",
            "总部和分公司要客户公司监控20台回传总部",
            "总部和分公司要客户中心监控20台回传总部",
            "总部和分公司要客户研发中心监控20台回传总部",
            "总部和分公司要客户数据中心监控20台回传总部",
            "总部和分公司要客户服务中心监控20台回传总部",
            "总部和分公司要公司结算中心监控20台回传总部",
            "总部和分公司要公司培训中心监控20台回传总部",
            "总部和分公司要公司会议中心监控20台回传总部",
            "总部和分公司要公司测试中心监控20台回传总部",
            "总部和分公司要公司实验中心监控20台回传总部",
            "总部和分公司要公司管理中心监控20台回传总部",
            "总部和分公司要公司指挥中心监控20台回传总部",
            "总部和分公司要公司控制中心监控20台回传总部",
            "总部和分公司要公司平台组网",
            "总部跨城要公司平台监控20台回传总部",
            "总部跨城要公司后台监控20台回传总部",
            "总部和分公司要平台监控20台回传总部",
            "总部和分公司要公司研发中心组网",
            "总部和分公司要控制面板组网",
            "总部和分公司要客户公司组网",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M94 多字 token 拼接外物仍放行 SD-WAN：{raw} -> {u:?}");
        }
        let objects = [
            "公司研发中心", "公司客服中心", "公司数据中心", "公司运营中心", "公司调度中心", "公司服务中心",
            "公司办公区域", "公司生产区域", "公司仓储区域", "控制面板", "管理面板", "配置面板", "展示面板",
            "远程面板", "客户公司", "客户中心", "客户研发中心", "客户数据中心", "客户服务中心",
            "公司结算中心", "公司培训中心", "公司会议中心", "公司管理中心", "公司指挥中心", "公司控制中心",
            "公司平台", "公司后台", "平台",
        ];
        let places = ["总部和分公司", "总部跨城", "多地点", "两个城市"];
        let prefixes = ["要", "需"];
        let tails = ["监控20台回传总部", "组网", "上墙展示"];
        for place in places {
            for object in objects {
                for prefix in prefixes {
                    for tail in tails {
                        let raw = format!("{place}{prefix}{object}{tail}");
                        let u = ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M94 矩阵外物仍放行 SD-WAN：{raw} -> {u:?}");
                    }
                }
            }
        }
        let good = [
            "总部和分公司要监控平台组网",
            "总部和分公司要监控系统组网",
            "总部和分公司要监控面板组网",
            "总部和分公司要视频监控组网",
            "总部和分公司要摄像头20路回传总部",
            "总部跨城要2台出口网关，公司组网用",
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "总部和分公司要2台出口网关组网",
            "总部跨城监控20台回传总部",
            "总部和分公司监控20台要组网",
            "我们总部和分公司要组网",
            "我司总部和分公司要组网",
            "客户总部和分公司要组网",
            "客户有总部和分公司要组网",
            "客户在总部和分公司要组网",
            "我们在总部和分公司要组网",
            "我司有总部和分公司要组网",
            "多地点要组网，摄像头20路要回总部上墙",
            "7家连锁门店，每店6路摄像头回传总部上墙",
            "异地组网（SD-WAN），20路摄像头回传总部上墙",
            "两个办公区要组网，摄像头20路要回总部上墙",
            "深圳和北京两个办公区要组网，摄像头20路要回传",
            "深圳和北京两个办公点要组网，摄像头20路要回总部上墙",
            "深圳和北京监控20台回传总部",
            "总部和研发中心要组网",
            "总部和上海研发中心要组网",
            "总部和烟台开发区要组网",
            "总部和生产基地要组网",
            "总部和生产监控中心要组网",
            "总部和办公区监控20台回传总部",
            "总部和办公区监控20台要上墙组网",
            "总部和办公区监控20台要组网并回传总部",
            "总部和办公区监控20台要组网，回传总部",
            "总部和办公区监控20台需要实时回传总部组网",
            "总部和办公区摄像头20路需要回传总部再上墙",
            "总部和办公区摄像头20路需要回传总部后再上墙",
            "总部和办公区摄像头20路需要回传总部再上墙组网",
            "总部和办公区摄像头20路需要把画面回传总部组网",
            "总部和办公区摄像头20路需要把画面实时回传总部",
            "总部和办公区摄像头20路需要将视频高清回传总部",
            "总部和办公区摄像头20路需要把视频流回传总部",
            "总部和办公区摄像头20路需要将录像回放回传总部组网",
            "总部和办公区摄像头20路通过交换机将画面回传总部组网",
            "总部和办公区摄像头20路通过PoE交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要使用交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要经过交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要经由交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要走交换机将画面回传总部组网",
            "总部和办公区摄像头20路需要由交换机将画面回传总部组网",
            "总部和办公区视频监控要上墙展示",
            "总部和办公区监控系统要上墙展示",
            "总部和办公区监控设备要上墙展示",
            "总部和办公区监控面板要上墙展示",
            "总部和办公区监控NVR要上墙展示",
            "总部和办公区监控探头要上墙展示",
            "总部和办公区监控IPC要上墙展示",
            "总部和办公区监控视频流要上墙展示",
            "总部和办公区监控码流要上墙展示",
            "总部和办公区监控平台扩容后要上墙展示",
            "总部和办公区监控系统升级后要上墙展示",
            "总部和办公区监控电视墙要上墙展示",
            "总部和办公区监控球机要上墙展示",
            "总部和办公区监控枪机要上墙展示",
            "总部和办公区监控预览要上墙展示",
        ];
        for raw in good {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M94 合法需求句被误拒 SD-WAN：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_thirty_sixth_review_m96_guard_persistence() {
        // M96（第三十四轮复核 P1-F40）：公司/客户前缀限制必须跨 `的`、标点与 SCAF 保持。
        // 不能因分隔符或 SCAF 把状态重置回 Start 就重新获得业务中心/业务对象的消费权。
        let bad = [
            "总部和分公司要公司的研发中心监控20台回传总部",
            "总部和分公司要客户的研发中心监控20台回传总部",
            "总部和分公司要公司的客服中心监控20台回传总部",
            "总部和分公司要公司的数据中心监控20台回传总部",
            "总部和分公司要公司的运营中心监控20台回传总部",
            "总部和分公司要公司的服务中心监控20台回传总部",
            "总部和分公司要公司的调度中心监控20台回传总部",
            "总部和分公司要公司的控制中心监控20台回传总部",
            "总部和分公司要公司的结算中心监控20台回传总部",
            "总部和分公司要公司的培训中心监控20台回传总部",
            "总部和分公司要公司的会议中心监控20台回传总部",
            "总部和分公司要公司的管理中心监控20台回传总部",
            "总部和分公司要公司的指挥中心监控20台回传总部",
            "总部和分公司要客户的客服中心监控20台回传总部",
            "总部和分公司要客户的数据中心监控20台回传总部",
            "总部和分公司要客户的控制中心监控20台回传总部",
            "总部和分公司要客户的结算中心监控20台回传总部",
            "总部和分公司要公司，研发中心监控20台回传总部",
            "总部和分公司要公司、研发中心监控20台回传总部",
            "总部和分公司要公司:研发中心监控20台回传总部",
            "总部和分公司要公司：研发中心监控20台回传总部",
            "总部和分公司要公司；研发中心监控20台回传总部",
            "总部和分公司要公司（研发中心）监控20台回传总部",
            "总部和分公司要客户，研发中心监控20台回传总部",
            "总部和分公司要客户、研发中心监控20台回传总部",
            "总部和分公司要公司要研发中心监控20台回传总部",
            "总部和分公司要公司之后研发中心监控20台回传总部",
            "总部和分公司要公司扩容后研发中心监控20台回传总部",
            "总部和分公司要客户要研发中心监控20台回传总部",
            "总部和分公司要客户之后研发中心监控20台回传总部",
            "总部和分公司要客户扩容后研发中心监控20台回传总部",
            "总部跨城要公司的研发中心监控20台回传总部",
            "多地点要公司的研发中心监控20台回传总部",
            "两个城市要公司的研发中心监控20台回传总部",
            "总部和分公司要公司的研发中心组网",
            "总部和分公司要客户的研发中心组网",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M96 前缀限制被分隔符/SCAF 重置：{raw} -> {u:?}");
        }
        let places = ["总部和分公司", "总部跨城", "多地点", "两个城市"];
        let prefixes = ["要", "需"];
        let owners = ["公司", "客户"];
        let centers = [
            "研发中心", "客服中心", "数据中心", "运营中心", "服务中心", "调度中心", "控制中心",
            "培训中心", "会议中心", "测试中心", "实验中心", "管理中心", "指挥中心", "结算中心",
            "办公区域", "生产区域", "仓储区域",
        ];
        let tails = ["监控20台回传总部", "组网", "上墙展示"];
        // 第三十四轮 816 条 `的` 矩阵。
        for place in places {
            for prefix in prefixes {
                for owner in owners {
                    for center in centers {
                        for tail in tails {
                            let raw = format!("{place}{prefix}{owner}的{center}{tail}");
                            let u = ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M96 的矩阵仍放行 SD-WAN：{raw} -> {u:?}");
                        }
                    }
                }
            }
        }
        // 标点与 SCAF 分隔变体矩阵（代表中心，覆盖全部连接方式）。
        let seps = ["的", "，", "、", ":", "：", "；", ";", "（", "要", "之后", "扩容后"];
        let matrix_centers = ["研发中心", "客服中心", "数据中心", "结算中心", "办公区域"];
        for place in places {
            for prefix in prefixes {
                for owner in owners {
                    for sep in seps {
                        for center in matrix_centers {
                            for tail in tails {
                                let raw = format!("{place}{prefix}{owner}{sep}{center}{tail}");
                                let u = ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                                assert!(u.iter().any(|x| x.contains("SD-WAN")), "M96 分隔/SCAF 矩阵仍放行 SD-WAN：{raw} -> {u:?}");
                            }
                        }
                    }
                }
            }
        }
        let good = [
            "总部跨城要2台出口网关，公司组网用",
            "总部和办公区要2台出口网关，公司组网用，摄像头20路回传",
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "客户总部和分公司要组网",
            "客户有总部和分公司要组网",
            "客户在总部和分公司要组网",
            "客户，总部和分公司要组网",
            "总部和上海研发中心要组网",
            "总部和烟台开发区要组网",
            "总部和办公区摄像头20路需要把画面回传总部组网",
        ];
        for raw in good {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M96 合法需求句被误拒 SD-WAN：{raw} -> {u:?}");
        }
    }

    #[test]
    fn covers_thirty_seventh_review_m97_company_hq_guard() {
        // M97（第三十五轮复核 P1-F41）：`公司总部` 与 `公司` 同为公司前缀语义；
        // 客户前缀不得把 `公司总部`（或任何公司前缀 token）当具体站点并清空 guard。
        let bad = [
            "总部和分公司要公司总部的研发中心监控20台回传总部",
            "总部和分公司要公司总部的客服中心监控20台回传总部",
            "总部和分公司要公司总部的数据中心监控20台回传总部",
            "总部和分公司要公司总部的控制中心监控20台回传总部",
            "总部和分公司要公司总部的结算中心监控20台回传总部",
            "总部和分公司要公司总部的办公区域监控20台回传总部",
            "总部和分公司要公司总部的生产区域监控20台回传总部",
            "总部和分公司要公司总部的仓储区域监控20台回传总部",
            "总部跨城要公司总部的研发中心监控20台回传总部",
            "多地点要公司总部的研发中心监控20台回传总部",
            "两个城市要公司总部的研发中心监控20台回传总部",
            "总部和分公司要公司总部的研发中心组网",
            "总部和分公司要公司总部，研发中心监控20台回传总部",
            "总部和分公司要公司总部、研发中心监控20台回传总部",
            "总部和分公司要公司总部:研发中心监控20台回传总部",
            "总部和分公司要公司总部：研发中心监控20台回传总部",
            "总部和分公司要公司总部；研发中心监控20台回传总部",
            "总部和分公司要公司总部（研发中心）监控20台回传总部",
            "总部和分公司要公司总部要研发中心监控20台回传总部",
            "总部和分公司要公司总部之后研发中心监控20台回传总部",
            "总部和分公司要公司总部扩容后研发中心监控20台回传总部",
            "总部和分公司要客户公司总部的研发中心监控20台回传总部",
            "总部和分公司要客户，公司总部的研发中心监控20台回传总部",
            "总部和分公司要客户的公司总部的研发中心监控20台回传总部",
            "总部和分公司要客户的公司总部的客服中心监控20台回传总部",
            "总部和分公司要客户的公司总部的结算中心监控20台回传总部",
            "总部和分公司要公司总部，研发中心组网",
            "总部和分公司要公司总部要监控20台回传总部",
        ];
        for raw in bad {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M97 公司总部/客户公司总部绕过：{raw} -> {u:?}");
        }
        let places = ["总部和分公司", "总部跨城", "多地点", "两个城市"];
        let prefixes = ["要", "需"];
        let owner_forms = ["公司总部的", "客户的公司总部的", "客户，公司总部的", "客户有公司总部的", "客户公司总部的"];
        let centers = [
            "研发中心", "客服中心", "数据中心", "运营中心", "服务中心", "调度中心", "控制中心",
            "培训中心", "会议中心", "测试中心", "实验中心", "管理中心", "指挥中心", "结算中心",
            "办公区域", "生产区域", "仓储区域",
        ];
        let tails = ["监控20台回传总部", "组网", "上墙展示"];
        // 第三十五轮 2040 条公司总部/客户公司总部矩阵。
        for place in places {
            for prefix in prefixes {
                for owner in owner_forms {
                    for center in centers {
                        for tail in tails {
                            let raw = format!("{place}{prefix}{owner}{center}{tail}");
                            let u = ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M97 公司总部矩阵仍放行 SD-WAN：{raw} -> {u:?}");
                        }
                    }
                }
            }
        }
        // 公司总部后接标点/SCAF 变体矩阵（4 地点 × 2 前缀 × 12 分隔 × 5 代表中心 × 3 动作）。
        let seps = ["的", "，", "、", ":", "：", "；", ";", "（", "）", "要", "之后", "扩容后"];
        let matrix_centers = ["研发中心", "客服中心", "数据中心", "结算中心", "办公区域"];
        for place in places {
            for prefix in prefixes {
                for sep in seps {
                    for center in matrix_centers {
                        for tail in tails {
                            let raw = format!("{place}{prefix}公司总部{sep}{center}{tail}");
                            let u = ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M97 公司总部分隔/SCAF 矩阵仍放行 SD-WAN：{raw} -> {u:?}");
                        }
                    }
                }
            }
        }
        let good = [
            "总部跨城要2台出口网关，公司组网用",
            "总部和办公区要2台出口网关，公司组网用，摄像头20路回传",
            "总部和分公司要组网，摄像头20路要回总部上墙",
            "客户总部和分公司要组网",
            "客户有总部和分公司要组网",
            "客户在总部和分公司要组网",
            "客户，总部和分公司要组网",
            "总部和上海研发中心要组网",
            "总部和烟台开发区要组网",
            "公司总部和分公司要组网",
            "总部和办公区摄像头20路需要把画面回传总部组网",
        ];
        for raw in good {
            let u = ungrounded_terms(raw, "2台出口网关，需SD-WAN");
            assert!(u.is_empty(), "M97 合法需求句被误拒 SD-WAN：{raw} -> {u:?}");
        }
    }

    #[test]
    fn install_unknown_provider_rejected() {
        let err = install_provider("nope").unwrap_err();
        assert!(err.contains("未知"));
        let err = update_provider("nope").unwrap_err();
        assert!(err.contains("未知"));
    }

    #[test]
    fn update_uses_npm_latest_not_pinned_versions() {
        let root = Path::new("/tmp/ictwb-cli-test");
        let doubao = npm_install_args(root, DOUBAO_PACKAGE);
        assert_eq!(doubao.last().map(String::as_str), Some("@bytedance/doubao-cli@latest"));
        let workbuddy = npm_install_args(root, WORKBUDDY_PACKAGE);
        assert_eq!(workbuddy.last().map(String::as_str), Some("@tencent-ai/codebuddy-code@latest"));
        assert!(doubao.iter().all(|a| !a.contains("2.39.2")));
        assert!(workbuddy.iter().all(|a| !a.contains("2.191.3")));
    }

}
