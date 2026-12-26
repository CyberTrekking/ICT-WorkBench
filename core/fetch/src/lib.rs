//! 官网抓取边界（M1 · `core/fetch`）。
//!
//! 只定义可替换接口与结果分类 + 离线解析层。HTTP 实现（`HttpFetcher`）自 M1 起落地，
//! 走可注入的 `HttpTransport`，测试用假传输层，生产用 `ureq`（锁点 3.1.4）。
//! 第 81 轮 C-81-2「命中即停」已在 2026-12-08 执行：伪造型号（两个）实测返回
//! `{"code":0,"data":""}`，真实型号返回 `data:[{...}]` —— 证明「step1 data 空 ⇒ 无此型号」
//! 成立，且**只看 `code` 会误判成功**（伪造型号 code 也是 0）。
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
        /// **请求时用的地址**，不是跟随重定向后的最终地址（transport 不回传真实 URI）。
        /// 字段名必须说实话，否则有人会拿它当「最终落地页」做去重或审计（第 133 轮软项）。
        requested_url: String,
        fetched_at: String,
    },
    /// 真无此型号。
    ///
    /// 接口形态的判据是**单一条件**：step1 `productSoftware` 的 `data` 为空（规格 v7 §5.6）。
    /// HTML 形态才要「换 URL 变体 + 站内搜索」二次核对（§5.4.4，M3）。两种形态判据不共用（§5.7）。
    /// 本次请求的事实：接口返回的 `data` 为空 —— **不代表该型号历史上不存在**。
    /// 删除既有型号必须由上层按历史状态决定，不得凭单次 NotFound 删库
    /// （接口退化一次就会批量消失；第 132 轮 §三）。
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

    /// 最近一次 `fetch_once` 的失败原因原文。两个实现都要有，否则「断网」与「改版」
    /// 在上层看起来一模一样（第 131 轮 R1 / 第 133 轮 Q2、Q3）。
    fn last_error(&self) -> Option<&str> {
        None
    }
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
    /// `rows` 是值通道；`model` 是这份响应**内部**的 `productModel`（规范化后）。
    /// 为空 = 这份页面没写自己是谁——「页在」不等于「这行参数属于哪个型号」。
    Params {
        rows: Vec<ParamRow>,
        model: Option<String>,
    },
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
    let model = models.first().map(|m| normalize_model(m)).filter(|m| !m.is_empty());
    Ok(Table::Params { rows, model })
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
///
/// **用途范围（N-101-1）**：只服务 **HTML 单页形态**（§5.4.4 / M3）——那种页面没有结构化
/// `productModel`，只能从标题节点拿型号、再和查询串比。**接口形态（A 形态）不用它**：那里有
/// `specItems[].productModel` 的精确值，身份判定走 `parse_table` 的唯一/多型号分支，比字符串后缀匹配硬。
/// 因此在 `HttpFetcher` 落地前，它没有生产调用者是**预期的**，不是「写了没接线」；M3 接 HTML 形态时接。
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
pub fn classify(step1_raw: &str, step2_raw: &str, requested_url: &str, fetched_at: &str) -> FetchOutcome {
    // 三入口共用同一份判定（C-131-1）：这里也走 `step2_verdict()`，不在别处再写一遍顺序。
    match step1_data_state(step1_raw) {
        Step1Data::Empty => return FetchOutcome::NotFound,
        Step1Data::MissingKey | Step1Data::NotJson => return FetchOutcome::StructureChanged,
        Step1Data::Present => {}
    }
    let parseable = parse_software(step1_raw).is_some();
    match step2_verdict(200, step2_raw, parseable).0 {
        "fetched" => FetchOutcome::Fetched {
            raw: step2_raw.to_string(),
            requested_url: requested_url.to_string(),
            fetched_at: normalize_fetched_at(fetched_at),
        },
        _ => FetchOutcome::StructureChanged,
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
    /// 回放结果的时间戳。默认空串——**不得用 1970-01-01 冒充**，
    /// 假时间一旦入库比空串更坏（第 133 轮 F1）。
    pub fetched_at: String,
    /// 最近一次的失败原因（缺 dump / 结构变化），与 `HttpFetcher` 同能力。
    pub last_error: Option<String>,
}

impl ReplayFetcher {
    pub fn with_page(mut self, sku: &str, step1: &str, step2: &str) -> Self {
        self.pages
            .insert(sku.to_string(), (step1.to_string(), step2.to_string()));
        self
    }

    /// 给回放结果注入时间戳（不传就留空串，由上层决定补什么）。
    pub fn with_fetched_at(mut self, ts: &str) -> Self {
        self.fetched_at = ts.to_string();
        self
    }
}

impl Fetcher for ReplayFetcher {
    fn fetch_once(&mut self, req: &SpecRequest) -> FetchOutcome {
        self.last_error = None;
        self.calls.push(req.sku.clone());
        match self.pages.get(&req.sku) {
            None => {
                // 没有 dump ≠ 真无此型号；按「结构/数据缺失」进人工，并留下原因。
                self.last_error = Some(format!("no dump for {}", req.sku));
                FetchOutcome::StructureChanged
            }
            Some((s1, s2)) => {
                let ts = self.fetched_at.clone();
                let out = classify(s1, s2, &format!("{}/{}", req.base, req.sku), &ts);
                if matches!(out, FetchOutcome::StructureChanged) {
                    self.last_error = Some("replay: 结构变化（step1 形态异常或 step2 无参数节点）".into());
                }
                out
            }
        }
    }

    fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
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

/// 同批次同内容检测的结果。**三类的后果不同，不许合并成一堆**：
///
/// - `conflicts`：指纹相同、而**各自页面里写着的型号不是同一个** → 至少有一方被错配，
///   这些 sku 的参数一律进人工，只能证明「页存在」（规格 §5.4.2 硬约束 3）。
/// - `no_identity`：指纹相同、但页面里根本没写型号 → 不是「跨型号」，是**不知道这行属于谁**，
///   比同内容更硬的理由：不得作任何一方的证据。单独列出，别混进 conflicts 充数。
/// - `duplicate_pages`：指纹相同、型号也确实是同一个 → 同一台设备被用两种写法抓了两遍，
///   去重即可，**不构成冲突**（不拦，否则正常型号会因为多一个文件名而进人工）。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SameContentReport {
    pub conflicts: Vec<Vec<String>>,
    pub no_identity: Vec<Vec<String>>,
    pub duplicate_pages: Vec<Vec<String>>,
}

/// 判「是不是不同型号」只看**页面内部**写着的 `productModel`，不看调用方给的 sku 串：
/// sku 是报价单写法（可能省厂商前缀、可能有别名），用它判会把同一台设备判成两台。
///
/// 入参第二元为 `(页面内部型号, 参数行)`；内部型号由 `parse_table` 给出（`None` = 页面没写）。
pub fn same_content_report(
    per_sku: &std::collections::BTreeMap<String, (Option<String>, Vec<ParamRow>)>,
) -> SameContentReport {
    let mut by_fp: std::collections::BTreeMap<u64, Vec<(String, Option<String>)>> =
        std::collections::BTreeMap::new();
    for (sku, (model, rows)) in per_sku {
        if rows.is_empty() {
            continue; // 空参数不参与：那是「没拿到」，不是「拿到了同样的内容」
        }
        let m = model
            .as_deref()
            .map(normalize_model)
            .filter(|m| !m.is_empty());
        by_fp
            .entry(content_fingerprint(rows))
            .or_default()
            .push((sku.clone(), m));
    }

    let mut report = SameContentReport::default();
    for group in by_fp.into_values() {
        if group.len() < 2 {
            continue;
        }
        let mut known: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        let mut unknown: Vec<String> = Vec::new();
        for (sku, model) in group {
            match model {
                Some(m) => known.entry(m).or_default().push(sku),
                None => unknown.push(sku),
            }
        }
        unknown.sort();
        let mixed = !unknown.is_empty() && !known.is_empty();
        if !unknown.is_empty() {
            report.no_identity.push(unknown.clone());
        }
        if mixed {
            // N-102-2：一组里「有身份的型号」与「没身份的页面」内容完全相同 → 那一台不能因为
            // 自己带了型号头就被无条件信任（模板页 + 带型号头的模板页会让它带着假参数过关）。
            // 保守处置：**整组进人工**，名单含双方。
            let mut all: Vec<String> = known.into_values().flatten().collect();
            all.extend(unknown);
            all.sort();
            report.conflicts.push(all);
        } else if known.len() > 1 {
            // 内部型号互不相同却同内容：无法判定谁才是这串参数的主人 → 全体进人工。
            let mut all: Vec<String> = known.into_values().flatten().collect();
            all.sort();
            report.conflicts.push(all);
        } else if let Some(skus) = known.into_values().next() {
            if skus.len() > 1 {
                let mut skus = skus;
                skus.sort();
                report.duplicate_pages.push(skus);
            }
        }
    }
    report.conflicts.sort();
    report.no_identity.sort();
    report.duplicate_pages.sort();
    report
}

// ---------------------------------------------------------------- HTTP 实现层（M1）
//
// 规格锚点：plans/023 §5.1~§5.4。两层拆分的目的只有一个——**能离线测**：
// 生产用 `ureq`，测试用假传输层；`Fetcher` 以上（`spec_job`）看不见区别。

/// 一次 GET 的传输边界。返回 `(HTTP 状态码, 响应体)`；网络层错误用 `Err(说明)`。
pub trait HttpTransport {
    fn get(&mut self, url: &str) -> Result<(u16, String), String>;

    /// 传输层实际使用的超时（毫秒）。`HttpFetcher` 报 `Timeout{ms}` 时只认这一个来源，
    /// 免得「传输层 300ms、字段 5000ms」时把假数字报给用户（N-131-1）。
    /// **故意不给默认实现**：漏实现必须编译失败，不能静默退化成 0（第 132 轮 R4）。
    fn timeout_ms(&self) -> u64;
}

/// 对 `ureq` 的薄封装。超时在构造 Agent 时统一设，调用点不再传。
pub struct UreqTransport {
    agent: ureq::Agent,
    timeout_ms: u64,
}

impl UreqTransport {
    pub fn new(timeout_ms: u64) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_millis(timeout_ms)))
            // 4xx/5xx 要在分类里区分反爬/限流，不能被 ureq 提前折成 Err 丢掉状态码。
            .http_status_as_error(false)
            .build();
        Self { agent: config.into(), timeout_ms }
    }
}

