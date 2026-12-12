//! 参数补全任务队列（M1 · `core/spec_job`）。
//!
//! 规格依据：`plans/023-M1规格冻结-2026-12-08.md` §5.6（抓取结果 → 状态映射）、§9（状态机）。
//! 三条可机检语义（10.2 M1 验收）：
//! 1. 断点续传时**已完成项不重抓**；
//! 2. 单型号单独补**不影响其他项**；
//! 3. 只有 `timeout` / `rate_limited` 可 `auto_resume`，其余必须人工介入。
//!
//! 本 crate 只做状态与不变量，不做抓取、不解析参数（R-01 / R-02）。

use ictwb_fetch::{fetched_at_is_missing, parse_table, BlockKind, FetchOutcome, Fetcher, SpecRequest, Table};

/// 一次调度用过哪一级「参数条数」口径。**必须写进审计行**：
/// `contracts/slot-registry.yaml` 的 partial_rule 要求比 partial 更弱的产出也要留标记，
/// 否则将来收紧到槽位级后，历史 done 与新 done 在库里长得一样（第 136 轮 U1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamsBasis {
    /// 只数「有值的参数行」，未做槽位映射
    RowsOnly,
    /// 已按 `param_field` 注册表映射到目标槽位
    Slots,
}

impl ParamsBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            ParamsBasis::RowsOnly => "rows_only",
            ParamsBasis::Slots => "slots",
        }
    }
}

/// rows_only：从应答原文数「有值的参数行」。值通道由 `fetch::parse_table` 定义
/// （空值行已被滤掉），所以这里数的就是「真能落库的条数」的下界估计。
/// 不用调用方传数，避免 `|_|1` 这种「反正抓到了」把 0 条参数写成 done（第 135 轮 H1）。
pub fn params_rows_of(outcome: &FetchOutcome) -> u32 {
    match outcome {
        FetchOutcome::Fetched { raw, .. } => match parse_table(raw) {
            Ok(Table::Params { rows, .. }) => rows.len() as u32,
            _ => 0,
        },
        _ => 0,
    }
}

/// 所有会进审计行的 `note` 文案。集中在这里，是为了让「文案本身干净」可被测试遍历检查
/// （N-165-2：`debug_assert` 在 release 会被编译掉，光靠它挡不住出货形态）。
pub const NOTE_TIMESTAMP_EMPTY: &str =
    "抓到参数但时间戳为空，改判 structure_changed（不得以空时间写库）";
pub const NOTE_STEP1_DATA_EMPTY: &str = "step1 data 为空（键在、值为空）";
pub const NOTE_PARAMS_EMPTY: &str = "参数表里没有有值的行";
pub const NOTE_LAYER_UNKNOWN: &str = "失败原因不明，需人工判层";
pub const NOTE_NO_REASON: &str = "抓取器未提供失败原因";
/// 崩溃恢复时补出来的审计行用它自报身份（N-167-4）：现场 `last_error` / `note`
/// 没有随快照走，补出来的行若写 `-`，读起来就像「当时无需说明」。
pub const NOTE_REBUILT_AFTER_CRASH: &str =
    "崩溃恢复补记：现场 last_error 与 note 未随快照保存";

/// 实际会被写进审计行的全部 note 文案（上列常量的集合）。
pub const NOTE_TEXTS: &[&str] = &[
    NOTE_TIMESTAMP_EMPTY,
    NOTE_STEP1_DATA_EMPTY,
    NOTE_PARAMS_EMPTY,
    NOTE_LAYER_UNKNOWN,
    NOTE_NO_REASON,
    NOTE_REBUILT_AFTER_CRASH,
];

/// `note` 段的取值：缺失用 `-`；值里**不许**有 ` | ` 或换行。
///
/// 为什么在源头断言而不是在解析侧转义：` | ` 是段分隔符，替换成 ` / ` 之后原文不可恢复
/// （N-161-3 / N-164-3）。现在安全只是碰巧——note 目前只有四句内部常量；
/// 哪天把抓取器原文塞进来就会静默失真。断言让「塞原文」这件事当场失败，而不是入库后才发现。
fn internal_internal_note_segment(note: Option<&str>) -> String {
    match note {
        None => "-".to_string(),
        Some(s) => {
            // 源头断言（debug 生效）：生产方不该把含分隔符/换行的文案塞进来。
            debug_assert!(
                !s.contains(" | ") && !s.contains('\n') && !s.contains('\r'),
                "段值不得含 ` | ` 或换行：审计行按 ` | ` 分段、按行分行，替换会让原文不可恢复"
            );
            // release 下断言被编译掉，但消毒仍会留痕（见 sanitize_segment）。
            sanitize_segment(s)
        }
    }
}

/// 外部原文段（`last_error`）：只消毒、不断言。抓取器的错误原文带换行是常态，
/// 断言会把它变成 panic；消毒 + 留痕才是对的（N-170-1）。
fn external_error_segment(v: Option<&str>) -> String {
    match v {
        None => "-".to_string(),
        Some(s) => sanitize_segment(s),
    }
}

/// 段值消毒：只要发生过替换（` | ` 或换行），就统一追加一个可辨识的痕迹。
///
/// 为什么换行也要留痕（N-166-1）：` | ` 只让值失真，换行会把一条记录在下游纯文本消费
/// （ledger / grep / `while read`）里劈成两半——比失真更危险。之前只有 ` | ` 分支留痕、
/// 换行分支在 release 下无声，等于门只装了一半。
fn sanitize_segment(s: &str) -> String {
    let had_sep = s.contains(" | ");
    let had_break = s.contains('\n') || s.contains('\r');
    // N-171-3：`\r\n` 会变成两个空格，压成单空格；` | `→` / ` 之后再统一压一次，
    // 保证下游按空白切分时不会多出空字段。
    let cleaned = s
        .replace(" | ", " / ")
        .replace(['\n', '\r'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if had_sep || had_break {
        format!("{cleaned}（原文含分隔符或换行，已转义）")
    } else {
        cleaned
    }
}

/// 快照里的可选文本段（`note` / `last_error`）编码。
///
/// 为什么要编码而不是像审计行那样「消毒成 / 」：审计行是**只写不读**的物证，
/// 换成 `/` 只损失可读性；快照要**读回来继续用**，替换等于把原文弄丢，
/// 恢复后的审计行又会变成一句转述。所以这里必须可逆：`%` `|` 换行转义，
/// 有值一律带 `s:` 前缀（否则一个值恰好是 `-` 时与「无值」撞车）。
fn enc_opt(v: Option<&str>) -> String {
    match v {
        None => "-".to_string(),
        Some(s) => {
            let mut out = String::with_capacity(s.len() + 2);
            out.push_str("s:");
            for ch in s.chars() {
                match ch {
                    '%' => out.push_str("%25"),
                    '|' => out.push_str("%7C"),
                    '\n' => out.push_str("%0A"),
                    '\r' => out.push_str("%0D"),
                    c => out.push(c),
                }
            }
            out
        }
    }
}

fn dec_opt(v: &str) -> Result<Option<String>, String> {
    if v == "-" {
        return Ok(None);
    }
    let body = v
        .strip_prefix("s:")
        .ok_or_else(|| format!("段值既不是 `-` 也不是 `s:` 前缀（{v}）"))?;
    let mut out = String::with_capacity(body.len());
    let mut it = body.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let a = it.next().ok_or("百分号转义不完整")?;
        let b = it.next().ok_or("百分号转义不完整")?;
        let hex = format!("{a}{b}");
        let byte = u8::from_str_radix(&hex, 16).map_err(|_| format!("非法转义 %{hex}"))?;
        if byte >= 0x80 {
            return Err(format!("非法转义 %{hex}：只允许转义 ASCII 控制字符与分隔符"));
        }
        out.push(byte as char);
    }
    Ok(Some(out))
}

impl RunReport {
    /// 审计行（一行一条，key=value，便于 grep 与机检）。
    /// 落盘方接上之前，这条串就是「审计口径」的可机检验收点（第 137 轮 H3 两撇）。
    /// 格式即契约（第 138 轮 X3 / 第 139 轮 Y3）：行首 `v=1` 是版本位，分隔符固定 ` | `，
    /// 值里若含 ` | ` 先换成 `/`。**允许加段**，加段必须同时升 `v` 并同步本用例与读取方。
    pub fn audit_row(&self) -> String {
        // v2 = v1 + `note`。note 是「为什么判成这一态」的原话，不进审计行就只剩枚举化的
        // fail_reason，复盘时只能猜（第 163 轮 N-163-3）。
        format!(
            "v=2 | sku={} | state={} | fail_reason={} | params_basis={} | params_written={} | attempts={} | fetch_calls={} | last_error={} | note={}",
            self.sku,
            self.state.as_str(),
            self.fail_reason.map(|r| r.as_str()).unwrap_or("-"),
            self.params_basis.as_str(),
            self.params_written,
            self.attempts,
            self.fetch_calls,
            // N-170-1：last_error 也要消毒并留痕（原来只换 ` | `，换行能把行劈两半）。
            // 但**不能**套 note 的断言：note 是我们自己的常量，带换行是 bug；
            // last_error 是抓取器的外部原文，带什么都正常，断言会把一次正常失败变成 panic。
            external_error_segment(self.last_error.as_deref()),
            internal_internal_note_segment(self.note.as_deref()),
        )
    }
}

/// 一次调度（`run_pending`）的结果回执，供审计表落一行。
#[derive(Debug, Clone)]
pub struct RunReport {
    pub sku: String,
    pub state: State,
    pub fail_reason: Option<FailReason>,
    /// 抓取器给的失败原因原文（断网 / 改版 / 缺 dump 才分得开）
    pub last_error: Option<String>,
    /// 本次被改判的说明（例如「抓到但时间戳为空」），没有就 None
    pub note: Option<String>,
    /// 本次参数条数的口径，审计行必须写出来
    pub params_basis: ParamsBasis,
    /// 本次计入的参数条数（`rows_only` 口径下 = 有值行数）
    pub params_written: u32,
    /// 落结果之后的累计抓取次数与尝试次数：审计要回答「这是第几次抓」
    pub attempts: u32,
    pub fetch_calls: u32,
    /// 被改判时保留已抓到的原文（**只用于补时间戳后复核**，不得直接写日志、不得出机；
    /// 见 egress 开工检查单，第 135 轮 T5）。
    pub raw_for_reapply: Option<String>,
}

/// 任务状态（5 个）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Pending,
    Running,
    Done,
    NotFound,
    ManualRequired,
    Failed,
}

impl State {
    /// 审计行里用的稳定 ASCII 名：`{:?}` 会随 Debug 实现变化，历史行会对不上（第 138 轮 X3）。
    pub fn as_str(self) -> &'static str {
        match self {
            State::Pending => "pending",
            State::Running => "running",
            State::Done => "done",
            State::NotFound => "not_found",
            State::ManualRequired => "manual_required",
            State::Failed => "failed",
        }
    }
}

/// 失败原因（9 个：§9.2 的 8 个 + round 373 按用户拍板加的 `NotFetched`）。
///
/// `NotFetched` 不在原 §9.2 枚举里，属**新增口径**：它表达「这批没抓到」，
/// 与 `NotFound`（官网确实没有）必须分开——前者可重试，后者直接转人工。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailReason {
    RateLimited,
    Challenge,
    Forbidden,
    StructureChanged,
    Timeout,
    NotFound,
    ParamsEmpty,
    Unknown,
    /// 这一次**根本没去抓**（批次里没这个型号，且这批没声明抓全）。
    ///
    /// 为什么单列一个值（round 373，用户 2026-12-12 拍板「加」）：原来借用 `timeout`，
    /// 结果 `parse_notes` 写「补参失败（timeout）」、`fail_reason` 也落 timeout，
    /// 排查的人会去查网络，而真相是这次没发请求。可按原因分开的前提是原因说真话。
    NotFetched,
}

impl FailReason {
    /// 这个原因属于「抓取层失败」还是「参数层结论」。
    /// **判断写进枚举自己**，不要在 `run_pending` 里维护排除名单——
    /// 第 136/137 轮连续两次栽在同一处：名单式排除永远差一格。
    pub fn is_fetch_failure(self) -> bool {
        matches!(
            self,
            FailReason::RateLimited
                | FailReason::Challenge
                | FailReason::Forbidden
                | FailReason::StructureChanged
                | FailReason::Timeout
        )
    }

    /// 只有这两类允许自动续跑（过滤键是 fail_reason，不是 state）。
    pub fn auto_resumable(self) -> bool {
        // NotFetched 也算可重试：这批没抓到不等于官网没有，下次抓全了可能就有了。
        matches!(self, FailReason::Timeout | FailReason::RateLimited | FailReason::NotFetched)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FailReason::RateLimited => "rate_limited",
            FailReason::Challenge => "challenge",
            FailReason::Forbidden => "forbidden",
            FailReason::StructureChanged => "structure_changed",
            FailReason::Timeout => "timeout",
            FailReason::NotFound => "not_found",
            FailReason::ParamsEmpty => "params_empty",
            FailReason::Unknown => "unknown",
            FailReason::NotFetched => "not_fetched",
        }
    }
}

