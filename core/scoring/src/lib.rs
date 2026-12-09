//! 打分排序（D-103）。**只排序，不淘汰**。
//!
//! 进入这里的候选已经过 `match::judge` 判为合规——所以本模块既不判硬约束，
//! 也不看证据等级决定「能不能用」，只回答「哪个更合适、为什么」。
//! 这个分工是 R-01 / 3.2 的要求：一处实现，别在 UI 里再算一遍。
//!
//! 公式（D-103，系数在 `config/weights.json`，改值走 D-117，不得静默改）：
//! `Score = 100 + 20·coverage − 30·over_penalty − 15·alt_cost − 10·price_norm + 5·evidence + 3·weak_match`
//!
//! 三项口径 D-103 给了名称、但「怎么落到一个数」没给，本模块的取法如下
//! （执行层选择，可复核、可校准，M2 用真实案例校准后须走 D-117 落档）：
//! - `coverage` = 满足的期望项数 / 期望项总数；供应 ≥ 需求即满足（速率同理，越级归过配不归未满足）。
//! - `over_penalty` = Σ 超出容差的部分 / Σ 需求，截断到 [0,1]。D-103 只写「超容差才计」；
//!   分母取 Σ 需求而非 Σ 容差，是因为速率容差为 0，用容差做分母会除零。
//! - 容差（D-103 原文）：端口 `max(4, 0.2×需求)`、PoE 功率与 AC 带机量 `0.3×需求`、速率 `0`。

use std::collections::BTreeMap;

use ictwb_schema::Grade;
use serde_json::Value;

/// 配置内嵌随包，可运行时用 [`Config::from_json`] 覆盖。
const BUILTIN: &str = include_str!("../../../config/weights.json");

#[derive(Debug, Clone, PartialEq)]
pub struct Weights {
    pub base: f64,
    pub coverage: f64,
    pub over_penalty: f64,
    pub alt_cost: f64,
    pub price_norm: f64,
    pub evidence: f64,
    pub weak_match: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tolerance {
    pub port_floor: f64,
    pub port_ratio: f64,
    pub power_ratio: f64,
    pub speed_ratio: f64,
    /// D-533：经济档的**成本容差**（成本高出最低成本这个比例就排到容差外）。
    /// 来源 D-529 的方向 + 本项把它变成配置值，代码里不再出现魔法数。
    pub economy_cost_tolerance: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EvidenceStrength {
    pub e0: f64,
    pub e1: f64,
    pub e1s: f64,
    pub e2: f64,
    pub e3: f64,
}

impl EvidenceStrength {
    pub fn of(&self, g: Grade) -> f64 {
        match g {
            Grade::E0 => self.e0,
            Grade::E1 => self.e1,
            Grade::E1s => self.e1s,
            Grade::E2 => self.e2,
            Grade::E3 => self.e3,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub version: u64,
    pub weights: Weights,
    pub tolerance: Tolerance,
    pub evidence: EvidenceStrength,
}

impl Default for Config {
    fn default() -> Self {
        Self::builtin().expect("内置权重表必须可解析")
    }
}

impl Config {
    pub fn builtin() -> Result<Self, String> {
        Self::from_json(BUILTIN)
    }

    /// D-534（round 186 P1）：**运行期读盘**，不再只认编译期内嵌。
    ///
    /// round 186 指出的塌点：`include_str!` 把 `config/weights.json` 焊进二进制，
    /// 改盘上那份 JSON 而不重编译时行为一点不变、还不报错，结果页却宣称「取自 config」。
    /// 现在默认路径 `config/weights.json` 优先，读不到/解析失败才回落内嵌，并且**把实际来源
    /// 原样返回**给调用方打印——用户从结果页就能看出「这次用的是盘上配置还是内嵌默认」。
    pub fn load(path: Option<&str>) -> (Self, String) {
        let p = path.unwrap_or("config/weights.json");
        match std::fs::read_to_string(p) {
            Ok(text) => match Self::from_json(&text) {
                Ok(c) => {
                    let src = format!("盘上配置 {p}（version {}）", c.version);
                    (c, src)
                }
                Err(e) => {
                    let c = Self::default();
                    (c, format!("内嵌默认——盘上 {p} 解析失败：{e}"))
                }
            },
            Err(e) => {
                let c = Self::default();
                (c, format!("内嵌默认——读不到 {p}：{e}"))
            }
        }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("权重表不是合法 JSON: {e}"))?;
        let w = v.get("weights").ok_or("缺少 weights")?;
        let t = v.get("tolerance").ok_or("缺少 tolerance")?;
        let e = v.get("evidence_strength").ok_or("缺少 evidence_strength")?;
        Ok(Self {
            version: v.get("version").and_then(Value::as_u64).unwrap_or(0),
            weights: Weights {
                base: num(w, "base")?,
                coverage: num(w, "coverage")?,
                over_penalty: num(w, "over_penalty")?,
                alt_cost: num(w, "alt_cost")?,
                price_norm: num(w, "price_norm")?,
                evidence: num(w, "evidence")?,
                weak_match: num(w, "weak_match")?,
            },
            tolerance: Tolerance {
                port_floor: num(t, "port_floor")?,
                port_ratio: num(t, "port_ratio")?,
                power_ratio: num(t, "power_ratio")?,
                speed_ratio: num(t, "speed_ratio")?,
                economy_cost_tolerance: num(t, "economy_cost_tolerance")?,
            },
            evidence: EvidenceStrength {
                e0: num(e, "E0")?,
                e1: num(e, "E1")?,
                e1s: num(e, "E1-s")?,
                e2: num(e, "E2")?,
                e3: num(e, "E3")?,
            },
        })
    }

    /// 某项需求的容差。槽位 → 口径的对应关系见 [`kind_of`]。
    pub fn tolerance_of(&self, slot: &str, demand: f64) -> f64 {
        match kind_of(slot) {
            Kind::Port => self.tolerance.port_floor.max(self.tolerance.port_ratio * demand),
            Kind::Power => self.tolerance.power_ratio * demand,
            Kind::Speed => self.tolerance.speed_ratio * demand,
        }
    }
}

fn num(v: &Value, key: &str) -> Result<f64, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("缺少数值字段 {key}"))
}

/// 期望项的容差口径。**这是执行层选择**：D-103 只按「端口 / PoE 功率与 AC 带机量 / 速率」三档给容差，
/// 没列槽位名单；这里把槽位归到三档。新增槽位必须同步这里，否则会落到 `Power` 兜底。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Port,
    Power,
    Speed,
}