impl HttpTransport for UreqTransport {
    fn get(&mut self, url: &str) -> Result<(u16, String), String> {
        let mut resp = self.agent.get(url).call().map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
        Ok((status, body))
    }

    fn timeout_ms(&self) -> u64 {
        self.timeout_ms
    }
}

/// 真实抓取器：两步 GET（先 `productSoftware` 取版本，再 `specTable` 取参数表）。
///
/// 状态码 → 五类结果的映射（规格 §5.2 / F-12）：反爬、限流、真无此型号必须分开，
/// 否则「重试」与「进人工队列」两种处置失去依据。
pub struct HttpFetcher<T: HttpTransport> {
    pub transport: T,
    /// 时间戳由调用方给（便于回放与断言），**原样保存，不做占位替换**：
    /// 假时间（如 1970-01-01）一旦入库比空串更坏。空串就保持空串，
    /// 由 `fetched_at_missing()` 供接线处断言——不允许「空着也算填了」（N-131-4）。
    pub fetched_at: String,
    /// 最近一次失败的原始原因（N-131-2）。结果枚举只有五类，塞不进原因，
    /// 但「300 个 SKU 一起失败」时运维必须能看出是断网还是改版。
    pub last_error: Option<String>,
}

impl<T: HttpTransport> HttpFetcher<T> {
    pub fn new(transport: T, fetched_at: impl Into<String>) -> Self {
        Self { transport, fetched_at: fetched_at.into(), last_error: None }
    }

    /// 调用方是否漏传时间戳。`spec_job` 接线处应断言为 false。
    pub fn fetched_at_missing(&self) -> bool {
        fetched_at_is_missing(&self.fetched_at)
    }

    fn timeout_outcome(&mut self, err: String) -> FetchOutcome {
        let ms = self.transport.timeout_ms();
        // debug 下直接炸；release 下不能沉默——数字不能假装是真的，但分类仍保持「可重试」，
        // 否则真超时会被误路由进人工（第 133 轮 Q1）。
        debug_assert!(ms > 0, "Timeout{{ms}} 不得为 0：传输层必须给真实超时值");
        self.last_error = Some(timeout_reason(ms, &err));
        FetchOutcome::Timeout { ms }
    }

    fn transport_failure(&mut self, err: String) -> FetchOutcome {
        // 第 136 轮 H1'：**先清洗再判定**。用原文判定时，`...?timeout=60000 failed: io error`
        // 这种 URL 带 timeout 的 io 错误会被判成「超时可重试」，而存下的原因却写着 io error，
        // 同一行记录两个字段互相打脸。
        let safe = sanitize_transport_error(&err);
        // 判定看「丢掉 URL / 查询片之后的视图」，落库看清洗后的文本——两者分工不同。
        if looks_like_timeout(&err) {
            return self.timeout_outcome(safe);
        }
        // 原因留下再返回，不然「断网」与「改版」在结果里长得一模一样。
        self.last_error = Some(safe);
        FetchOutcome::StructureChanged
    }
}

/// 型号名只需要转义少数几个字符即可放进查询串（字母数字与 `-._~` 原样保留）。
fn encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// step1 的 `data` 是否为空（伪造型号与「真无此型号」都是这个形态）。
///
/// 不能用 `parse_software().is_none()` 代替：解析失败（结构变了）与「data 为空」是两件事，
/// 前者要进人工、后者是真无；混成一个会让「结构变化」被记成「没这个型号」。
/// step1 响应里 `data` 的四种形态。**「键都没有」不是「值为空」**：
/// 接口表达「没有此型号」的实测形态是 `{"code":0,"data":""}`（键在、值为空）；
/// 而 `{"code":404,"message":"err"}` 这种没有 `data` 键的响应，根本不是这个接口的应答，
/// 只能按「结构变了、进人工」处置——按 NotFound 处置等于把型号从产品库里划掉（第 133 轮 F2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step1Data {
    /// 键在、值为 null / 空串 / 空对象 / 空数组
    Empty,
    /// 键在、有内容
    Present,
    /// 响应里压根没有 `data` 键
    MissingKey,
    /// 压根不是 JSON
    NotJson,
}

fn step1_data_state(raw: &str) -> Step1Data {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Step1Data::NotJson;
    };
    match v.get("data") {
        None => Step1Data::MissingKey,
        Some(serde_json::Value::Null) => Step1Data::Empty,
        Some(serde_json::Value::String(s)) => {
            if s.trim().is_empty() { Step1Data::Empty } else { Step1Data::Present }
        }
        Some(serde_json::Value::Array(a)) => {
            if a.is_empty() { Step1Data::Empty } else { Step1Data::Present }
        }
        Some(serde_json::Value::Object(o)) => {
            if o.is_empty() { Step1Data::Empty } else { Step1Data::Present }
        }
        Some(_) => Step1Data::Present,
    }
}