/// 重试来源：批量续跑 vs 单型号重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetrySource {
    AutoResume,
    ManualRetry,
}

/// 单个补全项。
#[derive(Debug, Clone)]
pub struct Item {
    pub sku: String,
    pub state: State,
    pub fail_reason: Option<FailReason>,
    pub attempts: u32,
    /// 真实抓取次数（DoD 的观测量：已完成项不得增长）
    pub fetch_calls: u32,
    /// 本次写入的参数条数（0 = 没拿到可用参数）
    pub params_written: u32,
    /// 上面这个数的口径（现在是 rows_only；槽位映射落地后转 Slots）
    pub params_basis: ParamsBasis,
    pub last_retry: Option<RetrySource>,
    /// 这一项「为什么判成这一态」的原话（N-169-1）。快照必须带着它走，
    /// 否则崩溃恢复补出来的审计行只能写一句「现场 note 未随快照保存」——
    /// 那是假话（正常路径也走同一条 flush 通路），且把真正的理由扔了。
    pub note: Option<String>,
    /// 抓取器给的失败原因原文（N-169-1 同族）。理由同上：它是审计行的 `last_error` 段。
    pub last_error: Option<String>,
    /// 这一项的审计行有没有真的落下去（N-167：kill 在「apply 之后、落审计之前」时，
    /// 只有这个位能告诉续跑方「还欠一条审计行」。没有它就只能靠猜，而猜错是静默少一条。）
    pub audit_emitted: bool,
}

impl Item {
    fn new(sku: &str) -> Self {
        Self {
            sku: sku.to_string(),
            state: State::Pending,
            fail_reason: None,
            attempts: 0,
            fetch_calls: 0,
            params_written: 0,
            params_basis: ParamsBasis::RowsOnly,
            last_retry: None,
            note: None,
            last_error: None,
            audit_emitted: false,
        }
    }
}

/// 任务队列。
#[derive(Debug, Clone)]
pub struct Job {
    pub items: Vec<Item>,
    /// 续跑游标：已处理到哪一项
    pub cursor: usize,
    /// 自动续跑上限（N-82-2：无上限时永久超时项会被无限重跑）
    pub max_attempts: u32,
}

impl Job {
    /// `max_attempts` 由调用方传入，**不在库里写默认值**（规格 §5.2：重试上限是配置项，
    /// 硬编码等于把阈值藏进代码，改配置不生效也不报错）。
    pub fn new(skus: &[&str], max_attempts: u32) -> Self {
        Self {
            items: skus.iter().map(|s| Item::new(s)).collect(),
            cursor: 0,
            max_attempts,
        }
    }

    fn idx(&self, sku: &str) -> Option<usize> {
        self.items.iter().position(|i| i.sku == sku)
    }

    /// 取下一个待跑项（从游标往后）。
    pub fn next_pending(&mut self) -> Option<usize> {
        while self.cursor < self.items.len() {
            let i = self.cursor;
            if self.items[i].state == State::Pending {
                self.items[i].state = State::Running;
                return Some(i);
            }
            self.cursor += 1;
        }
        None
    }

    /// 落一次抓取结果。`params_written` 是该 SKU 解析后目标槽位实际获得值的条数。
    ///
    /// 映射见规格 §5.6：`Fetched` 后还要看参数条数——0 条必须 `manual_required/params_empty`，
    /// 不得 `done`（B-80-1：5 个电源只有一条「系列」，落 done 就永远进不了补录队列）。
    pub fn apply(&mut self, idx: usize, outcome: FetchOutcome, params_written: u32) {
        let item = &mut self.items[idx];
        item.fetch_calls += 1;
        item.attempts += 1;
        // N-170-2：落新结论时，上一轮的「为什么」必须一起作废。
        // 不清的话，先被改判成「时间戳为空」、再直接 apply(Timeout)，审计行就会出现
        // 「state=failed 却写着原因是时间戳为空」——`apply` 是公开的，换个入口就撒谎。
        item.note = None;
        item.last_error = None;
        // 只有「真抓到」的结果才谈「写了几条参数」；其余结果里这个数没有意义，
        // 一律归零，免得审计表出现「结构变化却写了 3 条」（第 133 轮接线自测发现）。
        item.params_written = if matches!(outcome, FetchOutcome::Fetched { .. }) { params_written } else { 0 };

        let (state, reason) = match outcome {
            FetchOutcome::Fetched { .. } => {
                if params_written >= 1 {
                    (State::Done, None)
                } else {
                    (State::ManualRequired, Some(FailReason::ParamsEmpty))
                }
            }
            FetchOutcome::Timeout { .. } => (State::Failed, Some(FailReason::Timeout)),
            FetchOutcome::Blocked { kind } => match kind {
                BlockKind::RateLimited => (State::Failed, Some(FailReason::RateLimited)),
                BlockKind::Challenge => (State::ManualRequired, Some(FailReason::Challenge)),
                BlockKind::Forbidden => (State::ManualRequired, Some(FailReason::Forbidden)),
            },
            FetchOutcome::StructureChanged => {
                (State::ManualRequired, Some(FailReason::StructureChanged))
            }
            FetchOutcome::NotFound => (State::NotFound, Some(FailReason::NotFound)),
        };

        item.state = state;
        item.fail_reason = reason;
        self.advance_cursor(idx);
    }

    fn advance_cursor(&mut self, idx: usize) {
        if idx == self.cursor {
            self.cursor = idx + 1;
        }
    }

    /// 自动续跑：只重排队 `timeout` / `rate_limited`，且**不动已完成项**。
    pub fn auto_resume(&mut self) -> Vec<String> {
        let limit = self.max_attempts;
        let mut requeued = Vec::new();
        for item in self.items.iter_mut() {
            if item.state == State::Failed
                && item.fail_reason.map(|r| r.auto_resumable()).unwrap_or(false)
                && item.attempts < limit
            {
                item.state = State::Pending;
                // N-168-4：打回待跑时必须清失败原因，否则快照写出 `pending + timeout`
                // 这种 restore 自己会拒的文本（进度文件能写、读不回）。「为什么重排」
                // 由 last_retry 记，那个字段本来就是干这个的。
                item.fail_reason = None;
                item.last_retry = Some(RetrySource::AutoResume);
                // D-412（B 案，每 SKU 最终一条）：重排代表「上一次的结论作废、要重新下结论」。
                // 旧结论若已落库，那一行留着作历史（append-only 不改不删）；新结论必须能再记
                // 一行，所以这里复位销账位——不复位就永远补不上新结论，等于丢一条审计。
                item.audit_emitted = false;
                requeued.push(item.sku.clone());
            }
        }
        self.cursor = 0;
        requeued
    }

    /// 单型号重试：任何非 `Running` 状态都可重入（含 `done` / `not_found`），
    /// 只改目标项，其他项一个字段都不动（DoD 第二条）。
    pub fn manual_retry(&mut self, sku: &str) -> bool {
        let Some(i) = self.idx(sku) else {
            return false;
        };
        let item = &mut self.items[i];
        if item.state == State::Running {
            return false;
        }
        item.state = State::Pending;
        // 同 auto_resume：重排队 = 这一轮的失败结论作废，原因不能留在项上（N-168-4）。
        item.fail_reason = None;
        item.last_retry = Some(RetrySource::ManualRetry);
        // 同 auto_resume：重排 = 要重新下结论，新结论得能记一行（D-412）。
        item.audit_emitted = false;
        // B-82-3：游标必须回退到该项之前，否则 next_pending 永远取不到它（D-014 变成死路）
        self.cursor = self.cursor.min(i);
        true
    }

    /// 调度一项：取下一个待跑项 → 真抓一次 → 落结果。
    ///
    /// 写库前的硬要求：`Fetched` 的时间戳必须非空。空时间戳不得落 `done`
    /// （`sku_param.fetched_at` 会是空串，审计永远说不清什么时候抓的）；这里直接改判为
    /// `manual_required / structure_changed` 并在 `note` 里写明，批量不会因此中断。
    ///
    /// 参数条数不由调用方给：用 `fetch::parse_table` 从应答原文里数有值的行
    /// （第 135 轮 H1——闭包可以被写成 `|_|1`，那就等于「反正抓到了」）。
    /// 当前口径是 rows_only：数的是「有值的参数行」，还没收到槽位级；
    /// 槽位映射（`param_field` 注册表）落地后再收紧，届时只换计数函数，不改状态机。
    /// 返回 `None` 表示没有待跑项。
    pub fn run_pending<F: Fetcher>(&mut self, fetcher: &mut F, base: &str) -> Option<RunReport> {
        let idx = self.next_pending()?;
        let sku = self.items[idx].sku.clone();
        let req = SpecRequest { sku: sku.clone(), base: base.to_string(), software: None };
        let outcome = fetcher.fetch_once(&req);
        let last_error = fetcher.last_error().map(|s| s.to_string());

        let mut keep_raw = None;
        let (outcome, note) = match outcome {
            // 比断言更硬：不满足就改判，无论 debug / release 都不会写出空时间戳。
            // （`debug_assert` 在 release 下会被编译掉，只挡得住开发机，挡不住出货形态。）
            FetchOutcome::Fetched { raw, requested_url, fetched_at } if fetched_at_is_missing(&fetched_at) => {
                let _ = requested_url;
                // 已经抓到的原文留下来：补个时间戳就能复核，不必按 2 qps 再联网跑一遍。
                keep_raw = Some(raw);
                (
                    FetchOutcome::StructureChanged,
                    Some(NOTE_TIMESTAMP_EMPTY.to_string()),
                )
            }
            other => (other, None),
        };

        let written = params_rows_of(&outcome);
        self.apply(idx, outcome, written);
        debug_assert_eq!(written, self.items[idx].params_written, "params_written 只应有 apply 一个写者");
        let item = &self.items[idx];
        // G3：抓取器偷懒不写原因时，人工队列里不能出现「进了人工但不知道为什么」的空行。
        // 第 136 轮 H2'：按 fail_reason 判定「是不是失败」，不再按 state 名单——
        // NotFound 是正常结论，不能贴「抓取器未提供失败原因」（实测会写出假话）。
        let note = if note.is_some() {
            note
        } else {
            match item.fail_reason {
                // 参数层结论：抓取器其实成功了，不能贴「失败原因」。
                Some(FailReason::NotFound) => Some(NOTE_STEP1_DATA_EMPTY.to_string()),
                Some(FailReason::ParamsEmpty) => Some(NOTE_PARAMS_EMPTY.to_string()),
                // 未分层：既不硬塞进抓取层，也不装作是参数结论。
                Some(FailReason::Unknown) if last_error.is_none() => {
                    Some(NOTE_LAYER_UNKNOWN.to_string())
                }
                // 抓取层失败：抓取器没给原因时才显式标一句。
                Some(r) if r.is_fetch_failure() && last_error.is_none() => {
                    Some(NOTE_NO_REASON.to_string())
                }
                _ => None,
            }
        };

        let state = item.state;
        let fail_reason = item.fail_reason;
        let params_basis = item.params_basis;
        let params_written = item.params_written;
        let attempts = item.attempts;
        let fetch_calls = item.fetch_calls;
        // N-169-1：把「为什么判成这一态」的原话存进项里。不存的话，崩溃后重建的审计行
        // 只能写一句「现场 note 未随快照保存」——而正常路径走同一条 flush 通路，
        // 那句话在没崩的情况下也是假的，等于每一行都在撒谎。
        self.items[idx].note = note.clone();
        self.items[idx].last_error = last_error.clone();

        Some(RunReport {
            sku,
            state,
            fail_reason,
            last_error,
            note,
            params_basis,
            params_written,
            attempts,
            fetch_calls,
            raw_for_reapply: keep_raw,
        })
    }

    /// 测试与门禁用：抓取总次数（已完成项不重抓 ⇒ 该值不变）。
    pub fn total_fetch_calls(&self) -> u32 {
        self.items.iter().map(|i| i.fetch_calls).sum()
    }

    pub fn count(&self, state: State) -> usize {
        self.items.iter().filter(|i| i.state == state).count()
    }

