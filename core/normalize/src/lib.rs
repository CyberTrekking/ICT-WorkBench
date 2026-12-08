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

/// 剥掉频段词。规格 §7.2③ 写了三种可剥形态，**三种都要覆盖**：
/// `2.4GHz` / `5GHz`（可带空格写成 `5G Hz`）、`2.4G/5G 双频`、`5G频段`。
///
/// 只有在「G 后面接 Hz / 双频 / 频段」时才算频段——`5Gbps`、`1G 电口` 一律不动，
/// 否则会把真实速率一起删掉。删的时候连同前面的数字与并列表述（`2.4G/`）一起删。
fn strip_band_words(raw: &str) -> String {
    let mut cur = raw.to_string();
    loop {
        let lower = ascii_lower(&cur);
        let b = lower.as_bytes();
        let mut span: Option<(usize, usize)> = None;
        let mut i = 0usize;
        while i < b.len() {
            // 形态 A：连写 `ghz`
            if i + 3 <= b.len() && &b[i..i + 3] == b"ghz" {
                let start = extend_back_over_band(b, i);
                span = Some((start, i + 3));
                break;
            }
            // 形态 B：`g` + 可选空格 + `hz` / 双频 / 频段
            if b[i] == b'g' && i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.') {
                let mut k = i + 1;
                while k < b.len() && b[k] == b' ' {
                    k += 1;
                }
                let tail = &lower[k..];
                let len_tail = if tail.starts_with("hz") {
                    Some(2)
                } else if tail.starts_with("双频") {
                    Some("双频".len())
                } else if tail.starts_with("频段") {
                    Some("频段".len())
                } else {
                    None
                };
                if let Some(t) = len_tail {
                    let start = extend_back_over_band(b, i);
                    span = Some((start, k + t));
                    break;
                }
            }
            i += 1;
        }
        let Some((start, end)) = span else {
            return cur;
        };
        cur = format!("{}{}", &cur[..start], &cur[end..]);
    }
}

/// 从频段词里的 `g` / `ghz` 往回吃掉数字、点号与并列斜杠（`2.4G/5G` 要整段吃掉）。
fn extend_back_over_band(b: &[u8], from: usize) -> usize {
    let mut start = from;
    while start > 0 && (b[start - 1].is_ascii_digit() || b[start - 1] == b'.' || b[start - 1] == b'/')
    {
        start -= 1;
    }
    // `2.4G/5G`：走到 `/` 之后还要把前面的 `G` 与 `2.4` 一起吃掉
    while start > 0 && (b[start - 1] == b'g' || b[start - 1] == b'G') {
        start -= 1;
        while start > 0 && (b[start - 1].is_ascii_digit() || b[start - 1] == b'.') {
            start -= 1;
        }
    }
    start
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
/// 认两种写法：数字+单位（`1000Mbps` / `2.5G` / `10GBASE-T`），以及**中文档名**
/// （规格 §7.1 中文词条：`百兆` = 100M、`千兆` = 1G、`万兆` = 10G）。
/// 中文词条是实测逼出来的：官网写「3 x 千兆电口，2 x 万兆光口」，只认数字单位会把
/// 10G 上联漏成 2.5G（下批 `core/match` 据此判「有没有 10G 上行」会得出「没有」）。
pub fn speeds_gbps(raw: &str) -> Vec<f32> {
    let cleaned = strip_band_words(raw);
    let lower = ascii_lower(&cleaned);
    let mut hits: Vec<(usize, f32)> = Vec::new();

    // ① 中文档名
    for (word, gbps) in [("千兆", 1.0_f32), ("万兆", 10.0), ("百兆", 0.1)] {
        let mut from = 0usize;
        while let Some(rel) = lower[from..].find(word) {
            let pos = from + rel;
            hits.push((pos, gbps));
            from = pos + word.len();
        }
    }

    // ② 数字 + 单位
    let bytes = lower.as_bytes();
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
            hits.push((num_start, g));
        }
    }
    hits.sort_by_key(|(p, _)| *p);
    hits.into_iter().map(|(_, g)| g).collect()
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

