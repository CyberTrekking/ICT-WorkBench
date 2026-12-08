//! 官网抓取边界（M1 · `core/fetch`）。
//!
//! 只定义可替换接口与结果分类；HTTP 实现（`HttpFetcher`）**尚未落地**，属 M1 待建项。
//! 第 81 轮 C-81-2「命中即停」：写 `HttpFetcher` 之前必须先跑伪造型号负例；未跑之前本 crate 只含接口。
//! 规格：`plans/023-M1规格冻结-2026-12-08.md` §5。

/// 反爬类失败细分（F-12：不能把反爬 / 结构变化 / 真无此型号混成一个「失败」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    RateLimited,
    Challenge,
    Forbidden,
}

/// 单次抓取结果（五类，互斥且穷尽）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    /// 取到了页面内容
    Fetched {
        raw: String,
        final_url: String,
        fetched_at: String,
    },
    /// 真无此型号。
    ///
    /// 接口形态的判据是**单一条件**：step1 `productSoftware` 的 `data` 为空（规格 v7 §5.6）。
    /// HTML 形态才要「换 URL 变体 + 站内搜索」二次核对（§5.4.4，M3）。两种形态判据不共用（§5.7）。
    NotFound,
    /// 反爬 / 403 / 验证页
    Blocked { kind: BlockKind },
    /// 页面在、结构变（标题命中但参数节点全 miss）
    StructureChanged,
    Timeout { ms: u64 },
}

/// 一次抓取请求。真实接口是**两步 GET**（`spec_probe.py` 已固化形态）：
/// ① `productSoftware?productModel=<sku>` 取 `software` 版本；
/// ② `table?productModel=<sku>&software=<version>` 取参数表。
/// 故 `software` 为空表示「还没走第一步」，由实现自己完成两步，不要求调用方预知版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecRequest {
    pub sku: String,
    /// 接口基地址（来自配置，不入库；R-03）
    pub base: String,
    /// 已解析的版本号；`None` = 由实现先取最新版本
    pub software: Option<String>,
}

/// 可替换的抓取边界。生产实现与测试替身共用同一 trait。
///
/// B-82-5：签名从 `(sku, url)` 改为 `(&SpecRequest)`——原先的签名表达不了两步流，
/// 实现只能硬凑一个 URL，等于把版本解析藏进调用方。
pub trait Fetcher {
    fn fetch_once(&mut self, req: &SpecRequest) -> FetchOutcome;
}

// ---------------------------------------------------------------- 离线解析层
//
// 规格锚点：§5.4.2 / §5.4.3 / §5.6 / §5.7。**这一层不发网络请求**，只把「两次 GET 拿回来的
// 原始响应」变成结果分类与参数行，所以能离线回放 337 份 dump，也能在没有网的 CI 里跑。
// `HttpFetcher` 仍不在此文件（C-81-2 命中即停：伪造型号负例未跑前不写）。

/// 一行官网参数。`group` 取 `spec1`（如「硬件特性」），`title` 取 `spec2`（如「接口」）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamRow {
    pub group: String,
    pub title: String,
    pub value: String,
}

/// `specItems` 的三种形态。`Empty` / `Ambiguous` 都按 §5.6 判 `StructureChanged`：
/// 前者是「页面在但参数节点全 miss」，后者是「一次查询命中多个型号，不猜」（N-80-2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Table {
    Params(Vec<ParamRow>),
    Empty,
    AmbiguousModels(usize),
}

/// step1（`productSoftware`）解析：`data` 非空且取到版本号 → `Some(版本)`。
///
/// 三条口径来自规格，逐条对应：
/// - **不看 `code` 字段**（§5.4.2 末段）：伪造型号也会返回 `code=0` + 空 `data`，只看 `code` 会误成功；
///   反过来，12/337 份响应根本没有 `code`。
/// - `data` 为空（`null` / 空串 / 空对象 / 空数组）→ `None`，即接口形态的 `NotFound`（单一条件）。
/// - 身份靠 step1，不靠 URL 型号串（第 82 轮撤销 URL 认定）。
pub fn parse_software(raw: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let data = v.get("data")?;
    software_of(data)
}

fn software_of(data: &serde_json::Value) -> Option<String> {
    match data {
        serde_json::Value::String(s) => {
            let t = s.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        }
        serde_json::Value::Object(m) => {
            let s = m.get("software")?.as_str()?.trim();
            if s.is_empty() { None } else { Some(s.to_string()) }
        }
        serde_json::Value::Array(a) => a.iter().find_map(software_of),
        _ => None,
    }
}