    /// 已处理但审计行还欠着的项（kill 在 apply 之后、审计落库之前留下的账）。
    /// 续跑时必须把它们补出来，不许无声跳过（T12 第 167 轮验收口径 1b）。
    ///
    /// **口径（D-412 / T12 N-169-2 采 B 案）：一行 = 一个型号的「最终结论」**，
    /// 中间尝试不留行（`attempts` 字段即尝试证据）。因此这里的过滤式是
    /// 「终态且未销账」——重排（回到 Pending）等于上一次结论作废，那笔账随之取消，
    /// 这不是 bug 而是本口径的定义；重排同时会把 `audit_emitted` 复位，
    /// 保证新结论还能记一行。取「最新一条」由消费侧按 `rowid` 排序完成。
    pub fn pending_audit(&self) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter(|(_, i)| i.state != State::Pending && i.state != State::Running && !i.audit_emitted)
            .map(|(n, _)| n)
            .collect()
    }

    /// 标记「这一项的审计行已落库」。只改这一位，不动状态与计数。
    pub fn mark_audit_emitted(&mut self, idx: usize) {
        self.items[idx].audit_emitted = true;
    }

    /// 把「欠着的审计行」按当前 item 状态**读**出来。**不销账**（N-167-2）。
    ///
    /// 早一版是「读+销账」一步做完，于是「读到 → 落库失败 → 落盘」这条路上，
    /// 那条审计永久消失、状态还显示「已记账」。销账必须由调用方在真的写进去之后做。
    pub fn pending_audit_rows(&self) -> Vec<(usize, String)> {
        self.pending_audit()
            .into_iter()
            .map(|idx| {
                let i = &self.items[idx];
                let row = RunReport {
                    sku: i.sku.clone(),
                    state: i.state,
                    fail_reason: i.fail_reason,
                    last_error: i.last_error.clone(),
                    // N-169-1 / v=4：现场两段原话已随快照保存，照抄即可。
                    // 两段都为空时 `note=-` 是实话（这一态确实无需说明），不是「丢了」，
                    // 所以不再贴「崩溃恢复补记」——一旦贴，正常路径的每行都在说
                    // 「现场未保存」，审计表就从「能复盘」退化成「只能数行数」。
                    note: i.note.clone(),
                    params_basis: i.params_basis,
                    params_written: i.params_written,
                    attempts: i.attempts,
                    fetch_calls: i.fetch_calls,
                    raw_for_reapply: None,
                }
                .audit_row();
                (idx, row)
            })
            .collect()
    }

    /// 断点快照：纯文本、一行一条，便于 grep 与人工看（格式即契约，带版本位）。
    ///
    /// 为什么是纯文本而不是序列化框架：这份东西要能在 `cat` 下读懂、在 `diff` 下看出
    /// 哪一项退回去了；引入 serde 只为存六个字段不值得。
    pub fn snapshot(&self) -> String {
        let mut out = format!(
            "job | v={SNAPSHOT_VERSION} | cursor={} | max_attempts={} | items={}",
            self.cursor,
            self.max_attempts,
            self.items.len()
        );
        for i in &self.items {
            // 源头断言：sku 来自主数据，不该带分隔符/换行。带了就当场炸，别让
            // restore 那边报一句看不懂的「段 X 不是 k=v」（N-167-5）。
            debug_assert!(
                !i.sku.contains(" | ") && !i.sku.contains('\n') && !i.sku.contains('\r'),
                "sku 不得含 ` | ` 或换行：快照按 ` | ` 分段、按行分行"
            );
            out.push('\n');
            out.push_str(&format!(
                "item | v={SNAPSHOT_VERSION} | sku={} | state={} | fail_reason={} | attempts={} | fetch_calls={} | params_written={} | params_basis={} | audit_emitted={} | last_retry={} | note={} | last_error={}",
                i.sku,
                i.state.as_str(),
                i.fail_reason.map(|r| r.as_str()).unwrap_or("-"),
                i.attempts,
                i.fetch_calls,
                i.params_written,
                i.params_basis.as_str(),
                if i.audit_emitted { 1 } else { 0 },
                match i.last_retry {
                    None => "-",
                    Some(RetrySource::AutoResume) => "auto",
                    Some(RetrySource::ManualRetry) => "manual",
                },
                // v=4：现场两段原话随快照走（N-169-1）。不带走就只能事后补一句「未保存」。
                enc_opt(i.note.as_deref()),
                enc_opt(i.last_error.as_deref()),
            ));
        }
        out
    }

    /// 从快照恢复。**恢复后 `Running` 一律退回 `Pending`**：崩溃时这一项正跑到一半，
    /// 既没落结果也没写审计，留着 Running 会让它永远不被再取（等于静默跳过一项）。
    /// 退回 Pending 后最多多抓一次，但不会重复写库（apply 没跑过，params_written 还是 0）。
    pub fn restore(text: &str) -> Result<Job, String> {
        let mut lines = text.lines();
        let head = lines.next().ok_or("快照是空的")?;
        let head_kv = parse_kv_line(head, "job", &["v", "cursor", "max_attempts", "items"])?;
        let v = head_kv.get("v").unwrap();
        if v != SNAPSHOT_VERSION {
            return Err(format!("快照版本 {v} 不是本程序支持的 {SNAPSHOT_VERSION}"));
        }
        let cursor: usize = head_kv.get("cursor").unwrap().parse().map_err(|_| "cursor 不是整数".to_string())?;
        let max_attempts: u32 = head_kv
            .get("max_attempts")
            .unwrap()
            .parse()
            .map_err(|_| "max_attempts 不是整数".to_string())?;
        // N-167-1：没有这条，「少了一整行」和「本来就只有一行」在文件里长得一样。
        let expect_items: usize = head_kv
            .get("items")
            .unwrap()
            .parse()
            .map_err(|_| "items 不是整数".to_string())?;

        let mut items: Vec<Item> = Vec::new();
        for (n, line) in lines.enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let kv = parse_kv_line(
                line,
                "item",
                &[
                    "v", "sku", "state", "fail_reason", "attempts", "fetch_calls",
                    "params_written", "params_basis", "audit_emitted", "last_retry",
                    "note", "last_error",
                ],
            )
            .map_err(|e| format!("第 {} 条：{e}", n + 2))?;
            if kv.get("v").unwrap() != SNAPSHOT_VERSION {
                return Err(format!("第 {} 条：版本不一致", n + 2));
            }
            let sku = kv.get("sku").unwrap().clone();
            if sku.is_empty() || sku == "-" {
                return Err(format!("第 {} 条：sku 为空", n + 2));
            }
            if items.iter().any(|i: &Item| i.sku == sku) {
                return Err(format!("第 {} 条：sku 重复（{sku}）", n + 2));
            }
            let state_raw = kv.get("state").unwrap();
            let state = parse_state(state_raw)
                .ok_or(format!("第 {} 条：未知状态 {state_raw}", n + 2))?;
            let state = if state == State::Running { State::Pending } else { state };
            let fail_raw = kv.get("fail_reason").unwrap();
            let fail_reason = if fail_raw == "-" {
                None
            } else {
                Some(parse_fail_reason(fail_raw).ok_or(format!("第 {} 条：未知失败原因 {fail_raw}", n + 2))?)
            };
            if !reason_allowed(state, fail_reason) {
                return Err(format!(
                    "第 {} 条：state={} 不可能配 fail_reason={}（状态机不产出这种组合）",
                    n + 2,
                    state.as_str(),
                    fail_raw
                ));
            }
            let num = |k: &str| -> Result<u32, String> {
                kv.get(k).unwrap().parse::<u32>().map_err(|_| format!("第 {} 条：{k} 不是非负整数", n + 2))
            };
            let params_basis = match kv.get("params_basis").unwrap().as_str() {
                "rows_only" => ParamsBasis::RowsOnly,
                "slots" => ParamsBasis::Slots,
                x => return Err(format!("第 {} 条：未知参数口径 {x}", n + 2)),
            };
            let audit_emitted = match kv.get("audit_emitted").unwrap().as_str() {
                "0" => false,
                "1" => true,
                x => return Err(format!("第 {} 条：audit_emitted 只能是 0/1（{x}）", n + 2)),
            };
            let last_retry = match kv.get("last_retry").unwrap().as_str() {
                "-" => None,
                "auto" => Some(RetrySource::AutoResume),
                "manual" => Some(RetrySource::ManualRetry),
                x => return Err(format!("第 {} 条：未知 last_retry {x}", n + 2)),
            };
            let note = dec_opt(kv.get("note").unwrap()).map_err(|e| format!("第 {} 条：note {e}", n + 2))?;
            let last_error =
                dec_opt(kv.get("last_error").unwrap()).map_err(|e| format!("第 {} 条：last_error {e}", n + 2))?;
            items.push(Item {
                sku,
                state,
                fail_reason,
                attempts: num("attempts")?,
                fetch_calls: num("fetch_calls")?,
                params_written: num("params_written")?,
                params_basis,
                last_retry,
                note,
                last_error,
                audit_emitted,
            });
        }
        if items.is_empty() {
            return Err("快照里没有 item".to_string());
        }
        if items.len() != expect_items {
            return Err(format!(
                "快照头声明 items={expect_items}，实际只有 {} 条（文件被截断或写入中断）",
                items.len()
            ));
        }
        if cursor > items.len() {
            return Err(format!("cursor={cursor} 超出项数 {}", items.len()));
        }
        Ok(Job { items, cursor, max_attempts })
    }
}

/// 快照行解析：`head | v=1 | k=v …`，段集合必须与 `keys` 完全一致。
/// 少段、多段、重复段都报错——快照是恢复的唯一依据，容错等于让缺口静默扩散。
fn parse_kv_line(line: &str, head: &str, keys: &[&str]) -> Result<std::collections::BTreeMap<String, String>, String> {
    let parts: Vec<&str> = line.split(" | ").collect();
    if parts[0] != head {
        return Err(format!("行首应为 `{head}`，实际 `{}`", parts[0]));
    }
    let mut kv = std::collections::BTreeMap::new();
    for seg in &parts[1..] {
        let (k, v) = seg
            .split_once('=')
            .ok_or(format!("段 `{seg}` 不是 k=v（若这是 sku 或备注的尾巴，说明该值本身含 ` | `）"))?;
        if !keys.contains(&k) {
            return Err(format!("未知段 `{k}`"));
        }
        if kv.insert(k.to_string(), v.to_string()).is_some() {
            return Err(format!("段 `{k}` 重复"));
        }
    }
    for k in keys {
        if !kv.contains_key(*k) {
            return Err(format!("缺段 `{k}`"));
        }
    }
    Ok(kv)
}

/// 状态机里**可能**出现的「状态 × 失败原因」组合（N-167-3）。
/// 不校验这一条，一份手改或半旧的快照就能把 `done + timeout` 喂进审计表；
/// 审计的价值是「事后不能争辩」，能装下不可能的状态就不配叫审计。
fn reason_allowed(state: State, reason: Option<FailReason>) -> bool {
    match state {
        State::Pending | State::Running | State::Done => reason.is_none(),
        State::NotFound => reason == Some(FailReason::NotFound),
        State::ManualRequired => matches!(
            reason,
            Some(FailReason::ParamsEmpty)
                | Some(FailReason::Challenge)
                | Some(FailReason::Forbidden)
                | Some(FailReason::StructureChanged)
                | Some(FailReason::Unknown)
        ),
        State::Failed => matches!(
            reason,
            Some(FailReason::Timeout) | Some(FailReason::RateLimited) | Some(FailReason::Unknown)
        ),
    }
}

fn parse_state(s: &str) -> Option<State> {
    Some(match s {
        "pending" => State::Pending,
        "running" => State::Running,
        "done" => State::Done,
        "not_found" => State::NotFound,
        "manual_required" => State::ManualRequired,
        "failed" => State::Failed,
        _ => return None,
    })
}

fn parse_fail_reason(s: &str) -> Option<FailReason> {
    Some(match s {
        "rate_limited" => FailReason::RateLimited,
        "challenge" => FailReason::Challenge,
        "forbidden" => FailReason::Forbidden,
        "structure_changed" => FailReason::StructureChanged,
        "timeout" => FailReason::Timeout,
        "not_found" => FailReason::NotFound,
        "params_empty" => FailReason::ParamsEmpty,
        "unknown" => FailReason::Unknown,
        _ => return None,
    })
}

/// 快照格式版本（与 `audit_row` 的 `v=` 各自独立演进）。
/// 快照版本。v=3 → v=4：item 行加 `note` / `last_error` 两段（N-169-1）。
/// **旧版本不向后兼容**：盘上 v=3 文件会被明确拒（版本不匹配），不做静默降级——
/// 少两段就是「现场理由丢失」，静默读进去等于假装审计还能复盘（N-168-5 同族）。
pub const SNAPSHOT_VERSION: &str = "4";