/// 传输层错误串脱敏：**外部 transport 完全可以把整个 URL 和 token 塞进错误文本**，
/// 而这个字段要进审计表（将来还可能出机）。规则：含 `://` 的整段替换为 `<url>`，
/// 去掉 `token=`/`key=` 之类的查询片段，最后按**字符**截断到 200（不按字节，避免切坏中文）。
/// 判定输入：把「含 `://` 或 `?` 的整词」整段丢掉再做关键字匹配。
/// 为什么不是把 `timeout=` 加进脱敏名单：那会把 `timeout=30000 exceeded` 这种真超时
/// 洗成 `<redacted> exceeded`，真超时被推进人工、永不重试——用一个更严重的错换较轻的错
/// （第 137 轮 H1 两撇）。
/// 超时的拼写变体（**只收同一语义的写法，不收模糊语义**）。
/// 连字符 / 无连字符 / 中文写法都属于「同一个词」，不归一就会把「请求超时」记成「结构变」；
/// 而 `slow` / `latency` / `重试` 这类是猜，一律不收（第 138 轮 X2）。
/// 词级归一（第 139 轮 R2）：整串 substring 会把 `/timeout-config`、`timeout_waiting` 误判成超时。
/// 规则：① 丢掉含 `://` / `?` / `/` 的整词（路径段不是错误信号）；② 每个词再按标点切词；
/// ③ 逐词比对变体（`_` 视作词内字符，所以 `timeout_waiting…` 不算）。
fn timeout_probe_words(err: &str) -> Vec<String> {
    let mut words = Vec::new();
    for token in err.split_whitespace() {
        if token.contains("://") || token.contains('?') || token.contains('/') {
            continue;
        }
        let lowered = token.to_lowercase();
        for w in lowered.split(|c: char| "-=,:;()[]{}<>\"\'。，、：；！？".contains(c)) {
            if !w.is_empty() {
                words.push(w.to_string());
            }
        }
    }
    words
}

/// 超时判定本身：词级变体 + `timed out` / `time out` 两词组合。
fn looks_like_timeout(err: &str) -> bool {
    let words = timeout_probe_words(err);
    for w in &words {
        if w == "timeout" || w == "timedout" || w.contains("超时") || w.contains("逾时") {
            return true;
        }
    }
    words
        .windows(2)
        .any(|p| (p[0] == "timed" || p[0] == "time") && p[1] == "out")
}

pub fn sanitize_transport_error(err: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for token in err.split_whitespace() {
        let t_lower = token.to_ascii_lowercase();
        // 含查询片的词也整段替掉：`h/api?timeout=60000` 既不该进审计，也不该被当成超时信号。
        if token.contains("://") || token.contains('?') {
            parts.push("<url>".to_string());
        } else if t_lower.contains("token=") || t_lower.contains("key=") || t_lower.contains("secret") {
            parts.push("<redacted>".to_string());
        } else {
            parts.push(token.to_string());
        }
    }
    let joined = parts.join(" ");
    if joined.chars().count() > 200 {
        let head: String = joined.chars().take(200).collect();
        format!("{head}…")
    } else {
        joined
    }
}

/// 超时原因的文案。`ms == 0` 只可能来自「传输层没实现 `timeout_ms`」，
/// 这时数字不能假装是真的，但分类仍是可重试的 timeout（第 133 轮 Q1）。
fn timeout_reason(ms: u64, err: &str) -> String {
    if ms == 0 {
        format!("timeout_ms=0（传输层未报超时值）；原始错误：{err}")
    } else {
        err.to_string()
    }
}

/// 时间戳归一：`trim` 后为空就存空串。
/// 判定口径只在这里写一次，下游不必区分 `is_empty()` 与 `trim().is_empty()`（第 133 轮 F3）。
fn normalize_fetched_at(raw: &str) -> String {
    if fetched_at_is_missing(raw) { String::new() } else { raw.trim().to_string() }
}

/// 时间戳是否算「没填」。**只在这里定义一次**，Fetcher 与上层都调它，
/// 免得一处 `is_empty()`、一处 `trim().is_empty()` 慢慢分叉（第 134 轮软项）。
pub fn fetched_at_is_missing(ts: &str) -> bool {
    ts.trim().is_empty()
}

/// 反爬页面的粗判据。宁可多看两眼（进人工），也不要把它当成「没这个型号」。
/// step2 应答的**单一判定入口**（第 143 轮 N-142-1）。
///
/// `fetch_once` 与取证工具（`tests/verdict_dump.rs`，门禁消费它的输出）都走这一份顺序，
/// 语义变化只改这里——门禁不再自己复刻一份分类器，避免「一轮一次分叉」。
/// 返回 `(verdict, 原因)`，verdict ∈ `fetched` / `forbidden` / `rate_limited` / `challenge` /
/// `structure_changed`；只有 `fetched` 算成功抓取。
pub fn step2_verdict(status: u16, body: &str, step1_parseable: bool) -> (&'static str, Option<String>) {
    if let Some(kind) = blocked_for_status(status) {
        let tag = match kind {
            BlockKind::Forbidden => "forbidden",
            BlockKind::RateLimited => "rate_limited",
            BlockKind::Challenge => "challenge",
        };
        return (tag, Some(format!("HTTP {status} → {}", block_phrase(kind))));
    }
    if status != 200 {
        if looks_like_challenge(body) {
            return (
                "challenge",
                Some(format!("HTTP {status} → {}", block_phrase(BlockKind::Challenge))),
            );
        }
        return ("structure_changed", Some(format!("HTTP {status}（非 200）")));
    }
    if matches!(parse_table(body), Ok(Table::Params { .. })) {
        // step1 形状不可用（版本取不到）时不算抓到：参数表可能属于别的型号/版本。
        if !step1_parseable {
            return ("structure_changed", Some("step1 有 data 但取不到版本".to_string()));
        }
        return ("fetched", None);
    }
    if looks_like_challenge(body) {
        return (
            "challenge",
            Some(format!("解析失败，命中反爬标记 → {}", block_phrase(BlockKind::Challenge))),
        );
    }
    let reason = match api_error_code(body) {
        Some(code) => format!("返回 code={code}（接口报错，非参数表形态）"),
        None => "无参数节点（参数表结构变了或该型号无参数；也可能是 200 + JSON 错误体形态的拦截页）"
            .to_string(),
    };
    ("structure_changed", Some(reason))
}

/// 应答是不是「接口报错体」：JSON 且 `code` 存在且非 0。取不到就是 None。
fn api_error_code(body: &str) -> Option<i64> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let code = v.get("code")?.as_i64()?;
    if code == 0 {
        None
    } else {
        Some(code)
    }
}

fn looks_like_challenge(body: &str) -> bool {
    // 第 139 轮 Y1：**本函数只在结构解析失败 / 非 200 / 非 JSON 时才被调用**（顺序见 fetch_once），
    // 所以页面正文里出现「短信验证码」这类业务描述不会误判——正常参数页在解析成功那一刻就归位了。
    const MARKERS: [&str; 8] = [
        "captcha",
        "验证码",
        "安全验证",
        "just a moment",
        "cf-challenge",
        "access denied",
        "访问被阻断",
        "安全威胁",
    ];
    let lowered = body.to_ascii_lowercase();
    MARKERS.iter().any(|m| lowered.contains(m))
}

/// 拦截类型的对外文案：进审计表/人工队列的是给业务和补录员看的，不往里带 Debug 枚举名（第 135 轮 T1）。
fn block_phrase(kind: BlockKind) -> &'static str {
    match kind {
        BlockKind::Forbidden => "被拒绝（无权限）",
        BlockKind::RateLimited => "被限流",
        BlockKind::Challenge => "反爬验证页",
    }
}

fn blocked_for_status(status: u16) -> Option<BlockKind> {
    match status {
        401 | 403 | 407 => Some(BlockKind::Forbidden),
        429 | 503 => Some(BlockKind::RateLimited),
        _ => None,
    }
}