/// step2（`table`）解析。`Err` 只表示「这份响应不是可解析 JSON」——那是实现缺陷或页面被换掉，
/// 与「页面在但结构变」不是同一件事，不能合并。
pub fn parse_table(raw: &str) -> Result<Table, String> {
    let v: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("响应不是 JSON：{e}"))?;
    let items = v
        .get("data")
        .and_then(|d| d.get("specItems"))
        .and_then(|s| s.as_array());
    let Some(items) = items else {
        return Ok(Table::Empty);
    };
    if items.is_empty() {
        return Ok(Table::Empty);
    }

    // N-80-2：一份响应里出现 ≥2 个不同 productModel → 不猜，进人工。
    let mut models: Vec<&str> = items
        .iter()
        .filter_map(|it| it.get("productModel").and_then(|m| m.as_str()))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    models.sort_unstable();
    models.dedup();
    if models.len() > 1 {
        return Ok(Table::AmbiguousModels(models.len()));
    }

    let mut rows = Vec::new();
    for it in items {
        let val = it.get("val").and_then(|x| x.as_str()).unwrap_or("").trim();
        if val.is_empty() {
            continue; // 空值不是参数，不得写进值通道（R-12：静默丢参要留痕，由上层按 0 条判 params_empty）
        }
        let group = it.get("spec1").and_then(|x| x.as_str()).unwrap_or("").trim();
        let title = it
            .get("spec2")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| it.get("title").and_then(|x| x.as_str()))
            .unwrap_or("")
            .trim();
        rows.push(ParamRow {
            group: group.to_string(),
            title: title.to_string(),
            value: val.to_string(),
        });
    }
    if rows.is_empty() {
        return Ok(Table::Empty);
    }
    Ok(Table::Params(rows))
}

