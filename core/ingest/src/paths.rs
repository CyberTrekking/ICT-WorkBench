//! 仓库内资源文件定位：不依赖启动时工作目录。
//!
//! 双壳 App 通过 Finder / `open` 启动时工作目录不是仓库根；核心规则读取
//! `.local/*.tsv` 等数据文件若直接用相对路径，会静默读不到，导致口径漂移。
//! 这里统一先按当前目录找，找不到再从可执行文件向上找仓库根。

use std::path::{Path, PathBuf};

const REPO_MARKER: &str = "core/registry/slot-registry.yaml";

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

/// 从当前目录或可执行文件所在位置逐级向上找仓库根。
pub fn find_repo_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok();
    let exe = std::env::current_exe().ok();
    find_repo_root_in(cwd.as_deref(), exe.as_deref())
}

/// 先按调用方当前工作目录解析相对路径（保持 CLI 原行为），
/// 不存在时再相对仓库根解析；绝对路径原样返回。
pub fn resolve_repo_relative(rel: &str) -> PathBuf {
    let p = Path::new(rel);
    if p.is_absolute() || p.exists() {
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
