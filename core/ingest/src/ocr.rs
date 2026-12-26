//! 本地图片 OCR（M3 解析栈，D-626 / D-888）。
//!
//! 边界（R-15 / R-21）：
//! - 三端统一首选随包 **PP-OCRv6（qppocr 纯 Rust 推理）**，模型来自 PaddleOCR（Apache-2.0），
//!   随应用包分发，**无网络、无 Token、无云端兜底**；B 版统一使用随包 PP-OCR，
//!   不再接入 macOS Vision OCR；模型缺失或格式不支持时回退本地 Tesseract TSV（开发/旧包兼容）。
//! - 负责把图片识别成文字与坐标，由上层（`doc.rs`）按坐标重建表格并做可归槽判定；
//!   重建不出结构时如实按缺口处理。
//! - 设备照片 / 拓扑图没有表格行列，不会进入自动结构化逻辑。

use std::fmt;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

/// 本地 OCR 语言包：简体中文 + 英文（用户 2026-12-17 拍板先够用）。
pub const OCR_LANGS: &str = "chi_sim+eng";

/// 本地 Tesseract 可执行文件覆盖项（开发期 Homebrew / M5 随包打包都可指定）。
pub const OCR_BIN_ENV: &str = "ICTWB_TESSERACT_BIN";

/// 随包 PP-OCR 模型目录覆盖项（目录下需有 `small/{det,rec}.onnx` 与 `dict.txt`）。
pub const PPOCR_MODELS_DIR_ENV: &str = "ICTWB_PPOCR_MODELS_DIR";

/// Tauri 运行时通过 `resource_dir()` 解析出的随包模型目录（B 版 setup 注入）。
static CONFIGURED_PPOCR_MODELS_DIR: OnceLock<PathBuf> = OnceLock::new();

/// 壳层注入随包 PP-OCR 模型目录（只写一次；B 版 Tauri setup 调用）。
pub fn configure_ppocr_models_dir(dir: PathBuf) {
    let _ = CONFIGURED_PPOCR_MODELS_DIR.set(dir);
}

/// PP-OCR 模型目录是否齐全（small 档 det/rec + 字典）。
pub fn ppocr_models_dir_is_complete(dir: &Path) -> bool {
    dir.join("small/det.onnx").is_file()
        && dir.join("small/rec.onnx").is_file()
        && (dir.join("dict.txt").is_file() || dir.join("small/dict.txt").is_file())
}

/// 随包 PP-OCR 模型目录（相对可执行文件布局）：
/// - macOS `.app`：`Contents/MacOS/<exe>` → `../Resources/ppocr`
/// - Tauri 开发/Windows：`<exe_dir>/ppocr`
/// - 兼容 `<exe_dir>/resources/ppocr`
pub fn bundled_ppocr_models_dir(exe_dir: &Path) -> Option<PathBuf> {
    [
        exe_dir.join("../Resources/ppocr"),
        exe_dir.join("ppocr"),
        exe_dir.join("resources/ppocr"),
    ]
    .into_iter()
    .find(|p| ppocr_models_dir_is_complete(p))
    .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
}

/// 解析 PP-OCR 模型目录：环境变量 > 壳层注入 > 相对可执行文件随包布局。
pub fn ppocr_models_dir() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os(PPOCR_MODELS_DIR_ENV) {
        if !v.is_empty() {
            return Some(PathBuf::from(v));
        }
    }
    if let Some(dir) = CONFIGURED_PPOCR_MODELS_DIR.get() {
        if ppocr_models_dir_is_complete(dir) {
            return Some(dir.clone());
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .and_then(|dir| bundled_ppocr_models_dir(&dir))
}

/// 一条本地 OCR 文字观察（图片像素坐标，top 向下）。
#[derive(Debug, Clone, PartialEq)]
pub struct OcrObservation {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub confidence: f32,
    pub text: String,
}

/// 扫描 PDF 逐页栅格化倍率（1.0 = 72 DPI；2.0 ≈ 144 DPI，足以让本地 Tesseract 认出中文）。
/// 不读配置文件：纯 Rust 栅格化只做本地临时内存页图，不落盘。
pub const PDF_RENDER_SCALE: f32 = 2.0;

/// Tesseract 直接支持、且本路径接受的图片扩展名（小写比较）。
const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp", "pnm", "pbm", "pgm", "ppm",
];