/// 快照落盘：**写同目录临时文件 → fsync → rename**（T12 第 167 轮 N-167-1 / P5）。
///
/// 为什么不能直接 `write_all` 到目标文件：进程被 `kill -9` 时，写了一半的文件会被
/// 读成「只有前几项的快照」，而现在 `items=N` 会拦住它（fail-loud），但那已经是
/// 事后补救；rename 让「半个新文件」根本不叫那个名字，从源头上不会出现。
pub fn save_snapshot(job: &Job, path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    // 用「追加」而不是 with_extension：后者会替换扩展名，`a.snap` 与 `a.json`
    // 会撞成同一个 `a.tmp-<pid>`（N-168-1）。
    let tmp = std::path::PathBuf::from(format!("{}.tmp-{}", path.display(), std::process::id()));
    // N-168-2：上一次被 kill 留下的同前缀临时文件没人清，日积月累会被人误当快照。
    // 只清「本路径 + 本 pid 前缀」的残留，不碰别人的。
    if let Some(dir) = tmp.parent() {
        let prefix = format!(
            "{}.tmp-",
            path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
        );
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.starts_with(&prefix) && name != tmp.file_name().unwrap().to_string_lossy() {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(job.snapshot().as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    // 目录项也要落：否则 rename 只活在页缓存里，掉电后名字可能还是旧的。
    if let Some(dir) = path.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

/// 读快照。文件不存在时给一句人话（「没有快照」不等于「快照坏了」，调用方要分得开）。
pub fn load_snapshot(path: &std::path::Path) -> Result<Job, String> {
    if !path.exists() {
        return Err(format!("没有快照文件：{}", path.display()));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("读快照失败（{e}）"))?;
    Job::restore(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetched() -> FetchOutcome {
        FetchOutcome::Fetched {
            raw: "{}".into(),
            requested_url: "https://a.example/p/1".into(),
            fetched_at: "2026-12-08T00:00:00Z".into(),
        }
    }

    #[test]
    fn run_pending_uses_fetcher_and_surfaces_reason() {
        use ictwb_fetch::ReplayFetcher;

        let mut f = ReplayFetcher::default()
            .with_page(
                "A",
                r#"{"code":0,"data":[{"software":"V1"}]}"#,
                r#"{"code":0,"data":{"specItems":[{"productModel":"A","spec1":"端口","spec2":"电口","val":"24"}]}}"#,
            )
            .with_fetched_at("2026-12-08T00:00:00Z");
        let mut job = Job::new(&["A", "B"], 3);
        let ra = job.run_pending(&mut f, "https://x.invalid").expect("A 应被调度");
        assert_eq!(ra.state, State::Done);
        assert_eq!(ra.sku, "A");
        assert!(ra.note.is_none());

        let rb = job.run_pending(&mut f, "https://x.invalid").expect("B 应被调度");
        assert_eq!(rb.state, State::ManualRequired);
        assert_eq!(rb.fail_reason, Some(FailReason::StructureChanged));
        assert_eq!(rb.last_error.as_deref(), Some("no dump for B"), "缺 dump 的原因必须带到回执");
        assert_eq!(job.total_fetch_calls(), 2);
        assert!(job.run_pending(&mut f, "https://x.invalid").is_none());
    }

    #[test]
    fn empty_fetched_at_must_not_be_done() {
        // 第 133 轮接线约束：回放默认空时间戳，run_pending 必须拒绝把它写成 done。
        use ictwb_fetch::ReplayFetcher;

        let mut f = ReplayFetcher::default().with_page(
            "A",
            r#"{"code":0,"data":[{"software":"V1"}]}"#,
            r#"{"code":0,"data":{"specItems":[{"productModel":"A","spec1":"端口","spec2":"电口","val":"24"}]}}"#,
        );
        let mut job = Job::new(&["A"], 3);
        let r = job.run_pending(&mut f, "https://x.invalid").expect("A 应被调度");
        assert_eq!(r.state, State::ManualRequired, "空时间戳不得落 done");
        assert_eq!(r.fail_reason, Some(FailReason::StructureChanged));
        assert!(r.note.as_deref().unwrap_or("").contains("时间戳为空"));
        assert!(r.audit_row().contains("last_error=-") || r.audit_row().contains("last_error="));
        assert_eq!(job.items[0].params_written, 0);
    }

    #[test]
    fn not_found_gets_explanation_not_failure_note() {
        // 第 136 轮 H2' / P2 四撇：两条放同一用例——
        // NotFound 是正常结论，note 解释「data 为空」，不能贴「抓取器未提供失败原因」；
        // 真正静默的第三方抓取器仍必须拿到那句提示。
        struct NoSuch;
        impl Fetcher for NoSuch {
            fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
                FetchOutcome::NotFound
            }
        }
        let mut job = Job::new(&["A"], 3);
        let r = job.run_pending(&mut NoSuch, "https://x.invalid").expect("A 应被调度");
        assert_eq!(r.state, State::NotFound);
        assert_eq!(r.note.as_deref(), Some("step1 data 为空（键在、值为空）"));
        assert_ne!(r.note.as_deref(), Some("抓取器未提供失败原因"), "NotFound 不得被贴上失败说明");
        assert_eq!(r.params_basis, ParamsBasis::RowsOnly);
        assert_eq!(r.params_basis.as_str(), "rows_only", "审计行要能用字符串写出这个口径");

        struct Silent;
        impl Fetcher for Silent {
            fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
                FetchOutcome::Blocked { kind: BlockKind::Challenge }
            }
        }
        let mut job2 = Job::new(&["B"], 3);
        let r2 = job2.run_pending(&mut Silent, "https://x.invalid").expect("B 应被调度");
        assert_eq!(r2.note.as_deref(), Some("抓取器未提供失败原因"));
    }


    // ---- 第 167 轮：kill 中途恢复 ----
    // T12 口径：三处 kill 点各一例；每例带反向验证；总数守恒。

    /// 返回「有 3 条有值参数行」的应答，让 done 与 params_written=3 可断言。
    struct ThreeParams;
    impl Fetcher for ThreeParams {
        fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
            FetchOutcome::Fetched {
                raw: r#"{"code":0,"data":{"specItems":[{"spec1":"a","spec2":"b","val":"1"},{"spec1":"c","spec2":"d","val":"2"},{"spec1":"e","spec2":"f","val":"3"}]}}"#.into(),
                requested_url: "https://x.invalid".into(),
                fetched_at: "2026-12-08T00:00:00Z".into(),
            }
        }
    }

    /// 守恒断言：六态之和必须等于项数（任何 kill 点恢复后都成立）。
    fn assert_conserved(j: &Job, tag: &str) {
        let sum = j.count(State::Pending)
            + j.count(State::Running)
            + j.count(State::Done)
            + j.count(State::NotFound)
            + j.count(State::ManualRequired)
            + j.count(State::Failed);
        assert_eq!(sum, j.items.len(), "{tag}：六态之和必须等于项数");
    }

    #[test]
    fn kill_after_fetch_before_apply_does_not_double_write() {
        // 场景：A 已被取走（running）、抓取已发出，apply 还没跑就崩了。
        let mut job = Job::new(&["A", "B"], 2);
        let i = job.next_pending().expect("A 应被取走");
        assert_eq!(job.items[i].state, State::Running);
        assert_eq!(job.items[i].fetch_calls, 0, "抓取计数只在 apply 里加，崩溃时还是 0");
        let snap = job.snapshot();
        drop(job);

        let mut job = Job::restore(&snap).expect("快照必须能恢复");
        assert_eq!(
            job.items[0].state,
            State::Pending,
            "在飞项恢复后必须退回 pending——否则它永远等不到第二次调度（等于静默跳过一项）"
        );
        assert_conserved(&job, "恢复后");

        // 续跑：A 允许再抓一次（上一次没写库），但写出来的参数只能一份。
        let mut f = ThreeParams;
        let mut rows = Vec::new();
        while let Some(r) = job.run_pending(&mut f, "https://x.invalid") {
            rows.push(r.audit_row());
            let idx = job.items.iter().position(|it| it.sku == r.sku).unwrap();
            job.mark_audit_emitted(idx);
        }
        assert_eq!(job.items[0].params_written, 3, "重抓一次不得把参数条数翻倍");
        assert_eq!(rows.len(), 2, "两个 SKU 各一条审计行");
        assert!(rows.iter().filter(|r| r.contains("sku=A")).count() == 1, "同意图不得出现两条：{rows:?}");
        assert_conserved(&job, "续跑完");
    }

    #[test]
    fn kill_after_apply_before_audit_owes_exactly_one_row() {
        // 场景：A 已 done，审计行还没落库就崩了。
        let mut job = Job::new(&["A", "B"], 2);
        let mut f = ThreeParams;
        let r = job.run_pending(&mut f, "https://x.invalid").expect("A 应被调度");
        assert_eq!(r.state, State::Done);
        let snap = job.snapshot();
        drop(job);

        let mut job = Job::restore(&snap).expect("快照必须能恢复");
        assert_eq!(job.pending_audit().len(), 1, "恢复后必须知道自己还欠一条审计");
        assert_eq!(job.total_fetch_calls(), 1, "done 的项不得重抓");

        let rows = job.pending_audit_rows();
        assert_eq!(rows.len(), 1, "欠一条就补一条");
        let (idx, row) = rows[0].clone();
        assert!(row.contains("sku=A") && row.contains("state=done"), "{row}");
        assert!(row.contains("params_written=3"), "补出来的行必须带原始计数：{row}");
        // N-169-1 / v=4：note 与 last_error 已随快照保存，补出来的行必须是**现场原话**。
        // 这一项 done 且无话可说，所以是 `note=-` —— 那正是实话，不是「丢了」。
        assert!(row.contains("note=-"), "无话可说就写 `-`，不许贴「崩溃补记」：{row}");
        assert!(!row.contains(NOTE_REBUILT_AFTER_CRASH), "正常路径不得自称崩溃补记：{row}");

        // N-167-2：读到 ≠ 销账。没 mark 之前反复读、甚至过一遍快照，账必须还在。
        assert_eq!(job.pending_audit().len(), 1, "只查不销账");
        let again = Job::restore(&job.snapshot()).unwrap();
        assert_eq!(again.pending_audit().len(), 1, "过一遍快照也不得把账弄丢");
        assert_eq!(job.pending_audit_rows().len(), 1, "读两次也只欠一条");

        job.mark_audit_emitted(idx);
        assert!(job.pending_audit().is_empty(), "mark 之后才销账");
        assert!(job.pending_audit_rows().is_empty(), "不得重复补");

        // 继续跑：只剩 B，A 的抓取次数不再增长。
        let _ = job.run_pending(&mut f, "https://x.invalid").expect("B 应被调度");
        assert_eq!(job.items[0].fetch_calls, 1, "A 不得重抓");
        assert_conserved(&job, "续跑完");
    }

    /// 按型号给不同结果的抓取器：一次把所有合法终态都造出来。
    struct BySku;
    impl Fetcher for BySku {
        fn fetch_once(&mut self, req: &SpecRequest) -> FetchOutcome {
            match req.sku.as_str() {
                "OK" => FetchOutcome::Fetched {
                    raw: r#"{"code":0,"data":{"specItems":[{"spec1":"a","val":"1"},{"spec1":"b","val":"2"}]}}"#.into(),
                    requested_url: "https://x.invalid".into(),
                    fetched_at: "2026-12-08T00:00:00Z".into(),
                },
                "EMPTY" => FetchOutcome::Fetched {
                    raw: r#"{"code":0,"data":{"specItems":[{"spec1":"a","val":""}]}}"#.into(),
                    requested_url: "https://x.invalid".into(),
                    fetched_at: "2026-12-08T00:00:00Z".into(),
                },
                "TIMEOUT" => FetchOutcome::Timeout { ms: 1000 },
                "NOTFOUND" => FetchOutcome::NotFound,
                "CHALLENGE" => FetchOutcome::Blocked { kind: BlockKind::Challenge },
                _ => FetchOutcome::StructureChanged,
            }
        }
    }

    /// N-168-4 的正半区：**每个状态都要能存能读且语义一致**。
    /// 上一轮只验了「不可能的搭配要拒」，没验「可能的搭配都得能过」——洞就卡在这半边。
    fn assert_roundtrip(job: &Job, tag: &str) {
        let text = job.snapshot();
        let back = Job::restore(&text).unwrap_or_else(|e| {
            panic!("{tag}：自己写出的快照读不回来（{e}）\n{text}")
        });
        assert_eq!(back.items.len(), job.items.len(), "{tag}：项数不一致");
        assert_eq!(back.cursor, job.cursor, "{tag}：游标不一致");
        assert_eq!(back.max_attempts, job.max_attempts, "{tag}：重试上限不一致");
        for (a, b) in job.items.iter().zip(back.items.iter()) {
            let who = format!("{tag}/{}", a.sku);
            assert_eq!(b.sku, a.sku, "{who}：型号错位");
            // 在飞项恢复后退回 pending 是设计（否则永远不被再取），单独放行这一种差异。
            if a.state == State::Running {
                assert_eq!(b.state, State::Pending, "{who}：在飞项必须退回待跑");
            } else {
                assert_eq!(b.state, a.state, "{who}：状态不一致");
            }
            assert_eq!(b.fail_reason, a.fail_reason, "{who}：失败原因不一致");
            assert_eq!(b.attempts, a.attempts, "{who}：尝试次数不一致");
            assert_eq!(b.fetch_calls, a.fetch_calls, "{who}：抓取次数不一致");
            assert_eq!(b.params_written, a.params_written, "{who}：参数条数不一致");
            assert_eq!(b.params_basis, a.params_basis, "{who}：条数口径不一致");
            assert_eq!(b.audit_emitted, a.audit_emitted, "{who}：审计位不一致");
            assert_eq!(b.last_retry, a.last_retry, "{who}：重试来源不一致");
            // N-169-1：这两段是审计行的正文，丢了就等于把「为什么」抹掉。
            assert_eq!(b.note, a.note, "{who}：note 不一致（审计行会因此说谎）");
            assert_eq!(b.last_error, a.last_error, "{who}：last_error 不一致");
        }
    }

    #[test]
    fn every_state_survives_a_save_and_load() {
        // ① 原始未跑
        let job = Job::new(&["A", "B"], 3);
        assert_roundtrip(&job, "原始待跑");

        // ② 在飞（取走但没落结果）
        let mut job = Job::new(&["A", "B"], 3);
        job.next_pending().expect("A 应被取走");
        assert_roundtrip(&job, "在飞");

        // ③ 所有合法终态：done / manual_required(参数空) / failed / not_found / manual_required(挑战) / manual_required(改版)
        let mut job = Job::new(&["OK", "EMPTY", "TIMEOUT", "NOTFOUND", "CHALLENGE", "STRUCT"], 3);
        let mut f = BySku;
        let mut seen = 0;
        while let Some(r) = job.run_pending(&mut f, "https://x.invalid") {
            let idx = job.items.iter().position(|i| i.sku == r.sku).unwrap();
            job.mark_audit_emitted(idx);
            seen += 1;
        }
        assert_eq!(seen, 6);
        assert_roundtrip(&job, "六种终态");

        // ④ auto_resume 之后（timeout 可自动续跑）：这是上一轮漏掉的那一族
        let requeued = job.auto_resume();
        assert_eq!(requeued, vec!["TIMEOUT".to_string()], "只有可自动续跑的才重排");
        assert_roundtrip(&job, "自动续跑后");
        // 重排的项必须真的能再跑，且不得带着旧原因
        let idx = job.items.iter().position(|i| i.sku == "TIMEOUT").unwrap();
        assert_eq!(job.items[idx].fail_reason, None, "重排后不得留旧原因");
        assert_eq!(job.items[idx].last_retry, Some(RetrySource::AutoResume));

        // ⑤ manual_retry 之后（含对已 done 项单点重试）
        let mut job = Job::new(&["OK", "NOTFOUND"], 3);
        let mut f = BySku;
        while let Some(r) = job.run_pending(&mut f, "https://x.invalid") {
            let idx = job.items.iter().position(|i| i.sku == r.sku).unwrap();
            job.mark_audit_emitted(idx);
        }
        assert!(job.manual_retry("NOTFOUND"), "not_found 可人工重试");
        assert_roundtrip(&job, "人工重试后");
        let idx = job.items.iter().position(|i| i.sku == "NOTFOUND").unwrap();
        assert_eq!(job.items[idx].fail_reason, None);
        assert_eq!(job.items[idx].last_retry, Some(RetrySource::ManualRetry));

        // ⑥ 已 done 项也允许单点重试（D-014），同样要能存能读
        assert!(job.manual_retry("OK"));
        assert_roundtrip(&job, "对已完成项重试后");
    }

    #[test]
    fn truncated_snapshot_is_rejected_not_silently_shorter() {
        // N-167-1：快照少一整行时，恢复方必须报错。否则「少一项」与「本来只有一项」
        // 在文件里长得一样，续跑会静默漏掉一个 SKU。
        let job = Job::new(&["A", "B", "C"], 2);
        let full = job.snapshot();
        let lines: Vec<&str> = full.lines().collect();
        let cut = lines[..lines.len() - 1].join("\n");
        let err = Job::restore(&cut).unwrap_err();
        assert!(err.contains("items=3"), "错误要说出头声明的条数：{err}");
        assert!(err.contains("实际只有 2 条"), "{err}");

        // 头被改成更大的数也必须报错（否认「只看头」这种实现）。
        let inflated = full.replace("items=3", "items=4");
        assert!(Job::restore(&inflated).is_err(), "头与内容不一致必须拒绝");
        // 原样必须还能恢复（否则上面两条可能是「什么都拒」）。
        assert_eq!(Job::restore(&full).unwrap().items.len(), 3);
    }

    #[test]
    fn impossible_state_reason_pair_is_rejected() {
        // N-167-3：状态机不产出的组合不许通过恢复，否则审计表会装下「done + timeout」。
        let job = Job::new(&["A"], 2);
        let bad = job.snapshot().replace("state=pending | fail_reason=-", "state=done | fail_reason=timeout");
        let err = Job::restore(&bad).unwrap_err();
        assert!(err.contains("state=done"), "{err}");
        assert!(err.contains("fail_reason=timeout"), "{err}");

        // 合法组合必须能过：not_found 配 not_found、failed 配 timeout。
        let ok_nf = job.snapshot().replace("state=pending | fail_reason=-", "state=not_found | fail_reason=not_found");
        assert!(Job::restore(&ok_nf).is_ok());
        let ok_to = job.snapshot().replace("state=pending | fail_reason=-", "state=failed | fail_reason=timeout");
        assert!(Job::restore(&ok_to).is_ok());
    }

    #[test]
    fn kill_after_cursor_advance_before_persist_reprocesses_but_does_not_corrupt() {
        // 场景：A 已处理、游标已推进，但快照是处理前写的（落盘前崩）。
        let mut job = Job::new(&["A", "B"], 2);
        let stale = job.snapshot();
        let mut f = ThreeParams;
        let _ = job.run_pending(&mut f, "https://x.invalid").expect("A 应被调度");
        assert_eq!(job.items[0].params_written, 3);
        drop(job);

        let mut job = Job::restore(&stale).expect("快照必须能恢复");
        assert_conserved(&job, "回退到旧快照后");
        // 续跑：A 会被再抓一次（快照里它还没做），但结果覆盖而不是累加。
        let mut f2 = ThreeParams;
        let mut seen: Vec<String> = Vec::new();
        while let Some(r) = job.run_pending(&mut f2, "https://x.invalid") {
            let idx = job.items.iter().position(|it| it.sku == r.sku).unwrap();
            job.mark_audit_emitted(idx);
            seen.push(r.sku);
        }
        assert_eq!(seen, vec!["A".to_string(), "B".to_string()], "不得跳过任何一项");
        assert_eq!(job.items[0].params_written, 3, "重放只能覆盖，不能累加");
        assert_eq!(job.items[0].fetch_calls, 1, "旧快照里 A 是 0 次，重放后也只记 1 次");
        assert_conserved(&job, "续跑完");

        // 同一项再 apply 一次（模型：apply 落完、快照还没写就又崩，续跑重放）。
        // 计数可以涨（那是一次真抓），但参数条数只能覆盖，不能累加——否则重放 N 次
        // 就能把「写了 3 条」吹成「写了 3N 条」，而审计行会一本正经地记着这个假数。
        job.apply(0, ThreeParams.fetch_once(&SpecRequest { sku: "A".into(), base: "https://x.invalid".into(), software: None }), 3);
        assert_eq!(job.items[0].params_written, 3, "重放只能覆盖，不能累加");
        assert_eq!(job.items[0].fetch_calls, 2, "抓取次数按实际发生计");
    }

    #[test]
    #[should_panic(expected = "段值不得含 ` | ` 或换行")]
    fn note_with_separator_is_caught_at_the_source() {
        // N-164-3：允许它被「替换后入库」等于默认失真可接受。这里要求当场炸。
        // N-166-1：换行同罪，且 release 下也必须留痕（见 sanitize_segment）。
        let mut r = RunReport {
            sku: "A".into(),
            state: State::Failed,
            fail_reason: Some(FailReason::Challenge),
            last_error: None,
            note: Some("抓到 | 但时间戳为空".into()),
            params_basis: ParamsBasis::RowsOnly,
            params_written: 0,
            attempts: 1,
            fetch_calls: 1,
            raw_for_reapply: None,
        };
        let _ = r.audit_row();
        r.note = None;
    }

    #[test]
    fn sanitize_marks_both_separator_and_newline() {
        // N-166-1：两组替换都必须留下痕迹，且痕迹文案统一，下游一眼能看出「原文被改过」。
        for raw in ["a | b", "a\nb", "a\r\nb"] {
            let out = sanitize_segment(raw);
            assert!(
                out.contains("（原文含分隔符或换行，已转义）"),
                "替换过就必须留痕：{raw:?} → {out:?}"
            );
            assert!(!out.contains('\n'), "换行必须被消掉：{out:?}");
        }
        // 干净值不得被改写（否则每次审计都带一句假话）。
        assert_eq!(sanitize_segment("参数表里没有有值的行"), "参数表里没有有值的行");
    }

    #[test]
    fn every_note_text_is_row_safe() {
        // N-165-2：不依赖 debug/release——直接遍历常量集合，挨个断言「放进审计行也不破行」。
        // 往 NOTE_TEXTS 里塞一条 `a | b` 或带换行的，这条必须红。
        for note in NOTE_TEXTS {
            assert!(!note.contains(" | "), "note 不得含段分隔符：{note}");
            assert!(!note.contains('\n') && !note.contains('\r'), "note 不得含换行：{note}");
            let row = internal_internal_note_segment(Some(note));
            assert_eq!(&row, note, "文案本身干净时不得被改写：{note}");
            assert!(
                !row.contains("（原文含分隔符，已转义）"),
                "干净文案不该带转义痕迹：{row}"
            );
        }
    }

    #[test]
    fn params_empty_gets_its_own_note_and_audit_row() {
        // 第 137 轮 H2 两撇 / H3 两撇：参数层结论不得贴抓取失败文案；审计行必须带口径。
        struct EmptyVals;
        impl Fetcher for EmptyVals {
            fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
                FetchOutcome::Fetched {
                    raw: r#"{"code":0,"data":{"specItems":[{"productModel":"A","spec1":"a","spec2":"b","val":""}]}}"#.into(),
                    requested_url: "https://x.invalid".into(),
                    fetched_at: "2026-12-08T00:00:00Z".into(),
                }
            }
        }
        let mut job = Job::new(&["A"], 3);
        let r = job.run_pending(&mut EmptyVals, "https://x.invalid").expect("A 应被调度");
        assert_eq!(r.fail_reason, Some(FailReason::ParamsEmpty));
        assert_eq!(r.note.as_deref(), Some("参数表里没有有值的行"));
        assert!(!FailReason::ParamsEmpty.is_fetch_failure(), "params_empty 属参数层结论");
        assert!(FailReason::StructureChanged.is_fetch_failure());
        assert!(!FailReason::NotFound.is_fetch_failure());
        // 第 138 轮 W2：Unknown 不进抓取层——「我不知道」不能被贴成「抓取器没说」。
        assert!(!FailReason::Unknown.is_fetch_failure(), "unknown 属未分层，需人工判层");

        let row = r.audit_row();
        assert!(row.contains("params_basis=rows_only"), "审计行必须写出条数口径：{row}");
        assert!(row.contains("fail_reason=params_empty"), "{row}");
        assert!(row.contains("sku=A"), "{row}");
        // 缺失占位符是 spec_job 自己的决定（第 163 轮 N-163-1：这条断言原在 audit 的测试里，
        // 等于消费者替生产者拍板；搬回生产方这边）。
        assert!(row.contains("last_error=-"), "无 last_error 时用 `-` 占位：{row}");
        assert!(row.contains("note=参数表里没有有值的行"), "note 必须入行（v2）：{row}");
        // 第 138 轮 X3 / 第 139 轮 Y3：版本位 + 允许加段（加段必升 v）但不许改已有字段名。
        let parts: Vec<&str> = row.split(" | ").collect();
        assert_eq!(parts[0], "v=2", "行首必须是当前版本位：{row}");
        assert!(parts.len() >= 8, "字段退化：{row}");
        let keys: Vec<&str> = parts
            .iter()
            .map(|p| p.split('=').next().unwrap_or(""))
            .collect();
        for k in [
            "v", "sku", "state", "fail_reason", "params_basis", "params_written", "attempts", "fetch_calls",
            "last_error", "note",
        ] {
            assert!(keys.contains(&k), "缺字段 {k}：{row}");
        }
        assert!(row.contains("state=manual_required"), "state 必须 snake_case：{row}");
    }

    #[test]
    fn silent_fetcher_gets_explicit_note() {
        // 第 134 轮 G3 / P2''：第三方抓取器不实现 last_error 时，人工队列不得出现无解释的空行。
        struct Silent;
        impl Fetcher for Silent {
            fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
                FetchOutcome::Blocked { kind: BlockKind::Challenge }
            }
        }
        let mut job = Job::new(&["A"], 3);
        let r = job.run_pending(&mut Silent, "https://x.invalid").expect("A 应被调度");
        assert_eq!(r.state, State::ManualRequired);
        assert!(r.last_error.is_none());
        assert_eq!(r.note.as_deref(), Some("抓取器未提供失败原因"));
        assert_eq!((r.attempts, r.fetch_calls), (1, 1), "回执要能回答「这是第几次抓」");
    }

    #[test]
    fn zero_valued_rows_cannot_be_done() {
        // 第 135 轮 H1：条数来自 payload，不由调用方给。
        // 构造「抓取器说 Fetched、但参数行全是空值」的应答：run_pending 必须数出 0 条 → params_empty。
        struct EmptyVals;
        impl Fetcher for EmptyVals {
            fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
                FetchOutcome::Fetched {
                    raw: r#"{"code":0,"data":{"specItems":[{"productModel":"A","spec1":"端口","spec2":"电口","val":""}]}}"#.into(),
                    requested_url: "https://x.invalid".into(),
                    fetched_at: "2026-12-08T00:00:00Z".into(),
                }
            }
        }
        let mut job = Job::new(&["A"], 3);
        let r = job.run_pending(&mut EmptyVals, "https://x.invalid").expect("A 应被调度");
        assert_eq!(r.state, State::ManualRequired, "0 条有值参数不得 done");
        assert_eq!(r.fail_reason, Some(FailReason::ParamsEmpty));
        assert_eq!(job.items[0].params_written, 0);
    }

    #[test]
    fn resume_does_not_refetch_done_items() {
        // 模拟「跑两项后中断，重启续跑」：已完成项抓取次数必须不变
        let mut job = Job::new(&["A", "B", "C"], 3);
        let a = job.next_pending().unwrap();
        job.apply(a, fetched(), 3);
        let b = job.next_pending().unwrap();
        job.apply(b, fetched(), 2);
        let calls_before = job.total_fetch_calls();
        assert_eq!(calls_before, 2);
        assert_eq!(job.count(State::Done), 2);

        // 重启：只剩 C 待跑
        let c = job.next_pending().unwrap();
        job.apply(c, fetched(), 1);
        assert_eq!(job.items[a].fetch_calls, 1, "已完成项不得重抓");
        assert_eq!(job.items[b].fetch_calls, 1, "已完成项不得重抓");
        assert_eq!(job.total_fetch_calls(), 3);
    }

    #[test]
    fn manual_retry_does_not_touch_other_items() {
        let mut job = Job::new(&["A", "B"], 3);
        let a = job.next_pending().unwrap();
        job.apply(a, fetched(), 4);
        let b = job.next_pending().unwrap();
        job.apply(b, fetched(), 2);

        let snapshot_a = (job.items[0].state, job.items[0].fetch_calls, job.items[0].attempts);
        assert!(job.manual_retry("A"));
        assert_eq!(job.items[0].state, State::Pending);
        assert_eq!(
            (job.items[1].state, job.items[1].fetch_calls, job.items[1].attempts),
            (State::Done, 1, 1),
            "B 不得被影响"
        );
        assert_eq!(snapshot_a.1, job.items[0].fetch_calls);
    }

    #[test]
    fn fetched_without_params_must_not_be_done() {
        // B-80-1：页在、参数 0 条 ⇒ manual_required / params_empty
        let mut job = Job::new(&["PSU-1"], 3);
        let i = job.next_pending().unwrap();
        job.apply(i, fetched(), 0);
        assert_eq!(job.items[i].state, State::ManualRequired);
        assert_eq!(job.items[i].fail_reason, Some(FailReason::ParamsEmpty));
    }

    #[test]
    fn structure_changed_is_manual_not_auto() {
        let mut job = Job::new(&["X"], 3);
        let i = job.next_pending().unwrap();
        job.apply(i, FetchOutcome::StructureChanged, 0);
        assert_eq!(job.items[i].state, State::ManualRequired);
        assert!(job.auto_resume().is_empty(), "结构变化不得自动重跑");
        assert_eq!(job.items[i].fetch_calls, 1);
    }

    #[test]
    fn only_timeout_and_rate_limited_auto_resume() {
        let mut job = Job::new(&["T", "R", "C"], 3);
        let t = job.next_pending().unwrap();
        job.apply(t, FetchOutcome::Timeout { ms: 3000 }, 0);
        let r = job.next_pending().unwrap();
        job.apply(r, FetchOutcome::Blocked { kind: BlockKind::RateLimited }, 0);
        let c = job.next_pending().unwrap();
        job.apply(c, FetchOutcome::Blocked { kind: BlockKind::Challenge }, 0);

        let requeued = job.auto_resume();
        assert_eq!(requeued, vec!["T".to_string(), "R".to_string()]);
        assert_eq!(job.items[2].state, State::ManualRequired, "challenge 不得自动重跑");
    }

    #[test]
    fn not_found_can_reenter_by_manual_retry() {
        // B-78-2：not_found 不得永久锁死
        let mut job = Job::new(&["N"], 3);
        let i = job.next_pending().unwrap();
        job.apply(i, FetchOutcome::NotFound, 0);
        assert_eq!(job.items[i].state, State::NotFound);
        assert!(job.manual_retry("N"));
        assert_eq!(job.items[i].state, State::Pending);
    }

    #[test]
    fn manual_retry_makes_item_reachable_by_next_pending() {
        // B-82-3：重试后必须真的能被调度到，否则「单型号可单独补」是死路
        let mut job = Job::new(&["A", "B"], 3);
        let a = job.next_pending().unwrap();
        job.apply(a, fetched(), 2);
        let b = job.next_pending().unwrap();
        job.apply(b, fetched(), 2);
        assert_eq!(job.next_pending(), None, "都跑完了");

        assert!(job.manual_retry("A"));
        assert_eq!(job.next_pending(), Some(a), "重试项必须可被再次取到");
    }

    #[test]
    fn auto_resume_respects_max_attempts() {
        // N-82-2：永久超时不得无限续跑
        let mut job = Job::new(&["T"], 2);
        let i = job.next_pending().unwrap();
        job.apply(i, FetchOutcome::Timeout { ms: 1 }, 0);
        assert_eq!(job.auto_resume(), vec!["T".to_string()]);
        let i = job.next_pending().unwrap();
        job.apply(i, FetchOutcome::Timeout { ms: 1 }, 0);
        assert!(job.auto_resume().is_empty(), "达到上限后不得再自动续跑");
        assert_eq!(job.items[i].state, State::Failed);
    }

    #[test]
    #[ignore = "resume：模拟进程中断后一键继续（10.2 M1 验收命令）"]
    fn resume() {
        let mut job = Job::new(&["A", "B"], 3);
        let a = job.next_pending().unwrap();
        job.apply(a, fetched(), 2);
        let calls = job.total_fetch_calls();
        assert_eq!(calls, 1);
        let b = job.next_pending().unwrap();
        job.apply(b, fetched(), 2);
        assert_eq!(job.items[a].fetch_calls, 1);
        assert_eq!(job.total_fetch_calls(), 2);
    }

    /// 状态名是落库契约（`audit_log.state` 存的就是 `as_str()`），加一个态就等于放宽
    /// 审计表里那一列的取值域。冻结清单逼着加态的人在本测试改一次、并去想审计表要不要同步
    /// （第 160 轮 N-160-2：不把状态名写进 SQL CHECK，把收口放在这里）。
    #[test]
    fn state_names_are_a_closed_frozen_set() {
        const FROZEN: &[&str] = &[
            "pending",
            "running",
            "done",
            "not_found",
            "manual_required",
            "failed",
        ];
        let all = [
            State::Pending,
            State::Running,
            State::Done,
            State::NotFound,
            State::ManualRequired,
            State::Failed,
        ];
        let got: Vec<&str> = all.iter().map(|s| s.as_str()).collect();
        assert_eq!(got, FROZEN, "状态名变动会让历史审计行的语义漂移，必须同步本清单");
        // 顺带挡住「两个态映射到同一个字串」这种会让审计行无法反解的错误。
        let mut uniq = got.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), got.len(), "状态名必须两两不重复");
        // 落库侧只接受 ASCII 小写 + 下划线，避免中文/空格让 ` | ` 行格式被切开。
        for name in got {
            assert!(
                name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "状态名必须是 ASCII 小写+下划线：{name}"
            );
        }
    }
    /// D-412（B 案）的意图测试：重排**故意**作废上一笔账。
    /// 这条要挡住「后来者以为是 bug、把它改回 A 案」——改回去就会与用户口径打架。
    #[test]
    fn requeue_cancels_the_debt_on_purpose() {
        let mut job = Job::new(&["TIMEOUT"], 3);
        let mut f = BySku;
        let r = job.run_pending(&mut f, "https://x.invalid").expect("TIMEOUT 应被调度");
        assert_eq!(r.state, State::Failed);
        assert_eq!(job.pending_audit().len(), 1, "前置：失败结论欠一条审计");

        // 假设这一条已经落库（B 案：一行 = 一个型号的最终结论）
        job.mark_audit_emitted(0);
        assert!(job.pending_audit().is_empty(), "落库后就不欠了");

        assert_eq!(job.auto_resume(), vec!["TIMEOUT".to_string()]);
        // 重排 = 上一次结论作废：那笔账随之取消，不是「被吞掉」。
        assert!(job.pending_audit().is_empty(), "B 案：重排后不补上一轮的结论");
        // 但销账位必须复位，否则新一轮结论永远记不上（那才是真丢账）。
        assert!(!job.items[0].audit_emitted, "重排必须复位销账位");
        assert_eq!(job.items[0].fail_reason, None);
        assert_eq!(job.items[0].last_retry, Some(RetrySource::AutoResume));

        // 第二轮跑完，新结论要能再记一行。
        let _ = job.run_pending(&mut f, "https://x.invalid");
        assert_eq!(job.pending_audit().len(), 1, "新结论必须欠一条新账");
        let row = &job.pending_audit_rows()[0].1;
        assert!(row.contains("attempts=2"), "新行要带累计尝试次数：{row}");
    }

    /// 快照里 note / last_error 必须**逐字**还回来：它们是审计行的正文，
    /// 一旦被替换成 ` / `，事后复盘读到的就是转述而不是原话（N-169-1）。
    #[test]
    fn snapshot_keeps_note_and_last_error_verbatim() {
        let mut job = Job::new(&["A"], 2);
        let nasty = "含分隔符 | 与换行\n以及百分号 100% 和看起来像空值的 -";
        job.items[0].state = State::ManualRequired;
        job.items[0].fail_reason = Some(FailReason::StructureChanged);
        job.items[0].note = Some(nasty.to_string());
        job.items[0].last_error = Some("-".to_string()); // 值恰好是「-」，不许被当成空

        let back = Job::restore(&job.snapshot()).expect("含特殊字符的快照必须能恢复");
        assert_eq!(back.items[0].note.as_deref(), Some(nasty), "note 必须逐字还原");
        assert_eq!(back.items[0].last_error.as_deref(), Some("-"), "值为 - 与无值必须分得开");
        assert!(job.snapshot().lines().count() == 2, "编码后仍必须是一行一条");
    }
    /// N-170-1：`last_error` 与 `note` 必须走同一条消毒路——换行能把审计行劈成两行，
    /// 而那正是 N-166-1 修过的洞，当时只修了 note 那一半。
    #[test]
    fn last_error_with_newline_cannot_split_the_row() {
        struct Weird;
        impl Fetcher for Weird {
            fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
                FetchOutcome::Timeout { ms: 10 }
            }
            fn last_error(&self) -> Option<&str> {
                Some("连接超时\n第二行 | 带分隔符")
            }
        }
        let mut job = Job::new(&["A"], 2);
        let r = job.run_pending(&mut Weird, "https://x.invalid").expect("A 应被调度");
        let row = r.audit_row();
        assert_eq!(row.lines().count(), 1, "审计行物理上只能是一行：{row}");
        assert!(row.contains("已转义"), "替换过就必须留痕：{row}");
    }

    /// N-170-2：落新结论时上一轮的说明必须一起作废，否则换入口就撒谎。
    #[test]
    fn apply_does_not_inherit_the_previous_note() {
        let mut job = Job::new(&["A"], 2);
        let mut f = BySku;
        // 先造一次「时间戳为空」的改判（note 有原话）
        struct NoTs;
        impl Fetcher for NoTs {
            fn fetch_once(&mut self, _req: &SpecRequest) -> FetchOutcome {
                FetchOutcome::Fetched {
                    raw: "{}".into(),
                    requested_url: "https://x.invalid".into(),
                    fetched_at: String::new(),
                }
            }
        }
        let mut g = NoTs;
        let _ = job.run_pending(&mut g, "https://x.invalid");
        assert!(job.items[0].note.is_some(), "前置：这一轮确实有话要说");

        // 再直接落一个超时结论（public API，不经过 run_pending）
        job.apply(0, FetchOutcome::Timeout { ms: 5 }, 0);
        assert_eq!(job.items[0].note, None, "新结论不得继承上一轮的理由");
        let row = &job.pending_audit_rows()[0].1;
        assert!(!row.contains("时间戳为空"), "审计行不许出现上一轮的理由：{row}");
        let _ = &mut f;
    }
    /// N-171-3：`\r\n` 不得留下两个空格；反向验证——不压的话这条会红。
    #[test]
    fn crlf_collapses_to_one_space() {
        let got = external_error_segment(Some("第一行\r\n第二行"));
        assert!(!got.contains("  "), "不得出现连续空格：{got:?}");
        assert!(got.starts_with("第一行 第二行"), "换行应变成单空格：{got:?}");
    }

    /// 反向验证：若 `last_error` 不消毒，含换行的原文会让审计行物理上 >1 行。
    /// 这条断言的是「消毒确实发生了」，不是「代码里有个函数叫 external_error_segment」。
    #[test]
    fn without_sanitizing_the_row_would_break() {
        let raw = "连接超时\n第二行";
        let sanitized = external_error_segment(Some(raw));
        assert_eq!(sanitized.lines().count(), 1);
        assert!(raw.lines().count() > 1, "原始串本身必须能劈行，否则这条测试没意义");
    }
}

