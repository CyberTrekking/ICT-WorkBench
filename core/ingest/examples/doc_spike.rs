// M3-3a spike：把 doc/xlsx/pdf 转成 Markdown，验证「不联网、不下载模型」也能抽出表格。
//
// 只做示例，不进生产路径：生产接线要等 M0 放行 + `ingest/doc/` 模块化（D-626）。
// 用法：cargo run -p ictwb-ingest --example doc_spike -- <文件路径>
fn main() {
    let path = match std::env::args().nth(1) {
        Some(p) => p,
        None => {
            eprintln!("用法：doc_spike <文件路径>");
            std::process::exit(2);
        }
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("读文件失败：{e}");
            std::process::exit(3);
        }
    };
    match anydoc::to_markdown_bytes(&bytes, None) {
        Ok(md) => {
            println!("<!-- pages/chars: {} -->", md.chars().count());
            println!("{md}");
        }
        Err(e) => {
            // NeedsOcr 是「扫描件」，不是格式不支持——必须分开报，别让上层误判成坏文件。
            eprintln!("转换失败：{e:?}");
            std::process::exit(4);
        }
    }
}
