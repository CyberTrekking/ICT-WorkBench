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
    /// 页面在、标题不在、二次核对两次皆空（真无此型号）
    NotFound,
    /// 反爬 / 403 / 验证页
    Blocked { kind: BlockKind },
    /// 页面在、结构变（标题命中但参数节点全 miss）
    StructureChanged,
    Timeout { ms: u64 },
}

/// 可替换的抓取边界。生产实现与测试替身共用同一 trait。
pub trait Fetcher {
    fn fetch_once(&mut self, sku: &str, url: &str) -> FetchOutcome;
}