/// 补参失败后的重试排期（D-587：用户 2026-12-12「新型号自动补参」要求）。
///
/// 口径：首次自动补参失败 → **次日**再试一次 → **第三日**再试一次（共 3 次尝试）；
/// App 没启动就顺延到下次启动（due 日是下限，不是定时器）；三次都失败 → 产品库里挂提示、转人工。
///
/// 这里只放**纯策略**：第几次尝试、下一脚该落在第几天、以及「现在该不该跑」。
/// 天数从首次尝试当天算起（0 = 当天），不依赖本地时钟与时区，便于测试与库外调度复用。
pub mod retry {
    /// 首次补参算第 0 天；`RETRY_OFFSET_DAYS[n]` 是第 n 次尝试的偏移。
    /// 长度即「最多自动尝试次数」——再加一格就等于改口径，必须同时改条款。
    pub const RETRY_OFFSET_DAYS: [u32; 3] = [0, 1, 3];

    /// 下一次自动尝试的日期偏移（距首次尝试当天）。`None` = 自动次数用完，转人工。
    ///
    /// `attempts_done` 已经做过几次（含首次）。1 → 次日（+1）；2 → 第三日（+3）；
    /// 3 次用完 → None。
    pub fn next_attempt_offset_days(attempts_done: u32) -> Option<u32> {
        RETRY_OFFSET_DAYS.get(attempts_done as usize).copied()
    }