/// 判断路径是否是本路径支持的图片文件（只看扩展名；内容坏了由 Tesseract 报错）。
pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| IMAGE_EXTS.contains(&e.as_str()))
}

/// 解析本地 Tesseract 可执行文件（M5 / D-778 随包内置）：
/// 1. `ICTWB_TESSERACT_BIN` 显式覆盖；
/// 2. 随包内置布局（相对当前可执行文件）：
///    - macOS `.app`：`Contents/MacOS/<exe>` → `../Resources/tesseract/bin/tesseract`
///    - 通用：`<exe_dir>/tesseract/bin/tesseract`、`<exe_dir>/tesseract`
/// 3. 都找不到才退回 PATH 里的 `tesseract`。
pub fn bundled_tesseract_bin(exe_dir: &Path) -> Option<PathBuf> {
    let candidates = [
        exe_dir.join("../Resources/tesseract/bin/tesseract"),
        exe_dir.join("tesseract/bin/tesseract"),
        exe_dir.join("tesseract"),
    ];
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
}

/// 纯函数决策（便于单测）：有显式覆盖用覆盖，否则有随包用随包，先最后退回 PATH。
pub fn choose_tesseract_bin(env_val: Option<std::ffi::OsString>, bundled: Option<PathBuf>) -> PathBuf {
    match env_val {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => bundled.unwrap_or_else(|| PathBuf::from("tesseract")),
    }
}

pub fn tesseract_bin() -> PathBuf {
    let bundled = std::env::current_exe().ok().and_then(|exe| {
        let dir = exe.parent()?.to_path_buf();
        bundled_tesseract_bin(&dir)
    });
    choose_tesseract_bin(std::env::var_os(OCR_BIN_ENV), bundled)
}

/// 随包布局的 tessdata 目录（`<bundle>/share/tessdata`，需含至少一个 traineddata）。
pub fn bundled_tessdata_dir(bin: &Path) -> Option<PathBuf> {
    let dir = bin.parent()?.parent()?.join("share/tessdata");
    let has_data = std::fs::read_dir(&dir).ok()?.flatten().any(|e| {
        e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| x == "traineddata")
    });
    has_data.then_some(dir)
}

/// 给本地 Tesseract 子进程设置随包 tessdata（仅在调用方未显式设 `TESSDATA_PREFIX` 时）。
fn apply_tessdata_env(cmd: &mut Command, bin: &Path) {
    if std::env::var_os("TESSDATA_PREFIX").is_none() {
        if let Some(dir) = bundled_tessdata_dir(bin) {
            cmd.env("TESSDATA_PREFIX", dir);
        }
    }
}

/// 本地 OCR 错误。没有任何「改用云端」的分支。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrError {
    /// 找不到本地可执行文件 / 无法启动（不是 OCR 结果为空）。
    Unavailable { bin: String, detail: String },
    /// Tesseract 启动失败 / 返回非零。
    Failed { bin: String, code: Option<i32>, detail: String },
    /// 本地 PDF 栅格化失败（文件读不了 / 结构损坏 / 页图编码失败）。
    Rasterize { detail: String },
    /// 本地 PP-OCR（随包模型）加载或推理失败。
    PpOcr { detail: String },
}

impl fmt::Display for OcrError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OcrError::Unavailable { bin, detail } => write!(
                f,
                "找不到或无法启动本地 Tesseract（{bin}）：{detail}；请安装本地 Tesseract + chi_sim/eng 语言包，或用 {OCR_BIN_ENV} 指定本地可执行文件（不会改用云端 OCR）"
            ),
            OcrError::Failed { bin, code, detail } => write!(
                f,
                "本地 Tesseract（{bin}）识别失败（退出码 {}）：{detail}（不会改用云端 OCR）",
                code.map(|c| c.to_string()).unwrap_or_else(|| "信号终止".to_string())
            ),
            OcrError::Rasterize { detail } => write!(
                f,
                "本地 PDF 栅格化失败：{detail}（无网络 / 无云端兜底）"
            ),
            OcrError::PpOcr { detail } => write!(
                f,
                "本地 PP-OCR 识别失败：{detail}（无网络 / 无云端兜底）"
            ),
        }
    }
}

