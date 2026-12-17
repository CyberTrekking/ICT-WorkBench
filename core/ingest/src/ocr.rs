//! 本地 Tesseract 图片 OCR（M3 解析栈，D-626）。
//!
//! 边界（R-15 / R-21）：
//! - 只调用本机 `tesseract` 可执行文件（或 `ICTWB_TESSERACT_BIN` 指定的本地路径），
//!   **无网络、无 Token、无云端兜底**；找不到可执行文件就如实报错。
//! - 只负责把图片识别成**原始文本**，不重建单元格 / 行列表格结构；
//!   结构缺失由上层（`doc.rs`）明示缺口，不假装认出了表格。
//! - 设备照片 / 拓扑图不进任何自动结构化逻辑：图片结果一律当「无表格结构的原始文本」。

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 本地 OCR 语言包：简体中文 + 英文（用户 2026-12-17 拍板先够用）。
pub const OCR_LANGS: &str = "chi_sim+eng";

/// 本地 Tesseract 可执行文件覆盖项（开发期 Homebrew / M5 随包打包都可指定）。
pub const OCR_BIN_ENV: &str = "ICTWB_TESSERACT_BIN";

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