pub fn kind_of(slot: &str) -> Kind {
    match slot {
        "copper_ports" | "fiber_ports" | "poe" => Kind::Port,
        "uplink_speed" => Kind::Speed,
        // poe_budget_w / poe_port_w / poe_in_w / need_ac 及未来新增：按功率/带机量口径
        _ => Kind::Power,
    }
}

/// 一条期望项：要多少。
#[derive(Debug, Clone, PartialEq)]
pub struct Expectation {
    pub slot: String,
    pub demand: f64,
}

impl Expectation {
    pub fn new(slot: &str, demand: f64) -> Self {
        Self { slot: slot.into(), demand }
    }
}

/// 一个候选的供给事实（槽位 → 值）。缺某个槽位就是缺，**不按 0 算**。
pub type Supply = BTreeMap<String, f64>;

/// 打分入参。`alt_cost` 与 `weak_match` 由上层给（替代差异、弱信号命中），本模块不自己猜。
#[derive(Debug, Clone)]
pub struct Input<'a> {
    pub expect: &'a [Expectation],
    pub supply: &'a Supply,
    pub price: f64,
    /// 同组最高价，用于价格归一化；为 0 时价格项按 0 计（不除零）
    pub max_price: f64,
    pub grade: Grade,
    /// 0 = 原型号，1 = 差异最大
    pub alt_cost: f64,
    /// 0..1 弱匹配命中比例
    pub weak_match: f64,
}

/// 一项得分的来龙去脉。**必须能交给用户看**：只给总分不给理由，客户没法判断该不该改。
#[derive(Debug, Clone, PartialEq)]
pub struct Term {
    pub name: &'static str,
    pub raw: f64,
    pub weight: f64,
    pub contribution: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    pub total: f64,
    pub terms: Vec<Term>,
    /// 未满足的期望项（偏离清单直接引用）
    pub unmet: Vec<String>,
    /// 超出容差的项：(槽位, 超出量)
    pub over: Vec<(String, f64)>,
}