impl std::error::Error for OcrError {}

/// 调用指定的本地 Tesseract 识别一张图片，返回**原始文本**（不重建表格结构）。
pub fn ocr_image_with_bin(path: &Path, bin: &Path) -> Result<String, OcrError> {
    let bin_s = bin.display().to_string();
    let mut cmd = Command::new(bin);
    cmd.arg(path).arg("stdout").arg("-l").arg(OCR_LANGS);
    apply_tessdata_env(&mut cmd, bin);
    let out = cmd
        .output()
        .map_err(|e| OcrError::Unavailable { bin: bin_s.clone(), detail: e.to_string() })?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let detail = if detail.is_empty() { "无 stderr 输出".to_string() } else { detail };
        return Err(OcrError::Failed { bin: bin_s, code: out.status.code(), detail });
    }
    let text = String::from_utf8_lossy(&out.stdout).replace('\u{000c}', "");
    Ok(text.trim().to_string())
}

/// 用默认本地 Tesseract 识别图片。
pub fn ocr_image(path: &Path) -> Result<String, OcrError> {
    ocr_image_with_bin(path, &tesseract_bin())
}

/// 把内存中的 PNG 页图通过 stdin 交给本地 Tesseract，返回**原始文本**。
/// 不写临时文件，因此不会留下需要清理的中间图。
pub fn ocr_image_bytes_with_bin(png: &[u8], bin: &Path) -> Result<String, OcrError> {
    let bin_s = bin.display().to_string();
    let mut cmd = Command::new(bin);
    cmd.arg("stdin")
        .arg("stdout")
        .arg("-l")
        .arg(OCR_LANGS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_tessdata_env(&mut cmd, bin);
    let mut child = cmd
        .spawn()
        .map_err(|e| OcrError::Unavailable { bin: bin_s.clone(), detail: e.to_string() })?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| OcrError::Unavailable { bin: bin_s.clone(), detail: "无法打开 tesseract stdin".to_string() })?;
    let data = png.to_vec();
    // 写 stdin 与等输出并行，避免大图把管道写满造成互等。
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&data);
    });
    let out = child
        .wait_with_output()
        .map_err(|e| OcrError::Unavailable { bin: bin_s.clone(), detail: e.to_string() })?;
    let _ = writer.join();
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let detail = if detail.is_empty() { "无 stderr 输出".to_string() } else { detail };
        return Err(OcrError::Failed { bin: bin_s, code: out.status.code(), detail });
    }
    let text = String::from_utf8_lossy(&out.stdout).replace('\u{000c}', "");
    Ok(text.trim().to_string())
}

/// 用默认本地 Tesseract 识别内存中的 PNG 页图。
pub fn ocr_image_bytes(png: &[u8]) -> Result<String, OcrError> {
    ocr_image_bytes_with_bin(png, &tesseract_bin())
}

