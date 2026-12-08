//! 单位与口径归一（规格锚点 `plans/023` §七：六类原文规则 + 2.5G 四条边界 + 供电标准集合）。
//!
//! 这一层**只做「原文 → 数值/档位」**，不判业务：哪个槽位要哪个值、算不算满足，由
//! `core/match` 与 `core/consistency` 决定。放在 core 是因为同一件事只能有一份实现
//! （D-101 / R-01：UI 层不得出现归一化）。
//!
//! 三条硬约束（写死在代码里，防后来人「优化」掉）：
//! 1. `2.5G` 与 `25G` 必须分得开——`25G` 不得被 2.5G 吃尾巴（D-401 ⑦）。
//! 2. 归一化前先剥频段词（`2.4GHz` / `5GHz`），否则「5GHz 双频」会被当成 5G 端口速率。
//! 3. `2.5G ≠ 2.5GHz`：后者是频段，永不进速率档。
//!
//! 不认厂商前缀、不认品牌词：型号身份归 `core/fetch`，这里只处理单位。

/// 端口速率档位。用枚举而不是裸 `f32`，让档位比较不必依赖浮点相等。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SpeedTier {
    /// 100M
    M100,
    /// 1G（含 `10/100/1000BASE-T` 这类自适应写法，取上限档）
    G1,
    G2_5,
    G5,
    G10,
    /// 25G：**独立档**，不与 2.5G 合并
    G25,
    G40,
    G100,
}

impl SpeedTier {
    /// 档位名义速率（Gbps）。用 `f32` 只为表示 2.5，不用于判等。
    pub fn gbps(self) -> f32 {
        match self {
            SpeedTier::M100 => 0.1,
            SpeedTier::G1 => 1.0,
            SpeedTier::G2_5 => 2.5,
            SpeedTier::G5 => 5.0,
            SpeedTier::G10 => 10.0,
            SpeedTier::G25 => 25.0,
            SpeedTier::G40 => 40.0,
            SpeedTier::G100 => 100.0,
        }
    }
}

const ALL_TIERS: [SpeedTier; 8] = [
    SpeedTier::M100,
    SpeedTier::G1,
    SpeedTier::G2_5,
    SpeedTier::G5,
    SpeedTier::G10,
    SpeedTier::G25,
    SpeedTier::G40,
    SpeedTier::G100,
];

/// 数值 → 档位。落在两档之间（如 2G）返回 `None`：规格没有 2G 档，不硬塞。
pub fn tier_of(gbps: f32) -> Option<SpeedTier> {
    const EPS: f32 = 0.001;
    ALL_TIERS
        .iter()
        .copied()
        .find(|t| (gbps - t.gbps()).abs() < EPS)
}

/// 只把 ASCII 转小写，**保持字节下标不变**（后面按字节切片删频段词，不能改长度）。
fn ascii_lower(s: &str) -> String {
    s.chars().map(|c| c.to_ascii_lowercase()).collect()
}

/// 剥掉频段词：`2.4GHz` / `5GHz` / `5G Hz` 整段删掉（含其前数字与单位）。
///
/// 只删写死为 `GHz` 的——官网参数里的无线频段只这么写；删宽了会把真实速率（`5Gbps`）也删掉。
fn strip_band_words(raw: &str) -> String {
    let mut cur = raw.to_string();
    loop {
        let lower = ascii_lower(&cur);
        let bytes = lower.as_bytes();
        let mut found: Option<(usize, usize)> = None;
        let mut i = 0usize;
        while i + 3 <= bytes.len() {
            if &bytes[i..i + 3] == b"ghz" {
                let mut start = i;
                while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
                    start -= 1;
                }
                let mut end = i + 3;
                while end < bytes.len() && bytes[end] == b' ' {
                    end += 1;
                }
                found = Some((start, end));
                break;
            }
            i += 1;
        }
        let Some((start, end)) = found else {
            return cur;
        };
        // 数字与 `ghz` 都是 ASCII，start/end 必然落在字符边界上。
        cur = format!("{}{}", &cur[..start], &cur[end..]);
    }
}

