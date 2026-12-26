//! 仓库内资源文件定位：不依赖启动时工作目录。
//!
//! B 版 App 通过 Finder / `open` 启动时工作目录不是仓库根；核心规则读取
//! `.local/*.tsv` 等数据文件若直接用相对路径，会静默读不到，导致口径漂移。
//! 这里统一先按当前目录找，找不到再从可执行文件向上找仓库根。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const REPO_MARKER: &str = "core/registry/slot-registry.yaml";

/// 壳层（Tauri）首次启动时把随包数据种子复制到可写应用数据目录后注入这里。
/// 它必须优先于 cwd / 可执行文件路径：安装后的 App 从 Finder 启动时不应再去找源码仓库，
/// 也不该把业务写入写回只读/已签名的安装包。
static CONFIGURED_DATA_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// 只写一次；目录必须包含 `core/registry/slot-registry.yaml` 才会被当作有效数据根。
pub fn configure_data_root(dir: PathBuf) {
    if dir.join(REPO_MARKER).exists() {
        let _ = CONFIGURED_DATA_ROOT.set(dir);
    }
}

/// 当前进程显式注入的数据根（用于单元测试与壳层排障）。
pub fn configured_data_root() -> Option<&'static Path> {
    CONFIGURED_DATA_ROOT.get().map(PathBuf::as_path)
}

fn find_repo_root_from(start: &Path) -> Option<PathBuf> {
    let mut cur = start.to_path_buf();
    for _ in 0..14 {
        if cur.join(REPO_MARKER).exists() {
            return Some(cur);
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

fn find_repo_root_in(cwd: Option<&Path>, exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(c) = cwd {
        if let Some(root) = find_repo_root_from(c) {
            return Some(root);
        }
    }
    if let Some(e) = exe {
        if let Some(dir) = e.parent() {
            if let Some(root) = find_repo_root_from(dir) {
                return Some(root);
            }
        }
    }
    None
}

/// 安装到「应用程序」后的应用无法沿可执行文件向上找到仓库：
/// 优先读环境变量 `ICTWB_REPO_ROOT`，再读本机指针文件
/// `~/Library/Application Support/ICTWorkBench/repo-root`。
fn pointer_file() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Application Support/ICTWorkBench/repo-root"))
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))?;
        Some(PathBuf::from(base).join("ICTWorkBench").join("repo-root"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(base) = std::env::var_os("XDG_DATA_HOME") {
            return Some(PathBuf::from(base).join("ICTWorkBench").join("repo-root"));
        }
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join(".local/share/ICTWorkBench/repo-root"))
    }
}

fn pointer_repo_root() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("ICTWB_REPO_ROOT") {
        let p = PathBuf::from(v);
        if p.join(REPO_MARKER).exists() {
            return Some(p);
        }
    }
    let pointer = pointer_file()?;
    let text = std::fs::read_to_string(pointer).ok()?;
    let p = PathBuf::from(text.trim());
    if p.join(REPO_MARKER).exists() {
        Some(p)
    } else {
        None
    }
}

/// 数据根优先级：壳层注入的可写应用数据目录 → 当前目录/可执行文件向上找仓库 →
/// 环境变量 `ICTWB_REPO_ROOT` → 本机指针文件（macOS/Linux/Windows 各有路径）。
pub fn find_repo_root() -> Option<PathBuf> {
    if let Some(root) = configured_data_root() {
        return Some(root.to_path_buf());
    }
    let cwd = std::env::current_dir().ok();
    let exe = std::env::current_exe().ok();
    find_repo_root_in(cwd.as_deref(), exe.as_deref()).or_else(pointer_repo_root)
}

/// 先按调用方当前工作目录解析相对路径（保持 CLI 原行为），
/// 不存在时再相对仓库根解析；绝对路径原样返回。
pub fn resolve_repo_relative(rel: &str) -> PathBuf {
    let p = Path::new(rel);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    // 壳层注入数据根时优先它，避免从仓库目录启动 App 时误读写仓库 `.local`。
    if let Some(root) = configured_data_root() {
        let cand = root.join(p);
        if cand.exists() {
            return cand;
        }
    }
    if p.exists() {
        return p.to_path_buf();
    }
    if let Some(root) = find_repo_root() {
        let cand = root.join(p);
        if cand.exists() {
            return cand;
        }
    }
    p.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_repo_root_from_exe_when_cwd_elsewhere() {
        let base = std::env::temp_dir().join(format!(
            "ictwb-paths-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo = base.join("repo");
        let exe = repo.join("临时").join("build").join("app").join("bin");
        std::fs::create_dir_all(repo.join("core/registry")).unwrap();
        std::fs::create_dir_all(&exe).unwrap();
        std::fs::write(repo.join(REPO_MARKER), "slots: []\n").unwrap();
        let got = find_repo_root_in(Some(Path::new("/")), Some(&exe.join("app")));
        assert_eq!(got.as_deref(), Some(repo.as_path()));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
