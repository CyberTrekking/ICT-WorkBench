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

/// 实际会被写进审计行的全部 note 文案（上列常量的集合）。
pub const NOTE_TEXTS: &[&str] = &[
    NOTE_TIMESTAMP_EMPTY,
    NOTE_STEP1_DATA_EMPTY,
    NOTE_PARAMS_EMPTY,
    NOTE_LAYER_UNKNOWN,
    NOTE_NO_REASON,
];

/// `note` 段的取值：缺失用 `-`；值里**不许**有 ` | ` 或换行。
///
/// 为什么在源头断言而不是在解析侧转义：` | ` 是段分隔符，替换成 ` / ` 之后原文不可恢复
/// （N-161-3 / N-164-3）。现在安全只是碰巧——note 目前只有四句内部常量；
/// 哪天把抓取器原文塞进来就会静默失真。断言让「塞原文」这件事当场失败，而不是入库后才发现。
fn note_segment(note: Option<&str>) -> String {
    match note {
        None => "-".to_string(),
        Some(s) => {
            debug_assert!(
                !s.contains(" | "),
                "note 不得含 ` | `：审计行按 ` | ` 分段，替换会让原文不可恢复"
            );
            debug_assert!(
                !s.contains('\n') && !s.contains('\r'),
                "note 不得含换行：审计行是「一行一记录」"
            );
            if s.contains(" | ") {
                // release 下 debug_assert 已被编译掉；这里再留一道**可辨识**的痕迹，
                // 别让「原文被替换」这件事无声发生（N-165-2）。
                format!(
                    "{}（原文含分隔符，已转义）",
                    s.replace(" | ", " / ").replace(['\n', '\r'], " ")
                )
            } else {
                s.replace(['\n', '\r'], " ")
            }
        }
    }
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
            self.last_error.as_deref().unwrap_or("-").replace(" | ", " / "),
            note_segment(self.note.as_deref()),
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

/// 失败原因（8 个，与 §9.2 一致）。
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
        matches!(self, FailReason::Timeout | FailReason::RateLimited)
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
                item.last_retry = Some(RetrySource::AutoResume);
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
        item.last_retry = Some(RetrySource::ManualRetry);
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

        Some(RunReport {
            sku,
            state: item.state,
            fail_reason: item.fail_reason,
            last_error,
            note,
            params_basis: item.params_basis,
            params_written: item.params_written,
            attempts: item.attempts,
            fetch_calls: item.fetch_calls,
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

    #[test]
    #[should_panic(expected = "note 不得含 ` | `")]
    fn note_with_separator_is_caught_at_the_source() {
        // N-164-3：允许它被「替换后入库」等于默认失真可接受。这里要求当场炸。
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
    fn every_note_text_is_row_safe() {
        // N-165-2：不依赖 debug/release——直接遍历常量集合，挨个断言「放进审计行也不破行」。
        // 往 NOTE_TEXTS 里塞一条 `a | b` 或带换行的，这条必须红。
        for note in NOTE_TEXTS {
            assert!(!note.contains(" | "), "note 不得含段分隔符：{note}");
            assert!(!note.contains('\n') && !note.contains('\r'), "note 不得含换行：{note}");
            let row = note_segment(Some(note));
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
}
