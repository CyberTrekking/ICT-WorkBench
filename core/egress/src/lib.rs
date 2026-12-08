//! 出机白名单（R-16 / D-107）。
//!
//! 一条铁律：**默认拒绝**。字段不在 `allow` 里就不许出机，包括从没见过的字段名。
//! 白名单如果写成「列了黑名单才拦」，新增一个字段就自动放行，等于没有白名单。
//!
//! 三桶互斥（`config/egress-allowlist.yaml`）：
//! - `deny`：出现即拦，不存在「先放行后补规则」；
//! - `sanitize_before_send`：脱敏后才有资格谈出机，调用方必须显式标记已脱敏；
//! - `allow`：逐条加，不批量。
//!
//! **本模块只做政策判定，不打通任何网络**。`egress-allowlist.yaml` 的 `status` 仍是
//! `pending`——今天没有任何出机路径，这里就位的是「将来有出机路径时，先过这道判定」。

use std::collections::BTreeSet;

/// 出机字段的三个桶。一个字段只能落在其中之一。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub deny: BTreeSet<String>,
    pub sanitize_before_send: BTreeSet<String>,
    pub allow: BTreeSet<String>,
}

/// 政策自检失败：同一字段出现在两个桶。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    /// 一个字段只能在一个桶里，否则判定结果取决于查表顺序
    Overlap { field: String },
}

impl Policy {
    /// 内置政策，与 `config/egress-allowlist.yaml` 一字不差。
    /// 改这里必须同步改 yaml，`scripts/check_egress_parity.py` 会比对两边。
    pub fn builtin() -> Self {
        Self {
            deny: [
                "last_error",
                "note",
                "raw_for_reapply",
                "requested_url",
                "raw",
                "ocr_text",
                "file_id",
                "customer_id",
                "price",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            sanitize_before_send: BTreeSet::new(),
            allow: BTreeSet::new(),
        }
    }

    /// 从 JSON 载入（形如 `{"deny":[...],"sanitize_before_send":[...],"allow":[...]}`）。
    /// 空数组与缺键等价——缺的桶当空，不当错。
    pub fn from_json(s: &str) -> Result<Self, String> {
        let v: serde_json::Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
        let pick = |k: &str| -> Result<BTreeSet<String>, String> {
            match v.get(k) {
                None | Some(serde_json::Value::Null) => Ok(BTreeSet::new()),
                Some(serde_json::Value::Array(a)) => a
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .map(String::from)
                            .ok_or_else(|| format!("{k} 里有非字符串项"))
                    })
                    .collect(),
                Some(_) => Err(format!("{k} 必须是数组")),
            }
        };
        let p = Self {
            deny: pick("deny")?,
            sanitize_before_send: pick("sanitize_before_send")?,
            allow: pick("allow")?,
        };
        p.validate().map_err(|e| match e {
            PolicyError::Overlap { field } => format!("字段 {field} 同时落在两个桶里"),
        })?;
        Ok(p)
    }

    pub fn validate(&self) -> Result<(), PolicyError> {
        for f in &self.deny {
            if self.sanitize_before_send.contains(f) || self.allow.contains(f) {
                return Err(PolicyError::Overlap { field: f.clone() });
            }
        }
        for f in &self.sanitize_before_send {
            if self.allow.contains(f) {
                return Err(PolicyError::Overlap { field: f.clone() });
            }
        }
        Ok(())
    }
}

/// 一个待出机字段。`sanitized` 由调用方声明「我已经脱敏过了」——
/// 政策不替你判断脱敏质量，但**没有这个声明就不放行**。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub sanitized: bool,
}

impl Field {
    pub fn raw(name: &str) -> Self {
        Self { name: name.into(), sanitized: false }
    }

    pub fn sanitized(name: &str) -> Self {
        Self { name: name.into(), sanitized: true }
    }
}

/// 拦截原因。每种都要能说清「哪个字段、为什么」——出机事故不能只留一句「被拦了」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    /// 明确禁止出机（R-16 点名的那几类）
    Denied { field: String },
    /// 需要先脱敏
    NeedsSanitize { field: String },
    /// 不在白名单里。**默认拒绝，包括没见过的字段**
    NotListed { field: String },
}

impl Blocked {
    pub fn field(&self) -> &str {
        match self {
            Blocked::Denied { field }
            | Blocked::NeedsSanitize { field }
            | Blocked::NotListed { field } => field,
        }
    }

    pub fn reason(&self) -> &'static str {
        match self {
            Blocked::Denied { .. } => "禁止出机字段",
            Blocked::NeedsSanitize { .. } => "须先脱敏",
            Blocked::NotListed { .. } => "不在白名单",
        }
    }
}

/// 逐字段判定。**全过才返回 Ok**，任一被拦即整体拒绝——
/// 出机是原子的，不存在「先发一部分」。
///
/// 返回值保持入参顺序，出机内容可复现。
pub fn screen(policy: &Policy, fields: &[Field]) -> Result<Vec<String>, Blocked> {
    for f in fields {
        if policy.deny.contains(&f.name) {
            return Err(Blocked::Denied { field: f.name.clone() });
        }
        if policy.sanitize_before_send.contains(&f.name) {
            if !f.sanitized {
                return Err(Blocked::NeedsSanitize { field: f.name.clone() });
            }
            continue;
        }
        if policy.allow.contains(&f.name) {
            continue;
        }
        // 默认拒绝：白名单里没有的一律不出去
        return Err(Blocked::NotListed { field: f.name.clone() });
    }
    Ok(fields.iter().map(|f| f.name.clone()).collect())
}
