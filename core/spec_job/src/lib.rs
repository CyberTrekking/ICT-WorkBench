//! 参数补全任务队列（M1 · `core/spec_job`）。
//!
//! 规格依据：`plans/023-M1规格冻结-2026-12-08.md` §5.6（抓取结果 → 状态映射）、§9（状态机）。
//! 三条可机检语义（10.2 M1 验收）：
//! 1. 断点续传时**已完成项不重抓**；
//! 2. 单型号单独补**不影响其他项**；
//! 3. 只有 `timeout` / `rate_limited` 可 `auto_resume`，其余必须人工介入。
//!
//! 本 crate 只做状态与不变量，不做抓取、不解析参数（R-01 / R-02）。

use ictwb_fetch::{BlockKind, FetchOutcome};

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
    /// 本次写入的目标槽位参数条数（0 = 没拿到可用参数）
    pub params_written: u32,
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
        item.params_written = params_written;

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
            final_url: "https://a.example/p/1".into(),
            fetched_at: "2026-12-08T00:00:00Z".into(),
        }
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
}