    /// 现在（距首次当天的天数 `now_offset`）该不该跑这一项。
    ///
    /// 用 `>=` 而不是 `==`：App 那天没开，due 已过也要在下次启动补跑（顺延语义）。
    pub fn is_due(now_offset: u32, attempts_done: u32) -> bool {
        match next_attempt_offset_days(attempts_done) {
            Some(due) => now_offset >= due,
            None => false,
        }
    }

    /// 三次自动尝试都失败：产品库里要出提示、转人工。
    pub fn needs_manual(attempts_done: u32) -> bool {
        next_attempt_offset_days(attempts_done).is_none()
    }
}

#[cfg(test)]
mod retry_tests {
    use super::retry::*;

    #[test]
    fn three_attempts_on_day0_day1_day3_then_manual() {
        assert_eq!(next_attempt_offset_days(0), Some(0), "首次补参就在当天");
        assert_eq!(next_attempt_offset_days(1), Some(1), "第一次失败后次日在试");
        assert_eq!(next_attempt_offset_days(2), Some(3), "第二次失败后第三日再试");
        assert_eq!(next_attempt_offset_days(3), None, "三次用完不再自动");
        assert!(needs_manual(3), "三次失败必须转人工");
        assert!(!needs_manual(2), "还有一次机会时不能报人工");
    }