/// 单元单位解析：返回「以 Gbps 计的数值」。`base-t` / `base-x` 一律按 Mbps 理解。
fn unit_to_gbps(num: f32, unit: &str) -> Option<f32> {
    if unit.starts_with("gbps") || unit.starts_with("gb/s") {
        return Some(num);
    }
    if unit.starts_with("mbps") || unit.starts_with("mb/s") {
        return Some(num / 1000.0);
    }
    if unit.starts_with("base") {
        // 1000BASE-T / 1000BASE-X：BASE 前面的数是 Mbps
        return Some(num / 1000.0);
    }
    if unit.starts_with('g') && !unit.starts_with("gh") {
        return Some(num);
    }
    if unit.starts_with('m') && !unit.starts_with("mh") {
        return Some(num / 1000.0);
    }
    None
}

/// 抽出一段原文里所有速率（Gbps，按出现顺序）。频段词先剥掉。
///
/// `10/100/1000BASE-T` 会抽出 `0.01 / 0.1 / 1` 三个数，调用方取**最大值**作为端口档。
pub fn speeds_gbps(raw: &str) -> Vec<f32> {
    let cleaned = strip_band_words(raw);
    let lower = ascii_lower(&cleaned);
    let bytes = lower.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let num_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            if bytes[i] == b'.' && !(i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit()) {
                break;
            }
            i += 1;
        }
        let Ok(num) = lower[num_start..i].parse::<f32>() else {
            continue;
        };
        let unit_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'/' || bytes[i] == b'-')
        {
            i += 1;
        }
        if let Some(g) = unit_to_gbps(num, &lower[unit_start..i]) {
            out.push(g);
        }
    }
    out
}

/// 端口速率档：取一段原文里**最大**的速率档。一个都抽不到返回 `None`——不猜成 1G。
pub fn port_speed_tier(raw: &str) -> Option<SpeedTier> {
    speeds_gbps(raw).into_iter().filter_map(tier_of).max()
}

/// 供电标准。`bt` 必须带 Type，否则无法定功率（规格 §7.1 把 bt 拆 Type3 / Type4 两档）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoeStandard {
    /// 802.3af
    Af,
    /// 802.3at
    At,
    /// 802.3bt Type3
    BtType3,
    /// 802.3bt Type4
    BtType4,
}

impl PoeStandard {
    /// 供电端（PSE）单口功率上限。
    pub fn pse_watts(self) -> f32 {
        match self {
            PoeStandard::Af => 15.4,
            PoeStandard::At => 30.0,
            PoeStandard::BtType3 => 60.0,
            PoeStandard::BtType4 => 90.0,
        }
    }

    /// 受电端（PD）可用功率——与 PSE 侧不是同一个数，别混用。
    pub fn pd_watts(self) -> f32 {
        match self {
            PoeStandard::Af => 12.95,
            PoeStandard::At => 25.5,
            PoeStandard::BtType3 => 50.0,
            PoeStandard::BtType4 => 70.0,
        }
    }
}

