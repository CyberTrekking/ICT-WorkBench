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

pub mod rules;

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
    /// 枚举名 → 配置里的键名（D-421）。
    pub fn config_name(self) -> &'static str {
        match self {
            SpeedTier::M100 => "M100",
            SpeedTier::G1 => "G1",
            SpeedTier::G2_5 => "G2_5",
            SpeedTier::G5 => "G5",
            SpeedTier::G10 => "G10",
            SpeedTier::G25 => "G25",
            SpeedTier::G40 => "G40",
            SpeedTier::G100 => "G100",
        }
    }

    /// 档位名义速率（Gbps）。数值的权威是 `rules.json`（D-421），这里只留兜底。
    /// 用 `f32` 只为表示 2.5，不用于判等。
    pub fn gbps(self) -> f32 {
        rules::rules()
            .speed(self.config_name())
            .map_or_else(|| self.gbps_fallback(), |x| x.gbps)
    }

    fn gbps_fallback(self) -> f32 {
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

    /// 配置在册的全部档位，按速率升序。`ALL_TIERS` 由它派生，避免两处各写一遍。
    pub fn all() -> Vec<SpeedTier> {
        let mut v = ALL_TIERS.to_vec();
        v.sort_by(|a, b| a.gbps_fallback().partial_cmp(&b.gbps_fallback()).unwrap_or(std::cmp::Ordering::Equal));
        v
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

/// 剥掉频段词。规格 §7.2③ 覆盖五种写法：`2.4GHz` / `5GHz`（可带空格 `5G Hz`）、
/// `2.4G/5G 双频`、`5G频段`，以及并列斜杠形态。
///
/// **只剥已知频段数字**（2.4 / 5 / 5.8 / 6）。这条边界是 N-105-1 逼出来的：
/// 「任何 `G` 后接 双频/频段 就连前面数字一起删」会把 `2.5G 双频`、`10G 频段` 这类真实速率
/// 误剥成「无结论」。所以 `2.5G` / `1G` / `10G` / `25G` 后面接频段词时**原样保留**。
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
                if let Some(sp) = band_span(&lower, i) {
                    span = Some((sp, i + 3));
                    break;
                }
            }
            // 形态 B：`g` + 可选空格 + `hz` / 双频 / 频段
            if b[i] == b'g' && i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.') {
                let mut k = i + 1;
                while k < b.len() && b[k] == b' ' {
                    k += 1;
                }
                let tail = &lower[k..];
                let t = if tail.starts_with("hz") {
                    Some(2)
                } else if tail.starts_with("双频") {
                    Some("双频".len())
                } else if tail.starts_with("频段") {
                    Some("频段".len())
                } else {
                    None
                };
                if let Some(t) = t {
                    if let Some(sp) = band_span(&lower, i) {
                        span = Some((sp, k + t));
                        break;
                    }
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

/// 已知频段数字。只这几个进频段白名单——其余数字后接「双频/频段」一律视为真实速率。
fn is_band_number(text: &str) -> bool {
    matches!(text.parse::<f32>(), Ok(v) if [2.4, 5.0, 5.8, 6.0].iter().any(|x| (*x - v).abs() < 0.001))
}

/// 给定频段词标记（`g` / `ghz` 的起点），返回要删除的起始下标；`None` 表示**不是频段词**，原样保留。
fn band_span(lower: &str, marker: usize) -> Option<usize> {
    let b = lower.as_bytes();
    // 紧邻数字必须本身是已知频段数字
    let mut num_start = marker;
    while num_start > 0 && (b[num_start - 1].is_ascii_digit() || b[num_start - 1] == b'.') {
        num_start -= 1;
    }
    let num_text = &lower[num_start..marker];
    if !is_band_number(num_text) {
        return None;
    }
    // 再往前看有没有并列表述（`2.4G/`）：整段都必须是已知频段数字才一起删
    let mut start = num_start;
    let mut extended = false;
    while start > 0 && b[start - 1] == b'/' {
        // `/` 前应是 `G` 结尾的数字段
        let mut j = start - 1; // 指向 `/`
        if j > 0 && (b[j - 1] == b'g' || b[j - 1] == b'G') {
            j -= 1;
        }
        let mut ok_start = j;
        while ok_start > 0 && (b[ok_start - 1].is_ascii_digit() || b[ok_start - 1] == b'.') {
            ok_start -= 1;
        }
        if ok_start == j || !is_band_number(&lower[ok_start..j.min(lower.len())]) {
            break;
        }
        start = ok_start;
        extended = true;
    }
    let _ = extended;
    Some(start)
}

/// 单元单位解析：返回「以 Gbps 计的数值」。`base-t` / `base-x` 一律按 Mbps 理解。
fn unit_to_gbps(num: f32, unit: &str) -> Option<f32> {
    // Tbps 原先没有分支：招标单上「交换容量 ≥ 1.2Tbps」会整条抽不出来，
    // 于是这个型号在这项上变成「没数据」，被当证据不足而不是不够。
    // 1 Tbps = 1000 Gbps。早先写的是 1024（把「T」当二进制前缀），
    // 于是「76.8Tbps」被算成 78643.2Gbps，而同一台机器的机箱页也按 1024 存，
    // 两个数会在第四位小数上错开（78643.2 vs 78643.203125）、把本来够的机箱判成不够。
    // 交换容量是厂商按十进制标的，统一用 1000。
    if unit.starts_with("tbps") || unit.starts_with("tb/s") {
        return Some(num * 1000.0);
    }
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
        // 数字与单位之间允许空格：「336 Gbps(bit/s)」这种写法占容量类字段的一半，
        // 不跳空格会把整个值当解析失败，于是这台机器在容量这项上「没数据」。
        let sp = i;
        while i < bytes.len() && bytes[i] == b' ' && i - sp < 2 {
            i += 1;
        }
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
    /// 枚举名 → 配置里的键名（D-421）。
    pub fn config_name(self) -> &'static str {
        match self {
            PoeStandard::Af => "af",
            PoeStandard::At => "at",
            PoeStandard::BtType3 => "bt_type3",
            PoeStandard::BtType4 => "bt_type4",
        }
    }

    /// 供电端（PSE）单口功率上限。数值权威是 `rules.json`（D-421）。
    pub fn pse_watts(self) -> f32 {
        rules::rules()
            .poe(self.config_name())
            .map_or_else(|| self.pse_watts_fallback(), |x| x.pse_watts)
    }

    /// 受电端（PD）可用功率——与 PSE 侧不是同一个数，别混用。
    pub fn pd_watts(self) -> f32 {
        rules::rules()
            .poe(self.config_name())
            .map_or_else(|| self.pd_watts_fallback(), |x| x.pd_watts)
    }

    fn pse_watts_fallback(self) -> f32 {
        match self {
            PoeStandard::Af => 15.4,
            PoeStandard::At => 30.0,
            PoeStandard::BtType3 => 60.0,
            PoeStandard::BtType4 => 90.0,
        }
    }

    fn pd_watts_fallback(self) -> f32 {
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

    /// **可证明的下界**：集合里已知标准的最大值（`bt_unknown` 时也返回）。
    /// 用途（N-105-2）：PD 功率 ≤ 下界 → 直接可判「带得动」，不必进人工；
    /// PD 功率 > 下界且 `bt_unknown` → 才进人工。它**不是**上限，别拿它当上限用。
    pub fn lower_bound_pse_watts(&self) -> Option<f32> {
        self.standards
            .iter()
            .map(|x| x.pse_watts())
            .fold(None, |acc: Option<f32>, w| Some(acc.map_or(w, |a| a.max(w))))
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

    // bt 的 Type 是整串级属性（`802.3af/at/bt Type3` 末尾只有一个 Type），
    // 但**每一处出现都要过极性**（N-106-1：`802.3bt Type3，不支持 Type4` 曾被读成两档都支持，
    // 方向是假通过——70W 的 PD 会被判「带得动」）。
    // 合并口径：**否定优先**（N-107-4）。同一档只要有任一出现被否，该档就丢弃——
    // 否则「Type3，不支持 Type4，不支持 Type3」会因第一处肯定而给出 60W（高估方向）。
    let bt_type3 = present_and_unnegated(&lower, &["type3", "type-3", "typeⅲ"]);
    let bt_type4 = present_and_unnegated(&lower, &["type4", "type-4", "typeⅳ"]);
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
            // C-105-2：`poe++` 里也含 `poe+`，此时**不得**顺手塞一个 at 进来。
            // 规格只授权「PoE++ = bt 类、Type 不明」，没有授权它同时蕴含 at。
            let is_part_of_plusplus = needle == "poe+" && lower[pos + needle.len()..].starts_with('+');
            if !is_part_of_plusplus && !negated_before(&lower, pos) {
                match std {
                    Some(x) => push(x),
                    None => saw_bt = true,
                }
            }
            from = pos + needle.len();
        }
    }

    if saw_bt {
        // C-105-1（回归修正）：`Type3/Type4` 两种都写时**两档都要进集合**，
        // 上一版写成 `else if` 只留 Type3，把 90W 压成 60W（方向是漏配）。
        if bt_type3 {
            push(PoeStandard::BtType3);
        }
        if bt_type4 {
            push(PoeStandard::BtType4);
        }
        if !bt_type3 && !bt_type4 {
            bt_unknown = true;
        }
    }
    out.sort_by(|a, b| a.pse_watts().total_cmp(&b.pse_watts()));
    PoeSet {
        standards: out,
        bt_unknown,
    }
}

/// `pos` 之前是否被否定。判据分两层：
///
/// 1. **同分句**（C-108-4）：先看 `pos` 之前、最近一个 `，,；;。.` 之后的那一段里有没有
///    `不支持` / `不含`。这条管并列枚举——`不支持 Type3 和 Type4` 里的 `Type4`
///    与否定词之间隔了「Type3 和」，紧邻窗口看不见它，会给出 90W（高估）。
/// 2. **紧邻**（N-106-2）：剥掉紧邻修饰词（`标准` / `规范` / `的` / `任何`）后，
///    看是否以 `不支持` / `不含` 结尾，或末字是 `非` / `无`。
///
/// 为什么 `非`/`无` 不做分句级：`无线` 里也有「无」，分句级会把 `2.4G 无线，支持PoE+`
/// 整句误判成否定。
fn negated_before(compact_lower: &str, pos: usize) -> bool {
    let upto = pos.min(compact_lower.len());
    let head_all = &compact_lower[..upto];
    // 注意用 char_indices 按字符推进：中文标点占 3 字节，`i + 1` 会切在字符中间 panic
    let clause_start = head_all
        .char_indices()
        .rev()
        .find(|(_, c)| matches!(c, '，' | ',' | '；' | ';' | '。' | '.' | '\n'))
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let clause = &head_all[clause_start..];
    if clause.contains("不支持") || clause.contains("不含") {
        return true;
    }

    let mut head = head_all;
    loop {
        let mut trimmed = head;
        for suf in ["标准", "规范", "的", "任何"] {
            if let Some(stripped) = head.strip_suffix(suf) {
                trimmed = stripped;
                break;
            }
        }
        if trimmed.len() == head.len() {
            break;
        }
        head = trimmed;
    }
    if head.ends_with("不支持") || head.ends_with("不含") {
        return true;
    }
    matches!(head.chars().last(), Some('非') | Some('无'))
}

/// 该档**出现过、且每一处出现都没有被否定**（用于 Type3 / Type4 这种整串级属性）。
///
/// 半路上换成「任一出现未被否定就算支持」是错的：`Type3，不支持 Type4，不支持 Type3`
/// 会被读成支持 Type3（60W），方向是高估。整串级属性按「否定优先」合并（N-107-4）。
fn present_and_unnegated(compact_lower: &str, needles: &[&str]) -> bool {
    let mut seen = false;
    for needle in needles {
        let mut from = 0usize;
        while let Some(rel) = compact_lower[from..].find(needle) {
            let pos = from + rel;
            seen = true;
            if negated_before(compact_lower, pos) {
                return false;
            }
            from = pos + needle.len();
        }
    }
    seen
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
        // 交换容量常写 Tbps：1.2Tbps = 1200G（十进制，厂商口径）
        assert_eq!(speeds_gbps("1.2Tbps"), vec![1200.0]);
        // 76.8Tbps 必须和机箱页的 76.8Tbps 算成同一个数，否则「够」会被判成「不够」
        assert_eq!(speeds_gbps("76.8Tbps"), vec![76800.0]);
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
    fn band_whitelist_keeps_real_speeds() {
        // N-105-1：只有 2.4 / 5 / 5.8 / 6 才是频段；2.5G、10G 后接频段词时是真实速率，不得剥
        for text in ["2.5G 双频", "2.5G双频", "10G 频段", "1G 频段", "25G 双频"] {
            assert!(
                port_speed_tier(text).is_some(),
                "真实速率不得被频段规则剥掉：{text}"
            );
        }
        assert_eq!(port_speed_tier("2.5G双频"), Some(SpeedTier::G2_5));
        assert_eq!(port_speed_tier("10G 频段"), Some(SpeedTier::G10));
        // 并列里混着真实速率时，只剥频段那一段，真实速率留下
        assert_eq!(port_speed_tier("1G/2.4GHz 双频"), Some(SpeedTier::G1));
        // 纯频段仍是 None
        assert_eq!(port_speed_tier("2.4GHz/5GHz 双频"), None);
        assert_eq!(port_speed_tier("5.8GHz 频段"), None);
    }

    #[test]
    fn bt_type3_and_type4_together_keep_the_higher_tier() {
        // C-105-1（回归）：两种都写时必须两档都在，max 取 90W，不得被压成 60W
        let both = poe_standards("802.3bt Type3/Type4");
        assert_eq!(
            both.standards,
            vec![PoeStandard::BtType3, PoeStandard::BtType4]
        );
        assert_eq!(both.max_pse_watts(), Some(90.0));

        let rev = poe_standards("802.3bt Type4/Type3");
        assert_eq!(rev.max_pse_watts(), Some(90.0));

        let both_cn = poe_standards("802.3bt Type3 与 Type4");
        assert_eq!(both_cn.max_pse_watts(), Some(90.0));
    }

    #[test]
    fn poe_plusplus_does_not_imply_at() {
        // C-105-2：PoE++ 只代表「bt 类、Type 不明」，不得顺手塞 at
        let pp = poe_standards("支持 PoE++ 供电");
        assert!(pp.standards.is_empty(), "PoE++ 不得读成 at：{:?}", pp.standards);
        assert!(pp.bt_unknown);
        assert_eq!(pp.max_pse_watts(), None);

        // 「非标准PoE+」是复合否定词，不得读成 at
        assert!(poe_standards("非标准PoE+ 供电").standards.is_empty());
    }

    #[test]
    fn type_polarity_is_judged_per_occurrence() {
        // N-106-1：支持 Type3、不支持 Type4 → 只能给 60W（70W 的 PD 不得被判带得动）
        assert_eq!(
            poe_standards("802.3bt Type3，不支持 Type4").max_pse_watts(),
            Some(60.0)
        );
        assert_eq!(
            poe_standards("802.3bt Type4，不支持 Type3").max_pse_watts(),
            Some(90.0)
        );
        let none = poe_standards("802.3bt 不支持 Type3，不支持 Type4");
        assert!(none.bt_unknown);
        assert_eq!(none.max_pse_watts(), None);
    }

    #[test]
    fn negation_covers_parallel_enumeration() {
        // C-108-4：否定词与第二个档之间隔了并列连接词，仍须判否定（否则 90W 高估）
        for text in [
            "802.3bt 不支持 Type3 和 Type4",
            "802.3bt 不支持Type3、Type4",
            "802.3bt 不支持 Type3 与 Type4",
        ] {
            let set = poe_standards(text);
            assert_eq!(set.max_pse_watts(), None, "并列枚举必须一并否定：{text}");
            assert!(set.bt_unknown);
        }
        // 分句边界要挡住：前一句的否定不得管到后一句
        assert_eq!(
            poe_standards("802.3bt 不支持 Type3，支持 Type4").max_pse_watts(),
            Some(90.0),
            "分句边界必须挡住：前一句的否定不得管到后一句"
        );
        // `无线` 里的「无」不得被当否定
        assert_eq!(
            poe_standards("2.4G 无线，支持PoE+").standards,
            vec![PoeStandard::At]
        );
    }

    #[test]
    fn negation_wins_over_affirmation_within_the_same_tier() {
        // N-107-4：同一档既有肯定又有否定 → 该档丢弃（高估方向必须堵死）
        assert_eq!(
            poe_standards("802.3bt Type3，不支持 Type4，不支持 Type3").max_pse_watts(),
            None
        );
        assert!(poe_standards("802.3bt Type3，不支持 Type4，不支持 Type3").bt_unknown);
    }

    #[test]
    fn compound_negation_with_modifier_is_recognized() {
        // N-106-2：否定词后面缀修饰语（标准/规范）也要判否定
        assert!(poe_standards("不支持标准PoE+ 供电").standards.is_empty());
        assert!(poe_standards("非规范 PoE+ 供电").standards.is_empty());
        assert_eq!(poe_standards("支持标准PoE+ 供电").standards, vec![PoeStandard::At]);
    }

    #[test]
    fn bt_unknown_still_reports_a_lower_bound() {
        // N-105-2：下界（at = 30W）是可证明的，别因「上限不确定」把能带的 PD 也推进人工
        let s = poe_standards("802.3af/at/bt");
        assert_eq!(s.max_pse_watts(), None, "上限不得猜");
        assert_eq!(s.lower_bound_pse_watts(), Some(30.0), "下界可给");
        // 一个 25W 的 PD 在下界之内 → 可直接判带得动
        assert!(25.0 <= s.lower_bound_pse_watts().unwrap());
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
