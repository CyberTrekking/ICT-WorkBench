//! 归一化规则表（D-421）：数值的唯一权威在 `core/normalize/rules.json`。
//!
//! 为什么单独抽出来：`1000Mbps → 1G`、`802.3af → 15.4W(PSE) / 12.95W(PD)` 这类映射
//! 以前写死在 `SpeedTier` / `PoeStandard` 的 `match` 里。写死的问题不是「不好看」，
//! 是**改一个瓦数要改代码、改完还没人知道改过**。现在数值放配置，代码只留类型标签。
//!
//! 两条语义保证：
//! 1. **配置坏了不崩**：内置表解析失败时回落到编译期常量（`fallback_*`），并保持行为不变。
//! 2. **配置与枚举不许漂**：`tests/rules_parity.rs` 断言每个枚举变体都能在配置里查到同名项，
//!    且数值与回落值相等——改配置不改枚举会红，改枚举不改配置也会红。

use std::sync::OnceLock;

use serde_json::Value;

/// 内置于二进制；改它需要重编译（与 slot-field-map 同一取舍）。
const BUILTIN: &str = include_str!("../rules.json");

#[derive(Debug, Clone, PartialEq)]
pub struct SpeedTierDef {
    pub name: String,
    pub gbps: f32,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PoeStdDef {
    pub name: String,
    pub pse_watts: f32,
    pub pd_watts: f32,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NormalizeRules {
    pub version: u64,
    pub speed_tiers: Vec<SpeedTierDef>,
    pub poe_standards: Vec<PoeStdDef>,
}

impl NormalizeRules {
    pub fn builtin() -> Self {
        Self::from_json(BUILTIN).unwrap_or_else(|e| {
            // 内置资源坏了是构建期问题，但不能让运行时 panic：回落常量并留痕。
            eprintln!("WARN normalize rules.json 解析失败，回落到编译期常量：{e}");
            Self::fallback()
        })
    }

    /// 编译期常量版（与配置同值）。只在配置不可用时使用。
    pub fn fallback() -> Self {
        Self {
            version: 0,
            speed_tiers: [
                ("M100", 0.1_f32),
                ("G1", 1.0),
                ("G2_5", 2.5),
                ("G5", 5.0),
                ("G10", 10.0),
                ("G25", 25.0),
                ("G40", 40.0),
                ("G100", 100.0),
            ]
            .iter()
            .map(|(n, g)| SpeedTierDef {
                name: (*n).to_string(),
                gbps: *g,
                aliases: Vec::new(),
            })
            .collect(),
            poe_standards: [
                ("af", 15.4_f32, 12.95_f32),
                ("at", 30.0, 25.5),
                ("bt_type3", 60.0, 50.0),
                ("bt_type4", 90.0, 70.0),
            ]
            .iter()
            .map(|(n, pse, pd)| PoeStdDef {
                name: (*n).to_string(),
                pse_watts: *pse,
                pd_watts: *pd,
                aliases: Vec::new(),
            })
            .collect(),
        }
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("rules.json 不是合法 JSON: {e}"))?;
        let version = v.get("version").and_then(Value::as_u64).unwrap_or(0);

        let speed_tiers = arr(&v, "speed_tiers")?
            .iter()
            .map(|x| {
                Ok(SpeedTierDef {
                    name: s(x, "name")?,
                    gbps: num(x, "gbps")?,
                    aliases: str_list(x, "aliases"),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;

        let poe_standards = arr(&v, "poe_standards")?
            .iter()
            .map(|x| {
                Ok(PoeStdDef {
                    name: s(x, "name")?,
                    pse_watts: num(x, "pse_watts")?,
                    pd_watts: num(x, "pd_watts")?,
                    aliases: str_list(x, "aliases"),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;

        if speed_tiers.is_empty() || poe_standards.is_empty() {
            return Err("speed_tiers / poe_standards 不许为空".to_string());
        }
        Ok(Self {
            version,
            speed_tiers,
            poe_standards,
        })
    }

    pub fn speed(&self, name: &str) -> Option<&SpeedTierDef> {
        self.speed_tiers.iter().find(|x| x.name == name)
    }

    pub fn poe(&self, name: &str) -> Option<&PoeStdDef> {
        self.poe_standards.iter().find(|x| x.name == name)
    }
}

/// 进程内单例：内置表只解析一次。
pub fn rules() -> &'static NormalizeRules {
    static R: OnceLock<NormalizeRules> = OnceLock::new();
    R.get_or_init(NormalizeRules::builtin)
}

fn arr<'a>(v: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    v.get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("缺少数组 `{key}`"))
}

fn s(v: &Value, key: &str) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| format!("缺少字符串 `{key}`"))
}

fn num(v: &Value, key: &str) -> Result<f32, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .map(|x| x as f32)
        .ok_or_else(|| format!("缺少数值 `{key}`"))
}

fn str_list(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(ToString::to_string).collect())
        .unwrap_or_default()
}