    #[test]
    fn missed_day_resumes_on_next_launch() {
        // App 第二天没开，第四天启动：第二天那脚仍算到期，要补跑（顺延而不是跳过）
        assert!(is_due(4, 1));
        // 当天就启动、还没到次日：不提前跑
        assert!(!is_due(0, 1));
        assert!(is_due(1, 1));
        assert!(!is_due(2, 2), "第三日那脚不能提前到第二天");
        assert!(is_due(9, 2), "过期也要跑");
        assert!(!is_due(30, 3), "转人工后不再自动跑");
    }
}

/// 补参队列的**排期与落库接线**（D-587，2026-12-12）。
///
/// 分工：日期算术与「该不该跑」在 [`retry`]；库里怎么存由 `ictwb_db` 提供；本模块只把它们
/// 串成两条可调用的通路——**启动续跑**（`at_startup`）与**记录一次结果**（`record`）。
///
/// 为什么日期要自己算（不引 chrono）：本仓只认「日历日」，不涉及时区/时刻。
/// `due_on` 是下限语义（App 当天没开，次日启动仍算到期），用 ISO 串字典序比较即可；
/// 引一个时间库只会把「本地时区凌晨跑偏一天」这类问题带进来。
///
/// **没做（不许当成已上线）**：产品库内的提示位 UI 还没做——`manual_required()` 只是
/// 「该提示哪些 SKU」的数据源；App 壳不在本仓，启动点由壳调用 `at_startup`。
pub mod schedule {
    use ictwb_db::{SpecJobItem, load_spec_job_item, spec_job_due, spec_job_manual_required, upsert_spec_job_item};
    use rusqlite::{Connection, Result as SqlResult};

    use crate::{FailReason, retry};