pub fn score(input: &Input<'_>, cfg: &Config) -> Score {
    let n = input.expect.len();
    let mut unmet = Vec::new();
    let mut over = Vec::new();
    let mut demand_sum = 0.0;
    let mut over_sum = 0.0;

    for e in input.expect {
        demand_sum += e.demand.max(0.0);
        match input.supply.get(&e.slot) {
            // 缺值不是 0：没这个能力就是没满足，不能靠「0 >= 0」蒙混
            None => unmet.push(e.slot.clone()),
            Some(&s) => {
                if s + 1e-9 < e.demand {
                    unmet.push(e.slot.clone());
                    continue;
                }
                let tol = cfg.tolerance_of(&e.slot, e.demand);
                let exceed = s - e.demand - tol;
                if exceed > 1e-9 {
                    over_sum += exceed;
                    over.push((e.slot.clone(), exceed));
                }
            }
        }
    }

    let coverage = if n == 0 { 1.0 } else { (n - unmet.len()) as f64 / n as f64 };
    let over_penalty = if demand_sum > 0.0 {
        (over_sum / demand_sum).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let price_norm = if input.max_price > 0.0 {
        (input.price / input.max_price).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let evidence = cfg.evidence.of(input.grade);
    let alt = input.alt_cost.clamp(0.0, 1.0);
    let weak = input.weak_match.clamp(0.0, 1.0);

    let w = &cfg.weights;
    let terms = vec![
        Term { name: "base", raw: 1.0, weight: w.base, contribution: w.base },
        Term { name: "coverage", raw: coverage, weight: w.coverage, contribution: w.coverage * coverage },
        Term {
            name: "over_penalty",
            raw: over_penalty,
            weight: w.over_penalty,
            contribution: -w.over_penalty * over_penalty,
        },
        Term { name: "alt_cost", raw: alt, weight: w.alt_cost, contribution: -w.alt_cost * alt },
        Term {
            name: "price_norm",
            raw: price_norm,
            weight: w.price_norm,
            contribution: -w.price_norm * price_norm,
        },
        Term { name: "evidence", raw: evidence, weight: w.evidence, contribution: w.evidence * evidence },
        Term { name: "weak_match", raw: weak, weight: w.weak_match, contribution: w.weak_match * weak },
    ];
    let total = terms.iter().map(|t| t.contribution).sum();

    Score { total, terms, unmet, over }
}

/// 排序时的比较器：**规则置顶由 `match::prefer` 在打分之后做**，这里只按分排。
/// 星标只在这里出场：**Score 完全相等**时排前面（D-113）——不进 Score、不改权重。
pub fn order(a: &(String, Score, bool), b: &(String, Score, bool)) -> std::cmp::Ordering {
    b.1.total
        .partial_cmp(&a.1.total)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| b.2.cmp(&a.2))
        .then_with(|| a.0.cmp(&b.0))
}

#[cfg(test)]
mod cfg_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builtin_parses() {
        let c = Config::default();
        assert!(c.tolerance.economy_cost_tolerance > 0.0, "内置表必须有成本容差");
    }

    /// round 186 P3：**配置值到选型的链路**必须有断言。
    /// 原来只断言「读进来的数对不对」，没有「改了盘上文件、选型会不会跟着变」。
    #[test]
    fn load_reads_disk_config_and_value_reaches_tolerance() {
        let mut v: Value = serde_json::from_str(BUILTIN).unwrap();
        v["tolerance"]["economy_cost_tolerance"] = json!(0.25);
        let p = std::env::temp_dir().join("wb-cfg-load-test.json");
        std::fs::write(&p, v.to_string()).unwrap();
        let (cfg, src) = Config::load(Some(p.to_str().unwrap()));
        assert!(src.contains("盘上配置"), "来源必须标成盘上配置：{src}");
        assert_eq!(cfg.tolerance.economy_cost_tolerance, 0.25, "盘上 0.25 必须读进来");
        let _ = std::fs::remove_file(&p);

        let (d, src2) = Config::load(Some("/nonexistent/wb-weights.json"));
        assert!(src2.contains("内嵌默认"), "回落要写清原因：{src2}");
        assert_eq!(
            d.tolerance.economy_cost_tolerance,
            Config::default().tolerance.economy_cost_tolerance
        );
    }
}
