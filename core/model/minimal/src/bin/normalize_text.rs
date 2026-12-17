//! 离线诊断：对 stdin 每行文本跑内置归一化模型，输出 `OK\t版本\tsha\t改写句` 或 `ERR\t原因`。
//! 不联网、不读外部权重；仅用于离线盲测与门禁对拍，不承载业务规则。

use std::io::{self, BufRead, Write};

use ictwb_model_minimal::{BuiltinMinimalModel, InferenceProvider};

fn main() {
    let model = BuiltinMinimalModel::new();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let text = match line {
            Ok(t) => t,
            Err(_) => break,
        };
        match model.normalize(&text) {
            Ok(n) => {
                let _ = writeln!(out, "OK\t{}\t{}\t{}", n.model_version, n.model_sha256, n.normalized);
            }
            Err(e) => {
                let _ = writeln!(out, "ERR\t{e}");
            }
        }
    }
}