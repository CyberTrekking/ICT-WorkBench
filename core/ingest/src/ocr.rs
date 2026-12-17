//! 本地 Tesseract 图片 OCR（M3 解析栈，D-626）。
//!
//! 边界（R-15 / R-21）：
//! - 只调用本机 `tesseract` 可执行文件（或 `ICTWB_TESSERACT_BIN` 指定的本地路径），
//!   **无网络、无 Token、无云端兜底**；找不到可执行文件就如实报错。
//! - 只负责把图片识别成**原始文本**，不重建单元格 / 行列表格结构；
//!   结构缺失由上层（`doc.rs`）明示缺口，不假装认出了表格。
//! - 设备照片 / 拓扑图不进任何自动结构化逻辑：图片结果一律当「无表格结构的原始文本」。

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 本地 OCR 语言包：简体中文 + 英文（用户 2026-12-17 拍板先够用）。
pub const OCR_LANGS: &str = "chi_sim+eng";

/// 本地 Tesseract 可执行文件覆盖项（开发期 Homebrew / M5 随包打包都可指定）。
pub const OCR_BIN_ENV: &str = "ICTWB_TESSERACT_BIN";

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

/// 解析本地 Tesseract 可执行文件：优先 `ICTWB_TESSERACT_BIN`，否则 PATH 里的 `tesseract`。
pub fn tesseract_bin() -> PathBuf {
    match std::env::var_os(OCR_BIN_ENV) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => PathBuf::from("tesseract"),
    }
}

/// 本地 OCR 错误。没有任何「改用云端」的分支。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OcrError {
    /// 找不到本地可执行文件 / 无法启动（不是 OCR 结果为空）。
    Unavailable { bin: String, detail: String },
    /// Tesseract 启动失败 / 返回非零。
    Failed { bin: String, code: Option<i32>, detail: String },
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
        }
    }
}

impl std::error::Error for OcrError {}

/// 调用指定的本地 Tesseract 识别一张图片，返回**原始文本**（不重建表格结构）。
pub fn ocr_image_with_bin(path: &Path, bin: &Path) -> Result<String, OcrError> {
    let bin_s = bin.display().to_string();
    let out = Command::new(bin)
        .arg(path)
        .arg("stdout")
        .arg("-l")
        .arg(OCR_LANGS)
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