/// 用指定的本地 Tesseract 以 TSV 模式识别图片，按文本行合并成文字观察（带坐标）。
pub fn tesseract_tsv_observations_with_bin(
    path: &Path,
    bin: &Path,
) -> Result<Vec<OcrObservation>, OcrError> {
    let bin_s = bin.display().to_string();
    let mut cmd = Command::new(bin);
    cmd.arg(path)
        .arg("stdout")
        .arg("-l")
        .arg(OCR_LANGS)
        .arg("--psm")
        .arg("11")
        .arg("tsv");
    apply_tessdata_env(&mut cmd, bin);
    let out = cmd
        .output()
        .map_err(|e| OcrError::Unavailable { bin: bin_s.clone(), detail: e.to_string() })?;
    if !out.status.success() {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let detail = if detail.is_empty() { "无 stderr 输出".to_string() } else { detail };
        return Err(OcrError::Failed { bin: bin_s, code: out.status.code(), detail });
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(parse_tesseract_tsv(&stdout))
}

/// 把 Tesseract TSV 的词级输出按 `(block, par, line)` 合并成行级文字观察（纯函数）。
pub fn parse_tesseract_tsv(stdout: &str) -> Vec<OcrObservation> {
    struct LineAcc {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        conf_sum: f32,
        conf_n: f32,
        words: Vec<(usize, String)>,
    }
    let mut lines: std::collections::BTreeMap<(i32, i32, i32), LineAcc> =
        std::collections::BTreeMap::new();
    for (idx, line) in stdout.lines().enumerate() {
        if idx == 0 || line.trim().is_empty() {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 12 || cols[0].trim() != "5" {
            continue;
        }
        let text = cols[11].trim();
        if text.is_empty() {
            continue;
        }
        let parse_i32 = |s: &str| s.trim().parse::<i32>().ok();
        let (Some(block), Some(par), Some(line_no), Some(word_no)) = (
            parse_i32(cols[2]),
            parse_i32(cols[3]),
            parse_i32(cols[4]),
            parse_i32(cols[5]),
        ) else {
            continue;
        };
        let (Ok(left), Ok(top), Ok(width), Ok(height), Ok(conf)) = (
            cols[6].trim().parse::<f32>(),
            cols[7].trim().parse::<f32>(),
            cols[8].trim().parse::<f32>(),
            cols[9].trim().parse::<f32>(),
            cols[10].trim().parse::<f32>(),
        ) else {
            continue;
        };
        let acc = lines.entry((block, par, line_no)).or_insert_with(|| LineAcc {
            left: left,
            top: top,
            right: left + width,
            bottom: top + height,
            conf_sum: 0.0,
            conf_n: 0.0,
            words: Vec::new(),
        });
        acc.left = acc.left.min(left);
        acc.top = acc.top.min(top);
        acc.right = acc.right.max(left + width);
        acc.bottom = acc.bottom.max(top + height);
        if conf >= 0.0 {
            acc.conf_sum += conf;
            acc.conf_n += 1.0;
        }
        acc.words.push((word_no.max(0) as usize, text.to_string()));
    }
    lines
        .into_values()
        .map(|mut acc| {
            acc.words.sort_by_key(|(n, _)| *n);
            let text = acc
                .words
                .iter()
                .map(|(_, w)| w.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            OcrObservation {
                left: acc.left,
                top: acc.top,
                width: (acc.right - acc.left).max(1.0),
                height: (acc.bottom - acc.top).max(1.0),
                confidence: if acc.conf_n > 0.0 {
                    acc.conf_sum / acc.conf_n / 100.0
                } else {
                    0.0
                },
                text,
            }
        })
        .filter(|o| !o.text.trim().is_empty())
        .collect()
}

/// 把 qppocr 的文字行转换成统一的 `OcrObservation`（坐标取四角点外接框，原图像素空间）。
pub fn qppocr_lines_to_observations(lines: &[qppocr::TextLine]) -> Vec<OcrObservation> {
    lines
        .iter()
        .filter_map(|line| {
            let text = line.text.trim().replace(['\n', '\r'], " ");
            if text.is_empty() {
                return None;
            }
            let min_x = line.pts.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
            let max_x = line.pts.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max);
            let min_y = line.pts.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
            let max_y = line.pts.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
            Some(OcrObservation {
                left: min_x,
                top: min_y,
                width: (max_x - min_x).max(1.0),
                height: (max_y - min_y).max(1.0),
                confidence: line.confidence,
                text,
            })
        })
        .collect()
}

/// 进程级 PP-OCR 引擎缓存：qppocr `Engine` 一次构造可多次复用且 `&self` 并发安全，
/// 避免每张图重复加载约 30MB 模型（之前每次识别都新建引擎）。
static PPOCR_ENGINES: OnceLock<Mutex<HashMap<PathBuf, Arc<qppocr::Engine>>>> = OnceLock::new();

fn ppocr_engines() -> &'static Mutex<HashMap<PathBuf, Arc<qppocr::Engine>>> {
    PPOCR_ENGINES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ppocr_engine(models_dir: &Path) -> Result<Arc<qppocr::Engine>, OcrError> {
    let key = std::fs::canonicalize(models_dir).unwrap_or_else(|_| models_dir.to_path_buf());
    if let Some(engine) = ppocr_engines()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned()
    {
        return Ok(engine);
    }
    let engine = Arc::new(
        qppocr::Engine::builder()
            .tier(qppocr::Tier::Small)
            .preset(qppocr::Preset::Accuracy)
            .build(&key)
            .map_err(|e| OcrError::PpOcr {
                detail: format!("加载随包模型失败（{}）：{e}", models_dir.display()),
            })?,
    );
    ppocr_engines()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, Arc::clone(&engine));
    Ok(engine)
}

/// 应用启动时后台预热随包 PP-OCR 引擎，把首帧模型加载挪出用户拖拽路径。
/// B 版统一走内置 PP-OCR；模型缺失时静默返回，由调用路径如实报缺口。
pub fn prewarm_ocr() {
    if let Some(dir) = ppocr_models_dir() {
        let _ = ppocr_engine(&dir);
    }
}

fn ppocr_model_error(e: qppocr::Error, models_dir: &Path) -> OcrError {
    OcrError::PpOcr {
        detail: format!("模型目录 {}：{e}", models_dir.display()),
    }
}

/// 用指定模型目录的随包 PP-OCR 识别图片文件，返回带坐标的文字观察。
pub fn ppocr_observations_with_dir(
    path: &Path,
    models_dir: &Path,
) -> Result<Vec<OcrObservation>, OcrError> {
    let engine = ppocr_engine(models_dir)?;
    let out = engine
        .run_image_file(path)
        .map_err(|e| ppocr_model_error(e, models_dir))?;
    Ok(qppocr_lines_to_observations(&out.lines))
}

/// 用指定模型目录的随包 PP-OCR 识别内存图片字节（PNG 页图等）。
pub fn ppocr_observations_bytes_with_dir(
    bytes: &[u8],
    models_dir: &Path,
) -> Result<Vec<OcrObservation>, OcrError> {
    let engine = ppocr_engine(models_dir)?;
    let out = engine
        .run_image_bytes(bytes)
        .map_err(|e| ppocr_model_error(e, models_dir))?;
    Ok(qppocr_lines_to_observations(&out.lines))
}

fn observations_text(obs: &[OcrObservation]) -> String {
    obs.iter()
        .map(|o| o.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 旧回退链：本地 Tesseract TSV（统一首选随包 PP-OCR，不再接 Vision）。
fn legacy_ocr_image_observations(path: &Path) -> Result<Vec<OcrObservation>, OcrError> {
    tesseract_tsv_observations_with_bin(path, &tesseract_bin())
}

/// 识别图片文字及坐标：B 版统一首选随包 PP-OCRv6（qppocr 纯 Rust，离线），
/// 模型缺失/格式不支持时回退本地 Tesseract TSV（无网络 / 无 Token）。
pub fn ocr_image_observations(path: &Path) -> Result<Vec<OcrObservation>, OcrError> {
    let mut ppocr_err: Option<OcrError> = None;
    if let Some(dir) = ppocr_models_dir() {
        match ppocr_observations_with_dir(path, &dir) {
            Ok(obs) if !obs.is_empty() => return Ok(obs),
            Ok(_) => {}
            Err(e) => ppocr_err = Some(e),
        }
    }
    match legacy_ocr_image_observations(path) {
        Ok(obs) if !obs.is_empty() => Ok(obs),
        Ok(obs) => {
            if let Some(e) = ppocr_err {
                Err(e)
            } else {
                Ok(obs)
            }
        }
        Err(legacy_err) => {
            if let Some(e) = ppocr_err {
                Err(e)
            } else {
                Err(legacy_err)
            }
        }
    }
}

/// 识别内存图片字节（PNG 页图）的纯文本：有随包 PP-OCR 时优先走它，否则 Tesseract stdin。
pub fn ocr_image_bytes_text(png: &[u8]) -> Result<String, OcrError> {
    if let Some(dir) = ppocr_models_dir() {
        let obs = ppocr_observations_bytes_with_dir(png, &dir)?;
        return Ok(observations_text(&obs));
    }
    ocr_image_bytes_with_bin(png, &tesseract_bin())
}

/// 检查一页按 `PDF_RENDER_SCALE` 缩放后的像素尺寸是否在 hayro/vello 的 u16 可表示范围内。
/// 这是库结构边界（1–65535 px），不是业务阈值：避免 `hayro::render` 把超大浮点尺寸
/// 静默 cast 成 u16 上限后直接申请十几 GB 位图。像素面积/页数上限属决策值，不在此硬编码。
fn checked_page_px(page_no: usize, width_pt: f32, height_pt: f32) -> Result<(u16, u16), OcrError> {
    let w = width_pt * PDF_RENDER_SCALE;
    let h = height_pt * PDF_RENDER_SCALE;
    let max = u16::MAX as f32;
    if !w.is_finite() || !h.is_finite() || w < 1.0 || h < 1.0 || w > max || h > max {
        return Err(OcrError::Rasterize {
            detail: format!(
                "第 {page_no} 页渲染尺寸 {w}×{h} px 超出可表示范围（1–65535 px）"
            ),
        });
    }
    Ok((w as u16, h as u16))
}

/// 扫描 PDF 逐页栅格化（纯 Rust hayro）：把每一页在内存渲染成白底 PNG 后立刻交给回调，
/// 回调返回后该页 PNG 即释放，因此峰值内存只与单页有关、不随总页数累积。
/// 不落盘、不联网、不带模型权重；`on_page` 的页码从 1 开始；返回处理的总页数。
pub fn with_rasterized_pdf_pages<F>(path: &Path, mut on_page: F) -> Result<usize, OcrError>
where
    F: FnMut(usize, &[u8]) -> Result<(), OcrError>,
{
    let bytes = std::fs::read(path)
        .map_err(|e| OcrError::Rasterize { detail: format!("读取 PDF 失败：{e}") })?;
    let pdf = hayro::hayro_syntax::Pdf::new(bytes)
        .map_err(|e| OcrError::Rasterize { detail: format!("PDF 结构无法解析：{e}") })?;
    if pdf.pages().is_empty() {
        return Err(OcrError::Rasterize { detail: "PDF 没有任何页面".to_string() });
    }
    let cache = hayro::RenderCache::new();
    let interpreter = hayro::hayro_interpret::InterpreterSettings::default();
    let render_settings = hayro::RenderSettings::default();
    let pixmap_settings = hayro::PixmapSettings {
        x_scale: PDF_RENDER_SCALE,
        y_scale: PDF_RENDER_SCALE,
        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
    };
    let mut count = 0usize;
    for page in pdf.pages().iter() {
        count += 1;
        let (w_pt, h_pt) = page.render_dimensions();
        checked_page_px(count, w_pt, h_pt)?;
        let pixmap = hayro::render(
            page,
            &cache,
            &interpreter,
            &render_settings,
            &pixmap_settings,
        );
        let png = pixmap
            .into_png()
            .map_err(|e| OcrError::Rasterize { detail: format!("第 {count} 页 PNG 编码失败：{e}") })?;
        on_page(count, &png)?;
        drop(png);
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_ext_whitelist_is_case_insensitive_and_excludes_documents() {
        assert!(is_supported_image(Path::new("scan.PNG")));
        assert!(is_supported_image(Path::new("photo.jpeg")));
        assert!(is_supported_image(Path::new("a.tif")));
        assert!(is_supported_image(Path::new("a.webp")));
        assert!(!is_supported_image(Path::new("清单.xlsx")));
        assert!(!is_supported_image(Path::new("手册.pdf")));
        assert!(!is_supported_image(Path::new("noext")));
    }

    #[test]
    fn bundled_bin_lookup_and_precedence() {
        let tmp = std::env::temp_dir().join(format!("ictwb-ocr-bundled-{}", std::process::id()));
        let app_exe = tmp.join("App.app/Contents/MacOS");
        let bundled = tmp.join("App.app/Contents/Resources/tesseract/bin/tesseract");
        std::fs::create_dir_all(&app_exe).unwrap();
        std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        std::fs::write(&bundled, b"fake").unwrap();
        let bundled_canon = std::fs::canonicalize(&bundled).unwrap();
        // macOS .app 布局：exe_dir=Contents/MacOS → ../Resources/tesseract/bin/tesseract
        assert_eq!(bundled_tesseract_bin(&app_exe), Some(bundled_canon.clone()));
        // 通用布局：<exe_dir>/tesseract
        let flat = tmp.join("flat");
        std::fs::create_dir_all(&flat).unwrap();
        std::fs::write(flat.join("tesseract"), b"fake").unwrap();
        let flat_canon = std::fs::canonicalize(flat.join("tesseract")).unwrap();
        assert_eq!(bundled_tesseract_bin(&flat), Some(flat_canon));
        // 优先级：显式覆盖 > 随包 > PATH
        assert_eq!(choose_tesseract_bin(Some("/x/t".into()), Some(bundled_canon.clone())), PathBuf::from("/x/t"));
        assert_eq!(choose_tesseract_bin(None, Some(bundled_canon.clone())), bundled_canon);
        assert_eq!(choose_tesseract_bin(Some("".into()), None), PathBuf::from("tesseract"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn qppocr_lines_convert_to_bbox_observations() {
        let lines = [
            qppocr::TextLine {
                text: " AP  17台\n".to_string(),
                chars: vec![],
                confidence: 0.97,
                rotation: 0,
                retried: false,
                pts: [[10.0, 20.0], [120.0, 20.0], [120.0, 36.0], [10.0, 36.0]],
                rec_in_w: 100,
            },
            qppocr::TextLine {
                text: "   ".to_string(),
                chars: vec![],
                confidence: 0.1,
                rotation: 0,
                retried: false,
                pts: [[0.0, 0.0], [5.0, 0.0], [5.0, 5.0], [0.0, 5.0]],
                rec_in_w: 5,
            },
        ];
        let obs = qppocr_lines_to_observations(&lines);
        assert_eq!(obs.len(), 1, "空文本行不得进入坐标重建");
        assert_eq!(obs[0].text, "AP  17台");
        assert_eq!(obs[0].left, 10.0);
        assert_eq!(obs[0].top, 20.0);
        assert_eq!(obs[0].width, 110.0);
        assert_eq!(obs[0].height, 16.0);
        assert_eq!(obs[0].confidence, 0.97);
    }

    #[test]
    fn bundled_ppocr_models_dir_lookup_and_completeness() {
        let tmp = std::env::temp_dir().join(format!("ictwb-ppocr-bundled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let app_exe = tmp.join("App.app/Contents/MacOS");
        let resources = tmp.join("App.app/Contents/Resources/ppocr");
        std::fs::create_dir_all(resources.join("small")).unwrap();
        std::fs::create_dir_all(&app_exe).unwrap();
        std::fs::write(resources.join("small/det.onnx"), b"fake").unwrap();
        std::fs::write(resources.join("small/rec.onnx"), b"fake").unwrap();
        assert!(!ppocr_models_dir_is_complete(&resources), "缺 dict.txt 不算完整");
        std::fs::write(resources.join("dict.txt"), b"a\nb\n").unwrap();
        assert!(ppocr_models_dir_is_complete(&resources));
        let canon = std::fs::canonicalize(&resources).unwrap();
        assert_eq!(bundled_ppocr_models_dir(&app_exe), Some(canon));
        // 通用布局：<exe_dir>/ppocr
        let flat = tmp.join("flat");
        let flat_models = flat.join("ppocr/small");
        std::fs::create_dir_all(&flat_models).unwrap();
        std::fs::write(flat_models.join("det.onnx"), b"fake").unwrap();
        std::fs::write(flat_models.join("rec.onnx"), b"fake").unwrap();
        std::fs::write(flat.join("ppocr/dict.txt"), b"a\n").unwrap();
        let flat_canon = std::fs::canonicalize(flat.join("ppocr")).unwrap();
        assert_eq!(bundled_ppocr_models_dir(&flat), Some(flat_canon));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn bundled_tessdata_dir_requires_traineddata() {
        let tmp = std::env::temp_dir().join(format!("ictwb-ocr-tessdata-{}", std::process::id()));
        let bin = tmp.join("tesseract/bin/tesseract");
        let data = tmp.join("tesseract/share/tessdata");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, b"fake").unwrap();
        assert_eq!(bundled_tessdata_dir(&bin), None);
        std::fs::write(data.join("eng.traineddata"), b"fake").unwrap();
        assert_eq!(bundled_tessdata_dir(&bin), Some(data.clone()));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn missing_bin_is_unavailable_not_empty_text() {
        let e = ocr_image_with_bin(Path::new("whatever.png"), Path::new("/no/such/ictwb-tesseract"))
            .expect_err("不存在的本地可执行文件必须报错");
        match e {
            OcrError::Unavailable { bin, .. } => assert!(bin.contains("ictwb-tesseract"), "{bin}"),
            other => panic!("期望 Unavailable，实际 {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn fake_local_tesseract_receives_stdout_and_langs_args() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ictwb-ocr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("fake-tesseract");
        // 记录参数并输出两行「原始文字」；不写任何网络 / 云端路径。
        std::fs::write(
            &bin,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args.txt\"\nprintf '交换机 2 台\\n24 个千兆电口\\n\\f'\n",
        )
        .unwrap();
        let mut perm = std::fs::metadata(&bin).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&bin, perm).unwrap();
        let img = dir.join("x.png");
        std::fs::write(&img, b"not-an-image").unwrap();
        let text = ocr_image_with_bin(&img, &bin).expect("假 tesseract 应成功");
        assert!(text.contains("交换机 2 台"), "{text:?}");
        assert!(!text.contains('\u{000c}'), "末尾换页符要去掉：{text:?}");
        let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args.get(1).copied(), Some("stdout"));
        assert_eq!(args.get(2).copied(), Some("-l"));
        assert_eq!(args.get(3).copied(), Some(OCR_LANGS));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn fake_local_tesseract_reads_png_bytes_from_stdin() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ictwb-ocr-bytes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("fake-tesseract-bytes");
        std::fs::write(
            &bin,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/args.txt\"\ncat >/dev/null\nprintf '扫描页 1\\n交换机 2 台\\n'\n",
        )
        .unwrap();
        let mut perm = std::fs::metadata(&bin).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&bin, perm).unwrap();
        let text = ocr_image_bytes_with_bin(b"fake-png-bytes", &bin).expect("假 tesseract 应成功");
        assert!(text.contains("交换机 2 台"), "{text:?}");
        let args = std::fs::read_to_string(dir.join("args.txt")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(args.first().copied(), Some("stdin"));
        assert_eq!(args.get(1).copied(), Some("stdout"));
        assert_eq!(args.get(2).copied(), Some("-l"));
        assert_eq!(args.get(3).copied(), Some(OCR_LANGS));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn minimal_one_page_pdf(media_box: &str) -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox {media_box} >>"),
        ];
        let mut out = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for (i, obj) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.push_str(&format!("{} 0 obj\n{}\nendobj\n", i + 1, obj));
        }
        let xref = out.len();
        out.push_str(&format!("xref\n0 {}\n", objects.len() + 1));
        out.push_str("0000000000 65535 f \n");
        for off in &offsets {
            out.push_str(&format!("{off:010} 00000 n \n"));
        }
        out.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        out.into_bytes()
    }

    #[test]
    fn oversized_page_is_rejected_before_bitmap_allocation() {
        let dir = std::env::temp_dir().join(format!("ictwb-ocr-huge-page-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pdf = dir.join("huge.pdf");
        // 40000pt × 2.0 = 80000px，超过 u16 可表示上限；预检必须直接报错，不能先分配位图。
        std::fs::write(&pdf, minimal_one_page_pdf("[0 0 40000 40000]")).unwrap();
        let e = with_rasterized_pdf_pages(&pdf, |_, _| Ok(()))
            .expect_err("超出 u16 范围的页尺寸必须报错");
        assert!(matches!(e, OcrError::Rasterize { .. }), "{e:?}");
        let msg = e.to_string();
        assert!(msg.contains("超出可表示范围"), "{msg}");
        assert!(msg.contains("第 1 页"), "{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn nonzero_tesseract_is_failed_with_stderr() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ictwb-ocr-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("bad-tesseract");
        std::fs::write(&bin, "#!/bin/sh\necho 'Error opening data file chi_sim.traineddata' >&2\nexit 1\n").unwrap();
        let mut perm = std::fs::metadata(&bin).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&bin, perm).unwrap();
        let e = ocr_image_with_bin(Path::new("x.png"), &bin).expect_err("非零退出必须报错");
        match e {
            OcrError::Failed { code, detail, .. } => {
                assert_eq!(code, Some(1));
                assert!(detail.contains("chi_sim"), "{detail}");
            }
            other => panic!("期望 Failed，实际 {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