/// 供电标准集合。**不是**一个能「随便取最大」的列表——组合写法里若出现 `bt` 但没写 Type，
/// 就只能知道「至少到 at，且还有一档更高的 bt 没定」，此时**不许**用 at 的 30W 代表整机能力。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PoeSet {
    pub standards: Vec<PoeStandard>,
    /// 出现过 `bt` 但没写 Type3/Type4。置真时 `max_pse_watts()` 返回 `None`（不猜）。
    pub bt_unknown: bool,
}

impl PoeSet {
    pub fn is_empty(&self) -> bool {
        self.standards.is_empty() && !self.bt_unknown
    }

    pub fn contains(&self, s: PoeStandard) -> bool {
        self.standards.contains(&s)
    }

    /// 整机可给的**确定**单口功率上限。`bt_unknown` 置真时返回 `None`：
    /// 返回 30W 会让下游把「bt 设备」判成「at 设备」，方向是漏配（能带的判成不能带）。
    pub fn max_pse_watts(&self) -> Option<f32> {
        if self.bt_unknown {
            return None;
        }
        self.standards
            .iter()
            .map(|x| x.pse_watts())
            .fold(None, |acc: Option<f32>, w| Some(acc.map_or(w, |a| a.max(w))))
    }
}

/// 从原文解析供电标准集合（规格 §7.3：组合写法先展开成集合再匹配）。
///
/// 认三种写法：完整 `802.3af` / `802.3at` / `802.3bt Type3`；斜杠组合 `802.3af/at/bt Type3`；
/// 以及 `PoE af` / `PoE at` 短写。`bt` 未写 Type → `bt_unknown = true`（**不是**静默丢掉）。
///
/// 极性（N-104-1）：紧邻前置的 `不支持` / `非` / `无` / `不含` 判定为否定，不计入集合。
/// 只认**紧邻**，不认「整句里有个无」——`无线` 里的 `无` 不得把后面的 `802.3af` 判成否定。
pub fn poe_standards(raw: &str) -> PoeSet {
    let lower = ascii_lower(raw).replace(' ', "");
    let bytes = lower.as_bytes();
    let mut out: Vec<PoeStandard> = Vec::new();
    let mut bt_unknown = false;
    let mut push = |s: PoeStandard| {
        if !out.contains(&s) {
            out.push(s);
        }
    };

    // bt 的 Type 是整串级属性（`802.3af/at/bt Type3` 末尾只有一个 Type）
    let bt_type3 = lower.contains("type3") || lower.contains("type-3") || lower.contains("typeⅲ");
    let bt_type4 = lower.contains("type4") || lower.contains("type-4") || lower.contains("typeⅳ");
    let mut saw_bt = false;

    // ① `802.3` 后面跟一串 `af/at/bt`
    let mut i = 0usize;
    while i + 5 <= bytes.len() {
        if &bytes[i..i + 5] == b"802.3" {
            let negated = negated_before(&lower, i);
            let mut j = i + 5;
            loop {
                // 只取紧邻两个字母：`802.3btType3` 去掉空格后是 `802.3bttype3`，
                // 按「连续字母」取会读成 `bttype3`，bt 就丢了。
                let tok_start = j;
                let mut k = j;
                while k < bytes.len() && bytes[k].is_ascii_alphabetic() && k - tok_start < 2 {
                    k += 1;
                }
                let tok = &lower[tok_start..k];
                let this_negated = negated || negated_before(&lower, tok_start);
                match tok {
                    "af" if !this_negated => push(PoeStandard::Af),
                    "at" if !this_negated => push(PoeStandard::At),
                    "bt" if !this_negated => saw_bt = true,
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
    for (needle, std) in [
        ("poeaf", Some(PoeStandard::Af)),
        ("poeat", Some(PoeStandard::At)),
        ("poebt", None),
    ] {
        let mut from = 0usize;
        while let Some(rel) = lower[from..].find(needle) {
            let pos = from + rel;
            // `802.3af` 已处理过，避免重复计数；`poeaf` 自身不会与 `802.3` 重叠
            if !negated_before(&lower, pos) {
                match std {
                    Some(x) => push(x),
                    None => saw_bt = true,
                }
            }
            from = pos + needle.len();
        }
    }

    // ③ 商业简称：`PoE+` = at（业界定义，非推断）；`PoE++` = bt 类但**Type 不明** → 不敢定档。
    // 依据：实测 dump 有 13 行含 `PoE++` 且无一写 Type；若只认 `802.3bt` 会把它们读成「无标准」，
    // 而它们实际是「至少到 bt，具体 60/90W 未写」。
    for (needle, std) in [("poe++", None), ("poe+", Some(PoeStandard::At))] {
        let mut from = 0usize;
        while let Some(rel) = lower[from..].find(needle) {
            let pos = from + rel;
            if !negated_before(&lower, pos) {
                match std {
                    Some(x) => push(x),
                    None => saw_bt = true,
                }
            }
            from = pos + needle.len();
        }
    }

    if saw_bt {
        if bt_type3 {
            push(PoeStandard::BtType3);
        } else if bt_type4 {
            push(PoeStandard::BtType4);
        } else {
            bt_unknown = true;
        }
    }
    out.sort_by(|a, b| a.pse_watts().total_cmp(&b.pse_watts()));
    PoeSet {
        standards: out,
        bt_unknown,
    }
}

/// `pos` 之前紧邻的否定词（`不支持` / `非` / `无` / `不含`）。只看紧邻，不看整句。
fn negated_before(compact_lower: &str, pos: usize) -> bool {
    let head = &compact_lower[..pos.min(compact_lower.len())];
    if head.ends_with("不支持") || head.ends_with("不含") {
        return true;
    }
    matches!(head.chars().last(), Some('非') | Some('无'))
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
        assert_eq!(port_speed_tier("10GBASE-T"), Some(SpeedTier::G10));
        assert_eq!(port_speed_tier("1000BASE-X"), Some(SpeedTier::G1));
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
    fn all_five_band_forms_are_stripped() {
        // C-104-1：§7.2③ 写了多种形态，五种都必须是 None（都只是频段，不是速率）
        for text in [
            "2.4GHz/5GHz 双频",
            "2.4G/5G 双频",
            "5G 双频",
            "5G频段",
            "5G Hz 双频",
        ] {
            assert_eq!(port_speed_tier(text), None, "频段词不得当速率：{text}");
        }
        // 而真实速率仍要留
        assert_eq!(port_speed_tier("5GHz 双频，1G 电口"), Some(SpeedTier::G1));
        assert_eq!(port_speed_tier("2.4GHz 与 2.5G 端口"), Some(SpeedTier::G2_5));
        assert_eq!(port_speed_tier("5Gbps 上行"), Some(SpeedTier::G5));
    }

    #[test]
    fn chinese_tier_words_are_recognized() {
        // C-104-2：官网真实写法「3 x 千兆电口，4 x 2.5G电口，2 x 万兆光口」→ 必须到 10G
        assert_eq!(
            port_speed_tier("3 x 千兆电口，4 x 2.5G电口，2 x 万兆光口"),
            Some(SpeedTier::G10)
        );
        assert_eq!(
            port_speed_tier("4 x 千兆电口，3 x 2.5G电口，2 x 万兆光口"),
            Some(SpeedTier::G10)
        );
        assert_eq!(port_speed_tier("24 个千兆电口"), Some(SpeedTier::G1));
        assert_eq!(port_speed_tier("8 个百兆电口"), Some(SpeedTier::M100));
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
        assert_eq!(af.standards, vec![PoeStandard::Af]);
        assert!(!af.bt_unknown);
        assert_eq!(PoeStandard::Af.pse_watts(), 15.4);
        assert_eq!(PoeStandard::Af.pd_watts(), 12.95);

        let at = poe_standards("802.3at");
        assert_eq!(at.standards, vec![PoeStandard::At]);
        assert_eq!(at.max_pse_watts(), Some(30.0));
        assert_eq!(PoeStandard::At.pd_watts(), 25.5);
    }

    #[test]
    fn poe_bt_with_type_is_definite() {
        assert_eq!(poe_standards("802.3bt Type3").standards, vec![PoeStandard::BtType3]);
        assert_eq!(poe_standards("802.3bt Type4").standards, vec![PoeStandard::BtType4]);
        assert_eq!(poe_standards("802.3bt Type3").max_pse_watts(), Some(60.0));
        assert_eq!(PoeStandard::BtType4.pse_watts(), 90.0);
    }

    #[test]
    fn poe_bt_without_type_is_never_silently_downgraded() {
        // C-104-4：单写 bt 无 Type → bt_unknown；**组合**写法也是 bt_unknown，不许只剩 af/at
        let single = poe_standards("802.3bt");
        assert!(single.bt_unknown);
        assert!(single.standards.is_empty());
        assert_eq!(single.max_pse_watts(), None, "bt 未定档时不得给出下界");

        let combo = poe_standards("802.3af/at/bt");
        assert!(combo.bt_unknown, "组合里 bt 无 Type 必须留信号");
        assert_eq!(combo.standards, vec![PoeStandard::Af, PoeStandard::At]);
        assert_eq!(combo.max_pse_watts(), None, "不得用 at 的 30W 冒充整机能力");

        let long = poe_standards("PoE/PoE+/PoE++（IEEE802.3af/at/bt）");
        assert!(long.bt_unknown);
        assert_eq!(long.max_pse_watts(), None);
    }

    #[test]
    fn poe_combination_expands_to_set() {
        let s = poe_standards("802.3af/at");
        assert_eq!(s.standards, vec![PoeStandard::Af, PoeStandard::At]);
        assert!(!s.bt_unknown);
        assert_eq!(s.max_pse_watts(), Some(30.0));

        let with_type = poe_standards("802.3af/at/bt Type3");
        assert_eq!(
            with_type.standards,
            vec![PoeStandard::Af, PoeStandard::At, PoeStandard::BtType3]
        );
        assert_eq!(with_type.max_pse_watts(), Some(60.0));

        assert_eq!(poe_standards("802.3at + 802.3at").standards, vec![PoeStandard::At]);
    }

    #[test]
    fn negation_is_not_counted_as_support() {
        // N-104-1：否定词不得读成「支持」（假通过比假失败危险）
        assert!(poe_standards("不支持 PoE at").standards.is_empty());
        assert_eq!(
            poe_standards("支持 802.3af，不支持 PoE at").standards,
            vec![PoeStandard::Af]
        );
        assert!(poe_standards("不支持802.3at").standards.is_empty());
        // 但「无线」里的「无」不得误伤后面的标准
        assert_eq!(
            poe_standards("支持 802.3af，无线接入").standards,
            vec![PoeStandard::Af]
        );
    }

    #[test]
    fn commercial_poe_shorthand() {
        // PoE+ 是 at 的业界写法；PoE++ 是 bt 类但 Type 不明 → 不敢定档
        let plus = poe_standards("PoE+ 供电");
        assert_eq!(plus.standards, vec![PoeStandard::At]);
        assert!(!plus.bt_unknown);

        let plusplus = poe_standards("支持 PoE++ 供电");
        assert!(plusplus.bt_unknown, "PoE++ 不得读成「无标准」或「at」");
        assert_eq!(plusplus.max_pse_watts(), None);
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