    /// 把 `YYYY-MM-DD` 换成「距 1970-01-01 的天数」（Howard Hinnant 的 civil 算法）。
    /// 非法日期返回 `None`：宁可报错，也不拿一个猜出来的日子去排期。
    pub fn day_number(date: &str) -> Option<i64> {
        let b = date.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return None;
        }
        let y: i64 = date[0..4].parse().ok()?;
        let m: i64 = date[5..7].parse().ok()?;
        let d: i64 = date[8..10].parse().ok()?;
        if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
            return None;
        }
        let y2 = if m <= 2 { y - 1 } else { y };
        let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
        let yoe = y2 - era * 400;
        let mp = (m + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Some(era * 146_097 + doe - 719_468)
    }

    /// 反过来：天数 → `YYYY-MM-DD`。
    pub fn date_of_day(days: i64) -> String {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = if m <= 2 { y + 1 } else { y };
        format!("{y:04}-{m:02}-{d:02}")
    }

    fn is_leap(y: i64) -> bool {
        (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
    }

    fn days_in_month(y: i64, m: i64) -> i64 {
        match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if is_leap(y) => 29,
            2 => 28,
            _ => 0,
        }
    }

    /// `date + n` 天（n 可为负）。非法入参返回 `None`，不猜。
    pub fn add_days(date: &str, n: i64) -> Option<String> {
        Some(date_of_day(day_number(date)? + n))
    }

    /// 一次尝试的结果（`record` 的唯一入参形状）。
    ///
    /// 用枚举而不是「bool + 一堆 Option」：补参只有「拿到参数」「确定失败」两种终局，
    /// 中间态（超时）属于失败的一种。多一个布尔就多一种没人测的组合。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AttemptResult {
        /// 拿到可用参数：转 `done`，不再排期。
        ParamsWritten,
        /// 抓取/参数失败：按 D-587 排期或转人工。
        Failed(FailReason),
    }

    /// 今天的日历日（`YYYY-MM-DD`，本地时区）。
    ///
    /// 为什么问 SQLite 而不是问系统时钟：库里的 `due_on` 也是按 SQLite 的本地日期写的
    /// （`date('now','localtime')`），两处取同一个来源，「今天到期」才不会被
    /// 时区/UTC 差一天拆开。Rust 侧不引时间库的理由见本模块头。
    pub fn today(conn: &Connection) -> SqlResult<String> {
        conn.query_row("SELECT date('now','localtime')", [], |r| r.get(0))
    }

    /// 启动时该跑的那批 SKU（按 due 先后、再按 sku_id 的固定序）。
    ///
    /// 这就是「App 启动续跑」的入口：壳在启动时传连接与今天，拿到什么就跑什么；
    /// 空表/没到期都返回空 `Vec`（不报错——启动路径上「没事可做」是正常态）。
    pub fn at_startup(conn: &Connection, today: &str) -> SqlResult<Vec<String>> {
        // 先清扫上次进程死在半路的 `running`：不清的话这些行既不在 due 里（due 只选
        // pending/failed），也没有任何入口能把它们改回来——永久卡死。启动是最合适的
        // 清扫点：此刻不可能有「另一个我正在跑」的正当 running（369 起的挂账，round 389）。
        recover_running(conn)?;
        Ok(spec_job_due(conn, today)?.into_iter().map(|i| i.sku_id).collect())
    }

    /// 标记「这一行正在抓」——`running` 的唯一写入点。
    ///
    /// 写之前先把 `state` 置为 `running`，抓完再走 [`record`] 落终局。进程若在这两步之间
    /// 被杀，行就停在 `running`；由 `at_startup` 的 [`recover_running`] 收回 `pending`。
    /// 返回 `false` 表示没有这一行（不是队列成员，调用方不该假装抓了）。
    pub fn begin_attempt(conn: &Connection, sku: &str, today: &str) -> SqlResult<bool> {
        // round 396（P3-389-1）：**只有排队中的行能进 `running`**（`pending` / `failed`）。
        //
        // 原来只按 `sku_id` 改，任何态都能进来——包括 `done` / `manual_required` / `not_found`。
        // 配合 `recover_running` 一律回落 `pending`、以及 due 查询把 `due_on IS NULL` 当到期，
        // 三者叠加就成了一条暗门：对已抓完/已转人工的型号手工补参，进程一崩，
        // 该行被「回收」成 `pending` 重新进自动队列——绕过「转人工后不许再自动跑」与
        // 「有值就够」（D-411），人看的 `note` 也会被覆盖。
        // 入口限态之后，「`running` 里只可能是本来就在排队的行」这条前提才成立。
        let n = conn.execute(
            "UPDATE spec_job_item SET state = 'running', last_attempt_at = ?2
              WHERE sku_id = ?1 AND state IN ('pending', 'failed')",
            rusqlite::params![sku, today],
        )?;
        Ok(n > 0)
    }

    /// 把上次崩溃留下的 `running` 收回 `pending`，返回收回条数。
    ///
    /// **不动 `attempts` / `due_on`**：崩在抓取中途不是「一次失败」，不该消耗三次预算；
    /// `due_on` 也保持原样（它本来就是到期才被捞起来的，收回后仍然到期）。
    /// `note` 写清「重启回收」，避免下一双眼睛把它当成「抓过但没结果」。
    pub fn recover_running(conn: &Connection) -> SqlResult<usize> {
        let n = conn.execute(
            "UPDATE spec_job_item
                SET state = 'pending',
                    -- round 396（P3-389-1）：`note` 改**追加**，不再覆盖。原来的整句赋值会把
                    -- 人写的备注（「已电话核对」「等客户确认型号」）一句不留地抹掉，
                    -- 而这条备注往往是转人工或人工补参时唯一留下的线索。
                    -- round 400（396/397 判词 nit）：
                    --   ① `due_on IS NULL` 的行一律不动。排队行入队必带 `due_on`，所以
                    --      「running 只可能来自排队行」从口头前提变成 SQL 事实；手工写进
                    --      running 的终局行（due_on 为 NULL）留在原处，等下一双眼睛看。
                    --   ② 反复崩溃会无限叠句，这里只留**末尾 400 字**（最新的在尾），
                    --      人写的开头备注不会被今天这句挤掉时效性更差的旧回收句。
                    note = CASE
                             WHEN note IS NULL OR note = '' THEN '上次运行中断（running 未落终局），启动时回收为 pending、不计失败次数'
                             ELSE substr(note || ' ｜ 上次运行中断（running 未落终局），启动时回收为 pending、不计失败次数', -400)
                           END
              WHERE state = 'running' AND due_on IS NOT NULL",
            [],
        )?;
        Ok(n)
    }

    /// 新产品入库：入队并**当天就排一次**（`due_on = today`，`attempts = 0`）。
    /// 已存在的行不动——重复入库不该把「已经失败两次」的进度清零。
    pub fn enqueue(conn: &Connection, sku: &str, today: &str) -> SqlResult<()> {
        if load_spec_job_item(conn, sku)?.is_some() {
            return Ok(());
        }
        upsert_spec_job_item(
            conn,
            &SpecJobItem {
                sku_id: sku.to_string(),
                state: "pending".to_string(),
                fail_reason: None,
                attempts: 0,
                first_failed_on: None,
                due_on: Some(today.to_string()),
                last_attempt_at: None,
                last_error: None,
                note: None,
            },
        )
    }

    /// 存量回填：把「成品型号、参数表为空、还没进队列」的 SKU 一次性排进今天。
    ///
    /// 为什么要它：`enqueue` 只在**新产品入库**时被调用；437/537 个存量型号是在补参队列
    /// 建表（369）之前导进来的，库里 `spec_job_item` 一直是 0 行——「补参」这条路对存量
    /// 型号从未启动过。没有回填入口，就只能等人一个个点「官网补参」。
    ///
    /// 判据只取「`sku_param` 里该型号**一行都没有**」：有值的（哪怕只有一条 E1）不动——
    /// 补参的达标口径是「需求用到的参数有值」（D-411），不是「参数必须齐」，把有值的行
    /// 重抓一遍只会覆盖已验证数据。
    ///
    /// 幂等：已在 `spec_job_item` 里的型号跳过（含 `done` / `manual_required`），
    /// 不会把「已经转人工」的行偷偷拉回自动队列。返回新入队条数。
    pub fn backfill_missing(conn: &Connection, today: &str) -> SqlResult<usize> {
        let ids = backfill_candidates(conn)?;
        for id in &ids {
            enqueue(conn, id, today)?;
        }
        Ok(ids.len())
    }

    /// 回填判据的**唯一来源**：dry-run 与实跑都调它。
    ///
    /// 曾经 bin 的 `--dry-run` 里内联了同一段 SQL（round 390 自报的重复点）：两处字符串
    /// 一旦分叉，干跑报的规模与实跑入队的条数就会不一致，而「先看规模再决定要不要开」
    /// 正是这个开关唯一的用途。收回一处，改判据只改这里。
    pub fn backfill_candidates(conn: &Connection) -> SqlResult<Vec<String>> {
        let mut stmt = conn.prepare(
            "SELECT s.sku_id FROM sku s
              WHERE s.role = 'finished'
                AND NOT EXISTS (SELECT 1 FROM sku_param p WHERE p.sku_model = s.sku_id)
                AND NOT EXISTS (SELECT 1 FROM spec_job_item j WHERE j.sku_id = s.sku_id)
              ORDER BY s.sku_id ASC",
        )?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<SqlResult<Vec<_>>>()
    }

    /// 产品库里「补参失败、要转人工」的那批（提示位的数据源）。
    pub fn manual_required(conn: &Connection) -> SqlResult<Vec<SpecJobItem>> {
        spec_job_manual_required(conn)
    }

    /// 记一次尝试，返回写回库里的那一行（调用方可以直接拿去更新界面）。
    ///
    /// 规则（D-587）：
    /// - 成功 → `done`、清 `due_on`；`attempts`（连续失败次数）与 `first_failed_on` **一起清零**。
    /// - 失败且原因不属 `timeout / rate_limited` → 直接 `manual_required`，**不排三天**
    ///   （型号不存在、结构变了这类再试三次也是白试）。
    /// - 失败且可自动重试 → `attempts+1`；还有下一脚就把 `due_on` 定在
    ///   `first_failed_on + 偏移`（0/1/3），三脚用完转 `manual_required`。
    ///
    /// `first_failed_on` 只在**第一次失败**时落，之后不再动——偏移量的原点一旦漂移，
    /// 「第三日」就变成了「第三次失败后的第三日」，与用户口径不符。
    /// 备注追加：空则直接用新句，非空用「；」接上。原来的两处写法各拼一次，口径容易分叉。
    fn join_note(base: Option<&str>, extra: &str) -> String {
        match base {
            Some(b) if !b.is_empty() => format!("{b}；{extra}"),
            _ => extra.to_string(),
        }
    }

    pub fn record(
        conn: &Connection,
        sku: &str,
        today: &str,
        result: AttemptResult,
    ) -> SqlResult<SpecJobItem> {
        record_with_note(conn, sku, today, result, None)
    }

    /// 这个型号在 `sku_param` 里有没有行——「参数还在不在」的唯一判据。
    ///
    /// 只问有没有，不问够不够（D-411：达标口径是「需求用到的参数有值」，不是「参数齐」）。
    fn params_present(conn: &Connection, sku: &str) -> SqlResult<bool> {
        let n: i64 = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sku_param WHERE sku_model = ?1)",
            [sku],
            |r| r.get(0),
        )?;
        Ok(n != 0)
    }

    /// 同 [`record`]，但允许调用方补一句**人话理由**（写进 `note`，覆盖默认文案）。
    ///
    /// 为什么需要（round 371）：`FailReason` 只有 8 个值，「这批 dump 没声明全量、型号缺席」
    /// 在枚举里只能借 `timeout` 表达，默认文案会写「第 1 次补参失败（timeout）」——
    /// 那是假话（根本没发请求）。库里的备注是给人排查用的，不能让它指错方向。
    pub fn record_with_note(
        conn: &Connection,
        sku: &str,
        today: &str,
        result: AttemptResult,
        note: Option<&str>,
    ) -> SqlResult<SpecJobItem> {
        let mut item = load_spec_job_item(conn, sku)?.unwrap_or(SpecJobItem {
            sku_id: sku.to_string(),
            state: "pending".to_string(),
            fail_reason: None,
            attempts: 0,
            first_failed_on: None,
            due_on: None,
            last_attempt_at: None,
            last_error: None,
            note: None,
        });
        item.last_attempt_at = Some(today.to_string());

        // round 397（自报 (b)/(c)）：**终局态不许被一次失败拉回队列**。
        //
        // `record` 原来只看这一次结果：`done` 的行（已有参数）再被手工重抓、这次失败，
        // 状态会被改回 `failed` 或 `manual_required`，`attempts` 也从 0 加到 1——
        // 于是一个「有值就够」（D-411）的型号重新进了自动队列，还占了失败预算。
        // `manual_required` 同理：转人工是**状态跃迁**，不该因为一次「可自动重试」的失败
        // 降回 `failed` 再次自动跑。
        // 两种终局态都只记「这次没成」这个事实，不动状态、不动预算、不清参数。
        // 注意（round 397 自报）：`done` **不在**这个守卫里。`done` 的行再报失败，
        // 可能是「参数又缺了」（成功清零口径，2026-12-12 用户拍板）——那种情况本来就该
        // 重新排队试三次。我第一版把 `done` 也挡住，直接把
        // `success_resets_budget_so_next_gap_gets_three_tries_again` 跑挂了，才确认这条边界。
        if let AttemptResult::Failed(reason) = &result {
            let why = reason.as_str();
            // round 401（397 判词 §2）：`done` 不能只看状态，要看**参数还在不在**。
            //
            // 397 的守卫只挡 `manual_required`，`done` 一律放回队列——理由是「失败可能意味着
            // 参数又缺了」。但常见情形恰相反：一个参数齐全的型号被手工点「官网补参」、官网
            // 超时，结果状态从 `done` 变成 `failed`、`attempts=1`，次日自动跑、再失败两次就
            // 判「用满三次转人工」——它的参数从来没缺过，只因为一次网络抖动被踢出 `done`。
            // 判据就问事实：库里这个型号还有没有 `sku_param` 行。有 → 只记这次的错，不动状态。
            if item.state == "done" && params_present(conn, sku)? {
                let extra = format!("这次补参未成功（{why}），但参数仍在库，保持 done、不回自动队列");
                item.note = Some(join_note(item.note.as_deref(), &extra));
                item.last_error = Some(why.to_string());
                upsert_spec_job_item(conn, &item)?;
                return Ok(item);
            }
            if item.state == "manual_required" {
                let extra = format!(
                    "这次补参未成功（{why}），该行已转人工——保持 manual_required，不回到自动队列"
                );
                item.note = Some(join_note(item.note.as_deref(), &extra));
                item.last_error = Some(why.to_string());
                upsert_spec_job_item(conn, &item)?;
                return Ok(item);
            }
        }

        match result {
            AttemptResult::ParamsWritten => {
                item.state = "done".to_string();
                item.fail_reason = None;
                item.due_on = None;
                item.last_error = None;
                // 成功即清预算（round 371，用户 2026-12-12 拍板「成功清零，只算连续失败」）：
                // `attempts` 记的是**连续失败次数**，不是总跑次数。否则「失败两次 + 成功一次」
                // 之后，该型号下次再缺参会被直接判用满三次、跳过自动重试。
                item.attempts = 0;
                item.first_failed_on = None;
                item.note = Some("补参成功，失败计数清零".to_string());
            }
            AttemptResult::Failed(reason) => {
                item.attempts += 1;
                item.fail_reason = Some(reason.as_str().to_string());
                item.first_failed_on = item.first_failed_on.or(Some(today.to_string()));
                if !reason.auto_resumable() {
                    item.state = "manual_required".to_string();
                    item.due_on = None;
                    item.note = Some(format!(
                        "{} 属确定性失败，不排自动重试，直接转人工补参",
                        reason.as_str()
                    ));
                } else {
                    match retry::next_attempt_offset_days(item.attempts) {
                        Some(offset) => {
                            let base = item.first_failed_on.clone().unwrap_or_else(|| today.to_string());
                            item.due_on = add_days(&base, offset as i64);
                            item.state = "failed".to_string();
                            item.note = Some(format!(
                                "第 {} 次补参失败（{}），下次自动重试日 {}",
                                item.attempts,
                                reason.as_str(),
                                item.due_on.clone().unwrap_or_else(|| "未定".to_string())
                            ));
                        }
                        None => {
                            item.state = "manual_required".to_string();
                            item.due_on = None;
                            item.note = Some(format!(
                                "自动补参已用满 {} 次（最后一次：{}），转人工补参",
                                item.attempts,
                                reason.as_str()
                            ));
                        }
                    }
                }
            }
        }

        if let Some(extra) = note {
            item.note = Some(join_note(item.note.as_deref(), extra));
        }

        upsert_spec_job_item(conn, &item)?;
        Ok(item)
    }
}

/// 批次审计账（D-587；review 382/383 定口径）。
///
/// 与 `audit_log` 的分工：那边一行一个 SKU 的一次处理（per-SKU 契约），
/// 这边一行一次 dump 批次（批次事件）。两本账各自 append-only、各自能对齐。
pub mod batch_audit {
    use rusqlite::{params, Connection};

    /// 一次 `import_spec_dump` 运行的批次结论。13 个字段与 `batch_audit` 表 13 列一一对应。
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct BatchAuditRecord {
        pub batch_id: String,
        pub recorded_at: String,
        pub dump_dir: String,
        pub files: u32,
        pub understood: u32,
        pub models: u32,
        /// `manifest` / `flag` / `override` / `none`。被拒写 `none`，不写 NULL
        /// （「被拒」是已知状态，NULL 表示「不知道」，见 review 385 §3①）
        pub source: String,
        pub reason: Option<String>,
        pub due: u32,
        pub written: u32,
        pub params_empty: u32,
        pub not_found: u32,
        pub not_fetched: u32,
    }

    impl BatchAuditRecord {
        /// 不变量：`due = written + params_empty + not_found + not_fetched`。
        ///
        /// 为什么当不变量而不是「最好成立」：每个到期行在本次运行里必然且只能落到
        /// 四个去向之一。对不上就是统计漏了一格，此时写进库的账与 `--report`
        /// 会一起错，而且错得「看起来很正常」。宁可在写库前炸，也不留糊涂账。
        pub fn invariant_ok(&self) -> bool {
            (self.written as u64
                + self.params_empty as u64
                + self.not_found as u64
                + self.not_fetched as u64)
                == self.due as u64
        }
    }

    /// 追加一行批次账。append-only 由库层三条触发器兜底，这里只负责形状与不变量。
    pub fn append(conn: &Connection, rec: &BatchAuditRecord) -> Result<(), String> {
        if !rec.invariant_ok() {
            return Err(format!(
                "批次账不变量不成立：due={} 应等于 written({}) + params_empty({}) + \
                 not_found({}) + not_fetched({}) = {}；统计漏了一格，拒绝写账",
                rec.due,
                rec.written,
                rec.params_empty,
                rec.not_found,
                rec.not_fetched,
                rec.written as u64
                    + rec.params_empty as u64
                    + rec.not_found as u64
                    + rec.not_fetched as u64
            ));
        }
        if rec.batch_id.trim().is_empty() || rec.recorded_at.trim().is_empty() {
            return Err("批次账缺 batch_id 或 recorded_at：没有时间锚的行事后无法与其他账对齐".into());
        }
        if !matches!(
            rec.source.as_str(),
            "manifest" | "flag" | "override" | "none"
        ) {
            return Err(format!(
                "批次账 source 只能是 manifest / flag / override / none，实际是 {}",
                rec.source
            ));
        }
        conn.execute(
            "INSERT INTO batch_audit (batch_id, recorded_at, dump_dir, files, understood, models, \
             source, reason, due, written, params_empty, not_found, not_fetched) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                rec.batch_id,
                rec.recorded_at,
                rec.dump_dir,
                rec.files,
                rec.understood,
                rec.models,
                rec.source,
                rec.reason,
                rec.due,
                rec.written,
                rec.params_empty,
                rec.not_found,
                rec.not_fetched,
            ],
        )
        .map(|_| ())
        .map_err(|e| format!("写批次账失败：{e}"))
    }
}