/// 从原文解析供电标准集合（规格 §7.3：组合写法先展开成集合再匹配）。
///
/// 认三种写法：完整 `802.3af` / `802.3at` / `802.3bt Type3`；斜杠组合 `802.3af/at/bt Type3`；
/// 以及 `PoE af` / `PoE at` 这类短写。`bt` 未写 Type → **不定档**（空集里没有 bt），交给保守路径。
/// 输出按功率升序、去重。
pub fn poe_standards(raw: &str) -> Vec<PoeStandard> {
    let lower = ascii_lower(raw).replace(' ', "");
    let bytes = lower.as_bytes();
    let mut out: Vec<PoeStandard> = Vec::new();
    let mut push = |s: PoeStandard| {
        if !out.contains(&s) {
            out.push(s);
        }
    };

    // bt 的 Type 是整串级属性（`802.3af/at/bt Type3` 只有末尾一个 Type）
    let bt_type3 = lower.contains("type3") || lower.contains("type-3") || lower.contains("typeⅲ");
    let bt_type4 = lower.contains("type4") || lower.contains("type-4") || lower.contains("typeⅳ");
    let mut saw_bt = false;

    // ① 完整或斜杠组合：`802.3` 后面跟一串 `af/at/bt`
    let mut i = 0usize;
    while i + 5 <= bytes.len() {
        if &bytes[i..i + 5] == b"802.3" {
            // 只取紧邻的**两个字母**作为标准代号：`802.3btType3` 去掉空格后是
            // `802.3bttype3`，若按「连续字母」取会读成 `bttype3`，bt 就丢了。
            let mut j = i + 5;
            loop {
                let tok_start = j;
                let mut k = j;
                while k < bytes.len() && bytes[k].is_ascii_alphabetic() && k - tok_start < 2 {
                    k += 1;
                }
                match &lower[tok_start..k] {
                    "af" => push(PoeStandard::Af),
                    "at" => push(PoeStandard::At),
                    "bt" => saw_bt = true,
                    _ => {}
                }
                j = k;
                if j < bytes.len() && bytes[j] == b'/' {
                    j += 1;
                    continue;
                }
                break;
            }
            i = j.max(i + 5);
        } else {
            i += 1;
        }
    }

    // ② 短写：`poeaf` / `poeat` / `poebt`（没有 `802.3` 前缀的场合）
    if lower.contains("poeaf") {
        push(PoeStandard::Af);
    }
    if lower.contains("poeat") {
        push(PoeStandard::At);
    }
    if lower.contains("poebt") {
        saw_bt = true;
    }

    if saw_bt {
        if bt_type3 {
            push(PoeStandard::BtType3);
        }
        if bt_type4 {
            push(PoeStandard::BtType4);
        }
    }
    out.sort_by(|a, b| a.pse_watts().total_cmp(&b.pse_watts()));
    out
}

/// 解析功率（瓦）：`370W` / `370 W` / `370瓦` / `90.5W` / `整机 370W（PoE 预算）`。
/// 只认 `W` / `瓦`，不认 `V` 等其它单位（避免把 `220V` 当功率）。
pub fn watts(raw: &str) -> Option<f32> {
    let lower = ascii_lower(raw);
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            if bytes[i] == b'.' && !(i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit()) {
                break;
            }
            i += 1;
        }
        let Ok(num) = lower[start..i].parse::<f32>() else {
            i = start + 1;
            continue;
        };
        let mut j = i;
        while j < bytes.len() && bytes[j] == b' ' {
            j += 1;
        }
        if let Some(rest) = lower.get(j..) {
            if rest.starts_with('w') {
                // `w` 后面紧跟字母 → 是 `wan` 之类，不是功率
                let after = rest[1..].chars().next();
                if !matches!(after, Some(c) if c.is_ascii_alphabetic()) {
                    return Some(num);
                }
            } else if rest.starts_with('瓦') {
                return Some(num);
            }
        }
        i = start + 1;
    }
    None
}