impl<T: HttpTransport> Fetcher for HttpFetcher<T> {
    fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    fn fetch_once(&mut self, req: &SpecRequest) -> FetchOutcome {
        // 每次调用都从干净状态开始：否则「先失败后成功」的结果会挂着上一条失败原因，
        // 审计表里出现「抓取成功但原因是 DNS 失败」这种自相矛盾的记录（第 132 轮 R3）。
        self.last_error = None;
        let base = req.base.trim_end_matches('/');
        let sku = encode_query_component(&req.sku);
        let step1_url = format!("{base}/spec/productSoftware?productModel={sku}");

        let step1 = match self.transport.get(&step1_url) {
            Ok(v) => v,
            Err(err) => return self.transport_failure(err),
        };
        let (s1_status, s1_body) = step1;
        if let Some(kind) = blocked_for_status(s1_status) {
            // 只记状态码，**不拼 body / 不拼 URL**：transport 的错误串与响应体都是不可信输入，
            // 将来要出机（R-16 白名单）时这两个字段必须是可控的短句（第 134 轮 G1 / S5）。
            self.last_error = Some(format!("step1 HTTP {s1_status} → {}", block_phrase(kind)));
            return FetchOutcome::Blocked { kind };
        }
        if s1_status != 200 {
            // 非 200 的正文若是拦截页（405 + 中文拦截文案），先判被挡，不要记成「结构变了」。
            if looks_like_challenge(&s1_body) {
                self.last_error = Some(format!("step1 HTTP {s1_status} → {}", block_phrase(BlockKind::Challenge)));
                return FetchOutcome::Blocked { kind: BlockKind::Challenge };
            }
            self.last_error = Some(format!("step1 HTTP {s1_status}（非 200）"));
            return FetchOutcome::StructureChanged;
        }
        match step1_data_state(&s1_body) {
            // 伪造型号实测形态：code=0 且 data=""。**只判 code 会误成功**，所以这里判 data。
            // NotFound 是**正常结论**，不是失败原因：写进 last_error 会让审计表出现
            // 「失败原因：无此型号」（第 135 轮小账）。原因字段只记「为什么没抓成」。
            Step1Data::Empty => return FetchOutcome::NotFound,
            // 没有 data 键 / 不是 JSON：拒绝按「没这个型号」处置（第 133 轮 F2）。
            Step1Data::MissingKey => {
                self.last_error = Some("step1 应答没有 data 键（不是本接口的形态）".to_string());
                return FetchOutcome::StructureChanged;
            }
            Step1Data::NotJson => {
                // 结构优先的反面：解析不了才允许看文案（Y1）。
                if looks_like_challenge(&s1_body) {
                    self.last_error = Some(format!("step1 非 JSON → {}", block_phrase(BlockKind::Challenge)));
                    return FetchOutcome::Blocked { kind: BlockKind::Challenge };
                }
                self.last_error = Some("step1 应答不是 JSON".to_string());
                return FetchOutcome::StructureChanged;
            }
            Step1Data::Present => {}
        }
        // C-131-1（大）：已知版本（续跑）时，**不拿 step1 的解析结果改判 NotFound**。
        // 否则 step1 轻微变形就会把存在的型号记成不存在，等于从产品库里划掉它。
        let software = match req.software.clone().or_else(|| parse_software(&s1_body)) {
            Some(v) => v,
            None => {
                self.last_error = Some("step1 有 data 但取不到 software 版本".to_string());
                return FetchOutcome::StructureChanged;
            }
        };

        let step2_url = format!(
            "{base}/spec/specTable?productModel={sku}&software={}",
            encode_query_component(&software)
        );
        let (s2_status, s2_body) = match self.transport.get(&step2_url) {
            Ok(v) => v,
            Err(err) => return self.transport_failure(err),
        };
        // 判定顺序只在 `step2_verdict()` 里写一次（第 143 轮 N-142-1）。
        let step1_parseable = parse_software(&s1_body).is_some();
        let (verdict, reason) = step2_verdict(s2_status, &s2_body, step1_parseable);
        if let Some(r) = &reason {
            self.last_error = Some(format!("step2 {r}"));
        }
        match verdict {
            "fetched" => FetchOutcome::Fetched {
                raw: s2_body,
                requested_url: step2_url,
                fetched_at: normalize_fetched_at(&self.fetched_at),
            },
            "forbidden" => FetchOutcome::Blocked { kind: BlockKind::Forbidden },
            "rate_limited" => FetchOutcome::Blocked { kind: BlockKind::RateLimited },
            "challenge" => FetchOutcome::Blocked { kind: BlockKind::Challenge },
            _ => FetchOutcome::StructureChanged,
        }
    }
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
        let Table::Params { rows, model } = t else { panic!("应为参数行") };
        assert_eq!(model.as_deref(), Some("XXAAAA"), "内部型号要带出来（规范化后）");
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
        // 规格 §5.4.2 硬约束 3：三台**页面内部写着不同型号**却拿到完全相同的参数内容，
        // 至少一方被错配 → 一律进人工，不得各自记成证据。
        let rows = vec![
            ParamRow { group: "系列".into(), title: "系列".into(), value: "PM-7X00".into() },
        ];
        let mut per_sku = std::collections::BTreeMap::new();
        for (sku, model) in [("PM-0001", "PM-0001"), ("PM-0002", "PM-0002"), ("PM-0003", "PM-0003")] {
            per_sku.insert(sku.to_string(), (Some(model.to_string()), rows.clone()));
        }
        // 第四台内容不同，不得被卷进去
        per_sku.insert(
            "PM-0004".to_string(),
            (
                Some("PM-0004".to_string()),
                vec![ParamRow { group: "系列".into(), title: "系列".into(), value: "PM-8X00".into() }],
            ),
        );
        let r = same_content_report(&per_sku);
        assert_eq!(r.conflicts.len(), 1, "只有一组跨型号冲突");
        assert_eq!(r.conflicts[0], vec!["PM-0001", "PM-0002", "PM-0003"]);
        assert!(r.no_identity.is_empty());
        assert!(r.duplicate_pages.is_empty());
    }

    #[test]
    fn same_model_two_spellings_is_not_a_conflict() {
        // C-101-1：两个文件名写法（报价单省了前缀）指向**同一台**，不算冲突；
        // 否则正常型号会因为多一个文件名而进人工。
        let rows = vec![ParamRow { group: "系列".into(), title: "系列".into(), value: "PM-7X00".into() }];
        let mut per_sku = std::collections::BTreeMap::new();
        per_sku.insert("PM-0101".to_string(), (Some("PM-0101".to_string()), rows.clone()));
        per_sku.insert("0101".to_string(), (Some("PM-0101".to_string()), rows.clone()));
        let r = same_content_report(&per_sku);
        assert!(r.conflicts.is_empty(), "同一型号两种写法不得判为跨型号冲突");
        assert_eq!(r.duplicate_pages, vec![vec!["0101".to_string(), "PM-0101".to_string()]]);
    }

    #[test]
    fn same_content_without_page_identity_is_listed_separately() {
        // 页面没写自己是谁：理由比「同内容」更硬——不知道这行属于哪台，不得作证据。
        let rows = vec![ParamRow { group: "系列".into(), title: "系列".into(), value: "PM-7X00".into() }];
        let mut per_sku = std::collections::BTreeMap::new();
        per_sku.insert("PM-0201".to_string(), (None, rows.clone()));
        per_sku.insert("PM-0202".to_string(), (None, rows.clone()));
        let r = same_content_report(&per_sku);
        assert!(r.conflicts.is_empty(), "无身份不得混进跨型号冲突");
        assert_eq!(r.no_identity, vec![vec!["PM-0201".to_string(), "PM-0202".to_string()]]);
    }

    #[test]
    fn one_identified_page_plus_anonymous_pages_is_conservative() {
        // N-102-2：模板页（无身份）+ 带型号头的模板页（有身份）内容相同 → 有身份那台也不能信。
        let rows = vec![ParamRow { group: "系列".into(), title: "系列".into(), value: "PM-7X00".into() }];
        let mut per_sku = std::collections::BTreeMap::new();
        per_sku.insert("PM-0301".to_string(), (Some("PM-0301".to_string()), rows.clone()));
        per_sku.insert("PM-0302".to_string(), (None, rows.clone()));
        let r = same_content_report(&per_sku);
        assert_eq!(r.conflicts.len(), 1, "混合组整组进人工");
        assert_eq!(r.conflicts[0], vec!["PM-0301".to_string(), "PM-0302".to_string()]);
        assert_eq!(r.no_identity, vec![vec!["PM-0302".to_string()]], "无身份单列仍保留");
    }

    #[test]
    fn empty_rows_never_count_as_same_content() {
        // 空参数是「没拿到」，不是「拿到了同样的空」——不能因为都空就把型号判成同内容。
        let mut per_sku = std::collections::BTreeMap::new();
        per_sku.insert("PM-0001".to_string(), (Some("PM-0001".to_string()), Vec::new()));
        per_sku.insert("PM-0002".to_string(), (Some("PM-0002".to_string()), Vec::new()));
        let r = same_content_report(&per_sku);
        assert!(r.conflicts.is_empty() && r.no_identity.is_empty() && r.duplicate_pages.is_empty());
    }

    // ------------------------------------------------------------ HTTP 实现层

    struct MockTransport {
        replies: Vec<Result<(u16, String), String>>,
        pub urls: Vec<String>,
        timeout_ms: u64,
    }

    impl MockTransport {
        fn new(replies: Vec<Result<(u16, String), String>>) -> Self {
            Self { replies, urls: Vec::new(), timeout_ms: 0 }
        }

        fn with_timeout(mut self, ms: u64) -> Self {
            self.timeout_ms = ms;
            self
        }
    }

    impl HttpTransport for MockTransport {
        fn get(&mut self, url: &str) -> Result<(u16, String), String> {
            self.urls.push(url.to_string());
            if self.replies.is_empty() {
                return Err("no more replies".into());
            }
            self.replies.remove(0)
        }

        fn timeout_ms(&self) -> u64 {
            self.timeout_ms
        }
    }

    fn req(base: &str, sku: &str) -> SpecRequest {
        SpecRequest { sku: sku.into(), base: base.into(), software: None }
    }

    #[test]
    fn http_fake_model_is_not_found_not_success() {
        // C-81-2 实测形态：伪造型号 code=0 且 data=""。只判 code 会误成功。
        let fake = r#"{"code":0,"data":"","message":"ok"}"#.to_string();
        let mut f = HttpFetcher::new(MockTransport::new(vec![Ok((200, fake))]), "t");
        assert_eq!(f.fetch_once(&req("https://x.invalid/anno/api", "PM-FAKE")), FetchOutcome::NotFound);
        assert_eq!(f.transport.urls.len(), 1, "NotFound 只该走一步，不该再请求参数表");
    }

    #[test]
    fn http_two_step_builds_urls_without_hardcoded_domain() {
        let step1 = r#"{"code":0,"data":[{"software":"V1.0","latest":true}]}"#.to_string();
        // 字段名按 parse_table 的真实读法：spec1=组、spec2=项、val=值（空 val 不算参数）。
        let step2 = r#"{"code":0,"data":{"specItems":[{"productModel":"PM-1","spec1":"端口","spec2":"电口","val":"24"}]}}"#.to_string();
        let mut f = HttpFetcher::new(MockTransport::new(vec![Ok((200, step1)), Ok((200, step2))]), "2026-12-08T00:00:00Z");
        let out = f.fetch_once(&req("https://x.invalid/anno/api/", "PM-1"));
        assert!(matches!(out, FetchOutcome::Fetched { .. }), "{out:?}");
        assert_eq!(f.transport.urls.len(), 2);
        assert!(f.transport.urls[0].ends_with("/spec/productSoftware?productModel=PM-1"), "{}", f.transport.urls[0]);
        assert!(f.transport.urls[1].contains("software=V1.0"), "{}", f.transport.urls[1]);
        assert!(!f.transport.urls[0].contains("//anno"), "base 末尾斜杠不得拼出双斜杠");
    }

    #[test]
    fn http_rate_limit_and_forbidden_are_blocked() {
        let mut f = HttpFetcher::new(MockTransport::new(vec![Ok((429, String::new()))]), "t");
        assert_eq!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::Blocked { kind: BlockKind::RateLimited });

        let mut f2 = HttpFetcher::new(MockTransport::new(vec![Ok((403, String::new()))]), "t");
        assert_eq!(f2.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::Blocked { kind: BlockKind::Forbidden });
    }

    #[test]
    fn status_code_wins_over_marker_text() {
        // 第 145 轮 N-145-2：这三行把「状态码优先于文案」的顺序钉死。
        // 关键：**必须让 step1 正常返回**，否则 403 在 step1 阶段就被
        // `blocked_for_status` 拦下，压根走不到 `step2_verdict()`，这条用例就成了假的
        // （第 145 轮我自己先写错过一版：门禁与单测都不红，但顺序改了它们也不红）。
        // 顺序一旦反过来，403/429 会先命中「访问被阻断」变成 Challenge，本用例立刻红。
        // 门禁看不到这个差别（blocked 的合法集合同时接受 forbidden/challenge），
        // 所以顺序只由这里守，不要指望 mutation-check。
        let step1 = r#"{"code":0,"data":[{"software":"V1.0","latest":true}]}"#.to_string();
        let body = "<html>访问被阻断</html>".to_string();

        let mut f403 = HttpFetcher::new(
            MockTransport::new(vec![Ok((200, step1.clone())), Ok((403, body.clone()))]),
            "t",
        );
        assert_eq!(
            f403.fetch_once(&req("https://x.invalid", "PM-1")),
            FetchOutcome::Blocked { kind: BlockKind::Forbidden },
            "step2 403 + 拦截文案 必须先按状态码判 Forbidden"
        );

        let mut f429 = HttpFetcher::new(
            MockTransport::new(vec![Ok((200, step1.clone())), Ok((429, body.clone()))]),
            "t",
        );
        assert_eq!(
            f429.fetch_once(&req("https://x.invalid", "PM-1")),
            FetchOutcome::Blocked { kind: BlockKind::RateLimited },
            "step2 429 + 拦截文案 必须先按状态码判 RateLimited"
        );

        // 405 没有状态码定性，回到文案判定 → Challenge
        let mut f405 = HttpFetcher::new(
            MockTransport::new(vec![Ok((200, step1)), Ok((405, body))]),
            "t",
        );
        assert_eq!(
            f405.fetch_once(&req("https://x.invalid", "PM-1")),
            FetchOutcome::Blocked { kind: BlockKind::Challenge },
            "step2 405 无状态码定性，按文案判 Challenge"
        );
    }

    #[test]
    fn blocked_status_table_is_covered_row_by_row() {
        // 第 146 轮 N-146-2：状态码映射改**表驱动**，增删一个码必须同时改这张表。
        // 注意：本表只看 kind，钉不住「非 200 分支排在 200 分支之前」这个**顺序**；
        // 顺序的真正守门人是 `every_failure_branch_leaves_a_reason`（第 149 轮 T12 实测：
        // 短路 `if status != 200` 会让那条红、而本表仍绿）。别把那条的 needle 放宽。
        // 逐条写断言的旧写法漏过 503（141 轮 STATUS_MAPPED 先例），表驱动让漏项立刻红。
        // 顺序也在这里再钉一次：401/403/407 即便带拦截文案也必须 Forbidden。
        let step1 = r#"{"code":0,"data":[{"software":"V1.0","latest":true}]}"#.to_string();
        let body = "<html>访问被阻断</html>".to_string();
        let table: [(u16, BlockKind); 7] = [
            (401, BlockKind::Forbidden),
            (403, BlockKind::Forbidden),
            (407, BlockKind::Forbidden),
            (429, BlockKind::RateLimited),
            (503, BlockKind::RateLimited),
            (405, BlockKind::Challenge),
            (500, BlockKind::Challenge),
        ];
        for (status, want) in table {
            let mut f = HttpFetcher::new(
                MockTransport::new(vec![Ok((200, step1.clone())), Ok((status, body.clone()))]),
                "t",
            );
            assert_eq!(
                f.fetch_once(&req("https://x.invalid", "PM-1")),
                FetchOutcome::Blocked { kind: want },
                "HTTP {status} 应判 {want:?}"
            );
        }

        // 第 147 轮 N-147-1：非 200、**无拦截文案** → structure_changed（页面改版队列），
        // 不是 challenge（反爬队列）。两条队列的处理人、重试策略都不同，误报会让人去换 IP。
        // 418 特意选一个未被 blocked_for_status 映射的码，避免和「状态码优先」搅在一起。
        for status in [500u16, 418] {
            let mut f = HttpFetcher::new(
                MockTransport::new(vec![
                    Ok((200, step1.clone())),
                    Ok((status, "<html>服务器开小差</html>".to_string())),
                ]),
                "t",
            );
            assert_eq!(
                f.fetch_once(&req("https://x.invalid", "PM-1")),
                FetchOutcome::StructureChanged,
                "HTTP {status} 无拦截文案 应判 StructureChanged"
            );
        }
    }

    #[test]
    fn http_challenge_page_is_not_not_found() {
        let body = "<html>安全验证 captcha</html>".to_string();
        let mut f = HttpFetcher::new(MockTransport::new(vec![Ok((200, body))]), "t");
        assert_eq!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::Blocked { kind: BlockKind::Challenge });
    }

    #[test]
    fn http_timeout_reports_transport_value_and_keeps_reason() {
        // N-131-1：Timeout{ms} 必须等于传输层实际值（这里 1500），不能再有第二个数字来源。
        let mut f = HttpFetcher::new(
            MockTransport::new(vec![Err("request timeout".into())]).with_timeout(1500),
            "t",
        );
        assert_eq!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::Timeout { ms: 1500 });
        assert!(f.last_error.as_deref().unwrap_or("").contains("timeout"), "失败原因必须留下");

        // N-131-2：DNS/连接失败的原文要留住，否则断网和改版在结果里长得一样。
        let mut f2 = HttpFetcher::new(MockTransport::new(vec![Err("dns failure".into())]), "t");
        assert_eq!(f2.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::StructureChanged);
        assert_eq!(f2.last_error.as_deref(), Some("dns failure"));
    }

    #[test]
    fn http_garbage_step1_is_structure_changed_not_not_found() {
        // 结构变了（不是 JSON）与「真无此型号」必须分开：前者进人工，后者才判 NotFound。
        let mut f = HttpFetcher::new(MockTransport::new(vec![Ok((200, "<html>oops</html>".into()))]), "t");
        assert_eq!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::StructureChanged);
    }

    #[test]
    fn empty_definition_is_shared_by_all_three_entry_points() {
        // C-131-1（T12 第 131 轮给的五行业收口）：
        // classify / fetch_once(software=None) / fetch_once(software=Some) 三处必须逐格一致。
        let step2_ok = r#"{"code":0,"data":{"specItems":[{"productModel":"PM-1","spec1":"端口","spec2":"电口","val":"24"}]}}"#.to_string();

        let cases: Vec<(&str, FetchOutcome)> = vec![
            (r#"{"code":0,"data":null}"#, FetchOutcome::NotFound),
            (r#"{"code":0,"data":""}"#, FetchOutcome::NotFound),
            (r#"{"code":0,"data":{}}"#, FetchOutcome::NotFound),
            (r#"{"code":0,"data":{"software":null}}"#, FetchOutcome::StructureChanged),
        ];
        for (step1, want) in cases {
            assert_eq!(
                classify(step1, &step2_ok, "https://x.invalid", "t"),
                want,
                "classify 与约定不一致：{step1}"
            );
            let mut f = HttpFetcher::new(
                MockTransport::new(vec![Ok((200, step1.to_string())), Ok((200, step2_ok.clone()))]),
                "t",
            );
            assert_eq!(f.fetch_once(&req("https://x.invalid", "PM-1")), want, "software=None 不一致：{step1}");

            let mut f2 = HttpFetcher::new(
                MockTransport::new(vec![Ok((200, step1.to_string())), Ok((200, step2_ok.clone()))]),
                "t",
            );
            let mut r2 = req("https://x.invalid", "PM-1");
            r2.software = Some("V9".into());
            assert_eq!(f2.fetch_once(&r2), want, "software=Some 不一致：{step1}");
        }

        // 第五行：data 有可用版本 + step2 有效 → 三处都算「抓到了」（第 132 轮软项 4：补齐后两格）
        let step1_ok = r#"{"code":0,"data":[{"software":"V1","latest":true}]}"#;
        assert!(
            matches!(classify(step1_ok, &step2_ok, "https://x.invalid", "t"), FetchOutcome::Fetched { .. }),
            "classify 第五行应为 Fetched"
        );
        let mut f = HttpFetcher::new(
            MockTransport::new(vec![Ok((200, step1_ok.to_string())), Ok((200, step2_ok.clone()))]),
            "t",
        );
        assert!(
            matches!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::Fetched { .. }),
            "software=None 第五行应为 Fetched"
        );
        let mut f2 = HttpFetcher::new(
            MockTransport::new(vec![Ok((200, step1_ok.to_string())), Ok((200, step2_ok.clone()))]),
            "t",
        );
        let mut r2 = req("https://x.invalid", "PM-1");
        r2.software = Some("V1".into());
        assert!(
            matches!(f2.fetch_once(&r2), FetchOutcome::Fetched { .. }),
            "software=Some 第五行应为 Fetched"
        );
    }

    #[test]
    fn known_software_never_turns_existing_model_into_not_found() {
        // C-131-1（大）：续跑时已知版本，step1 变形**不得**把存在的型号判成不存在。
        // 按 T12 第 131 轮那张矩阵，`{"software":null}` 的正解是 StructureChanged（进人工），
        // 只要不是 NotFound 就说明「不会从产品库里划掉这台」。
        let step1 = r#"{"code":0,"data":{"software":null}}"#.to_string();
        let step2 = r#"{"code":0,"data":{"specItems":[{"productModel":"PM-1","spec1":"端口","spec2":"电口","val":"24"}]}}"#.to_string();
        let mut f = HttpFetcher::new(MockTransport::new(vec![Ok((200, step1)), Ok((200, step2))]), "t");
        let mut r = req("https://x.invalid", "PM-1");
        r.software = Some("V1".into());
        let out = f.fetch_once(&r);
        assert_ne!(out, FetchOutcome::NotFound, "已知版本时把存在的型号判成了 NotFound");
        assert_eq!(out, FetchOutcome::StructureChanged, "矩阵正解是结构变化，进人工");
    }

    #[test]
    fn missing_data_key_is_structure_changed_not_not_found() {
        // 第 133 轮 F2 / P1'：`data` 键都没有 ≠ 值为空。NotFound 是删库级结论，不得由它触发。
        let no_key = r#"{"code":404,"message":"err"}"#;
        assert_eq!(classify(no_key, r#"{"code":0,"data":{}}"#, "u", "t"), FetchOutcome::StructureChanged);
        let mut f = HttpFetcher::new(MockTransport::new(vec![Ok((200, no_key.to_string()))]), "t");
        assert_eq!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::StructureChanged);
        // 对照组：键在、值为空，仍是 NotFound
        let empty = r#"{"code":0,"data":""}"#;
        let mut f2 = HttpFetcher::new(MockTransport::new(vec![Ok((200, empty.to_string()))]), "t");
        assert_eq!(f2.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::NotFound);
    }

    #[test]
    fn fetched_at_is_normalized_to_empty_string() {
        // 第 133 轮 F3：空白时间戳在构造处就归一成空串，下游只需判 is_empty()。
        match classify(r#"{"code":0,"data":[{"software":"V1"}]}"#, r#"{"code":0,"data":{"specItems":[{"productModel":"PM-1","spec1":"a","spec2":"b","val":"1"}]}}"#, "u", "   ") {
            FetchOutcome::Fetched { fetched_at, .. } => assert_eq!(fetched_at, ""),
            other => panic!("期望 Fetched，实得 {other:?}"),
        }
    }

    #[test]
    fn replay_never_stamps_1970_and_reports_reason() {
        // 第 133 轮 F1 / P3' + Q3 / P2'：回放不得冒充时间；缺 dump 必须给原因。
        let mut r = ReplayFetcher::default().with_page(
            "PM-1",
            r#"{"code":0,"data":[{"software":"V1"}]}"#,
            r#"{"code":0,"data":{"specItems":[{"productModel":"PM-1","spec1":"a","spec2":"b","val":"1"}]}}"#,
        );
        match r.fetch_once(&req("https://x.invalid", "PM-1")) {
            FetchOutcome::Fetched { fetched_at, .. } => {
                assert_eq!(fetched_at, "", "回放默认不得写任何时间戳");
                assert!(!fetched_at.contains("1970"), "1970 冒充时间被禁止");
            }
            other => panic!("期望 Fetched，实得 {other:?}"),
        }
        assert!(r.last_error().is_none(), "成功回放不该有失败原因");

        assert_eq!(r.fetch_once(&req("https://x.invalid", "PM-NODUMP")), FetchOutcome::StructureChanged);
        assert_eq!(r.last_error(), Some("no dump for PM-NODUMP"), "缺 dump 必须留下原因");

        let mut r2 = ReplayFetcher::default()
            .with_page("PM-1", r#"{"code":0,"data":[{"software":"V1"}]}"#, r#"{"code":0,"data":{"specItems":[]}}"#)
            .with_fetched_at("2026-12-08T00:00:00Z");
        assert!(matches!(r2.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::StructureChanged));
    }

    #[test]
    fn zero_timeout_does_not_pass_as_real_number() {
        // 第 133 轮 Q1：transport 未报超时值时，分类仍可重试，但原因里必须写明 0 是假的。
        // debug 构建下 `timeout_outcome` 的 debug_assert 会先炸，所以这里直接钉文案函数。
        assert!(timeout_reason(0, "request timeout").contains("timeout_ms=0"));
        assert_eq!(timeout_reason(1500, "request timeout"), "request timeout");
    }

    #[test]
    fn every_failure_branch_leaves_a_reason() {
        // 第 134 轮 G1 / 第 135 轮软项：分支数要与 HttpFetcher 里写原因的分支对齐（12 条）。
        let ok1 = r#"{"code":0,"data":[{"software":"V1"}]}"#.to_string();
        let cases: Vec<(Vec<Result<(u16, String), String>>, &str)> = vec![
            (vec![Ok((200, r#"{"code":404,"message":"err"}"#.to_string()))], "没有 data 键"),
            (vec![Ok((200, "<html>oops</html>".to_string()))], "不是 JSON"),
            (vec![Ok((200, r#"{"code":0,"data":{"x":1}}"#.to_string()))], "取不到 software"),
            (vec![Ok((200, ok1.clone())), Ok((200, r#"{"code":0,"data":{"specItems":[]}}"#.to_string()))], "无参数节点"),
            (vec![Ok((200, "<html>安全验证</html>".to_string()))], "反爬验证页"),
            (vec![Ok((403, String::new()))], "HTTP 403"),
            (vec![Ok((401, String::new()))], "HTTP 401"),
            (vec![Ok((407, String::new()))], "HTTP 407"),
            (vec![Ok((429, String::new()))], "HTTP 429"),
            (vec![Ok((200, ok1.clone())), Ok((403, String::new()))], "step2 HTTP 403"),
            (vec![Ok((200, ok1.clone())), Ok((500, String::new()))], "step2 HTTP 500"),
            (vec![Ok((200, ok1.clone())), Ok((200, "<html>安全验证</html>".to_string()))], "step2 解析失败"),
            (vec![Ok((200, ok1.clone())), Ok((200, r#"{"code":500,"message":"internal error"}"#.to_string()))], "接口报错"),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for (replies, needle) in cases {
            let mut f = HttpFetcher::new(MockTransport::new(replies), "t");
            let out = f.fetch_once(&req("https://x.invalid", "PM-1"));
            let reason = f
                .last_error()
                .unwrap_or_else(|| panic!("{out:?} 没有留下原因"))
                .to_string();
            assert!(reason.contains(needle), "期望原因含「{needle}」，实得「{reason}」");
            seen.insert(reason);
        }
        assert_eq!(seen.len(), 13, "13 个分支的原因不应重复成一句");
    }

    #[test]
    fn transport_error_is_sanitized_before_storage() {
        // 第 135 轮 H3 / P3 三撇：外部 transport 可能把 URL 与 token 塞进错误串，
        // 这些串要进审计表，落库前必须脱敏。
        let dirty = "SECRET-MARK io error while reading https://intranet.local/api?token=abc123";
        let mut f = HttpFetcher::new(MockTransport::new(vec![Err(dirty.into())]), "t");
        assert_eq!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::StructureChanged);
        let reason = f.last_error().unwrap_or("");
        assert!(!reason.contains("SECRET"), "错误串里的敏感词不得原样落库：{reason}");
        assert!(!reason.contains("abc123"), "token 值不得原样落库：{reason}");
        assert!(!reason.contains("intranet.local"), "URL 不得原样落库：{reason}");
        assert!(reason.contains("<url>"), "URL 应被替换为占位：{reason}");

        // 超时路径同样要脱敏（它走 timeout_outcome，但入口已 sanitize）
        let mut f2 = HttpFetcher::new(
            MockTransport::new(vec![Err("timeout while calling https://x.local/a?key=k1".into())]).with_timeout(900),
            "t",
        );
        assert_eq!(f2.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::Timeout { ms: 900 });
        let r2 = f2.last_error().unwrap_or("");
        assert!(!r2.contains("x.local"), "超时原因里也不得留 URL：{r2}");
        assert!(r2.to_ascii_lowercase().contains("timeout"), "可重试判定要用的关键字不能被抹掉：{r2}");
    }

    #[test]
    fn timeout_is_decided_after_sanitizing() {
        // 第 136 轮 H1' / P1 四撇：一真一假放同一用例里，只测一边会把另一边修坏。
        // 假：URL 里带 timeout=60000 的 io 错误，不是超时。
        let fake_timeout = "GET https://h.invalid/api?timeout=60000 failed: io error";
        let mut f = HttpFetcher::new(MockTransport::new(vec![Err(fake_timeout.into())]).with_timeout(1000), "t");
        assert_eq!(
            f.fetch_once(&req("https://x.invalid", "PM-1")),
            FetchOutcome::StructureChanged,
            "URL 里带 timeout= 的 io 错误不得被判成超时"
        );
        assert!(!f.last_error().unwrap_or("").contains("timeout=60000"));

        // 真：清洗后仍含 timeout 关键字，必须照旧判超时（可重试）。
        let mut f2 = HttpFetcher::new(
            MockTransport::new(vec![Err("timed out after 60s".into())]).with_timeout(1000),
            "t",
        );
        assert_eq!(f2.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::Timeout { ms: 1000 });
    }

    #[test]
    fn query_fragment_cannot_fake_a_timeout() {
        // 第 137 轮 H1 两撇 / P1 五撇：一真一假同用例。
        // 假：无协议头、靠查询片冒充的「timeout」不得判超时。
        let mut f = HttpFetcher::new(
            MockTransport::new(vec![Err("h/api?timeout=60000 io error".into())]).with_timeout(1000),
            "t",
        );
        assert_eq!(
            f.fetch_once(&req("https://x.invalid", "PM-1")),
            FetchOutcome::StructureChanged,
            "查询片里的 timeout 不得让 io 错误变成超时"
        );
        assert!(!f.last_error().unwrap_or("").contains("timeout=60000"), "查询片不该进审计原因");

        // 真：`timeout=30000 exceeded` 没有 `?`，关键字必须保留 → 仍判超时。
        let mut f2 = HttpFetcher::new(
            MockTransport::new(vec![Err("timeout=30000 exceeded".into())]).with_timeout(1000),
            "t",
        );
        assert_eq!(
            f2.fetch_once(&req("https://x.invalid", "PM-1")),
            FetchOutcome::Timeout { ms: 1000 },
            "把 timeout= 加进脱敏名单会修坏这条真超时"
        );
    }

    /// 第 139 轮 Y1 / P1 七撇：真实参数页里出现「短信验证码」这类业务词，必须仍然 Fetched。
    #[test]
    fn params_page_mentioning_captcha_is_still_fetched() {
        let step2 = r#"{"code":0,"data":{"specItems":[
            {"spec1":"安全","spec2":"登录","title":"登录","val":"支持","description":"身份认证通过后向用户发送短信验证码，短信验证码校验通过后才认为成功登录","productModel":"XX-AAAA"}
        ]}}"#;
        let mut f = HttpFetcher::new(
            MockTransport::new(vec![Ok((200, STEP1_OK.to_string())), Ok((200, step2.to_string()))]),
            "t",
        );
        match f.fetch_once(&req("https://x.invalid", "PM-1")) {
            FetchOutcome::Fetched { .. } => {}
            other => panic!("正文里出现「验证码」的业务页被误判成反爬：{other:?}"),
        }
    }

    /// 第 139 轮 Y1 / P1 七撇另一半：真被挡页（HTTP 405 + 拦截文案）必须判被挡，不能 Fetched。
    /// Y1 的真实语料复核（默认不跑：读 `.local/spec-dump/*.json`，不入库）。
    /// `cargo test -p ictwb-fetch --offline -- --ignored local_dumps` 可复现：
    /// 正文里带「验证码」的正常参数页必须被判 Fetched（工单口径：误判 0）。
    #[test]
    #[ignore = "读本地 .local dump（不入库），供审查员现场复核"]
    fn local_dumps_with_captcha_text_are_fetched() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/spec-dump");
        if !dir.exists() {
            return;
        }
        let mut checked = 0usize;
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Ok(body) = std::fs::read_to_string(&path) else { continue };
            if !body.contains("验证码") {
                continue;
            }
            checked += 1;
            assert!(
                matches!(classify(STEP1_OK, &body, "u", "t"), FetchOutcome::Fetched { .. }),
                "{} 含「验证码」但解析成功，应判 Fetched",
                path.display()
            );
        }
        assert!(checked > 0, "没有找到含「验证码」的语料，本用例等于没跑");
        println!("checked {checked} 份含「验证码」的真实参数页，全部 Fetched");
    }

    /// 第 141 轮 N-141-1 的对偶：JSON 体带拦截文案、HTTP 非 200 且状态码本身不映射成
    /// Forbidden/RateLimited（这里用 405），必须判被挡——「非 200 先看文案」这条顺序的证。
    #[test]
    fn json_error_body_with_marker_on_non_mapped_status_is_challenge() {
        let body = r#"{"code":405,"message":"访问被阻断，检测到安全威胁"}"#;
        let mut f = HttpFetcher::new(
            MockTransport::new(vec![Ok((200, STEP1_OK.to_string())), Ok((405, body.to_string()))]),
            "t",
        );
        assert_eq!(
            f.fetch_once(&req("https://x.invalid", "PM-1")),
            FetchOutcome::Blocked { kind: BlockKind::Challenge }
        );
    }

    #[test]
    fn blocked_page_is_challenge_even_on_non_200() {
        let blocked = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/step1/malformed.html"
        ));
        let mut f = HttpFetcher::new(MockTransport::new(vec![Ok((405, blocked.to_string()))]), "t");
        assert_eq!(
            f.fetch_once(&req("https://x.invalid", "PM-1")),
            FetchOutcome::Blocked { kind: BlockKind::Challenge }
        );
    }

    #[test]
    fn timeout_spelling_variants_are_not_structure_changes() {
        // 第 138 轮 X2 / P1 六撇：同一语义的不同拼写必须判超时；同时不能把查询片重新放开。
        for err in ["request timed-out", "connection timedout", "read time-out", "请求超时（30s）", "逾时 30 秒"] {
            let mut f = HttpFetcher::new(MockTransport::new(vec![Err(err.into())]).with_timeout(1000), "t");
            assert_eq!(
                f.fetch_once(&req("https://x.invalid", "PM-1")),
                FetchOutcome::Timeout { ms: 1000 },
                "「{err}」是超时，不该记成结构变化"
            );
        }
        // 反向：模糊语义 / 查询片不许因此被放开
        for err in ["slow response", "h/api?timeout=60000 io error", "read /timeout-config failed", "timeout_waiting_forever_but_not_timeout"] {
            let mut f = HttpFetcher::new(MockTransport::new(vec![Err(err.into())]).with_timeout(1000), "t");
            assert_ne!(
                f.fetch_once(&req("https://x.invalid", "PM-1")),
                FetchOutcome::Timeout { ms: 1000 },
                "「{err}」不该判超时"
            );
        }
    }

    #[test]
    fn overlong_transport_error_is_truncated_by_chars() {
        let long = "故障".repeat(300);
        let out = sanitize_transport_error(&long);
        assert!(out.chars().count() <= 201, "按字符截断到 200（+省略号），实得 {}", out.chars().count());
    }

    #[test]
    fn last_error_is_cleared_on_success() {
        // 第 132 轮 R3 / P1：失败→成功后，成功那次不得再挂着上一条失败原因。
        let fail_then_ok = MockTransport::new(vec![
            Err("dns failure".into()),
            Ok((200, r#"{"code":0,"data":[{"software":"V1"}]}"#.to_string())),
            Ok((200, r#"{"code":0,"data":{"specItems":[{"productModel":"PM-1","spec1":"端口","spec2":"电口","val":"24"}]}}"#.to_string())),
        ]);
        let mut f = HttpFetcher::new(fail_then_ok, "2026-12-08T00:00:00Z");
        assert_eq!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::StructureChanged);
        assert_eq!(f.last_error.as_deref(), Some("dns failure"));
        assert!(matches!(f.fetch_once(&req("https://x.invalid", "PM-1")), FetchOutcome::Fetched { .. }));
        assert!(f.last_error.is_none(), "成功之后不得残留上一条失败原因：{:?}", f.last_error);
    }

    #[test]
    fn fetched_at_missing_flags_empty_string_only() {
        // N-131-4：空串不做占位替换，只由调用方断言。
        let f = HttpFetcher::new(MockTransport::new(vec![]), "");
        assert!(f.fetched_at_missing());
        assert_eq!(f.fetched_at, "", "空串必须保持空串，不得替换成假时间");

        let f2 = HttpFetcher::new(MockTransport::new(vec![]), "2026-12-08T00:00:00Z");
        assert!(!f2.fetched_at_missing());

        let f3 = HttpFetcher::new(MockTransport::new(vec![]), "   ");
        assert!(f3.fetched_at_missing(), "纯空白也算漏传");
    }

    #[test]
    fn ureq_transport_keeps_status_codes_and_reports_refused() {
        // 回环服务器（不连外网）：钉住「3xx/4xx 不被折成 Err」与「连接拒绝的原因」。
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定回环端口");
        let port = listener.local_addr().expect("取端口").port();
        let handle = std::thread::spawn(move || {
            if let Ok((mut sock, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf);
                let _ = sock.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 5\r\n\r\nhello");
            }
        });

        let mut t = UreqTransport::new(3000);
        let (status, body) = t.get(&format!("http://127.0.0.1:{port}/x")).expect("回环请求应成功");
        assert_eq!(status, 403, "状态码必须原样返回，不能被折成 Err");
        assert_eq!(body, "hello");
        handle.join().ok();

        // 另取一个端口，绑上立刻释放 → 连它必然拒绝；不依赖上一次连接用过的端口（第 132 轮 R5）。
        let closed_port = {
            let tmp = TcpListener::bind("127.0.0.1:0").expect("绑临时端口");
            let p = tmp.local_addr().expect("取临时端口").port();
            drop(tmp);
            p
        };
        let mut t2 = UreqTransport::new(1000);
        let err = t2
            .get(&format!("http://127.0.0.1:{closed_port}/y"))
            .expect_err("端口已关，应当失败");
        let lowered = err.to_ascii_lowercase();
        assert!(!lowered.contains("timeout"), "连接拒绝不能被写成超时：{err}");
    }
}

/// D-906：B 版官网补参（纯 Rust 抓取 + 展示边库导入；FFI 注入数据根）。
pub mod official_backfill;

/// D-908：本机 / 局域网大模型 OpenAI 兼容 HTTP 传输（仅 core/fetch 联网）。
pub mod local_llm_http;