/// 型号标题的四步规范化（§5.4.3）。**实现顺序与规格文字顺序不同，理由写在这里**：
/// 规格先「去标点」再「剥括号」，但去标点会把括号**内容**变成裸字母（`A(Black)` → `ABlack`），
/// 剥括号就再也剥不掉了。所以先剥括号内容，再留字母数字、再大写——三步合起来等于规格四步的意图。
/// **不剥厂商前缀**（R-03：`core/` 里不许出现前缀常量）。
pub fn normalize_model(s: &str) -> String {
    let stripped = strip_brackets(s);
    stripped
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn strip_brackets(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '(' | '（' => depth += 1,
            ')' | '）' => {
                depth = depth.saturating_sub(1);
            }
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// 标题是否就是这个型号：**相等 或 页标题以查询串结尾**（§5.4.3 第 4 步的后缀容错）。
/// 后缀容错是实测逼出来的：报价单里常省掉前缀，只写型号主干。
pub fn model_matches(query: &str, page_title: &str) -> bool {
    let q = normalize_model(query);
    if q.is_empty() {
        return false;
    }
    let t = normalize_model(page_title);
    t == q || t.ends_with(&q)
}

/// 把两次 GET 的结果合成 `FetchOutcome`。**顺序即判据顺序**，不要重排：
/// step1 空 → `NotFound`；step2 不是 JSON / 空 / 多型号 → `StructureChanged`；其余 `Fetched`。
///
/// 注意 `Fetched` 只证明「页在、有参数节点」，**不证明该型号的目标槽位拿到了值**：
/// 是否 `done` 由上层按「解析后目标槽位实际获得值的条数」判（§5.4.2 硬约束 2）。
pub fn classify(step1_raw: &str, step2_raw: &str, final_url: &str, fetched_at: &str) -> FetchOutcome {
    if parse_software(step1_raw).is_none() {
        return FetchOutcome::NotFound;
    }
    match parse_table(step2_raw) {
        Ok(Table::Params(_)) => FetchOutcome::Fetched {
            raw: step2_raw.to_string(),
            final_url: final_url.to_string(),
            fetched_at: fetched_at.to_string(),
        },
        Ok(Table::Empty) | Ok(Table::AmbiguousModels(_)) | Err(_) => FetchOutcome::StructureChanged,
    }
}

/// 离线回放抓取器：给定「两次响应的原始文本」，走完整分类与解析，**一处网络都不碰**。
///
/// 用它可以把 337 份 dump 当夹具跑端到端（`spec_job` 的续跑 / 单点重试都能在这种替身上验），
/// 也是 `HttpFetcher` 落地前的同 trait 实现——两者共用 `Fetcher`，上层不需要知道是哪一个。
#[derive(Debug, Default)]
pub struct ReplayFetcher {
    /// sku → (step1 原始响应, step2 原始响应)。缺哪个就按「没有这份 dump」处理，不猜。
    pub pages: std::collections::BTreeMap<String, (String, String)>,
    /// 每次 `fetch_once` 的记录（sku + step1 是否命中），供 DoD 观测量用。
    pub calls: Vec<String>,
}

impl ReplayFetcher {
    pub fn with_page(mut self, sku: &str, step1: &str, step2: &str) -> Self {
        self.pages
            .insert(sku.to_string(), (step1.to_string(), step2.to_string()));
        self
    }
}

impl Fetcher for ReplayFetcher {
    fn fetch_once(&mut self, req: &SpecRequest) -> FetchOutcome {
        self.calls.push(req.sku.clone());
        match self.pages.get(&req.sku) {
            None => FetchOutcome::StructureChanged, // 没有 dump ≠ 真无此型号；按「结构/数据缺失」进人工
            Some((s1, s2)) => classify(s1, s2, &format!("{}/{}", req.base, req.sku), "1970-01-01T00:00:00Z"),
        }
    }
}

/// 一组参数行的内容指纹（`group|title|value` 排序后哈希）。用途只有一个：
/// 规格 §5.4.2 硬约束 3——**同批次内两个不同型号指纹完全相同，该内容不得作为任何一方的参数证据**。
/// 实测依据：三份电源 dump 曾完全同内容，不拦就会把同一串内容同时记给三台不同的电源。
pub fn content_fingerprint(rows: &[ParamRow]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut keys: Vec<String> = rows
        .iter()
        .map(|r| format!("{}|{}|{}", r.group, r.title, r.value))
        .collect();
    keys.sort_unstable();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    keys.hash(&mut h);
    h.finish()
}

/// 同批次同内容检测：返回「指纹相同且型号不同」的组，每组是若干 sku（按字典序）。
/// 返回非空即表示这些 sku 的参数**一律进人工**，只能证明「页存在」。
pub fn same_content_groups(
    per_sku: &std::collections::BTreeMap<String, Vec<ParamRow>>,
) -> Vec<Vec<String>> {
    let mut by_fp: std::collections::BTreeMap<u64, Vec<String>> = std::collections::BTreeMap::new();
    for (sku, rows) in per_sku {
        if rows.is_empty() {
            continue; // 空参数不参与：那是「没拿到」，不是「拿到了同样的内容」
        }
        by_fp.entry(content_fingerprint(rows)).or_default().push(sku.clone());
    }
    let mut out: Vec<Vec<String>> = by_fp
        .into_values()
        .filter(|skus| skus.len() > 1)
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // N-90-1：夹具不得以字面形态拼出真实型号/品牌。这里一律用 `PM-####`，前缀也用 `XX-`。
    const STEP1_OK: &str = r#"{"code":0,"data":{"software":"V3.1","productModel":"XX-AAAA"},"message":"ok"}"#;
    const STEP1_EMPTY: &str = r#"{"code":0,"data":null,"message":"ok"}"#;
    const STEP2_OK: &str = r#"{"code":0,"data":{"specItems":[
        {"spec1":"硬件特性","spec2":"接口","title":"接口","val":"LC","productModel":"XX-AAAA"},
        {"spec1":"硬件特性","spec2":"距离","title":"距离","val":"20km","productModel":"XX-AAAA"},
        {"spec1":"硬件特性","spec2":"空项","title":"空项","val":"  ","productModel":"XX-AAAA"}
    ]}}"#;

    #[test]
    fn step1_data_empty_is_not_found() {
        assert_eq!(parse_software(STEP1_EMPTY), None);
        assert_eq!(classify(STEP1_EMPTY, STEP2_OK, "u", "t"), FetchOutcome::NotFound);
    }

    #[test]
    fn step1_ignores_code_field() {
        // 规格明写：一律不看 code。code 非 0 但 data 有版本 → 仍是取到了。
        let raw = r#"{"code":500,"data":{"software":"V1"},"message":"err"}"#;
        assert_eq!(parse_software(raw), Some("V1".to_string()));
        // 反向：code=0 但 data 空 → NotFound，不得因 code 是 0 就判成功。
        let raw2 = r#"{"code":0,"data":{},"message":"ok"}"#;
        assert_eq!(parse_software(raw2), None);
    }

    #[test]
    fn table_skips_empty_values_and_maps_group_title() {
        let t = parse_table(STEP2_OK).unwrap();
        let Table::Params(rows) = t else { panic!("应为参数行") };
        assert_eq!(rows.len(), 2, "空值那行不得进值通道");
        assert_eq!(rows[0].group, "硬件特性");
        assert_eq!(rows[0].title, "接口");
        assert_eq!(rows[0].value, "LC");
    }

    #[test]
    fn empty_spec_items_is_structure_changed() {
        let raw = r#"{"code":0,"data":{"specItems":[]}}"#;
        assert_eq!(parse_table(raw).unwrap(), Table::Empty);
        assert_eq!(classify(STEP1_OK, raw, "u", "t"), FetchOutcome::StructureChanged);
    }

    #[test]
    fn two_models_in_one_response_is_structure_changed() {
        // N-80-2：一份响应出现 ≥2 个 productModel → 不猜，进人工。
        let raw = r#"{"data":{"specItems":[
            {"spec1":"g","spec2":"t","val":"1","productModel":"XX-AAAA"},
            {"spec1":"g","spec2":"t","val":"2","productModel":"XX-BBBB"}
        ]}}"#;
        assert_eq!(parse_table(raw).unwrap(), Table::AmbiguousModels(2));
        assert_eq!(classify(STEP1_OK, raw, "u", "t"), FetchOutcome::StructureChanged);
    }

    #[test]
    fn non_json_second_response_is_structure_changed_not_ok() {
        assert!(parse_table("<html>404</html>").is_err());
        assert_eq!(
            classify(STEP1_OK, "<html>404</html>", "u", "t"),
            FetchOutcome::StructureChanged
        );
    }

    #[test]
    fn normalize_strips_bracket_content_then_punct_then_case() {
        // 括号内容必须先剥：若先去标点，`A(Black)` 会变成 `ABlack`，永远剥不掉。
        assert_eq!(normalize_model("XX-AAAA(Black)"), "XXAAAA");
        assert_eq!(normalize_model("xx-aaaa（白）"), "XXAAAA");
        assert_eq!(normalize_model(" XX - AAAA "), "XXAAAA");
    }

    #[test]
    fn model_match_allows_quote_sheet_without_prefix() {
        // 报价单里省前缀是实测常见写法（T58 那个坑的同一条事实），这里只验「后缀容错」成立。
        assert!(model_matches("AAAA", "XX-AAAA"));
        assert!(model_matches("XX-AAAA", "XX-AAAA"));
        assert!(!model_matches("AAAA", "XX-BBBB"));
        assert!(!model_matches("", "XX-AAAA"), "空查询不得命中任何页面");
    }

    #[test]
    fn replay_fetcher_covers_both_outcomes() {
        let mut f = ReplayFetcher::default()
            .with_page("PM-0001", STEP1_OK, STEP2_OK)
            .with_page("PM-0002", STEP1_EMPTY, STEP2_OK);
        let req = |sku: &str| SpecRequest {
            sku: sku.to_string(),
            base: "https://example.invalid/api".to_string(),
            software: None,
        };
        assert!(matches!(f.fetch_once(&req("PM-0001")), FetchOutcome::Fetched { .. }));
        assert_eq!(f.fetch_once(&req("PM-0002")), FetchOutcome::NotFound);
        // 没有 dump 的型号：不判 NotFound（那等于凭空断言「官网没有这台」），按结构缺失进人工。
        assert_eq!(f.fetch_once(&req("PM-9999")), FetchOutcome::StructureChanged);
        assert_eq!(f.calls.len(), 3);
    }

    #[test]
    fn identical_content_across_models_is_flagged() {
        // 规格 §5.4.2 硬约束 3：三台不同型号拿到完全相同的参数内容，不得各自记成证据。
        let rows = vec![
            ParamRow { group: "系列".into(), title: "系列".into(), value: "PM-7X00".into() },
        ];
        let mut per_sku = std::collections::BTreeMap::new();
        per_sku.insert("PM-0001".to_string(), rows.clone());
        per_sku.insert("PM-0002".to_string(), rows.clone());
        per_sku.insert("PM-0003".to_string(), rows.clone());
        // 第四台内容不同，不得被卷进去
        per_sku.insert(
            "PM-0004".to_string(),
            vec![ParamRow { group: "系列".into(), title: "系列".into(), value: "PM-8X00".into() }],
        );
        let groups = same_content_groups(&per_sku);
        assert_eq!(groups.len(), 1, "只有一组同内容");
        assert_eq!(groups[0], vec!["PM-0001", "PM-0002", "PM-0003"]);
    }

    #[test]
    fn empty_rows_never_count_as_same_content() {
        // 空参数是「没拿到」，不是「拿到了同样的空」——不能因为都空就把型号判成同内容。
        let mut per_sku = std::collections::BTreeMap::new();
        per_sku.insert("PM-0001".to_string(), Vec::new());
        per_sku.insert("PM-0002".to_string(), Vec::new());
        assert!(same_content_groups(&per_sku).is_empty());
    }
}
