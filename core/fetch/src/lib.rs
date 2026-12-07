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