/// 整机 PoE 预算（瓦）。与单口功率**分列**：本函数只做数值解析，落哪个槽位由调用方决定。
pub fn poe_budget_watts(raw: &str) -> Option<f32> {
    watts(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 夹具只用单位与端口描述，不含任何真实型号/品牌（N-90-1）。

    #[test]
    fn mbps_and_gbps_unify() {
        assert_eq!(speeds_gbps("1000Mbps"), vec![1.0]);
        assert_eq!(speeds_gbps("2500Mbps"), vec![2.5]);
        assert_eq!(speeds_gbps("10Gbps"), vec![10.0]);
        assert_eq!(port_speed_tier("1000Mbps 电口"), Some(SpeedTier::G1));
    }

    #[test]
    fn adaptive_speed_takes_max_tier() {
        assert_eq!(port_speed_tier("10/100/1000BASE-T"), Some(SpeedTier::G1));
        assert_eq!(port_speed_tier("100/1000BASE-T"), Some(SpeedTier::G1));
        assert_eq!(port_speed_tier("100BASE-TX"), Some(SpeedTier::M100));
    }

    #[test]
    fn two_point_five_g_and_25g_do_not_collide() {
        // 规格 §7.2 第 1、2 条
        assert_eq!(port_speed_tier("2.5G 光口"), Some(SpeedTier::G2_5));
        assert_eq!(port_speed_tier("2500M 光口"), Some(SpeedTier::G2_5));
        assert_eq!(port_speed_tier("25G 光口"), Some(SpeedTier::G25));
        assert_eq!(port_speed_tier("100G 上行"), Some(SpeedTier::G100));
        assert_ne!(
            port_speed_tier("2.5G"),
            port_speed_tier("25G"),
            "2.5G 与 25G 必须是两档"
        );
    }

    #[test]
    fn band_words_are_stripped_before_speed() {
        // 规格 §7.2 第 3、4 条
        assert_eq!(port_speed_tier("2.4GHz/5GHz 双频"), None);
        assert_eq!(port_speed_tier("支持 5GHz 频段"), None);
        assert_eq!(port_speed_tier("5GHz 双频，1G 电口"), Some(SpeedTier::G1));
        assert_eq!(port_speed_tier("2.4GHz 与 2.5G 端口"), Some(SpeedTier::G2_5));
    }

    #[test]
    fn unknown_text_does_not_guess_a_tier() {
        assert_eq!(port_speed_tier("未标注"), None);
        assert_eq!(port_speed_tier(""), None);
        assert_eq!(port_speed_tier("220V 输入"), None);
    }

    #[test]
    fn poe_af_at_watt_pairs() {
        let af = poe_standards("802.3af");
        assert_eq!(af, vec![PoeStandard::Af]);
        assert_eq!(af[0].pse_watts(), 15.4);
        assert_eq!(af[0].pd_watts(), 12.95);

        let at = poe_standards("802.3at");
        assert_eq!(at, vec![PoeStandard::At]);
        assert_eq!(at[0].pse_watts(), 30.0);
        assert_eq!(at[0].pd_watts(), 25.5);
    }

    #[test]
    fn poe_bt_requires_type() {
        assert!(poe_standards("802.3bt").is_empty(), "bt 未写 Type 不得定档");
        assert_eq!(poe_standards("802.3bt Type3"), vec![PoeStandard::BtType3]);
        assert_eq!(poe_standards("802.3bt Type4"), vec![PoeStandard::BtType4]);
        assert_eq!(PoeStandard::BtType3.pse_watts(), 60.0);
        assert_eq!(PoeStandard::BtType4.pse_watts(), 90.0);
    }

    #[test]
    fn poe_combination_expands_to_set() {
        let s = poe_standards("802.3af/at/bt Type3");
        assert_eq!(
            s,
            vec![PoeStandard::Af, PoeStandard::At, PoeStandard::BtType3]
        );
        assert_eq!(poe_standards("802.3at + 802.3at"), vec![PoeStandard::At]);
    }

    #[test]
    fn watts_parses_w_and_chinese_unit() {
        assert_eq!(watts("370W"), Some(370.0));
        assert_eq!(watts("370 W"), Some(370.0));
        assert_eq!(watts("370瓦"), Some(370.0));
        assert_eq!(watts("90.5W"), Some(90.5));
        assert_eq!(watts("整机 370W（PoE 预算）"), Some(370.0));
        assert_eq!(poe_budget_watts("370W"), Some(370.0));
    }

    #[test]
    fn watts_rejects_non_power_units() {
        assert_eq!(watts("220V"), None);
        assert_eq!(watts("1WAN 口"), None, "WAN 不是功率");
        assert_eq!(watts("未标注"), None);
    }
}
