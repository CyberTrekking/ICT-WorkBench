//! 说人话的需求 → 结构化需求（原型「需求接入统一输入框」/ D-447）。
//!
//! 这个模块只做一件事：从一段中文里**摘出确定说过的**事，并留下原文片段作证据。
//! 它不做的事更要说清楚：
//! - 不猜设备型号（型号由引擎在合规集合里选，不是文本解析的活）
//! - 不把"没提到"当"不需要"（没说无线 ≠ 不要无线，进 `unsure` 让人补）
//! - 不填它没把握的数字（宁可少一层，也不要配出一个客户没要的方案）
//!
//! 所以输出里每条抽取都带 `evidence`（原文片段）和 `how`（原文直说 / 按常识推的）。
//! 用户核对时看的是这个，不是看一个漂亮的 JSON。

use serde_json::{json, Value};

/// 一条抽取结果。`how` 只有两个值：`stated`（原文直说）/ `derived`（按常识推）。
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub slot: String,
    pub value: String,
    pub evidence: String,
    pub how: &'static str,
}

/// 这一段是不是在说 AP（round 452，收 review 450 P2-450-1 / 451 P2-451-2）。
///
/// 两条文本入口（`bom_layers` 按层清单 / `to_demand` 自由文本）原来各写一份判据，
/// 于是同一句「无线控制器，AP 要 4 个千兆光口」在一条路上是 ap、另一条路上是 switch——
/// 客户看到「配不出」还是「29 个可选」取决于写没写台数。这里只留一份。
///
/// 三条硬约束：
/// ① **`AP` 两侧不能是 ASCII 字母**：`CAPWAP` / `MAP` 里的 AP 不算点名 AP
///    （实测「支持 CAPWAP 集中管理的接入层 8个千兆电口」被误判成 ap，客户拿到「可选 0」，
///    按 switch 口径是「可选 81」）；
/// ② 控制器 / 管理平台 / 授权 / License 一律不算 AP（D-495：一段里有「AP」二字就把整台控制器
///    当 30 台 AP 配出去）；
/// ③ 段里出现「交换机」也不算——`AP 要 4 个光口，交换机 24 个电口` 这种逗号并段的句子，
///    那几个口是交换机的。
/// `AP` 这两个字母单独出现才算——`CAPWAP` / `MAP` 里的 AP 不是无线接入点。
///
/// round 455（review 452 自问点 2）：这判据原来有两份（`nlq.rs` 一份、`ask.rs` 一份），
/// 「判类只有一处」这话就又不成立了。现在只有这一份：`looks_like_ap` 与 `ask.rs`
/// 的「要供电的设备」回答都调它。**别再复制这段逻辑。**
/// round 631（T28 r37 观察项）：小写 `olt` 也是同一类设备，按字母边界大小写无关判。
fn olt_word(s: &str) -> bool {
    let up = s.to_uppercase();
    up.match_indices("OLT").any(|(i, _)| {
        let prev = up[..i].chars().next_back();
        let next = up[i + 3..].chars().next();
        let ascii = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphabetic());
        !ascii(prev) && !ascii(next)
    })
}

/// round 634 返工（T28 r42 BLOCK）：ONU 与 OLT 同样按字母边界、大小写无关判。
fn onu_word(s: &str) -> bool {
    let up = s.to_uppercase();
    up.match_indices("ONU").any(|(i, _)| {
        let prev = up[..i].chars().next_back();
        let next = up[i + 3..].chars().next();
        let ascii = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphabetic());
        !ascii(prev) && !ascii(next)
    })
}

/// round 637 返工（T28 r46 BLOCK）：GPON / EPON 同样按字母边界判——`agpon` / `bgpon` 不是 PON 制式，
/// 不能被当成光单元；真实制式前缀（`xgpon` / `10GEPON` / `ngpon` / `10GPON` / `2.5GPON`）仍放行。
/// 注意：GPON 自身以 G 开头，`10GPON` 的紧邻前缀是纯数字 `10`、`2.5GPON` 是 `5`，不是 `10G`——
/// 纯数字前缀与以 G 结尾的制式前缀都要认；大小写转换只用 `to_ascii_uppercase`（`ß` 不会被展开成 `SS`）。
fn pon_word(s: &str) -> bool {
    let up = s.to_ascii_uppercase();
    ["GPON", "EPON"].iter().any(|k| {
        up.match_indices(k).any(|(i, _)| {
            let head = &up[..i];
            let start = head
                .char_indices()
                .rev()
                .take_while(|&(_, c)| c.is_ascii_alphanumeric())
                .last()
                .map(|(j, _)| j)
                .unwrap_or(head.len());
            let run = &head[start..];
            run.is_empty()
                || run.chars().all(|c| c.is_ascii_digit())
                || matches!(
                    run,
                    "X" | "G" | "N" | "XG" | "XGS" | "NG" | "10G" | "25G" | "50G" | "100G" | "5G" | "2G" | "1G"
                )
        })
    }) || {
        // round 638（T28 r47 观察项）：连字符 / 空格拆开的 PON 制式写法——`XG-PON` / `XGS-PON` /
        // `NG-PON2` / `10G-PON` / `10G PON` / `2.5G PON` 原来一个都不命中，会被配成交换机；
        // 只认「制式前缀 + 分隔符 + PON」，裸 `PON` 不认（既有口径不动）。
        let mut off = 0usize;
        let mut hit = false;
        while let Some(pos) = up[off..].find("PON") {
            let i = off + pos;
            // round 639（T28 r48 观察项）：PON 后的 ASCII 字母数字后缀只允许纯数字（`NG-PON2` 可以，
            // `NG-PON2X` 不算）；全角空格 / 制表符 / 换行与 `-`、`_` 一样当分隔符。
            let tail = up[i + 3..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>();
            let next_ok = tail.chars().all(|c| c.is_ascii_digit());
            let head = &up[..i];
            let trimmed = head.trim_end_matches(|c: char| c == '-' || c == '_' || c.is_whitespace());
            let dashed = trimmed.len() < head.len();
            let start = trimmed
                .char_indices()
                .rev()
                .take_while(|&(_, c)| c.is_ascii_alphanumeric())
                .last()
                .map(|(j, _)| j)
                .unwrap_or(trimmed.len());
            let run = &trimmed[start..];
            if dashed
                && next_ok
                && matches!(
                    run,
                    "XG" | "XGS" | "NG" | "10G" | "25G" | "50G" | "100G" | "2.5G" | "2G" | "1G" | "5G"
                )
            {
                hit = true;
                break;
            }
            off = i + 3;
        }
        hit
    }
}

/// round 640 返工 4（T28 r53 BLOCK）：防火墙 / 路由器 / 网关的品类词只在「主导这台设备的小句」里认。
/// ① 按标点切成小句（含冒号、括号），空白小句不消耗「首句」资格；首个带设备的实质小句定类；
/// ② 否定识别作用域：设备词之前出现否定词（中间可隔「配/用/装/一台/任何/额外的/新增」等修饰）
///    或设备词之后紧跟否定（`网关不用`、`防火墙另购`、`防火墙不采购`）→ 该出现作废；
///    `不含光模块的防火墙` 中间隔着名词「光模块」不算否定设备；
/// ③ `性能/规格/参数/功能/吞吐/授权` 这类规格旁述只过滤「非主设备」：非首小句、或同小句前面
///    已有别的设备（`交换机 4个电口 防火墙吞吐量4Gbps`）；首句主设备 `防火墙 性能4Gbps 4个电口` 照认。
fn device_clause_class(s: &str) -> Option<&'static str> {
    const NEG_TRIGGER: [&str; 90] = [
        "不能", "不得", "不可", "不准", "不可以", "不可以配", "不允许", "不允许配", "勿", "禁止", "禁止配", "禁止使用", "避免", "杜绝", "不接受", "不需要", "不需要配", "不要", "不要配", "不用", "不用配", "不配", "不装", "不安装", "不选", "不采用", "不使用", "不启用", "不想要", "不想", "不含", "不包含", "不包括", "不需", "不需配", "不打算", "不建议", "不计划", "不考虑", "不考虑配", "不买", "不采购", "不部署", "不新增", "不经过", "无需", "无须", "无须配", "没有", "没必要", "无", "未配", "未", "别配", "别用", "别买", "别选", "别装", "别采购", "排除", "去掉", "去除", "剔除", "省掉", "绕过", "免", "拒绝", "取消", "不必", "不带", "不要求", "用不上", "不再", "不再需要", "不再采购", "不再使用", "暂不", "不批", "拒装", "严禁", "不许", "不愿", "放弃", "不情愿", "无法", "不予", "不提供", "不支持", "不选用", "不选配",
    ];
    const NEG_POST: [&str; 62] = [
        "另购", "另采", "不要", "不要配", "不用", "不用配", "不配", "不装", "不买", "不选", "不采购", "不部署", "不启用", "不使用", "不允许", "不可以", "不想要", "拒绝", "旁路", "旁挂", "后面", "前面", "之后", "之前", "不算", "除外", "免了", "不需要", "禁止", "排除", "去掉", "去除", "无需", "无须", "不需", "剔除", "省掉", "不再", "不再需要", "暂不", "暂不采购", "用不上", "没必要", "不再采购", "不再使用", "不要求", "不批", "免配", "免用", "免采购", "无法", "不能", "严禁", "不许", "放弃", "不提供", "不支持", "不予", "不必", "不情愿", "不可", "严格禁止",
    ];
    // 否定词与设备词之间允许的修饰/动词字（「不能配」「不要一台」「额外的」「新增」等）。
    const BRIDGE_CHARS: [char; 64] = [
        '一', '任', '何', '额', '外', '所', '有', '切', '部', '台', '个', '套', '配', '用', '装', '加', '使', '采', '选', '择', '买', '购', '需', '要', '带', '含', '括', '上', '再', '多', '另', '的', '安', '置', '署', '设', '量', '数', '添', '新', '增', '以', '允', '启', '许', '购', '法', '在', '放', '弃', '于', '机', '房', '里', '到', '进', '给', '其', '中', '供', '愿', '预', '不', '提',
    ];
    let bridge_tail = |tail: &str| -> bool {
        tail.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || BRIDGE_CHARS.contains(&c))
    };
    // round 640 返工 6（T28 r55 BLOCK）：否定作用域从逐字白名单改为「触发词 + 作用域判断」：
    // 触发词后如果是「修饰/数量/动作短语」→ 否定设备存在（`不需要单独配`、`不需要放在机柜里的`、
    // `严禁使用PoE的`、`无法安装4个电口的`）；如果只剩「属性名词」→ 只否定属性、不否定设备
    // （`不含PoE的防火墙`、`不需要PoE的防火墙`、`不需要带PoE的防火墙` 仍是防火墙）。
    const ACTION_WORDS: [&str; 38] = [
        "配", "装", "用", "采购", "购买", "买", "选", "择", "采用", "使", "放", "把", "将",
        "挂", "串联", "引入", "接入", "接", "支持", "提供", "增加", "增", "加", "添", "部署",
        "做", "当", "充当", "经过", "架设", "上架", "连接", "建设", "建", "搭", "实施",
        "纳入", "列入",
    ];
    const ATTR_WORDS: [&str; 14] = [
        "模块", "光口", "电口", "万兆", "千兆", "百兆", "无线", "功能", "授权", "冗余",
        "双机", "堆叠", "三层", "二层",
    ];
    const PROHIBIT: [&str; 15] = [
        "严禁", "禁止", "不许", "不准", "不得", "勿", "杜绝", "排除", "放弃", "拒绝",
        "不允许", "不接受", "不批", "禁止配", "不可以",
    ];
    // 动作型否定：宾语是光模块/模块时属于属性否定（`不采购光模块的防火墙` 仍是防火墙），
    // 宾语是整机（PoE/万兆防火墙）时才否定设备存在。
    const PROHIBIT_ACTION: [&str; 13] = [
        "不采购", "不购买", "不买", "不选", "不选用", "不采用", "不使用", "不部署",
        "不装", "不安装", "不新增", "不再采购", "不再使用",
    ];
    // 属性修饰短语（以「的」结尾）：先说「支持/做/挂墙/上架/选配/配置/安装」等，
    // 与存在性动作（采购/部署/使用/安装一台…）区分开。
    let attr_participle = |tail: &str| -> bool {
        let body = tail.trim().trim_end_matches('的');
        if body.is_empty() {
            return false;
        }
        body.starts_with("支持")
            || body.starts_with("做")
            || body.contains("挂墙")
            || body.contains("上架")
            || body.starts_with("选配")
            || body.ends_with("配置")
            || matches!(body, "安装" | "配置" | "支持" | "选配" | "挂墙" | "上架")
    };
    // 存在性动作（宾语是设备本身）：`不需要采购PoE的防火墙` 是否定买这台设备，不是否定 PoE 属性。
    const EXIST_ACTIONS: [&str; 24] = [
        "采购", "购买", "买", "部署", "使用", "配", "接", "挂", "放", "把", "将", "选",
        "选择", "选用", "采用", "引入", "接入", "连接", "安装", "装", "用", "串联",
        "旁挂", "旁路",
    ];
    // 组件属性短语：去掉空白、大小写无关，允许 `和/、/与/及` 并列（光模块/PoE）。
    let is_component_attr = |tail: &str| -> bool {
        let t = tail.trim_end();
        if !t.ends_with('的') {
            return false;
        }
        let raw = &t[..t.len() - '的'.len_utf8()];
        let compact: String = raw
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_lowercase()
            .replace("或者", "或")
            .replace("或是", "或")
            .replace("抑或", "或")
            .replace("亦或", "或")
            .replace("跟", "或")
            .replace("以及", "及");
        if compact.is_empty() {
            return false;
        }
        let mut any = false;
        for part in compact.split(|c: char| matches!(c, '和' | '或' | '、' | '与' | '及' | '/' | '+' | '，' | ',')) {
            if part.is_empty() {
                continue;
            }
            any = true;
            if !matches!(part, "光模块" | "poe") {
                return false;
            }
        }
        any
    };
    // 只认单个「光模块的」（用于 `不再 + 动作 + 光模块的`）。
    let is_module_only_attr = |tail: &str| -> bool {
        let t = tail.trim_end();
        if !t.ends_with('的') {
            return false;
        }
        let raw = &t[..t.len() - '的'.len_utf8()];
        raw.chars().filter(|c| !c.is_whitespace()).collect::<String>() == "光模块"
    };
    let filler_tail = |tail: &str| -> bool {
        tail.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || BRIDGE_CHARS.contains(&c))
    };
    let has_action = |tail: &str| -> bool { ACTION_WORDS.iter().any(|w| tail.contains(w)) };
    let looks_attr = |tail: &str| -> bool {
        if tail.chars().any(|c| c.is_ascii_alphanumeric())
            || ATTR_WORDS.iter().any(|w| tail.contains(w))
        {
            return true;
        }
        tail.trim_end().ends_with('的')
            && ["支持", "做", "挂墙", "上架", "选配", "配置", "安装"]
                .iter()
                .any(|w| tail.contains(w))
    };
    let neg_pre = |pre: &str| -> bool {
        let pre = pre.trim_end();
        if pre.is_empty() {
            return false;
        }
        let mut offs: Vec<usize> = pre.char_indices().map(|(i, _)| i).collect();
        offs.push(pre.len());
        for k in offs {
            let mut tail = &pre[k..];
            let mut head = pre[..k].trim_end();
            // 「不需」+「要…」合起来就是「不需要」，别把「要」当宾语造成 `不需` 短前缀误判。
            if head.ends_with("不需") && tail.starts_with('要') {
                let cut = k + '要'.len_utf8();
                head = pre[..cut].trim_end();
                tail = &pre[cut..];
            }
            // `不选` 后面紧跟 `配…` 时先跳过，让下一个切分点按 `不选配` 整体判断，
            // 避免短前缀 `不选` 把 `不选配PoE的防火墙` 当整机否定；`不选配防火墙` 仍由整体判存在否定。
            if head.ends_with("不选") && (tail.starts_with('配') || tail.starts_with('用')) {
                continue;
            }
            if head.is_empty() {
                continue;
            }
            // round 643 返工（T28 r66 B1）：取最长匹配的否定触发词，再判是不是「无线」里的「无」。
            // `无线路由器 2台` / `无线网关 2台` 的「无」不是否定词，否则会把这类整机句误杀成拒答。
            let neg_w = NEG_TRIGGER
                .iter()
                .filter(|w| head.ends_with(**w))
                .max_by_key(|w| w.len());
            let Some(neg_w) = neg_w else {
                continue;
            };
            if *neg_w == "无" && (head.ends_with("无线") || tail.starts_with('线')) {
                continue;
            }
            // `不选配` 直接跟组件词 + 的（`不选配光模块的防火墙`、`不选配PoE的防火墙`）才算属性否定；
            // 直接跟设备或带修饰的设备（`不选配防火墙`、`不选配带PoE的防火墙`）是存在否定。
            if head.ends_with("不选配") {
                if is_component_attr(tail) {
                    return false;
                }
                return true;
            }
            // `不再 + 动作 + 光模块的防火墙` 是属性否定（firewall）；`不再 + 动作 + PoE的` / 设备本身才是存在否定。
            if head.ends_with("不再") {
                const RE_ACTIONS: [&str; 22] = [
                    "采购", "购买", "选购", "选用", "采用", "选择", "引入", "接入", "配置", "选配",
                    "使用", "部署", "安装", "新增", "纳入", "列入", "选", "买", "用", "装", "配", "放",
                ];
                let verb = RE_ACTIONS
                    .iter()
                    .filter(|v| tail.starts_with(**v))
                    .max_by_key(|v| v.len())
                    .copied();
                if let Some(v) = verb {
                    let rest = &tail[v.len()..];
                    if is_module_only_attr(rest) {
                        return false;
                    }
                    // `不再选配PoE的防火墙` 与 `不选配PoE的` 同口径：只否定组件属性，设备仍是防火墙。
                    if v == "选配" && is_component_attr(rest) {
                        return false;
                    }
                    // `不再配置的/不再安装的防火墙` 是属性修饰，不是否定设备存在。
                    if matches!(v, "配置" | "安装") && rest.trim() == "的" {
                        return false;
                    }
                    return true;
                }
            }
            // 禁止类触发词语义是「这类设备不许出现」，属性词也照样否定设备存在。
            if PROHIBIT.iter().any(|w| head.ends_with(w)) {
                return true;
            }
            // 只有严格的「光模块的」组件属性尾才按属性放过；`模块化`、`双模块`、`业务模块`、`模块的` 都不算。
            let module_attr = tail.trim_end().ends_with('的')
                && tail.trim().trim_end_matches('的') == "光模块";
            if !module_attr && PROHIBIT_ACTION.iter().any(|w| head.ends_with(w)) {
                return true;
            }
            // 以「的」结尾：先分属性短语（支持PoE的/挂墙安装的/配置的）与存在性动作（采购PoE的/安装PoE的），
            // 属性短语才按属性否定放过，存在性动作否定设备存在。
            if tail.trim_end().ends_with('的') {
                if module_attr || attr_participle(tail) {
                    return false;
                }
                if EXIST_ACTIONS.iter().any(|w| tail.contains(w)) {
                    return true;
                }
                if !tail.chars().any(|c| c.is_ascii_digit()) && looks_attr(tail) {
                    return false;
                }
            }
            if filler_tail(tail) {
                return true;
            }
            if has_action(tail) {
                return true;
            }
            // round 643 返工（T28 r66 B1）：`不需要无线路由器 2台` 里 tail 只剩「无线」——
            // 这是整机名的一部分（无线路由器 / 无线网关），否定的是整机，不是「无线」属性。
            if tail.trim() == "无线" {
                return true;
            }
            if looks_attr(tail) {
                // 只否定属性（PoE / 光模块 / 万兆 …），不是否定设备本身。
                return false;
            }
            return true;
        }
        false
    };
    let desc_post = |post: &str| -> bool {
        let t = post.trim_start();
        t.starts_with("吞吐")
            || t.starts_with("性能")
            || t.starts_with("功能")
            || t.starts_with("规格")
            || t.starts_with("参数")
            || t.starts_with("授权")
    };
    let neg_post = |post: &str| -> bool {
        let t = post.trim_start();
        if t.starts_with("前面板") || t.starts_with("后面板") {
            return false;
        }
        if let Some(w) = NEG_POST.iter().find(|w| t.starts_with(**w)) {
            let raw_rest = &t[w.len()..];
            let had_space = raw_rest.starts_with(char::is_whitespace);
            let rest = raw_rest.trim_start();
            // 能力/接口描述（`防火墙不支持PoE`、`不提供光口`、`不能做NAT`、`不可少`、`不支持4个电口`）
            // 不是否定设备存在；带空格的 `不支持 4个电口` 仍按整机否定。
            let capability = rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                || (!had_space
                    && rest.starts_with(|c: char| c.is_ascii_digit())
                    && (rest.contains('口')
                        || ["万兆", "千兆", "百兆", "PoE", "poe", "GE", "SFP", "双",
                            "10G", "40G", "25G", "100G", "2.5G", "5G", "50G", "100M"]
                            .iter()
                            .any(|k| rest.contains(k))))
                || ["做", "支持", "少", "光口", "电口", "万兆", "千兆", "百兆", "三层",
                    "二层", "双机", "双电源", "双主控", "冗余", "模块", "功能", "授权",
                    "热备", "堆叠"]
                    .iter()
                    .any(|k| rest.starts_with(k));
            if capability {
                return false;
            }
            return true;
        }
        false
    };
    let mut first = true;
    for clause in s.split(['，', ',', '；', ';', '。', '：', ':', '（', '(', '）', ')']) {
        if clause.trim().is_empty() {
            continue;
        }
        let is_first = first;
        first = false;
        let mut hits: Vec<(&'static str, usize, usize)> = Vec::new();
        for (w, cls) in [
            ("防火墙", "firewall"),
            ("路由器", "gateway"),
            ("网关", "gateway"),
        ] {
            let mut from = 0;
            while let Some(i) = clause[from..].find(w) {
                let a = from + i;
                let b = a + w.len();
                let pre = &clause[..a];
                let post = &clause[b..];
                let mut post_ok = !neg_post(post);
                if post_ok && desc_post(post) {
                    // 规格旁述过滤只作用于非主设备：非首小句，或同小句前面已有别的设备。
                    let other_before = ["交换机", "路由器", "网关", "无线接入点", "无线AP", "面板", "机框", "网桥", "OLT"]
                        .iter()
                        .any(|d| pre.contains(d))
                        || olt_word(pre)
                        || onu_word(pre);
                    if !is_first || other_before {
                        post_ok = false;
                    }
                }
                if !neg_pre(pre) && post_ok {
                    hits.push((cls, a, b));
                }
                from = b;
            }
        }
        hits.sort_by_key(|h| h.1);
        if hits.is_empty() {
            continue;
        }
        if hits.iter().any(|h| h.0 == "firewall") {
            return Some("firewall");
        }
        return Some("gateway");
    }
    None
}

/// round 644：混合句里「否定某样设备」的小句（`不需要防火墙 2台` / `严禁网关 2台`）在交给
/// 单行解析前先摘掉，只留真正要采购的部分。
///
/// 为什么必须摘：单行路径的台数是从整句 `qty_of` 读的，不摘掉的话否定句里的「2 台」会串到
/// 后面不带台数的设备头上——`不需要防火墙 2台，需要交换机 4个电口` 原来出 switch ×2、
/// `不需要防火墙 2台，需要网关` 原来出 gateway ×2（T28 r67 观察项）。
///
/// 只摘「整段只是否定防火墙 / 路由器 / 网关」的小句：段里同时写了交换机等主机、或本身是
/// 肯定句（`无线路由器 2台`）都不动；只有否定小句、没有别的内容时也整句不动（保留原拒答）。
fn strip_negated_device_clauses(text: &str) -> (String, Vec<String>) {
    const HOSTS: [&str; 8] = [
        "交换机", "AP", "无线接入点", "面板", "OLT", "机框", "服务器", "存储",
    ];
    let clauses: Vec<&str> = text
        .split(['，', ',', '；', ';', '。', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if clauses.len() < 2 {
        return (text.trim().to_string(), Vec::new());
    }
    let is_neg_dev = |c: &str| -> bool {
        ["防火墙", "路由器", "网关"].iter().any(|d| c.contains(d))
            && !HOSTS.iter().any(|d| c.contains(d))
            && device_clause_class(c).is_none()
            && ["不", "禁", "勿", "没", "无", "免", "排除", "拒绝", "放弃"]
                .iter()
                .any(|k| c.contains(k))
    };
    let removed: Vec<String> = clauses
        .iter()
        .filter(|c| is_neg_dev(c))
        .map(|s| s.to_string())
        .collect();
    if removed.is_empty() {
        return (text.trim().to_string(), Vec::new());
    }
    let kept: Vec<&str> = clauses.iter().copied().filter(|c| !is_neg_dev(c)).collect();
    if kept.is_empty() {
        return (text.trim().to_string(), Vec::new());
    }
    let notes: Vec<String> = removed
        .iter()
        .map(|c| {
            format!(
                "「{c}」这句里的防火墙 / 路由器 / 网关是否定或规格描述，没有要采购的设备，已跳过"
            )
        })
        .collect();
    (kept.join("，"), notes)
}

pub fn ap_word(s: &str) -> bool {
    let up = s.to_uppercase();
    up.match_indices("AP").any(|(i, _)| {
        let prev = up[..i].chars().next_back();
        let next = up[i + 2..].chars().next();
        let ascii = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphabetic());
        !ascii(prev) && !ascii(next)
    })
}

/// 只判「这段是不是在说无线接入点这个**东西**」：字母边界 + 控制器/管理平台/授权排除。
///
/// round 456（review 455 P3-455-2）：三层判类必须共用同一份词表——
/// `ap_word`（字母边界）→ `ap_like`（再叠排除词）→ `looks_like_ap = ap_like && !交换机`。
/// 原来 `ask.rs` 里是 `ap_word(&raw) || raw.contains("无线")`，客户答「无线控制器 1 台」
/// 照样被记成 `load_type=ap`，供电按 AP 估。**别再复制这段逻辑。**
pub fn ap_like(s: &str) -> bool {
    (ap_word(s) || s.contains("无线接入点") || s.contains("无线AP"))
        && !(s.contains("控制器")
            || s.contains("管理平台")
            || s.contains("授权")
            || s.contains("License")
            || s.contains("license"))
}

/// 这一段能不能整段当 AP 配。段里同时写了交换机的，说明口是交换机的事（`looks_like_ap` 的历史口径）。
fn looks_like_ap(seg: &str) -> bool {
    ap_like(seg) && !seg.contains("交换机")
}

/// 交换机（含 PoE 交换机）在描述文字里的正名，用于待定行/说明，不猜端口数。
fn up_contains_poe(seg: &str) -> bool {
    let up = seg.to_uppercase();
    up.contains("POE")
}

/// 按层列出来的设备清单（BOM）→ 需求层。
///
/// 真实案例里客户常常不是描述场景，而是直接给一张清单：
/// 「二层网管交换机 48口+4光口 9台；24口+2光口 11台；16口+2光口 8台」。
/// 这种文本**没有场景、没有人数**，场景解析只会抓到第一个数字，把 5 层压成 1 层——
/// 案例10 实测就是这么错的（9+11+8+3+4 台被读成「2 台 24 口」）。
///
/// 判据很硬：一段话里必须同时有「N 口」和「K 台」才算一层；一层都没有就返回 `None`，
/// 交回场景解析，不抢活。识别到 ≥2 层才认为这是清单，避免把普通一句话需求误判成清单。
/// D-588（round 453）：逗号连写会把两样东西并成一段。
///
/// 分段符只有 `；;\n。`，于是「机房 4 个光口，30 台 AP」是一段：段里既有 4 个光口、又有 30 台 AP，
/// 判类按段给答案——整段判成 AP，`fiber_ports=4` 落到 AP 头上，等于 30 台 AP 每台要 4 个光口
/// （review 451 实测就是这个账）。客户这句话的意思显然是「机房要 4 个光口」＋「30 台 AP」。
///
/// 不把逗号一律当分段符（那会拆坏「交换机 24 个电口，2 台」这类正常写法），
/// 只在这一种边界上拆：**右边以「N 台 + 设备名」开头**，且**左边提到口**。
/// 拆了就记一条 note，让客户知道这句话被读成了两段。
pub fn split_comma_layers(text: &str) -> (String, bool) {
    const DEVICES: [&str; 12] = [
        "AP", "无线接入点", "无线AP", "交换机", "路由器", "防火墙", "网关", "面板", "OLT", "机框",
        // round 501（T28 P3-499-1）：`2 台 24 口交换机，服务器 1 台` 原来右段连拆都不拆，
        // 整段并进左段、服务器那台一个字都不提。补「服务器 / 存储」让右段至少被拆出来出声。
        "服务器", "存储",
    ];
    // round 459（review 457 P2-457-2）：`N 台` 和设备名之间允许**修饰语**。
    // 457 之前只认「N 台 + 设备词打头」，于是：
    //   `30 台 AP 和 2 台万兆/PoE/核心/三层交换机` → 右边认不出 → 整句并回一段 → 连 30 台 AP 一起丢掉（REFUSE）；
    //   `30 台 AP 和 2 台 OLT/机框` → 右边不是设备词 → 整句判 AP，另外半句一个字都不提。
    // 现在先跳过这些修饰语再判设备名；设备词表补 OLT / 机框。
    const MODIFIERS: [&str; 12] = [
        "万兆", "千兆", "百兆", "PoE", "POE", "poe", "核心", "汇聚", "接入", "三层", "二层", "网管",
    ];
    /// 右段是否以设备名打头（允许 `接入/核心/PoE` 这类修饰语）。round 568。
    fn starts_device_name(s: &str) -> bool {
        let t = strip_modifiers(s.trim_start());
        DEVICES.iter().any(|d| t.starts_with(d))
    }
    fn strip_modifiers(mut s: &str) -> &str {
        loop {
            let mut hit = false;
            for m in MODIFIERS {
                if let Some(t) = s.strip_prefix(m) {
                    s = t.trim_start();
                    hit = true;
                }
            }
            if !hit {
                return s;
            }
        }
    }
    // round 456（review 453 P2-453-1）：「N 个口，M 台交换机」里的交换机**就是这批口的主人**，
    // 拆开等于把台数从端口层上剥走——453 实测：`机房 24 个电口，2 台交换机`
    // 变成 1 台占位 + 「另需采购 2 台交换机 ×2」，客户要 2 台却拿到 1 台。
    // 所以「右上段设备是端口天然主人 + 左上段没写任何设备名」时不拆。
    // 但左上段自己写了设备（`30 台 AP，2 台 8 口交换机`）就说明这是两样东西，照拆——
    // 453/454 实测这句原来整段判成 `switch ×30`，客户写的 30 台 AP 反而丢了。
    // round 457（review 456 P3-456-2）：原来只有交换机/网桥/OLT/机框，`机房 4 个光口，2 台防火墙`
    // 会把 4 个光口记到「交换机 ×1」头上，防火墙那 2 台反而没端口。防火墙/路由器/网关也有端口，
    // 同样算「这批口的主人」。
    const PORT_OWNERS: [&str; 7] = ["交换机", "网桥", "OLT", "机框", "防火墙", "路由器", "网关"];
    /// `AP` 紧接着「台」之前的写法（`30 台 AP 楼` / `共 5 台 AP`）：这是设备名，不是地名。
    ///
    /// round 462（review 461 P2-461-1）：台和 AP 之间还常夹着「无线 / 双频 / 吸顶」这类修饰语
    /// ——`30 台无线AP楼，2 台交换机` 因为夹了「无线」，判不出设备名 → 不拆段 → 整句丢弃，
    /// 拒答还写成「你写了 30 台交换机」（台数张冠、设备李戴）。中间这几个词是修饰语，不是另一个名词，
    /// 剥掉后仍算「台 + AP」。
    fn ap_after_tai(s: &str) -> bool {
        const AP_LEAD_MODS: [&str; 10] = [
            "无线", "双频", "吸顶", "面板", "放装", "室内", "室外", "千兆", "万兆", "Wi-Fi",
        ];
        let b: Vec<char> = s.chars().collect();
        for i in 0..b.len().saturating_sub(1) {
            if b[i] != 'A' || b[i + 1] != 'P' {
                continue;
            }
            let mut head: String = b[..i].iter().collect();
            loop {
                let trimmed = head.trim_end().to_string();
                let mut hit = false;
                for m in AP_LEAD_MODS {
                    if let Some(t) = trimmed.strip_suffix(m) {
                        head = t.trim_end().to_string();
                        hit = true;
                    }
                }
                if !hit {
                    head = trimmed;
                    break;
                }
            }
            if head.ends_with('台') {
                return true;
            }
        }
        false
    }

    /// 抹掉「AP + 区域词」里的 `AP`（`AP 区 / AP区 / AP 厅 / AP 楼` 都是地名，不是设备名）。
    fn strip_ap_place(s: &str, area: &[&str]) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(i) = rest.find("AP") {
            out.push_str(&rest[..i]);
            let tail = rest[i + 2..].trim_start();
            match area.iter().find(|w| tail.starts_with(*w)) {
                // 地名：把 `AP` 丢掉，区域词保留（`24 个电口` 还在）
                Some(_) => rest = tail,
                None => {
                    out.push_str("AP");
                    rest = tail;
                }
            }
        }
        out.push_str(rest);
        out
    }
    fn has_device(s: &str) -> bool {
        // round 457（review 456 P3-456-1）：`AP 区 24 个电口，2 台交换机` 里的 `AP` 是**区域名**，
        // 却被当成「左段写了设备」，于是 owner 规则没参与、整句判成 ap ×1 + 另需采购、plan 配不出来。
        // 先抹掉「AP 区 / AP区」再判设备名。
        // round 459（review 457 P3-457-1）：**别再枚举字面**（上一版只抹了「区」，`AP 厅 / AP 楼` 照样漏）。
        // 改成：`AP` 后面紧跟区域词（区/厅/楼/栋/层/座/馆/园/院/机房/楼层/弱电间/机柜）时，
        // 这个 `AP` 是地名的一部分，不算设备名——判的是「后面跟的是什么」，不是「有没有这个字」。
        const AREA_WORDS: [&str; 12] = [
            "区", "厅", "楼", "栋", "层", "座", "馆", "园", "院", "机房", "楼层", "弱电间",
        ];
        let cleaned = strip_ap_place(s, &AREA_WORDS);
        // round 461（review 459 P2-459-1）：**抹掉 AP 之后要回填语义**。
        // `30 台 AP 楼，2 台交换机`：抹掉 `AP` 后左段只剩「30 台 楼」→ has_device=false →
        // 拆分条件里的 left_named 不成立 → 整段并成一句 → 含「交换机」→ 判不出 AP → **整句丢弃**。
        // 但 AP 前面紧跟着「N 台/共 N 台」时，这个 AP 明明是设备，后面的「楼」只是多写的字：
        // 设备名判定不该被地名规则吃掉。判据 = 「台」紧邻 AP 之前（台本身就带台数语义）。
        DEVICES.iter().any(|d| cleaned.contains(d)) || ap_after_tai(s)
    }
    // 「N 台」后面可能还挂着端口（`2 台 8 口交换机`），端口再后面才是设备名。
    /// 「台」之后到设备名之间的一切（速率词 / 修饰语 / 中段端口）——`starts_qty_device` 的尾部判定，
    /// 单独抽出来是为了让中文数字台数（`两台交换机`）和阿拉伯数字走**同一套**判定（round 460）。
    fn tail_after_tai_is_device(after_tai: &str) -> bool {
        let mut rest = after_tai.trim_start();
        // round 458：台数后面先跳过速率词——`2 台 25G 交换机` 原来在「台」后读到 `25G` 就放弃，
        // 整句又并回一段（`30 台 AP 和 2 台 25G 交换机` 于是判不出 AP、直接配不出来）。
        // 只认这几个速率写法，认不出就当没有，别把任意英文缩写都吞掉。
        for rs in ["100G", "40G", "25G", "10G", "2.5G", "千兆", "万兆", "百兆"] {
            if let Some(t) = rest.strip_prefix(rs) {
                rest = t.trim_start();
                break;
            }
        }
        // 先剥掉修饰语（`2 台 PoE 核心交换机`），再判后面的端口/设备
        rest = strip_modifiers(rest);
        // 跳过「8 口」「8 个电口」「24 个光口」这类中段端口描述
        loop {
            let mut e = 0usize;
            let mut d = 0usize;
            for (i, c) in rest.char_indices() {
                if c.is_ascii_digit() {
                    d += 1;
                    e = i + c.len_utf8();
                } else {
                    break;
                }
            }
            if d == 0 {
                break;
            }
            let mut tail = rest[e..].trim_start();
            if let Some(t) = tail.strip_prefix("个") {
                tail = t.trim_start();
            }
            if let Some(t) = tail.strip_prefix('电').or_else(|| tail.strip_prefix('光')) {
                tail = t.trim_start();
            }
            let Some(t) = tail.strip_prefix('口') else {
                break;
            };
            let t = t.trim_start();
            if t == rest {
                break;
            }
            rest = t;
        }
        DEVICES.iter().any(|d| strip_modifiers(rest).starts_with(d))
    }

    fn starts_qty_device(s: &str) -> bool {
        let s = s.trim_start();
        // round 504（T28 P3-499-1）：原来只认「N 台 + 设备」这一个语序，
        // `2 台 24 口交换机，服务器 1 台` 的右段写成「设备 + 台数」，判不成独立段 →
        // 并回左段 → 服务器那台一个字都不剩。这里补「设备名 + 数字 + 台」这一种语序。
        {
            let dev = strip_modifiers(s);
            if let Some(d) = DEVICES.iter().find(|d| dev.starts_with(**d)) {
                let rest = dev[d.len()..].trim_start();
                let mut e = 0usize;
                let mut cnt = 0usize;
                for (i, c) in rest.char_indices() {
                    if c.is_ascii_digit() {
                        cnt += 1;
                        e = i + c.len_utf8();
                    } else {
                        break;
                    }
                }
                if cnt > 0 && rest[e..].trim_start().starts_with('台') {
                    return true;
                }
                if let Some((_, used)) = cn_numeral_prefix(rest) {
                    if rest[used..].trim_start().starts_with('台') {
                        return true;
                    }
                }
            }
        }
        // round 464（review 462 P3-462-1）：`30 台 AP，共 2 台交换机` 里的「共」会把句首的后缀吃掉，
        // `"共 2 台交换机"` 不以数字开头 → 不拆 → 整句并成一段 → 拒答只提交换机，AP 那半无声消失。
        // 「共 / 合计 / 总共」只是语气词，去掉不影响台数。
        let s = ["一共", "合计", "总共", "共"]
            .iter()
            .find_map(|w| s.strip_prefix(*w))
            .map(|r| r.trim_start())
            .unwrap_or(s);
        // round 489：`24 口交换机，再要 11 台 8 口交换机`——「再要 / 还要 / 另要」同样是语气词，
        // 不剥掉右边就不以数字开头，整句并成一段：24 + 8 被加成 32 口、11 台 8 口交换机整个消失。
        // round 491（review 489 P3-489-1）：`另有 20 台 AP` / `另需 5 台交换机` 这类前缀没进词表，
        // 右边不以数字开头 → 不拆 → 整段并回上一段，20 台 AP 一个字都不剩。
        // round 587：`接 N 个 AP` / `带 N 台交换机` 是口语里的「另挂一批设备」，
        // 段首这个动词不剥掉，右段就不以数字开头，整段并回左段、AP 那半句无声消失
        // （`24口PoE交换机2台，接12个AP`）。只剥单字动词/动词短语，剥完仍要过台数+设备判定。
        let s = ["再需要", "还需要", "另需要", "另需", "还需", "再需", "还有", "另有", "额外", "再要", "还要", "另要", "另加", "再加", "再来", "另外", "需要", "下挂", "连接", "接", "带", "挂", "再", "另"]
            .iter()
            .find_map(|w| s.strip_prefix(*w))
            .map(|r| r.trim_start())
            .unwrap_or(s);
        let s = ["再需要", "还需要", "另需要", "另需", "还需", "再需", "还有", "另有", "额外", "再要", "还要", "另要", "另加", "再加", "再来", "另外", "需要", "再", "另"]
            .iter()
            .find_map(|w| s.strip_prefix(*w))
            .map(|r| r.trim_start())
            .unwrap_or(s);
        // round 489：区间词也是台数写法（`再要十几个 8 口交换机`）——不认它，逗号右边就不算
        // 「N 台 + 设备」，整句并成一段：24 + 8 加成 32 口，11 台 8 口交换机整个消失。
        for (w, _) in FUZZY_QTY {
            if let Some(r) = s.strip_prefix(w) {
                let r = r.trim_start();
                if let Some(after) = r.strip_prefix('台').or_else(|| r.strip_prefix('个')) {
                    if tail_after_tai_is_device(after) {
                        return true;
                    }
                }
            }
        }
        // round 460：`两台交换机` 也是「N 台 + 设备」，切分点要认得出（否则整句并回一段）。
        // round 586：`两台 AP` / `四个 AP` 的 AP 常按「个」计——只认「台」时右段判不成独立段，
        // 整句并回左段，4 个 AP 一个字都不剩。量词 `个` 后面确实跟设备名才算（`4 个电口` 不算）。
        if let Some((_, used)) = cn_numeral_prefix(s) {
            let rest = s[used..].trim_start();
            if rest.starts_with('台') {
                return tail_after_tai_is_device(rest.strip_prefix('台').unwrap_or(""));
            }
            if let Some(after) = rest.strip_prefix('个') {
                if tail_after_tai_is_device(after) {
                    return true;
                }
            }
        }
        let mut end = 0usize;
        let mut digits = 0usize;
        for (i, c) in s.char_indices() {
            if c.is_ascii_digit() {
                digits += 1;
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        if digits == 0 {
            return false;
        }
        let rest = s[end..].trim_start();
        // round 586：`4 个 AP` 是「N 个 + 设备」，与「N 台 + 设备」同义；只认「台」时
        // 右段判不成独立段、整段并回左段，AP 那半句无声消失（`24口交换机2台，4个AP`）。
        if let Some(after) = rest.strip_prefix('台') {
            return tail_after_tai_is_device(after);
        }
        if let Some(after) = rest.strip_prefix('个') {
            return tail_after_tai_is_device(after);
        }
        false
    }

    // round 456（review 454 P2-454-1）：连带词也不切，`30 台 AP 和 2 台交换机` 整句丢。
    // 只在「连词左边写了台数、右边是 N 台+设备」时把连词换成逗号，交给下面的统一逻辑判断。
    let mut norm = String::with_capacity(text.len());
    // round 491（review 489 P3-489-1）：`另加 5 台 48 口交换机` 里「加」被当连词换成逗号，
    // 只剩一个孤零零的「另」，右侧这句就再也拼不回「5 台+设备」——24 口和 48 口被加成为 72 口。
    // 多字连词必须整体消费（长的先命中，按位置取最左）。
    let conns = ["以及", "还有", "另有", "另加", "再加", "另需", "还需", "和", "加", "及", "与", "、"];
    let mut rest = text;
    let mut conn_split = false;
    loop {
        let mut hit: Option<(usize, usize)> = None;
        for c in conns {
            if let Some(pos) = rest.find(c) {
                let left = &rest[..pos];
                let right = &rest[pos + c.len()..];
                if left.contains('台') && starts_qty_device(right) {
                    match hit {
                        Some((p, _)) if p <= pos => {}
                        _ => hit = Some((pos, c.len())),
                    }
                }
            }
        }
        let Some((pos, len)) = hit else {
            norm.push_str(rest);
            break;
        };
        // round 491（review 489 P3-489-1）：连词两边都是「N 台+设备」（连词命中条件已保证），
        // 这就是两样东西，直接落成段分隔符 `；`。原来换成 `，` 再交给下面的逐段判据，
        // 可连词前本来就有一个逗号 → 出现空段 → 右段失去「左段上下文」→ 判据失效，两段又并回去。
        let left = rest[..pos].trim_end();
        norm.push_str(left.trim_end_matches(|c| matches!(c, '，' | ',' | '、')));
        norm.push('；');
        conn_split = true;
        rest = rest[pos + len..].trim_start();
        if let Some(t) = rest.strip_prefix('，').or_else(|| rest.strip_prefix(',')) {
            rest = t.trim_start();
        }
    }
    const SITES: [&str; 8] = ["机房", "弱电间", "机柜", "楼层", "竖井", "井道", "弱电箱", "配电间"];
    /// 右段是不是「场所 + 纯端口」（`机房 4 个光口`）：带口、带场所词、不含「每」、且不是 `N 台+设备`。
    fn right_is_site_ports(s: &str) -> bool {
        let s = s.trim_start();
        s.contains('口')
            && !s.contains('每')
            && !starts_qty_device(s)
            && SITES.iter().any(|w| s.contains(w))
    }
    /// 左段写了台数（`30 台 AP`）。没有台数就不是「设备 + 场所端口」的写法。
    fn prev_qty(s: &str) -> bool {
        let has_digit = s.chars().any(|c| c.is_ascii_digit());
        if s.contains('台') {
            return has_digit;
        }
        // round 586：AP 常用「个」计（`接4个AP`）。只认「台」时左段被当成没写台数，
        // 右段（`24口交换机2台`）并回左段，4 个 AP 一个字都不剩、台数还被交换机顶走。
        // 但「个」必须**紧跟着设备名**（`4 个 AP`）——`AP 要 4 个千兆光口` 里的「个」是端口，
        // 不算台数（踩过：把它当台数会拆坏 t451 那句，交换机那半从 1156 变成配不出来）。
        if !has_digit {
            return false;
        }
        let b: Vec<char> = s.chars().collect();
        for i in 0..b.len() {
            if b[i] != '个' {
                continue;
            }
            let mut start = i;
            while start > 0 && b[start - 1].is_ascii_digit() {
                start -= 1;
            }
            if start == i {
                continue;
            }
            let tail: String = b[i + 1..].iter().collect();
            let tail = tail.trim_start();
            if DEVICES.iter().any(|d| strip_modifiers(tail).starts_with(d)) {
                return true;
            }
        }
        false
    }
    /// 右段是不是「层名 + 端口 + 台数」（`汇聚层需要 48 口 1 台`）。
    ///
    /// round 491：端口写在台数**前面**的按层清单（`接入层需要 24 口 2 台，汇聚层需要 48 口 1 台`）
    /// 原来右段不以「N 台」开头 → 不拆 → 两层的口数被加在一起（24+48=72 口、2 台），
    /// 汇聚层整层消失。层名是这段自己的主语，带层名的段一定不是上一层的尾巴。
    /// 右段是不是「口数 + 设备 + 台数」（`24口交换机2台`，口数在设备名前）。
    ///
    /// round 586：`接4个AP，24口PoE交换机2台` 的右段不以「N 台」打头，原来判不成独立段，
    /// 整句并回左段：台数取 AP 的 4，设备却按交换机算（4 台交换机），AP 无声消失。
    fn starts_ports_device(s: &str) -> bool {
        let mut rest = s.trim_start();
        // 跳过前导「24 个电口 / 24 口」
        let mut d = 0usize;
        let mut end = 0usize;
        for (i, c) in rest.char_indices() {
            if c.is_ascii_digit() {
                d += 1;
                end = i + c.len_utf8();
            } else {
                break;
            }
        }
        if d == 0 {
            return false;
        }
        rest = rest[end..].trim_start();
        if let Some(t) = rest.strip_prefix('个') {
            rest = t.trim_start();
        }
        if let Some(t) = rest.strip_prefix('电').or_else(|| rest.strip_prefix('光')) {
            rest = t.trim_start();
        }
        let Some(t) = rest.strip_prefix('口') else {
            return false;
        };
        rest = t.trim_start();
        // 设备名前面还可能挂着速率/形态修饰语
        let rest = strip_modifiers(rest);
        DEVICES.iter().any(|d| rest.starts_with(d)) && s.contains('台')
    }

    fn starts_layer_clause(s: &str) -> bool {
        const LEADS: [&str; 6] = ["接入层", "汇聚层", "核心层", "接入", "汇聚", "核心"];
        let s = s.trim_start();
        let Some(r) = LEADS.iter().find_map(|w| s.strip_prefix(*w)) else {
            return false;
        };
        let r = ["需要", "还要", "还需", "要", "带"]
            .iter()
            .find_map(|w| r.trim_start().strip_prefix(*w))
            .map(|t| t.trim_start())
            .unwrap_or_else(|| r.trim_start());
        // round 499（T28 P2-491-1）：原来要求同段既有「口」又有「台」，于是
        // `2 台 24 口交换机，核心层交换机再 1 台` 的右半段（有台、无口数）并回左段，
        // 整句只剩 2 台、后半段整段消失、零提示。有「台」加上设备词或口数即可拆段。
        r.contains('台')
            && (r.contains('口')
                || ["交换机", "AP", "路由器", "防火墙", "网关", "机框", "OLT"]
                    .iter()
                    .any(|d| r.contains(d)))
    }
    let parts: Vec<&str> = norm.split('，').collect();
    if parts.len() < 2 {
        // round 491：连词已直接落成 `；` 时，句子里可能一个逗号都没有——
        // 原逻辑会把 norm 整个丢掉、返回原文（等于这次拆分白做）。
        if conn_split {
            return (norm, true);
        }
        return (text.to_string(), false);
    }
    let mut out = String::with_capacity(text.len());
    let mut changed = conn_split;
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            let prev = parts[i - 1].trim_end();
            let port_word = prev.contains('口');
            let owner = PORT_OWNERS.iter().any(|d| part.contains(d));
            let left_named = has_device(prev) && !ap_copper_ports_without_qty(prev);
            // round 552（自查，T28 未覆）：左段是「每台 …」的**续句**时，它描述的是上一台设备的
            // 单机规格，不是「这批口归右边那台」（456 的端口主人规则）。不区分的话
            // `40 台接入交换机，每台 24 个电口，1 台核心交换机 24 个电口` 里最后那个逗号不拆，
            // 整句并成一层：层名取「核心层」、台数取 40、口数 24+24=48 —— 客户要 1 台核心变 40 台核心。
            let prev_per_unit = {
                let p = prev.trim_start();
                p.starts_with('每') || p.contains("每台") || p.contains("单台")
            };
            // round 556（T28 P1-551-1）：`核心交换机1台，8个电口，接入交换机40台，24个电口`——
            // 左段「8 个电口」纯端口、没设备名，456 的端口主人规则就判这 8 口「归后面那台接入」，
            // 三个逗号一个都不拆：整句并成「核心 1 台、铜 8+24=32 口」，40 台接入整层静默消失。
            // 可再往前一段明明写着「核心交换机 1 台」——这 8 口是有主人的，右段那台接入不是它的主人。
            // 判据：前两段是「设备 + 台数」→ 端口主人豁免不生效（只前推一段，不做链式回溯）。
            let left_ports_have_owner = i >= 2
                && has_device(parts[i - 2])
                && !ap_copper_ports_without_qty(parts[i - 2])
                && prev_qty(parts[i - 2]);
            // round 458（D-590 解除）：反向写法 `30 台 AP，机房 4 个光口` —— 左边是带台数的设备，
            // 右边是「场所 + 纯端口」。整段并成一层时，4 个口被按 30 台摊成「每台 ≥4 口」，
            // 客户实际要的是机房那一台交换机有 4 个光口。
            // 只在这种边界上拆：右边必须带**场所词**（机房/弱电间/机柜/楼层…）且**没有「每」**
            // ——`30 台 AP，4 个千兆光口` 没场所词，是「每台 4 个口」，不许拆。
            let site_ports = right_is_site_ports(part);
            let prev_has_qty = prev_qty(prev);
            // 左边自己写了设备名（`30 台 AP`）时，就算没写「口」也说明这是两样东西，照拆；
            // 纯端口段（`机房 24 个电口`）才受「端口主人」保护。
            if site_ports && left_named && prev_has_qty {
                out.push('；');
                changed = true;
            } else if starts_layer_clause(part) && port_word && prev_has_qty {
                // round 491：`接入层需要 24 口 2 台，汇聚层需要 48 口 1 台`——右段自己带层名、
                // 自己带口数和台数，一定是另一层，不是上一层的尾巴。
                out.push('；');
                changed = true;
            } else if (left_named && prev_has_qty || (i >= 2 && has_device(parts[i - 2]) && prev_qty(parts[i - 2])))
                && (starts_device_name(part) || starts_ports_device(part))
                && part.contains('口')
            {
                // round 568：`AP 30台，接入交换机24口`——右段是另一样设备，只是没写台数。
                // 原来整段并成一层：台数取第一个数（30），设备名取交换机 → 变成「交换机 30 台」，
                // 客户写的 30 台 AP 却不见了。拆开后右段走「只写了口数、没写台数」的 1 台占位并出声。
                out.push('；');
                changed = true;
            } else if (port_word || left_named)
                && starts_qty_device(part)
                && !(owner && !left_named && !prev_per_unit && !left_ports_have_owner)
            {
                out.push('；');
                changed = true;
            } else {
                out.push('，');
            }
        }
        out.push_str(part);
    }
    (out, changed)
}

/// 一段里并列写了多组「口数 + 台数」时切成多段（round 567）。
///
/// `交换机：48口×2台，24口×3台` 原来整段只认第一组（48 口 2 台），`24口×3台` 静默消失；
/// `48口2台，24口3台` 更糟——两组口数被加在一起，成了「每台 ≥72 口、2 台」。
/// 切法：按每个「数字 +（个）(电|光…)?口」的起点下刀，要求**每一片自己带台数**；
/// 有一片不带台数（`24口交换机10台（含4个光口）` 的「4个光口」）就整段不动，交给下游按原样读。
fn split_port_qty_pairs(seg: &str) -> Vec<String> {
    let chars: Vec<char> = seg.chars().collect();
    let mut port_at: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i;
        while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.') {
            j += 1;
        }
        // 数字后面 4 个字以内出现「口」、且中间没撞上「台」或另一个数字 → 这是口数
        let mut is_port = false;
        let mut k = j;
        let stop = (j + 4).min(chars.len());
        while k < stop {
            if chars[k] == '口' {
                is_port = true;
                break;
            }
            if chars[k] == '台' || chars[k].is_ascii_digit() {
                break;
            }
            k += 1;
        }
        if is_port {
            port_at.push(start);
            i = k + 1;
        } else {
            i = j;
        }
    }
    if port_at.len() < 2 {
        return vec![seg.to_string()];
    }
    let mut pieces: Vec<String> = Vec::new();
    for (idx, &c) in port_at.iter().enumerate() {
        let start = if idx == 0 { 0 } else { c };
        let end = port_at.get(idx + 1).copied().unwrap_or(chars.len());
        let raw: String = chars[start..end].iter().collect();
        let trimmed = raw.trim().trim_matches(|c: char| c == '，' || c == ',' || c == '、');
        if trimmed.is_empty() {
            return vec![seg.to_string()];
        }
        pieces.push(trimmed.to_string());
    }
    if pieces.iter().any(|p| qty_of(p).is_none()) {
        return vec![seg.to_string()];
    }
    // 后几片常只剩「24口×3台」，设备名写在最前面那一组上——补回去，层名才不退化成一个口数。
    const NAMES: [&str; 7] = ["交换机", "网桥", "OLT", "机框", "防火墙", "路由器", "网关"];
    let head_name = NAMES.iter().find(|n| pieces[0].contains(**n)).copied();
    if let Some(name) = head_name {
        for p in pieces.iter_mut().skip(1) {
            if !NAMES.iter().any(|n| p.contains(n)) {
                *p = format!("{name} {p}");
            }
        }
    }
    pieces
}

/// 行业口语里的「24光24电」（24 个光口 + 24 个电口）省略「口」字。
/// 只在同一段内成对出现（光→电 或 电→光，中间允许 + / 、 / 空格 / 斜杠）时补回「口」，
/// 避免把「24光模块」「24电源」「24光纤」等误当端口；已是「24光口24电口」的原样保留。
fn expand_compact_port_pairs(text: &str) -> String {
    let cs: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 8);
    let is_sep = |c: char| {
        matches!(c, ' ' | '\u{3000}' | '+' | '＋' | '/' | '、' | '，' | ',' | '和' | '与')
    };
    let boundary_ok = |media: char, next: Option<char>| -> bool {
        match next {
            None => true,
            Some('口') => true,
            Some(c) if media == '光' => !matches!(c, '模' | '纤' | '接' | '复' | '缆' | '源'),
            Some(c) => !matches!(c, '源' | '流' | '压' | '池' | '话' | '视' | '缆' | '脑' | '信' | '阻' | '容'),
        }
    };
    let mut i = 0usize;
    while i < cs.len() {
        if !cs[i].is_ascii_digit() {
            out.push(cs[i]);
            i += 1;
            continue;
        }
        let a0 = i;
        while i < cs.len() && cs[i].is_ascii_digit() {
            i += 1;
        }
        out.extend(&cs[a0..i]);
        if i >= cs.len() {
            break;
        }
        let media = cs[i];
        if media != '光' && media != '电' {
            continue;
        }
        let after_media = i + 1;
        let first_explicit = cs.get(after_media) == Some(&'口');
        let mut j = if first_explicit { after_media + 1 } else { after_media };
        // 第一个介质后面紧跟「光模块 / 光纤 / 电源 / 光纤跳线」等非端口词时不参与成对展开
        if !first_explicit && !boundary_ok(media, cs.get(j).copied()) {
            out.push(media);
            i += 1;
            continue;
        }
        let sep_start = j;
        while j < cs.len() && is_sep(cs[j]) {
            j += 1;
        }
        let b0 = j;
        while j < cs.len() && cs[j].is_ascii_digit() {
            j += 1;
        }
        let has_second = j > b0;
        let opposite = if media == '光' { '电' } else { '光' };
        if has_second && j < cs.len() && cs[j] == opposite {
            let opp_explicit = cs.get(j + 1) == Some(&'口');
            let after_opp = if opp_explicit { j + 2 } else { j + 1 };
            if opp_explicit || boundary_ok(opposite, cs.get(after_opp).copied()) {
                out.push(media);
                // 原写法已经带「口」时，这个「口」也在下面要跳过的区间里，这里统一补回。
                out.push('口');
                out.extend(&cs[sep_start..j]);
                out.push(opposite);
                out.push('口');
                i = after_opp;
                continue;
            }
        }
        out.push(media);
        i += 1;
    }
    out
}

/// 「8+2 口」这类写法：第一个数是下联电口数，第二个数是上联口数（D-251）。
/// 库里没有单独的上联口槽位可筛，但至少不能把 2 当成整机口数——按原口径取第一个数。
/// 返回用于解析的副本；原文仍由调用方保留作标题/提示。
pub fn rewrite_plus_port_spec(text: &str) -> String {
    // 「24光24电核心交换机」这类省内写法的「口」字：写成「24光口24电口」，
    // 后面端口统计 / 光口 / 电口 / 层名全部按既有的「N光口 M电口」口径走。
    // 只在「数字+光/电」紧邻「另一介质数字+相反介质」时补，单写「光模块 / 电源 / 光纤」不动。
    let expanded = expand_compact_port_pairs(text);
    let cs: Vec<char> = expanded.chars().collect();
    let mut out = String::with_capacity(expanded.len());
    let mut i = 0usize;
    while i < cs.len() {
        if !cs[i].is_ascii_digit() {
            out.push(cs[i]);
            i += 1;
            continue;
        }
        let a0 = i;
        while i < cs.len() && cs[i].is_ascii_digit() {
            i += 1;
        }
        let a1 = i;
        let mut k = i;
        while k < cs.len() && cs[k] == ' ' {
            k += 1;
        }
        if k < cs.len() && (cs[k] == '+' || cs[k] == '＋') {
            let mut k2 = k + 1;
            while k2 < cs.len() && cs[k2] == ' ' {
                k2 += 1;
            }
            let b0 = k2;
            while k2 < cs.len() && cs[k2].is_ascii_digit() {
                k2 += 1;
            }
            let mut k3 = k2;
            while k3 < cs.len() && cs[k3] == ' ' {
                k3 += 1;
            }
            if k2 > b0 && k3 < cs.len() && cs[k3] == '口' {
                // 只保留第一个数 + 「口」；跳掉 +M 及空白。
                for c in &cs[a0..a1] {
                    out.push(*c);
                }
                out.push('口');
                i = k3 + 1;
                continue;
            }
        }
        for c in &cs[a0..a1] {
            out.push(*c);
        }
    }
    out
}

/// D-344：写了「授权 / 数据对接平台 / 云管 / VLAN / ACL」且没明写「非网管」时，
/// 该行只留网管机型；收紧后没有候选再退回原池并出声（在 plan.rs 处理）。
/// 客户明确写「二层交换机 / 二层网管」等设备规格时，标成 `layer2_only`。
/// D-787 终局口径（R-30 §7 B3 选项②）：核心 / 汇聚层一律按已验证三层配，不拿二层接入机顶替；
/// 这个标记只用于生成「客户写二层、按三层配，成本增加多少、需人工确认」的偏离提示，
/// 不再作为跳过三层准入的豁免开关。
///
/// 只认「二层」直接修饰设备名（二层交换机 / 二层网管交换机 / 二层核心交换机 / 二层网管）。
/// 否定（不需要额外的/无需采购的/不要求/没有/非二层）、场景与连接（用于连接/下挂/管理/兼容）、
/// 能力描述（支持二层交换机的功能 / 转发功能 / 功能）都不算；设备定语里的 无风扇 / 无阻塞 /
/// 非网管 / 特别版 不算否定（R-30 第五轮 B3-R2 / B6-R3 / B6-R4）。
pub fn wants_layer2_line(seg: &str) -> bool {
    let up = seg.to_uppercase();
    // 英文：`L2 SWITCH` / `LAYER 2` 也要先排除 NOT / NO / SUPPORT / FOR 等否定或场景前缀。
    let en_neg = ["NOT LAYER 2", "NOT LAYER2", "NOT L2", "NO LAYER 2", "NO L2", "SUPPORT L2", "FOR LAYER 2", "FOR L2"]
        .iter()
        .any(|k| up.contains(k));
    if !en_neg
        && (up.contains("LAYER 2") || up.contains("LAYER2") || up.contains("L2 SWITCH") || up.contains("L2SWITCH"))
    {
        return true;
    }
    let neg_phrases = [
        "不需要", "无需", "不用", "不要求", "不要", "不能", "不支持", "禁止", "拒绝", "避免",
        "反对", "没有", "不含", "并非", "不是", "不打算", "不准备", "不建议", "不准", "不许",
        "不得", "勿", "未要求", "不采用", "不使用", "不选", "不配", "不想要", "不具备",
    ];
    let scene_before = [
        "用于连接", "连接到", "连接至", "接入到", "接入至", "上联至", "下联至", "接至", "接到",
        "连接", "接入", "下挂", "下联", "上连", "上联", "级联", "带", "作为", "管理",
        "兼容", "对接", "连到", "连至",
    ];
    let mut from = 0usize;
    while let Some(rel) = seg[from..].find("二层") {
        let idx = from + rel;
        let before = seg[..idx].trim_end();
        let before_clause = before
            .rsplit(|c| matches!(c, '，' | ',' | '。' | '；' | ';' | '\n'))
            .next()
            .unwrap_or(before)
            .trim_end();
        let tail: String = {
            let mut cs: Vec<char> = before_clause.chars().rev().take(12).collect();
            cs.reverse();
            cs.into_iter().collect()
        };
        // 「不需要冗余的二层交换机」是“别配多余的二层”而不是“只要二层”，保留作正例的只有「冗余」类修饰。
        let redundant_only = tail.contains("冗余")
            && ["不需要", "无需", "不要", "不用"]
                .iter()
                .any(|n| tail.contains(n));
        // 第六轮复核 D：否定词得看宾语是不是「二层」本身。
        // `不需要PoE的二层网管交换机` / `不需要光口的二层网管交换机` 否定的是 PoE / 光口（局部定语），
        // 不是在否定「二层」这个规格，不能把整句判成否定二层。
        // `不需要额外的 / 额外部署的 / 单独采购的 / 多余的 二层交换机` 否定对象是整台二层交换机，仍算否定。
        let neg_local_attr = |neg_suffix: &str| -> bool {
            let Some(dpos) = neg_suffix.find('的') else { return false };
            let attr = neg_suffix[..dpos].to_ascii_lowercase();
            ["poe", "供电", "光口", "电口", "光模块", "模块", "风扇", "散热", "阻塞",
             "冗余", "堆叠", "电源", "端口"]
                .iter()
                .any(|a| attr.contains(a))
        };
        let negated_here = {
            let mut hit = false;
            for n in &neg_phrases {
                if let Some(pos) = tail.rfind(n) {
                    let suffix = &tail[pos + n.len()..];
                    if !neg_local_attr(suffix) {
                        hit = true;
                        break;
                    }
                }
            }
            hit
        };
        let negated = (!redundant_only && negated_here)
            || before_clause.chars().last().is_some_and(|c| matches!(c, '不' | '非' | '禁' | '勿' | '无' | '未'));
        // 场景/连接描述：动词与「二层」之间允许夹数量词（一台 / 1台 / 两台 / 10台）。
        // 例：`带一台二层交换机`、`下挂1台二层交换机`、`连接到一台二层交换机` 都不算设备规格。
        let scene = {
            let mut bc = before_clause.trim_end();
            if let Some(head) = bc.strip_suffix('台') {
                let hl = head.trim_end_matches(|c: char| {
                    c.is_ascii_digit()
                        || matches!(c, '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '两' | '几' | '多')
                        || c == ' '
                });
                if hl.len() < head.len() {
                    bc = head[..hl.len()].trim_end();
                    // 指代词：`管理这2台` / `带这两台` / `该1台`。
                    bc = bc.trim_end_matches(|c: char| matches!(c, '这' | '那' | '该' | '此')).trim_end();
                }
            }
            scene_before.iter().any(|v| bc.ends_with(v))
        };
        if negated || scene {
            from = idx + "二层".len();
            continue;
        }
        let after = &seg[idx + "二层".len()..];
        let clause: String = after
            .chars()
            .take_while(|c| !matches!(c, '，' | ',' | '。' | '；' | ';' | '\n'))
            .collect();
        // 直接修饰：在「二层」之后同一小句里出现「交换机」，中间允许 24口 / 千兆 / PoE / 网管 等定语，
        // 但不能有「的 / 网络 / 支持 / 用于 / 交换 / 转发 / 连接 / 兼容」这类短语隔断。
        let direct = if let Some(pos) = clause.find("交换机") {
            let mods = &clause[..pos];
            let after_dev = clause[pos + "交换机".len()..].trim_start();
            let after_dev = after_dev.strip_prefix('的').map(str::trim_start).unwrap_or(after_dev);
            !(after_dev.starts_with("功能")
                || after_dev.starts_with("能力")
                || after_dev.starts_with("特性")
                || after_dev.starts_with("转发")
                || after_dev.starts_with("交换")
                || after_dev.starts_with("接口"))
                && mods.chars().count() <= 20
                && !["的", "网络", "支持", "用于", "适用", "交换", "转发", "连接", "兼容"]
                    .iter()
                    .any(|k| mods.contains(k))
        } else {
            clause.starts_with("网管")
                || clause.starts_with("管理")
                // 标题行 `框式核心交换机 二层：` / `框式核心交换机（二层）：` / `框式核心交换机：二层`
                // 的「二层」紧贴设备名（允许括号与冒号在前后），且后直接冒号 / 行尾；
                // 「核心交换机 支持二层 / 用于二层」这类能力、用途描述不算（前句结尾是动词）。
                || ({
                    let b = before_clause.trim_end();
                    let b = b.trim_end_matches(|c: char| matches!(c, '（' | '(' | '：' | ':')).trim_end();
                    let c = clause.trim_start();
                    let c = c
                        .strip_prefix('）')
                        .or_else(|| c.strip_prefix(')'))
                        .unwrap_or(c)
                        .trim_start();
                    b.ends_with("交换机")
                        && (c.is_empty() || c.starts_with('：') || c.starts_with(':'))
                })
        };
        if direct {
            return true;
        }
        from = idx + "二层".len();
    }
    false
}

pub fn wants_managed_line(seg: &str) -> bool {
    let up = seg.to_uppercase();
    if seg.contains("非网管")
        || seg.contains("无网管")
        || seg.contains("不带网管")
        || seg.contains("非管理")
        || seg.contains("不可管理")
        || seg.contains("无需管理")
        || seg.contains("不需要管理")
        || seg.contains("不用管理")
        || seg.contains("不要管理")
        || seg.contains("傻瓜")
        || up.contains("NO MANAGEMENT")
    {
        return false;
    }
    // 「含 3 年特征库授权」是安全设备随整机带的功能授权，不是网管授权，不能据此收紧网管池。
    let license_only = ["特征库授权", "特征库", "防病毒授权", "IPS授权", "AV授权", "URL授权"]
        .iter()
        .any(|k| seg.contains(k) || up.contains(&k.to_uppercase()));
    // 「极简管理交换机 / 管理型交换机 / 管理交换机」是清单常见写法，和「可管理 / 网管」同义；
    // 漏掉它会让要求管理型的清单行不收紧网管池，配出二层非网管机型。
    let hit = ["数据对接平台", "云管", "云管理", "可管理", "管理型", "管理交换机", "极简管理", "三层", "VLAN", "ACL", "网管"]
        .iter()
        .any(|k| up.contains(k) || seg.contains(k));
    // 用户 2026-12-22 口径：需求里有 AI（AI多业务 / AI分析 / 人工智能）等业务，
    // 视同为需要网管功能（网关 / 交换机都要按网管能力收紧，不能配非网管机型）。
    let ai_hit = seg.contains("人工智能") || {
        let b = up.as_bytes();
        up.match_indices("AI").any(|(i, _)| {
            let left = i == 0 || !b[i - 1].is_ascii_alphanumeric();
            let right = i + 2 >= b.len() || !b[i + 2].is_ascii_alphanumeric();
            left && right
        })
    };
    hit || ai_hit || (!license_only && seg.contains("授权"))
}

/// 从一句话里抠 PoE 功率：返回（单口瓦数，整机预算瓦数）。round 569。
///
/// 只在数字前后有 PoE 语境时才算数——`摄像头 8W` 是终端功率，不是交换机的供电能力。
/// 判据（靠数字前面的 10 个字）：
/// - 前面 10 字含「单口 / 每口 / 端口 / 单端口」→ 单口能力；
/// - 前面 10 字含「预算 / 整机 / 总 / 合计」且整句有 PoE 语境 → 整机预算；
/// - 都不沾就不认，宁可不出这个约束也不乱筛。
fn poe_watts(seg: &str) -> (Option<u32>, Option<u32>) {
    let chars: Vec<char> = seg.chars().collect();
    let up = seg.to_uppercase();
    let poe_ctx = up.contains("POE") || seg.contains("供电") || seg.contains("网线供电");
    let mut port_w: Option<u32> = None;
    let mut budget_w: Option<u32> = None;
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        // 数字后面紧跟 W / w / 瓦（允许一个空格）
        let mut k = j;
        while k < chars.len() && chars[k] == ' ' {
            k += 1;
        }
        let is_watt = k < chars.len() && (chars[k] == 'W' || chars[k] == 'w' || chars[k] == '瓦');
        if !is_watt {
            i = j;
            continue;
        }
        let n: u32 = chars[start..j].iter().collect::<String>().parse().unwrap_or(0);
        if n == 0 {
            i = k + 1;
            continue;
        }
        let from = start.saturating_sub(10);
        let ctx: String = chars[from..start].iter().collect();
        if ctx.contains("单口") || ctx.contains("每口") || ctx.contains("单端口") || ctx.contains("端口") {
            port_w = Some(port_w.map_or(n, |v: u32| v.max(n)));
        } else if poe_ctx
            && (ctx.contains("预算")
                || ctx.contains("整机")
                || ctx.contains("总")
                || ctx.contains("合计")
                || ctx.contains("最大"))
        {
            budget_w = Some(budget_w.map_or(n, |v: u32| v.max(n)));
        }
        i = k + 1;
    }
    (port_w, budget_w)
}

/// 纯端口段的「紧邻主人」（round 565 / 566）。
///
/// 两种情形都按「上一段那台设备」算：
/// 1. **那台还没写端口**（`接入交换机40台，24个电口，核心交换机1台，8个电口` 的末段 8 口）——
///    要求全单只有这一台待定，否则仍是两可；
/// 2. **那台已写了别的介质、但不是这一种**（`核心交换机1台，24个电口，8个光口` 的光口）——
///    要求上一段本身就是纯端口段，即这口是在给刚挂完的那台续写。
///
/// 不让它进来的三种形状（都是旧用例顶出来的）：
/// - 这一介质那台已经写过（`2 台 48 口交换机，1 台 48 口防火墙，16 个电口` 仍出声问）；
/// - `每台/单台 …` 是上一台的规格说明，不是另一台设备；
/// - 上一段是别的形状（`网线若干`、`覆盖三层楼`），不追。
fn adjacent_host(
    seg_i: usize,
    segs: &[String],
    lines: &[serde_json::Value],
    want_slot: &str,
) -> Option<usize> {
    if seg_i == 0 || lines.is_empty() {
        return None;
    }
    const OWNERS: [&str; 7] = ["交换机", "网桥", "OLT", "机框", "防火墙", "路由器", "网关"];
    const HOSTS: [&str; 6] = ["switch", "router", "firewall", "gateway", "olt", "chassis"];
    let prev = &segs[seg_i - 1];
    let last = lines.len() - 1;
    let l = lines[last].as_object()?;
    if !HOSTS.contains(&l.get("class")?.as_str()?) {
        return None;
    }
    let has_slot = l
        .get("hard")
        .and_then(|h| h.as_array())
        .map(|a| {
            a.iter()
                .any(|h| h.get("slot").and_then(|v| v.as_str()) == Some(want_slot))
        })
        .unwrap_or(false);
    if has_slot {
        return None;
    }
    let prev_is_device = OWNERS.iter().any(|d| prev.contains(d)) && qty_of(prev).is_some();
    let prev_is_port_only = !OWNERS.iter().any(|d| prev.contains(d))
        && qty_of(prev).is_some()
        && prev.contains('口');
    if l.get("pending_spec").and_then(|v| v.as_bool()) == Some(true) {
        if !prev_is_device || prev.contains("每台") || prev.contains("单台") {
            return None;
        }
        let pending_hosts = lines
            .iter()
            .filter(|x| x.get("pending_spec").and_then(|v| v.as_bool()) == Some(true))
            .count();
        if pending_hosts != 1 {
            return None;
        }
        return Some(last);
    }
    if prev_is_port_only {
        return Some(last);
    }
    // 第三种情形：上一段是「设备 + 台数 + 别的介质」（`核心交换机1台，8个电口` 后面跟 `4个光口`）。
    // 这一段自己写了「口」，但没写这一种介质——同一台在续写另一种口。
    let med_word = if want_slot == "fiber_ports" { "光口" } else { "电口" };
    if prev_is_device && prev.contains('口') && !prev.contains(med_word) {
        return Some(last);
    }
    None
}

/// 区域词表。**只有这一份**：判定（`ap_followed_by_area`）与措辞（`place_word`）都从这里取。
///
/// review 467 P3-467-4 抓到的正是「两份一模一样的表」——将来加一个词只改一处，就会出现
/// 「地名支进去了、措辞却回落」的无声漂移。表里两列：第一列是原话里的区域词，
/// 第二列是它在提示里接在「这」后面的写法（`这层楼` / `这个区域` / `这栋楼` / `这个厅` / `这层` / `这座楼`）。
/// 只写「这楼」或「这区」都不像人说的话；顺序是先楼后栋，因为 `楼层` 该说成「这层楼」。
const AREA_WORDS: [(&str, &str); 6] = [
    ("楼", "层楼"),
    ("栋", "栋楼"),
    ("区", "个区域"),
    ("厅", "个厅"),
    ("层", "层"),
    ("座", "座楼"),
];

/// `AP` 后面紧跟区域词——这个 AP 是地名的一部分，不是设备。
fn ap_followed_by_area(s: &str) -> bool {
    // 大小写都要认：客户写 `ap 楼` 和 `AP 楼` 是同一句（本文件其他地方也同时认 AP/ap）。
    ["AP", "ap"].iter().any(|w| match s.find(*w) {
        Some(i) => {
            let tail = s[i + w.len()..].trim_start();
            AREA_WORDS.iter().any(|(a, _)| tail.starts_with(*a))
        }
        None => false,
    })
}

/// round 467（review 466 P3-466-4）：地名式两段句的提示原来一律写「这层楼」——`AP 区` 不是楼。
/// 按句子里实际出现的区域词取一个字回来。
fn place_word(s: &str) -> Option<&'static str> {
    AREA_WORDS
        .iter()
        .find(|(w, _)| s.contains(*w))
        .map(|(_, p)| *p)
}

/// 左段那批**电口**到底归谁：AP 自己，还是接 AP 的交换机？
///
/// round 463（review 457 Q1）：一台 AP 只有 1～2 个网口，`AP 24 个电口` 现实里是接它的交换机的口。
/// 这种左段不能当「写了设备」用来拆段——按设备名拆，24 口会被记成「1 台 AP 要 24 个电口」，
/// 库里一台 AP 都没这个数，整单直接配不出来。
///
/// round 464（review 462 P2-462-2）：`台 + 修饰语 + AP 楼` 被上一轮放宽修饰语认成了设备名，
/// 于是 `2 台双频 AP 楼 24 个电口，2 台交换机` 从 461 的 `switch×2 / 698` 退成 `ap×2 / 无金额`。
/// 判定补一条：**AP 后面跟区域词时（AP 楼 = 地名），这批电口也不归 AP**——地名里的 AP 不是设备，
/// 台数记在 AP 上只是客户写句子的习惯。
///
/// 只看电口：写光口的仍是 AP 上联（`AP 要 4 个千兆光口` 老行为不动）。
fn ap_copper_ports_without_qty(s: &str) -> bool {
    if !["AP", "ap", "无线"].iter().any(|w| s.contains(w)) {
        return false;
    }
    let (cu, fi) = sum_ports(s);
    if cu == 0 || fi > 0 {
        return false;
    }
    // `26 个面板 AP` 已经写了台数（个），不是「只写口数没写台数」。
    let b: Vec<char> = s.chars().collect();
    for i in 0..b.len() {
        let is_ap = (b[i] == 'A' && b.get(i + 1) == Some(&'P'))
            || (b[i] == '面' && b.get(i + 1) == Some(&'板'));
        if !is_ap { continue; }
        let mut j = i;
        while j > 0 && (b[j - 1].is_whitespace() || b[j - 1] == '面' && false) { j -= 1; }
        if j > 0 && b[j - 1] == '个' { return false; }
    }
    !s.contains('台') || ap_followed_by_area(s)
}

/// round 464（review 462 P3-462-2）：句尾只有台数、没写设备（`30 台 AP，共 5 台`）。
/// 这段原来被静默丢掉——30 台 AP 的账照出，尾巴的 5 台一声不响。
/// 判据：去掉「共/合计/总共」后只剩数字 + 量词，没有设备词也没有口数。
fn tail_only_qty_seg(s: &str) -> bool {
    let mut rest = s.trim();
    for p in ["一共", "合计", "总共", "共"] {
        if let Some(t) = rest.strip_prefix(p) {
            rest = t.trim_start();
        }
    }
    rest.chars().any(|c| c.is_ascii_digit())
        && rest.chars().all(|c| {
            c.is_ascii_digit()
                || c.is_whitespace()
                || matches!(c, '台' | '只' | '套' | '块' | '条' | '对' | '根' | '箱' | '张' | '片')
        })
}

/// round 464（review 462 P3-462-3）：**读不出来的台数必须拒答，不许回落 1 台**。
///
/// 判词给的口径（§6）：「读得出」= 整段中文数字能被文法完整覆盖；「读不出」= 出现文法外字符
/// （廿/俩/壹/佰/〇/半/几/数）——那就说出读不出来，让人改成阿拉伯数字。
/// 现状是 `24 口交换机 廿台` 静默读成 1 台（349 元），少 19 台比拒答危险得多。
fn unreadable_cn_qty(t: &str) -> Option<String> {
    // round 466（review 465 P2-465-1 / P2-465-2 / P3-465-3）：上一版按**枚举字表**判——
    // 回扫时把 BAD/FUZZY 字无条件算进数字段。枚举法的代价是双向的，两轮实测各撞一次：
    //   漏 → `十来台`/`二十来台`/`百来台`/`几十来台`：「来」不在字表里，回扫右邻就是「来」，
    //        当场停住 → 静默按 1 台出 349 元（`百来台` 低估 100 倍）；
    //   误伤 → `剩余 2 台…`/`多余 2 台…`/`上 2 台…`：`余`/`上` 在字表里，且紧挨数字，
    //        被一并吃进数字段 → 能读的 2 台反被判成「读不出来」拒答。
    // 现在改成**数词段判据**：从量词往左只吃「数字 / 中文数位 / 十百千万 / 零 / 小数点 / 空格」，
    // 模糊字（几/数/多/来/余/上）只有在**数字或量级旁边**才算进数字段，否则当边界停住——
    // 「剩余 2 台」的「余」左边是「剩」不是数字，于是只读「2」；「十来台」的「来」左边是「十」，
    // 于是整段判为读不出。同一条规则顺带修好引用截断（P3-465-3：原来 `三十几台` 只引到「十几台」，
    // 因为「三」当时不在允许字里）——现在整段数字都进 token，客户能照抄回自己的原话。
    const UNITS: [char; 10] = ['台', '套', '对', '块', '条', '根', '箱', '只', '张', '片'];
    // 读不出的字：繁写数字、五以上大写（壹/贰/叁/肆…）、〇、半、口语「俩/仨」、廿/卅。
    const BAD: [char; 18] = [
        '廿', '卅', '俩', '仨', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖', '拾', '佰', '仟',
        '〇', '半',
    ];
    // 模糊字。注意 **`两` 既不是怪字也不是模糊字**（`两套`=2 台，是正常写法），它只在
    // `is_num` 里当数位用——上一版把它放进 BAD 就会把「两台」整句判成读不出，别再加回去。
    const FUZZY: [char; 6] = ['几', '数', '多', '来', '余', '上'];
    let is_num = |c: char| {
        c.is_ascii_digit()
            || matches!(
                c,
                '零' | '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '两'
            )
    };
    let is_mag = |c: char| matches!(c, '十' | '百' | '千' | '万');
    // 模糊字够不够格算进数字段（review 465 §6 的可证伪预测就按这四条判）。
    // round 467（review 466 P2-466-1）：判邻位前**先跳过空格**。上一版数词段回扫把空格当允许字
    // （所以 `20 万 台` 能读对），可锚点判定却拿**紧邻原字符**看——`上 百台` 里「上」右边一格
    // 是空格 → 判成「不是模糊量词」→ 整段当边界停住 → 静默出 100 台/34900（465 同句是拒答）。
    // 同一句只要在模糊字旁边敲个空格，判定就翻。中文报价单从 OCR / 招标文档 / Word 粘过来，
    // 字间夹空格是常态，不能靠「客户别敲空格」兜。两条语义对齐：段里折叠空格，锚点也折叠。
    // 「空格」是**任何空白**，不是只有 ASCII 半角那一个：招标文档里 `上　百台`（全角空格 U+3000）、
    // Excel 单元格里 `上\t百台` 都出现过。只认半角空格等于把同一族漏洞留给下一份文档。
    let is_gap = |c: char| c.is_whitespace();
    let left_ns = |b: &[char], p: usize| -> Option<char> {
        let mut i = p;
        while i > 0 {
            i -= 1;
            if !is_gap(b[i]) {
                return Some(b[i]);
            }
        }
        None
    };
    let right_ns = |b: &[char], p: usize| -> Option<char> {
        let mut i = p + 1;
        while i < b.len() {
            if !is_gap(b[i]) {
                return Some(b[i]);
            }
            i += 1;
        }
        None
    };
    let fuzzy_counts = |b: &[char], p: usize| -> bool {
        let left = left_ns(b, p);
        let right = right_ns(b, p);
        match b[p] {
            // 「上百 / 上千 / 上万」——上 只在量级前才是模糊量词；「上 2 台」的 上 是修饰语。
            '上' => right.is_some_and(|c| matches!(c, '百' | '千' | '万')),
            // 「百余台」——余 只在数字/量级之后才是「多出来」；「剩余 2 台」的 余 是词头。
            '余' => left.is_some_and(|c| is_num(c) || is_mag(c)),
            // 几 / 数 / 多 / 来：左右任一侧挨着数字或量级就算（「几十」「十几」「十来」「四十来」）；
            // 直接跟在量词前（「几台」「数台」）同样算——那也读不出确定数。
            _ => {
                left.is_some_and(|c| is_num(c) || is_mag(c))
                    || right.is_some_and(|c| is_mag(c) || UNITS.contains(&c))
            }
        }
    };
    let b: Vec<char> = t.chars().collect();
    for i in 0..b.len() {
        if !UNITS.contains(&b[i]) {
            continue;
        }
        let mut k = i;
        let mut hit = false;
        while k > 0 {
            let c = b[k - 1];
            if is_num(c) || c == '.' || is_gap(c) || is_mag(c) || BAD.contains(&c) {
                if BAD.contains(&c) {
                    hit = true;
                }
                k -= 1;
                continue;
            }
            if FUZZY.contains(&c) {
                if fuzzy_counts(&b, k - 1) {
                    hit = true;
                    k -= 1;
                    continue;
                }
                break; // 不构成数字段的词头（剩余/多余/上次/上 2 台）就地停住
            }
            break;
        }
        if hit {
            let tok: String = b[k..=i].iter().collect();
            return Some(tok.trim().to_string());
        }
        // round 467（review 466 P3-466-2）：`百米台` 这类「数字 + 不认识的修饰字 + 量词」，
        // 回扫第一步就撞在不认识的字上（米），hit=false，台数回落 1 台、349 元——静默。
        // 判词说现实里构造不出这种句子，但口径必须写明：量词左边紧挨的字不认识、
        // 而它左边几步之内确实有数字/量级 → 判「读不出」，不回落 1 台。
        // 收窄成「数字 + 恰好一个字 + 量词」：中间只能隔一个不认识的字，且它的左边紧挨数字/量级。
        // 放宽成「四步内找到数字」会误伤产品名词——`24个2.5G光模块 2台` 里「块」的左边是「模」、
        // 再左边是「光」，第四步才碰到「5」，于是整句被判读不出（round 467 自测就撞上了）。
        // 判词说这类真句子构造不出，兜底的边界就该窄到只兜它点名的那一种形状。
        // review 467 P3-467-2：这里原来写着 `left_ns(&b, i - 1)`——未知字与量词之间一夹空白，
        // `i-1` 还落在空档里，回看得到的不是「未知字左边那一格」，于是 `百米 台` 静默 1 台。
        // 同一个病在本轮主活（空格翻转判定）刚修过，兜底这一支却没跟着改，表里不一。
        // 现在先把「量词左边最近的非空白字」的**实际下标**求出来，再从它往左看一格。
        if let Some(j) = (0..i).rev().find(|&k| !is_gap(b[k])) {
            let c0 = b[j];
            let unknown = !(is_num(c0)
                || is_mag(c0)
                || c0 == '.'
                || BAD.contains(&c0)
                || FUZZY.contains(&c0));
            if unknown {
                if let Some(k) = (0..j).rev().find(|&k| !is_gap(b[k])) {
                    if is_num(b[k]) || is_mag(b[k]) {
                        // review 467 P3-467-3：引文原来从「最后一个数字字符」起引，
                        // `100 米台` 报成「0 米台」（P3-465-3 的截断同族）。
                        // 现在从数字段头起引，客户能照抄回自己的原话。
                        let mut s0 = k;
                        while s0 > 0 {
                            let q = b[s0 - 1];
                            if is_num(q) || is_mag(q) || q == '.' || is_gap(q) {
                                s0 -= 1;
                            } else {
                                break;
                            }
                        }
                        let tok: String = b[s0..=i].iter().collect();
                        return Some(tok.trim().to_string());
                    }
                }
            }
        }
    }
    None
}

/// round 465（review 464 P3）：`24 口交换机 20 万个` —— 「20 万个」既可能是 20 万个**端口**，
/// 也可能是 20 万台设备（写错了量词）。现状是两样都没读出来，静默按 1 台出 349 元。
/// 判据：数字 + 千/万 + 「个」，且「个」后面不是电/光/口/点/房/间（那是端口或点位，合法）；
/// 命中就拒答，问清是「20 万台」还是「20 万个电口」。
fn ambiguous_ge_units(t: &str) -> Option<String> {
    let ok_after: [char; 6] = ['电', '光', '口', '点', '房', '间'];
    let b: Vec<char> = t.chars().collect();
    for i in 0..b.len() {
        if b[i] != '个' {
            continue;
        }
        if i + 1 < b.len() && ok_after.contains(&b[i + 1]) {
            continue;
        }
        // 往左回扫数字串，必须同时含数字与「千/万」才算这种写法
        let mut k = i;
        let mut has_scale = false;
        let mut has_digit = false;
        while k > 0 {
            let c = b[k - 1];
            if c.is_ascii_digit() {
                has_digit = true;
                k -= 1;
            } else if matches!(c, '十' | '百' | '千' | '万') {
                if c == '千' || c == '万' {
                    has_scale = true;
                }
                k -= 1;
            } else if c == ' ' || c == '.' {
                k -= 1;
            } else {
                break;
            }
        }
        if has_scale && (has_digit || k < i) {
            let tok: String = b[k..=i].iter().collect();
            return Some(tok.trim().to_string());
        }
    }
    None
}

/// 段里「设备 + 逗号 + 纯端口尾巴」的拆分（round 522，闭 T28 P2-513-1 残余）。
///
/// `1 台网关，24 个电口` 原来整段并成一条，24 口直接记到网关头上——网关这个品类压根没有 24 电口的机器，
/// 三档全变「不可交付」且一句话都不说。按 T28 round 510 §3 的判据，这段口该走「候选唯一才挂」：
/// 拆出来之后本单有几台能接端口的设备一目了然，≥2 台就出声问、不替客户挑。
///
/// 只在 ①尾巴是纯端口（有口数、无设备词、无台数、无配件词）②头部有台数且有主机类设备词（交换机/
/// 网关/路由器/防火墙/OLT/机框/网桥）时拆。`机房 4 个光口，30 台 AP` 这类尾巴是设备的，不动。
fn split_port_tail(seg: &str) -> Option<(String, String)> {
    let cut = seg
        .char_indices()
        .filter(|(_, c)| *c == '，' || *c == ',')
        .map(|(i, _)| i)
        .last()?;
    // 逗号本身可能是 3 字节（`，`），按字符宽度跳过，不能 `+1`。
    let w = seg[cut..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
    let (head, tail) = (&seg[..cut], &seg[cut + w..]);
    let tail = tail.trim();
    let head = head.trim();
    if head.is_empty() || tail.is_empty() {
        return None;
    }
    let (cu, fi) = sum_ports(tail);
    if cu == 0 && fi == 0 {
        return None;
    }
    const ANY_DEV: [&str; 10] = ["交换机", "网关", "路由器", "防火墙", "OLT", "机框", "网桥", "AP", "服务器", "存储"];
    if ANY_DEV.iter().any(|d| tail.contains(d)) {
        return None;
    }
    const ACC: [&str; 8] = ["模块", "线缆", "跳线", "配线架", "光纤", "电源", "板卡", "授权"];
    if ACC.iter().any(|k| tail.contains(k)) {
        return None;
    }
    if qty_of(tail).is_some() {
        return None;
    }
    const HOST: [&str; 7] = ["交换机", "网关", "路由器", "防火墙", "OLT", "机框", "网桥"];
    if qty_of(head).is_none() || !HOST.iter().any(|d| head.contains(d)) {
        return None;
    }
    Some((head.to_string(), tail.to_string()))
}

/// round 529（D-666，用户 2026-12-14 拍板「先按库里接不接得了筛」）：
/// 品类能接多少口，决定「这口给谁」要不要问客户。
///
/// 事实层（`scripts/export_port_capacity.py` 从库导出）：网关全系最大 10 个电口、
/// 防火墙 20、交换机 48——把网关算成一个候选，客户就得多答一轮「24 口给谁」，
/// 答不出来这 24 口就白丢。装了这张表，解析层先剔掉**物理上接不了**的行，只剩一台就直接挂。
/// **表里查不到的品类 = 未知 = 不剔人**（宁可多问一句，也不许把可能接得了的排除掉）。
#[derive(Default, Clone, Debug)]
pub struct PortCapacity {
    max: std::collections::BTreeMap<(String, String), f64>,
}

impl PortCapacity {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("读不了 {}：{e}", path.display()))?;
        let mut max = std::collections::BTreeMap::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || (i == 0 && line.starts_with("class")) {
                continue;
            }
            let mut it = line.split('\t');
            let (Some(c), Some(slot), Some(v)) = (it.next(), it.next(), it.next()) else {
                return Err(format!("第 {} 行不是三列：{line}", i + 1));
            };
            let v: f64 = v.trim().parse().map_err(|_| format!("第 {} 行上限不是数字：{line}", i + 1))?;
            max.insert((c.trim().to_string(), slot.trim().to_string()), v);
        }
        Ok(Self { max })
    }

    /// round 542（收 T28 P3-529-2）：这个品类**有没有**该槽位的登记。
    ///
    /// 「没登记」与「登记了但不够」是两件事：网关 23 款里 `fiber_ports` 一条都没有，
    /// 于是「1 台网关，24 个光口」被当成「接得了」直接贴上去出价（321/520/520）。
    /// 缺键只能算**不知道**，不能算「能接」。
    pub fn has(&self, class: &str, slot: &str) -> bool {
        self.max.contains_key(&(class.to_string(), slot.to_string()))
    }

    /// 这个品类能不能接 `n` 个该槽位的口。查不到品类 → `true`（不剔人）。
    /// **注意**：这里只回答「够不够」，不回答「知不知道」；要区分请先调 `has`。
    pub fn can_host(&self, class: &str, slot: &str, n: f64) -> bool {
        match self.max.get(&(class.to_string(), slot.to_string())) {
            Some(&cap) => cap + 1e-9 >= n,
            None => true,
        }
    }

    /// 空表 = 没配能力表 = 旧行为（不剔人）。
    pub fn is_empty(&self) -> bool {
        self.max.is_empty()
    }

    /// 该品类该槽位的上限（给「库里最大只有 X 口」这类话术用）。
    pub fn ceiling(&self, class: &str, slot: &str) -> Option<f64> {
        self.max.get(&(class.to_string(), slot.to_string())).copied()
    }
}

/// round 579：把「摄像头 / 监控 / 门禁 / 话机」这类**受电终端**的小句从整句里摘出去。
///
/// 原来 `20台摄像头，每台8W，24口PoE交换机2台` 会把摄像头的 20 当成交换机台数，
/// 出「20 台 × 每台 24 口 = 480 口」——终端数量和设备数量混成一个数。
/// 摘掉终端小句后，剩下的交换机小句自己带台数（2 台），不再被终端台数顶掉。
/// 返回（剩下的句子，终端功率说明）。
/// round 581：「共 3 层，每层 24 口交换机 2 台」这类**层数 × 每层台数**的写法。
///
/// 原实现只读「2 台」，3 层完全不参与——三层楼只配两台交换机，静默欠配一半以上。
/// 只认「每层」+ 明确的层数（`共 3 层` / `3 层楼` / `1-3 层`），且全句只有一处「每层」才乘；
/// 「三层交换机」是设备品类，不是楼层，层数判据里只认阿拉伯数字，避免误伤。
fn floor_multiplier(text: &str) -> Option<(String, String)> {
    if !text.contains("每层") {
        return None;
    }
    // 层数：共 N 层 / N 层楼 / a-b 层（含 a、b 两端）
    let chars: Vec<char> = text.chars().collect();
    let mut layers: Option<u64> = None;
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let first: u64 = chars[start..i].iter().collect::<String>().parse().ok()?;
            // 区间：1-3 层
            if i + 1 < chars.len() && (chars[i] == '-' || chars[i] == '~') && chars[i + 1].is_ascii_digit() {
                let mut j = i + 1;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                let second: u64 = chars[i + 1..j].iter().collect::<String>().parse().ok()?;
                if second > first && j < chars.len() && chars[j] == '层' {
                    layers = Some(second - first + 1);
                    break;
                }
                i = j;
                continue;
            }
            // 共 N 层 / N 层楼
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            if j < chars.len() && chars[j] == '层' {
                let after = chars.get(j + 1).copied().unwrap_or(' ');
                let before_has_gong = chars[..start].iter().collect::<String>().ends_with('共');
                if before_has_gong || after == '楼' || after == '建' {
                    layers = Some(first);
                    break;
                }
            }
            continue;
        }
        i += 1;
    }
    let layers = layers?;
    if layers < 2 {
        return None;
    }
    let segs: Vec<&str> = text
        .split(['，', ',', '；', ';'])
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .collect();
    let per: Vec<&str> = segs.iter().copied().filter(|x| x.contains("每层")).collect();
    if per.len() != 1 {
        return None;
    }
    let seg = per[0];
    // 台数：本段最后一个「台」前面的数字
    let sc: Vec<char> = seg.chars().collect();
    let t_end = sc.iter().rposition(|c| *c == '台')?;
    let mut d = t_end;
    while d > 0 && sc[d - 1].is_ascii_digit() {
        d -= 1;
    }
    let qty: u64 = if d == t_end {
        // 中文数字（`每层一台`）：只认 一~十，别的写法不猜
        let cn = if t_end > 0 { sc[t_end - 1] } else { ' ' };
        match cn {
            '一' => 1,
            '二' | '两' => 2,
            '三' => 3,
            '四' => 4,
            '五' => 5,
            '六' => 6,
            '七' => 7,
            '八' => 8,
            '九' => 9,
            '十' => 10,
            _ => return None,
        }
    } else {
        sc[d..t_end].iter().collect::<String>().parse().ok()?
    };
    if qty == 0 {
        return None;
    }
    let total = qty * layers;
    // 改写这一段：只保留「每层」之后的部分（`2台24口交换机`），把台数换成总数。
    // 原来从整段里倒着砍「层」字，`1-3层每层2台…` 会砍到「每层」自己身上，改出「1-3层每6台」。
    let per_k = seg.find("每层")? + "每层".chars().map(|c| c.len_utf8()).sum::<usize>();
    let rest: Vec<char> = seg[per_k..].chars().collect();
    let rt = rest.iter().rposition(|c| *c == '台')?;
    let mut rd = rt;
    while rd > 0 && rest[rd - 1].is_ascii_digit() {
        rd -= 1;
    }
    let head: String = rest[..rd].iter().collect();
    let tail: String = rest[rt..].iter().collect();
    let new_seg = format!("{head}{total}{tail}");
    let others: Vec<&str> = segs
        .iter()
        .copied()
        .filter(|x| !x.contains("每层") && !is_floor_only(x))
        .collect();
    let mut out = others.join("，");
    if !out.is_empty() {
        out.push('，');
    }
    out.push_str(&new_seg);
    Some((
        out,
        format!(
            "「{}」按 {layers} 层 × 每层 {qty} 台 = {total} 台读（层数写法按乘法算；若有楼层不需要设备请改写成逐层台数）",
            clip(text, 26)
        ),
    ))
}

/// 只描述楼层数的片段（`共3层`、`3层楼`），不携带设备信息。
fn is_floor_only(seg: &str) -> bool {
    let s = seg.trim();
    if !s.contains('层') {
        return false;
    }
    s.chars().all(|c| {
        c == '层' || c == '楼' || c == '共' || c == ' ' || c == '-' || c == '~' || c.is_ascii_digit()
    })
}

/// 受电终端的台数与每台功率（`20台摄像头，每台8W` → (20, 8)）。
/// 只在写明了「N 台/个 + 终端词」时给台数，`每台8W` 这类没有台数的段落不参与。
fn terminal_qty_watts(text: &str) -> (Option<u64>, Option<f64>) {
    const TERMINALS: [&str; 8] = [
        "摄像头", "摄像机", "监控", "门禁", "话机", "电话机", "传感器", "读卡器",
    ];
    const DEVICES: [&str; 10] = [
        "交换机", "路由器", "防火墙", "网关", "AP", "无线", "OLT", "ONU", "机框", "网桥",
    ];
    let segs: Vec<&str> = text
        .split(['，', ',', '；', ';'])
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .collect();
    let is_terminal =
        |x: &str| TERMINALS.iter().any(|k| x.contains(k)) && !DEVICES.iter().any(|k| x.contains(k));
    // 终端台数：只认「N 台/个 + 终端词」这一段里的数（`每台8W` 这种没有台数的段不算）。
    let mut qty: Option<u64> = None;
    for seg in segs.iter().filter(|x| is_terminal(x)) {
        if !seg.contains("台") && !seg.contains("个") {
            // 没有量词的段落不提供台数，落到下面的数字扫描
        }
        let chars: Vec<char> = seg.chars().collect();
        for i in 0..chars.len() {
            if chars[i] == '台' || chars[i] == '个' {
                let mut start = i;
                while start > 0 && chars[start - 1].is_ascii_digit() {
                    start -= 1;
                }
                if start < i {
                    if let Ok(n) = chars[start..i].iter().collect::<String>().parse::<u64>() {
                        qty = Some(n);
                        break;
                    }
                }
            }
        }
        if qty.is_some() {
            break;
        }
    }
    // 每台功率：`每个8W` / `每台 8W` / `单台8W`。
    let mut watts: Option<f64> = None;
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i] == 'W' || chars[i] == 'w' {
            let mut start = i;
            while start > 0 && (chars[start - 1].is_ascii_digit() || chars[start - 1] == '.') {
                start -= 1;
            }
            if start < i {
                let num: String = chars[start..i].iter().collect();
                let before: String = chars[..start].iter().take(start).skip(start.saturating_sub(3)).collect();
                if before.contains('每') || before.contains('单') {
                    if let Ok(w) = num.parse::<f64>() {
                        watts = Some(w);
                        break;
                    }
                }
            }
        }
    }
    if !segs.iter().any(|x| is_terminal(x)) {
        return (None, None);
    }
    (qty, watts)
}

/// 客户自己写明的 AP 台数与每台功率（`12 台 AP，每台 30 W` → (12, 30)）。
///
/// round 589（用户 2026-12-15 拍板「只出声、不改预算」）：这两个数**不进 `poe_load_w`**，
/// 只交给配单页和所选机型的受电参数比对——机型参数仍是预算口径，
/// 差得多就红字提示客户复核，不许拿客户没写过的低功率去证明「预算够」。
pub fn stated_ap_load(text: &str) -> Option<(u64, f64)> {
    let chars: Vec<char> = text.chars().collect();
    // 台数：数字 + 台/个 + （修饰语）AP/无线
    let mut qty: Option<u64> = None;
    for i in 0..chars.len() {
        if chars[i] != '台' && chars[i] != '个' {
            continue;
        }
        let mut st = i;
        while st > 0 && chars[st - 1].is_ascii_digit() {
            st -= 1;
        }
        if st == i {
            continue;
        }
        // 「台/个」后面必须**紧跟** AP（允许「无线 / 双频 / 吸顶」这类修饰语）。
        // 只看「后 9 个字里含 AP」会把 `24口PoE交换机2台，接12个AP` 的「2 台」当成 AP 台数（踩过）。
        let after: String = chars[i + 1..(i + 9).min(chars.len())].iter().collect();
        let mut after = after.trim_start();
        loop {
            // 只剥修饰语，别把「无线AP」整体剥掉——那样 `4个无线AP` 的 AP 也没了。
            let up = ["无线", "双频", "吸顶", "面板", "放装", "室内", "室外", "千兆", "万兆", "Wi-Fi"];
            match up.iter().find_map(|m| after.strip_prefix(*m)) {
                Some(t) => after = t.trim_start(),
                None => break,
            }
        }
        let before_qty: String = chars[..st].iter().collect();
        let ap_before = before_qty.trim_end().ends_with("AP")
            || before_qty.trim_end().ends_with("接入点");
        if after.starts_with("AP") || after.starts_with("接入点") || ap_before {
            if let Ok(n) = chars[st..i].iter().collect::<String>().parse::<u64>() {
                qty = Some(n);
                break;
            }
        }
    }
    let qty = qty?;
    // 每台功率：`每台/每个/单台 X W`
    let mut per: Option<f64> = None;
    for i in 0..chars.len() {
        if chars[i] != 'W' && chars[i] != 'w' {
            continue;
        }
        let mut st = i;
        while st > 0 && (chars[st - 1].is_ascii_digit() || chars[st - 1] == '.') {
            st -= 1;
        }
        if st == i {
            continue;
        }
        let from = st.saturating_sub(6);
        let before: String = chars[from..st].iter().collect();
        if before.contains('每') || before.contains('单') {
            if let Ok(w) = chars[st..i].iter().collect::<String>().parse::<f64>() {
                per = Some(w);
                break;
            }
        }
    }
    Some((qty, per?))
}

/// 客户自己写明的受电终端负载（`20 台摄像头，每台 8 W` → 160）。
pub fn stated_terminal_load(text: &str) -> Option<f64> {
    match terminal_qty_watts(text) {
        (Some(q), Some(w)) => Some(q as f64 * w),
        _ => None,
    }
}

/// 整句只写了受电终端、没写设备时的说明：`20 台摄像头、每台 8 W = 160 W`。
fn terminal_load_summary(text: &str) -> Option<String> {
    let (q, w) = terminal_qty_watts(text);
    match (q, w) {
        (Some(q), Some(w)) => Some(format!(
            "这段只写了受电终端：{q} 台、每台 {w} W，PoE 需求合计 {:.0} W",
            q as f64 * w
        )),
        (Some(q), None) => Some(format!("这段只写了受电终端 {q} 台，每台功率没写")),
        _ => None,
    }
}

fn strip_terminal_clauses(text: &str) -> Option<(String, Option<String>)> {
    const TERMINALS: [&str; 8] = [
        "摄像头", "摄像机", "监控", "门禁", "话机", "电话机", "传感器", "读卡器",
    ];
    const DEVICES: [&str; 10] = [
        "交换机", "路由器", "防火墙", "网关", "AP", "无线", "OLT", "ONU", "机框", "网桥",
    ];
    let segs: Vec<&str> = text
        .split(['，', ',', '；', ';'])
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .collect();
    if segs.len() < 2 {
        return None;
    }
    let is_terminal =
        |x: &str| TERMINALS.iter().any(|k| x.contains(k)) && !DEVICES.iter().any(|k| x.contains(k));
    if !segs.iter().any(|x| is_terminal(x)) {
        return None;
    }
    let (qty, watts) = terminal_qty_watts(text);
    let kept: Vec<&str> = segs.iter().copied().filter(|x| !is_terminal(x)).collect();
    if kept.is_empty() {
        return None;
    }
    let mut note = String::new();
    if let (Some(q), Some(w)) = (qty, watts) {
        note = format!(
            "受电终端 {q} 台、每台 {w} W：PoE 需求按 {:.0} W 计（假设每台都接在 PoE 口上；有自供电的要扣掉）",
            q as f64 * w
        );
    } else if let Some(q) = qty {
        note = format!("受电终端 {q} 台（功率没写，PoE 预算按库内机型自带值核）");
    }
    Some((
        kept.join("，"),
        if note.is_empty() { None } else { Some(note) },
    ))
}

pub fn bom_layers(text: &str) -> Option<(Vec<Value>, Vec<String>)> {
    bom_layers_with_capacity(text, &PortCapacity::default())
}

/// D-869：客户已经明写「N 台 PoE 交换机」且同单写了 AP 台数时，不再把交换机挂成
/// 「端口待定 / 不参与计价」——按 AP 总数 ÷ 台数算出每台至少需要的 PoE 电口数，
/// 落成 copper_ports / poe 两条硬约束，直接进入选型与计价。
fn resolve_pending_poe_switches(lines: &mut Vec<Value>, notes: &mut Vec<String>) {
    let aps: u64 = lines
        .iter()
        .filter(|l| l.get("class").and_then(|v| v.as_str()) == Some("ap"))
        .filter_map(|l| l.get("qty").and_then(|v| v.as_u64()))
        .sum();
    if aps == 0 {
        return;
    }
    let idxs: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            l.get("pending_spec").and_then(|v| v.as_bool()) == Some(true)
                && l.get("class").and_then(|v| v.as_str()) == Some("switch")
                && l.get("label")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.to_ascii_lowercase().contains("poe"))
        })
        .map(|(i, _)| i)
        .collect();
    if idxs.is_empty() {
        return;
    }
    let total_qty: u64 = idxs
        .iter()
        .filter_map(|&i| lines[i].get("qty").and_then(|v| v.as_u64()))
        .sum::<u64>()
        .max(1);
    let per = aps.div_ceil(total_qty).max(1);
    let resolved_label = format!("PoE 接入交换机（按 {aps} 台 AP 自动定端口）");
    for &i in &idxs {
        if let Some(obj) = lines[i].as_object_mut() {
            obj.remove("pending_spec");
            obj.remove("pricing");
            obj.insert("label".into(), json!(resolved_label));
            let hard = obj.entry("hard".to_string()).or_insert_with(|| json!([]));
            if let Some(arr) = hard.as_array_mut() {
                if !arr.iter().any(|h| h.get("slot").and_then(|v| v.as_str()) == Some("copper_ports")) {
                    arr.push(json!({"slot": "copper_ports", "at_least": per}));
                }
                if !arr.iter().any(|h| h.get("slot").and_then(|v| v.as_str()) == Some("poe")) {
                    arr.push(json!({"slot": "poe", "at_least": per}));
                }
            }
        }
    }
    notes.retain(|n| !(n.contains("未定价") && (n.contains("PoE") || n.contains("poe"))));
    notes.push(format!(
        "「PoE 接入交换机」按 {aps} 台 AP 自动定端口：{total_qty} 台每台至少 {per} 个 PoE 电口，已进入选型与计价（不再待定）"
    ));
}

pub fn bom_layers_with_capacity(
    text: &str,
    cap: &PortCapacity,
) -> Option<(Vec<Value>, Vec<String>)> {
    // D-251：「8+2 口」按第一个数 8 口算，只改写解析副本，不改调用方标题。
    let rewritten = rewrite_plus_port_spec(text);
    let text = rewritten.as_str();
    // round 644（T28 r67 观察项）：混合句里否定设备的小句先摘掉再按层解析，
    // 否则否定句的台数会被整句读走（`不需要防火墙 2台，需要交换机 4个电口` → switch ×2）。
    let (clean, neg_notes) = strip_negated_device_clauses(text);
    let mut r = if neg_notes.is_empty() {
        bom_layers_core(text, cap, true)?
    } else {
        let mut r = bom_layers_core(&clean, cap, true)?;
        for note in neg_notes.into_iter().rev() {
            if !r.1.contains(&note) {
                r.1.insert(0, note);
            }
        }
        r
    };
    // round 607（T28 r12 挂账 2）：`光纤跳线 / 配线架 / 收发器` 在 `ports_in` 里被跳过、
    // 不再落光口硬约束；但跳过不能静默——这里统一补一句，客户才知道那几个数字去哪了。
    // 只加在 pub 包装上（内部递归走 `bom_layers_core`），不会重复。
    if let Some((w, _)) = fiber_accessory_word(text) {
        let shown = fiber_accessory_shown(text, &w);
        let note = format!(
            "「{shown}」是耗材/配件，不是端口需求——已不计入端口数（配主机时随附；若要单独采购请另列一行说明数量）"
        );
        if !r.1.contains(&note) {
            r.1.push(note);
        }
    }
    resolve_pending_poe_switches(&mut r.0, &mut r.1);
    Some(r)
}

/// round 595（D-729）：`allow_subset` 只在这里用来**防止自递归**——
/// 分项台数超过总数时不能拆，要退回原句解析，而原句解析正是本函数；
/// 关掉开关再进来一次，既拿到原句结果，又不会无限递归。
fn bom_layers_core(
    text: &str,
    cap: &PortCapacity,
    allow_subset: bool,
) -> Option<(Vec<Value>, Vec<String>)> {
    let mut needs_storage_drive = false;
    // round 465（review 464 P2-464-1）：`几十台` / `上百台` 这类给不出确定台数的写法，
    // 原来走分层路径时**绕过了 `to_demand` 的拒答**——`24 口交换机 几十台` 直接出 10 台/3490 元。
    // 台数读不出就没有「按层清单」这回事：这里返回 None，把这句话交回 `to_demand`，
    // 由它统一出一句「台数写法认不出来」（一条判据、一个出口，不再各走各的）。
    // round 500（T28 P2-497-2）：守卫原先跑在 `expand_fuzzy_qty` 之前，于是「X百来台」这类
    // 可按下限读出的写法在改写前就被判死。先改写副本、再判守卫。
    // round 610（T28 R16-1）：`24口光纤配线架` 这类先抹掉数字，别让配线架的口数变成端口需求。
    let text_stripped = strip_fiber_accessory_qty(text);
    // D-251：「8+2 口」按第一个数 8 口算（只用于解析，不改原句/标题）。
    let text_rewritten = rewrite_plus_port_spec(&text_stripped);
    let text: &str = &text_rewritten;
    let (guard_text, _) = expand_fuzzy_qty(text);
    if unreadable_cn_qty(&guard_text).is_some() {
        return None;
    }
    // round 572：「交换机5台，其中2台48口，3台24口」这种「总数 + 其中分项」。
    // 以前整句只出一个「5 台 ≥48 口」：3 台 24 口被抬成 48 口（白花钱），24 口那档整段消失。
    // 分项台数正好等于总数就改写成「48口交换机2台，24口交换机3台」交给既有按层解析。
    if let Some((clauses, pending, note)) = subset_port_split(text).filter(|_| allow_subset) {
        // round 595（D-729）：分项台数加起来超过总数（`交换机3台，其中2台48口，3台24口`，
        // 2+3=5 > 3）——客户写自相矛盾了。以前 `subset_port_split` 直接 `return None`，
        // 整句回去走主循环，读成「3 台 ≥48 口」：24 口那档一个字不留、一句提示没有，
        // 还按更贵的那档配。现在返回空切分 + 一句矛盾提示，按原句解析并把提示带出去。
        if clauses.is_empty() && pending.is_none() {
            let (lines, mut notes) = bom_layers_core(text, cap, false)?;
            notes.insert(0, note);
            return Some((lines, notes));
        }
        // 逐句单独解析再拼：两段同品类一起走，第二段的口数会串到第一段上（本轮实测）。
        let mut lines: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = vec![note];
        for c in &clauses {
            match c {
                Seed::Clause(text) => {
                    match bom_layers_with_capacity(text, cap) {
                        Some((mut l, mut n)) => {
                            lines.append(&mut l);
                            notes.append(&mut n);
                        }
                        // round 596：拆出来的单句自己成不了层（例：`4口交换机1台` 低于库内最小档），
                        // 以前 `?` 让整次拆行返回 None——4 口那档无声消失、只剩 24 口。
                        // 客户写的口数不能因此丢：按已知口数直接建一行。
                        None => {
                            // 本句是这里自己拼出来的 `{口数}{介质}{设备名}{台数}台`，
                            // 直接按这个形状取数，不依赖 `sum_ports`（4 口会被它当噪声丢掉）。
                            let digits: String =
                                text.chars().take_while(|c| c.is_ascii_digit()).collect();
                            let ports: u64 = digits.parse().unwrap_or(0);
                            let fiber = text[digits.len()..].starts_with("光口");
                            let q = qty_of(text).unwrap_or(1) as u64;
                            let slot = if fiber { "fiber_ports" } else { "copper_ports" };
                            if ports > 0 {
                                lines.push(json!({
                                    "label": text.replace(&format!("{q}台"), ""),
                                    "class": "switch",
                                    "qty": q,
                                    "hard": [{"slot": slot, "at_least": ports}],
                                    "expect": [],
                                    "port_basis": null,
                                }));
                            }
                        }
                    }
                }
                Seed::Line { label, qty, slot, ports } => {
                    lines.push(json!({
                        "label": label,
                        "class": "switch",
                        "qty": qty,
                        "hard": [{"slot": slot, "at_least": ports}],
                        "expect": [],
                        "port_basis": null,
                    }));
                }
            }
        }
        // 分项只写了其中几台、其余端口没写：按台数占位，不猜端口、不参与计价。
        if let Some((dev, rest)) = pending {
            lines.push(json!({
                "label": dev,
                "class": "switch",
                "qty": rest,
                "hard": [],
                "expect": [],
                "port_basis": null,
                "pending_spec": true,
                "pricing": "excluded",
            }));
            notes.push(format!(
                "其余 {rest} 台的端口没写：先按台数占位、不参与计价；补一句「其余 {rest} 台 24 口」就能一并配"
            ));
        }
        return Some((lines, notes));
    }
    // round 466（review 465 Q1 ②）：这道守卫原来只挂在 `to_demand`，分层路径接走句子后
    // `交换机 24 口 2 台；20 万个` 直接出 349 元、`20 万个` 无声消失。同一道守卫两处都挂。
    if ambiguous_ge_units(text).is_some() {
        return None;
    }
    // round 581：层数 × 每层台数（`共3层，每层24口交换机2台` → 6 台）。
    if let Some((rewritten, fnote)) = floor_multiplier(text) {
        let (mut lines, mut notes) = bom_layers_with_capacity(&rewritten, cap)?;
        notes.push(fnote);
        return Some((lines, notes));
    }
    // round 579：终端小句摘掉再解析（`20台摄像头，每台8W，24口PoE交换机2台` 的 20 不是交换机台数）。
    if let Some((bare, tnote)) = strip_terminal_clauses(text) {
        let (mut lines, mut notes) = bom_layers_with_capacity(&bare, cap)?;
        if let Some(n) = tnote {
            notes.push(n);
        }
        return Some((lines, notes));
    }
    // round 577：并列两种裸口数（`24口和48口各若干`）——没说是每台都要还是分开配。
    // 累加会变成每台 72 口，取第一个又是瞎猜；两样都不能干，交回 to_demand 统一问客户。
    if bare_alt_ports(text) {
        return None;
    }
    // round 547（T28 P2-NLQ-量）：每段都写了台数和设备的句子（`办公楼10台无线AP，厂房10台无线AP`），
    // 走分层路径时原来整句被当成**一层**、台数只取第一个，第二段整段消失（写 20 也只配 10）。
    // 这种形状不需要再猜层次：一段就是一层，各自解析后按层拼起来。
    if let Some(segs) = qty_device_segments(text) {
        let mut lines: Vec<Value> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        for seg in &segs {
            // round 573：`48个电口接入交换机2台` / `接入交换机48口2台` 交给 `to_demand`
            // 会按「合计 48 ÷ 2 台 = 每台 24」读，和单独一句的读法相反（多段清单里必现，
            // 结果是欠配）。先统一成「48口接入交换机2台」，两处读法一致。
            let canon = canon_port_phrase(seg);
            let d = digest(&canon);
            let v = to_demand(&d, &canon).ok()?;
            let before = lines.len();
            if let Some(a) = v["lines"].as_array() {
                lines.extend(a.iter().cloned());
            }
            // 层名带上段里的地点/用途（`办公楼10台无线AP` → 「办公楼 无线AP」）：
            // 两段都叫「无线覆盖」时分不清哪层是楼里、哪层是厂房。
            // round 549：段里带端口时（`办公楼10台24口交换机`）只抹数字会剩下「办公楼口交换机」，
            // 数字后面那个量词/口数一起抹掉，才读得出是人写的层名。
            // 层名从归一口径里取（round 573）：`48个电口接入交换机2台` 里那句「个电口」
            // 抹完数字会剩成「个电口接入交换机」，读起来不像人写的层名。
            let named = canon_port_phrase(seg)
                .chars()
                .fold(String::new(), |mut acc, c| {
                    if c.is_ascii_digit() {
                        // 数字照吃，且连吃整个数字串
                        acc.push('\u{0}');
                    } else if c == '台' || c == '口' || c == '、' {
                        // 量词与口数单位不进口语化的层名
                        if !acc.ends_with('\u{0}') {
                            acc.push(c);
                        }
                    } else {
                        acc.push(c);
                    }
                    acc
                });
            let named = named.replace('\u{0}', "");
            let named = named.trim().to_string();
            if !named.is_empty() && lines.len() == before + 1 {
                if let Some(l) = lines.last_mut() {
                    l["label"] = json!(named);
                }
            }
            if let Some(a) = v["parse_notes"].as_array() {
                notes.extend(a.iter().filter_map(|n| n.as_str().map(str::to_string)));
            }
        }
        let total: f64 = lines.iter().filter_map(|l| l["qty"].as_f64()).sum();
        notes.insert(
            0,
            format!(
                "这句被逗号切成了 {} 段，每段各写了台数和设备（{}），按段各算一层、合计 {:.0} 台",
                segs.len(),
                segs.join(" / "),
                total
            ),
        );
        return Some((lines, notes));
    }
    // D-494：只写了数量的段（「1台」「2 台」）是上一段的尾巴，要并回去，不能丢。
    // 真实清单按行写时就是「名称 规格」换行「1台」——丢掉尾巴，整行就没有台数，
    // 等于整行没写，9 行的整网清单会被判成「只有 1 层」。
    let mut segs: Vec<String> = Vec::new();
    // round 512：被「一句里两样设备」拆出来的段——这些段没有逗号、也没有「再要」，
    // 但同样是「库里有、只是没写端口数」的形状，必须和「再要」那段共用同一个窄口子。
    let mut compound_pieces: std::collections::HashSet<String> = std::collections::HashSet::new();
    // round 487（review 486 Q1）：改写只作用于解析副本，层名/标题必须来自原文
    let mut origs: Vec<String> = Vec::new();
    // round 487（review 486 P3-486-1）：分层路径的段文本仍是原文，段内「N 个」没被改写——
    // `九个 24 口交换机，20 台 AP` 于是按 1 台占位、还提示「没写台数」。入口与每段各做一次。
    // 拆段仍用原文（层名要来自原文），段内解析各自改写
    // round 503（T28 P2-499-2 同族）：`要 2 台 24 口交换机 再要 1 台网关` 里没有逗号，
    // 「再要」后面那台网关整段消失、零提示。这里把「再要」当成显式分段词（它语义就是「另加一样」）。
    // 只替换「再要」——「还要」常接同一台的端口要求（`…还要 24 个电口`），拆它会拆坏。
    // round 505（T28 P2-503-1）：`再要` 后面如果只是端口要求（`再要 24 个电口`），
    // 它是同一台的规格，不是另一样设备——一律替换会把它拆出去、端口槽静默消失。
    // 只在「`再要` 后一段里确实带台数」时才当分段词。
    let had_zaiyao = text.contains("再要");
    let clause_text = {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(i) = rest.find("再要") {
            let (head, tail) = rest.split_at(i);
            out.push_str(head);
            let after = &tail["再要".len()..];
            // round 506（T28 P2-505-1）：原来只看「后 16 字里有没有台」，会跨到后文另一段
            // （`再要 24 个电口 给 3 台服务器` 把 3 台挪成交换机）。现在三条限制：
            // ① 窗口到下一个分隔（，,；;。 或下一个「再要」）为止；② 窗口以「纯端口」开头就不拆；
            // ③ 必须出现「台 + 设备词」才算另一样设备。
            const DEV: [&str; 13] = ["交换机", "路由器", "防火墙", "网关", "OLT", "机框", "AP", "面板", "服务器", "存储", "网桥", "无线接入点", "无线AP"];
            let window: String = after
                .chars()
                .take_while(|c| !matches!(c, '，' | ',' | '；' | ';' | '。'))
                .take(16)
                .collect();
            let wc: Vec<char> = window.chars().collect();
            // ② 以端口数开头（`24 个电口` / `24 口`）→ 是同一台的端口要求
            let mut k = 0usize;
            while k < wc.len() && wc[k].is_whitespace() { k += 1; }
            let mut digits = 0;
            while k < wc.len() && wc[k].is_ascii_digit() { k += 1; digits += 1; }
            let port_first = digits > 0 && {
                let mut j = k;
                while j < wc.len() && wc[j].is_whitespace() { j += 1; }
                let mut j2 = j;
                if j2 < wc.len() && wc[j2] == '个' { j2 += 1; }
                while j2 < wc.len() && wc[j2].is_whitespace() { j2 += 1; }
                matches!(wc.get(j2), Some('电') | Some('光') | Some('口'))
            };
            // ③ 「台」后紧跟设备词
            let tai_then_dev = wc.iter().enumerate().any(|(idx, c)| {
                if *c != '台' { return false; }
                let tail: String = wc[idx + 1..(idx + 5).min(wc.len())].iter().collect();
                let tail = tail.trim_start();
                DEV.iter().any(|d| tail.starts_with(d))
            });
            // round 513（T28 P2-506-3）：`再要 24 个电口` 这种纯端口尾巴也要单独切出来——
            // 切出来之后才谈得上「本单有几台候选」，否则它会被并进前一台设备的段里、
            // 那台设备自动多出 24 口（`…再要 1 台网关 再要 24 个电口` 就是这么让网关吃掉的）。
            // 前提是前面已经写过台数（说明确实已有设备），防止 `再要 24 个电口` 开头就切开。
            let has_prior_device = head.contains('台');
            if (window.contains('台') && tai_then_dev && !port_first) || (port_first && has_prior_device) {
                out.push('；');
            } else {
                out.push_str("再要");
            }
            rest = after;
        }
        out.push_str(rest);
        out
    };
    let (split_text, comma_split) = split_comma_layers(&clause_text);
    let mut fuzzy_notes: Vec<String> = Vec::new();
    // round 615（T28 r19 §6）：只有配件、没有设备的段，整段进「另需采购」并保留台数。
    let mut accessory_oos: Vec<(String, u64)> = Vec::new();
    for raw0 in split_text.split(['；', ';', '\n', '。']) {
        // round 616：设备与配件写在同一个逗号段里（`交换机1台，48口LC光纤配线架2架`）时，
        // 先把配件那半截切出去进「另需采购」，剩下的设备半截照常往下走。
        // 不切的话整段既没端口又带设备词，会被当成「另需采购」，等于把交换机报成配线架。
        let mut owned = raw0.to_string();
        {
            // round 632（T28 r37 观察项②）：`AP 2台，24个理线架` 的 AP 台数写在设备后面，
            // 原来这里不认 AP / 无线，整段被当配件吞掉；把 AP / 无线也认成设备词。
            let has_dev = [
                "交换机", "路由器", "防火墙", "网关", "OLT", "机框", "无线接入点",
            ]
            .iter()
            .any(|d| owned.contains(d))
                || ap_word(&owned)
                || owned.contains("无线");
            if has_dev {
                // round 618（T28 R22-1）：一段里可能写了不止一个配件，循环摘干净——
                // 留一个带「光纤」的配件词在段里，前面的电口就会被带成光口。
                let mut cut = false;
                while let Some((name, qty, rest)) = split_accessory_clause(&owned) {
                    accessory_oos.push((name, qty));
                    if rest == owned {
                        break;
                    }
                    owned = rest;
                    cut = true;
                }
                if cut {
                    // round 617（T28 R21-3）：设备那半截没写台数时，这一段在 bom 里产不出层，
                    // 整句退回自由文本——配件台数静默消失。按单台补上，与单句 `24口交换机` 同口径。
                    if !owned.is_empty() && qty_of(&owned).is_none() {
                        owned.push_str(" 1台");
                    }
                }
            }
        }
        let raw: &str = owned.as_str();
        // round 615（T28 r19 §6）：配件段整段被抹掉后既不出层、也不进「另需采购」，
        // 客户写的「2 架 / 10 架」凭空消失（D-390：没写端口数的行也不许整行丢）。
        // 只在这一段**没有设备词**时走这条：`…交换机…光纤配线架` 同段的情况由上面先切走。
        {
            let has_device = [
                "交换机", "路由器", "防火墙", "网关", "OLT", "机框", "无线接入点",
                "无线AP", "面板", "服务器", "存储", "网桥",
            ]
            .iter()
            .any(|d| raw.contains(d))
                || ap_word(raw)
                || raw.contains("无线");
            // 段里还带端口需求（`24口LC光纤配线架，24个电口` 合并成一段时）就别整段当配件——
            // 那 24 个电口是客户要的口，走正常解析，配件由 `to_demand` 出口那句提示带走。
            // round 617（T28 R21-1 名字残缺同族）：`24芯LC端口配线架5架` 的「端口」在配件名里，
            // 不是客户要的端口——先摘掉配件名再判，否则配件段整段被当成端口需求、台数丢失。
            let port_probe = match fiber_accessory_word(raw) {
                Some((w, _)) => raw.replacen(&w, "", 1),
                None => raw.to_string(),
            };
            let has_port_word = ["电口", "光口", "端口", "接口", "网口", "POE", "poe"]
                .iter()
                .any(|w| port_probe.contains(w));
            if !has_device && !has_port_word {
                if let Some((disp, _)) = fiber_accessory_word(raw) {
                    // round 619（T28 r23 P3）：数量写在前面的 `2架光纤配线架` —— 先剥前缀台数。
                    let (name, lead) = peel_leading_qty(disp.trim());
                    let spaced = if lead.is_none() {
                        raw.find(disp.trim()).and_then(|p| peel_prefix_qty_before(raw, p))
                    } else {
                        None
                    };
                    let (name, split_space) = if lead.is_none() && spaced.is_none() {
                        if let Some((ns, nm, q)) =
                            raw.find(disp.trim()).and_then(|p| peel_space_split_qty(raw, p, &name))
                        {
                            let _ = ns;
                            (nm, Some(q))
                        } else {
                            (name, None)
                        }
                    } else {
                        (name, None)
                    };
                    let qty = lead
                        .or_else(|| spaced.map(|(_, q)| q))
                        .or_else(|| split_space)
                        .or_else(|| {
                            grab_num(raw, &["架", "根", "条", "个", "套", "台"]).map(|(v, _)| v as u64)
                        })
                        .unwrap_or(1);
                    // 去掉名字里的数量词，台数交给 bin 统一拼「× N」（否则会「2架 × 2」）。
                    accessory_oos.push((name, qty));
                    continue;
                }
            }
        }
        let (fuzzy_seg, fnotes) = expand_fuzzy_qty(&collapse_unit_space(raw));
        fuzzy_notes.extend(fnotes);
        let rewritten = ge_unit_to_tai(&cn_to_arabic(&fuzzy_seg));
        let t = rewritten.trim();
        if t.is_empty() {
            continue;
        }
        if t.chars().count() < 4 {
            if let Some(last) = segs.last_mut() {
                last.push(' ');
                last.push_str(t);
            }
            if let Some(last) = origs.last_mut() {
                last.push(' ');
                last.push_str(raw.trim());
            }
            continue;
        }
        // round 512（T28 P2-504-1）：`2 台交换机 1 台网关` 这种「一句话里两样设备、只隔空格」的写法，
        // 原来整段按「网关优先」判类、台数取第一个数 → 只出一行「网关 2 台」，交换机整台消失且零提示。
        // 这里按「数字+台+设备词」再次切开；切不动就原样保留（不猜）。
        // 段里有口数语境（`AP 24 个电口 2 台交换机`）时**不拆**：那是「这 24 口由 2 台交换机接」，
        // 拆开就把口数和它该落的那台机器分到两段去了（round 512 撞出的用例）。
        // `出口网关` / `入口` 里的「口」不是端口语境，不能因此跳过拆句。
        let has_port_ctx = ["电口", "光口"].iter().any(|k| t.contains(k)) || {
            let b: Vec<char> = t.chars().collect();
            (0..b.len()).any(|i| {
                if !b[i].is_ascii_digit() {
                    return false;
                }
                let mut k = i;
                while k < b.len() && (b[k].is_ascii_digit() || b[k] == '.') { k += 1; }
                while k < b.len() && b[k].is_whitespace() { k += 1; }
                if k < b.len() && b[k] == '个' {
                    k += 1;
                    while k < b.len() && b[k].is_whitespace() { k += 1; }
                }
                if k < b.len() && matches!(b[k], '电' | '光') { k += 1; }
                k < b.len() && b[k] == '口'
            })
        };
        let pieces = if has_port_ctx {
            vec![t.to_string()]
        } else {
            split_compound_device(seg_of(t), t)
        };
        if pieces.len() > 1 {
            for p in &pieces { compound_pieces.insert(p.clone()); }
        }
        for piece in pieces {
            // round 567：一段里并列写了多组「口数 + 台数」（`交换机：48口×2台，24口×3台`）——
            // 原来只认第一组，后面几组一个字都不提，客户要的 3 台 24 口机整批消失。
            let paired = split_port_qty_pairs(&piece);
            if paired.len() > 1 {
                for pp in paired {
                    segs.push(pp.clone());
                    origs.push(pp);
                }
                continue;
            }
            // round 522：`1 台网关，24 个电口` 拆成两段，让 24 口走「候选唯一才挂」而不是硬贴网关。
            // 只在**确实被逗号拆过**的句子里拆尾巴（`comma_split`）：`2 台交换机，24 个电口` 这种
            // 右边不是设备的句子，split_comma_layers 不动它，整段本来就该按「2 台、24 口」读；
            // 在这里拆反而把台数那半送进「没有端口数」的出口，2 台会丢掉（round 522 实测撞过）。
            // round 552（自查）：「每台 …」是上一台设备的单机规格，不是另一样设备。
            // 拆出去之后它会被记到「本单唯一的这台设备」上、还多一条误导提示，层名也退化成
            // 「交换机 40 台」。整段留着，才会走「按 40 台分：每台 ≥24 口」和「有线接入」。
            // round 556（T28 P1-551-1 的另一半）：前面还有别的层时，`接入交换机40台，24个电口`
            // 的尾巴会被拆成独立段，40 台那层变成「端口待定」、24 口落进「没说给哪台」——
            // 同一句话去掉前面那段（`接入交换机40台，24个电口`）反而是「每台 ≥24 口」。
            // 逗号拆不拆不该改变口径。判据：**多台**设备的纯端口尾巴一律跟着它，不拆。
            // （522 的 `1 台网关，24 个电口` 是单台，仍然拆开走「候选唯一才挂」。）
            let multi_unit_head = qty_of(&piece).map(|q| q > 1).unwrap_or(false);
            let tail_split = if comma_split && !multi_unit_head {
                split_port_tail(&piece).filter(|(_, tail)| {
                    let t = tail.trim_start();
                    !(t.starts_with('每') || t.contains("每台") || t.contains("单台"))
                })
            } else {
                None
            };
            if let Some((head, tail)) = tail_split {
                // 两半各用自己那段当层名：`1 台网关，24 个电口` 不能整串当一层的名字。
                origs.push(head.clone());
                segs.push(head);
                origs.push(tail.clone());
                segs.push(tail);
            } else {
                segs.push(piece.clone());
                origs.push(piece);
            }
        }
    }
    let mut lines: Vec<Value> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    notes.extend(fuzzy_notes.drain(..));
    // round 464（review 462 P3-462-2）：句尾一段只有台数、没写设备时不能静默丢——出声，但不猜它归谁。
    // 逗号没被拆开时（右边不是「N 台+设备」），尾巴会留在最后一段里面，也要查一次。
    {
        let mut tail_piece: Option<String> = None;
        if let Some(last) = segs.last().cloned() {
            let pieces: Vec<&str> = last
                .split(['，', ',', '、'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if pieces.len() > 1 {
                if let Some(p) = pieces.last() {
                    if *p != last.trim() && tail_only_qty_seg(p) {
                        tail_piece = Some((*p).to_string());
                    }
                }
            } else if segs.len() > 1 && tail_only_qty_seg(&last) {
                tail_piece = Some(last.trim().to_string());
                segs.pop();
                origs.pop();
            }
        }
        if let Some(p) = tail_piece {
            notes.push(format!(
                "句尾「{p}」只写了台数、没写是哪样设备，没算进任何一层——若它就是上面那批的合计，请写成一句（如「5 台交换机」）重出"
            ));
        }
    }
    // round 456（review 453 P2-453-2）：「已按两段读」这句话原来拼在待解析文本尾部，
    // 客户一个字也看不到（grep 整份输出零命中）。现在直接进 notes，结果页能看见。
    if comma_split {
        notes.push(
            "这句原话用逗号连写了两种设备，已按两段分别算——若本来就指同一样东西，请改成一句重出"
                .to_string(),
        );
    }
    // round 463：`AP 24 个电口，2 台交换机` 里的 24 口按「接 AP 的交换机」算，**不是** AP 自己的口。
    // 这个替换必须说出来：客户写的是 AP，账记在交换机上，不说就是他看不懂的账。
    for part in text.split(['，', ',', '、', '；', ';']) {
        let p = part.trim();
        let place_only = !p.contains('台') && ap_followed_by_area(p);
        // round 466（review 465 P3-465-4）：地名式两段句（`AP 楼 24 个电口，2 台交换机`）原来
        // 完全不出声——那一支被 `!place_only` 抑制掉了。可这 24 口同样没记到 AP 头上（记给了
        // 同句交换机），客户的「楼里 24 个电口」被算成了「整层 24 口、由 2 台交换机接入」，
        // 口径换过一遍却不解释。地名句不该套「每台 AP」的措辞（那不是 AP 的口数），但换账本身要说。
        if place_only && ap_copper_ports_without_qty(p) {
            let (cu, _) = sum_ports(p);
            notes.push(format!(
                "「{p}」是地点 + 口数——已按「这{area}要 {cu} 个电口、由同句的交换机接入」算，没把这 {cu} 口记到 AP 头上（一台 AP 只有 1～2 个网口）；若 {cu} 是每台 AP 的口数，请写「每台 AP {cu} 个电口」后重出",
                area = place_word(p).unwrap_or("块地方")
            ));
            continue;
        }
        if ap_copper_ports_without_qty(p) && !place_only {
            let (cu, _) = sum_ports(p);
            // round 465（review 463 P3）：原话只说「归谁」，没说「几台」和「每台还是合计」——
            // 客户写 2 台交换机，note 却讲「那台」（单数）；「每台 ≥24 口、合计 48 口」的口径
            // 又只写在 port_basis 里，两处分开容易被只读到一处。这里把三个数一次说全。
            let sw_qty = qty_of_device(text, "交换机");
            let qty_part = match sw_qty {
                Some(q) if q > 0 => format!(
                    "台数取自同句的 {q} 台交换机，按「每台 ≥{cu} 口、合计 {cu2} 口」算；若 {cu} 是整单合计，请写「合计 {cu} 口、{q} 台」",
                    cu2 = cu * q
                ),
                _ => format!("没写几台——若是一次装 N 台，请写「N 台 {cu} 口交换机」"),
            };
            notes.push(format!(
                "「{p}」的 {cu} 个电口已按「接 AP 的交换机」算（一台 AP 只有 1～2 个网口，{cu} 口不是 AP 的口）；{qty_part}；若确实是每台 AP 都要 {cu} 个电口，请写成「每台 AP {cu} 个电口」后重出"
            ));
            break;
        }
    }
    for (seg_i, seg) in segs.iter().enumerate() {
        let disp: String = origs.get(seg_i).cloned().unwrap_or_else(|| seg.clone());
        // round 587：段首的「接 / 带 / 连接 / 下挂 / 挂」只表示「另挂一批设备」，不该进层名
        // （`24口PoE交换机2台，接12个AP` 的 AP 层原来叫「接12台AP」）。
        // 剥完必须紧跟数字或设备名才算——`接入交换机` 剥掉「接」会剩「入交换机」，不能动。
        let disp = {
            let mut d = disp.trim_start();
            for v in ["下挂", "连接", "接", "带", "挂"] {
                if let Some(t) = d.strip_prefix(v) {
                    let t = t.trim_start();
                    let starts_qty_or_dev = t
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit())
                        || ["交换机", "路由器", "防火墙", "网关", "AP", "无线", "OLT", "机框", "网桥", "服务器", "存储"]
                            .iter()
                            .any(|k| t.starts_with(k));
                    if starts_qty_or_dev {
                        d = t;
                    }
                    break;
                }
            }
            d.to_string()
        };
        let Some(qty) = qty_of(seg) else {
            // round 510 / 513（T28 P2-506-2 / P2-506-3 / P2-510-2）：
            // 纯端口段（`要 2 台交换机；再要 24 个电口`）不能静默消失，也不能替客户猜归属。
            // 判据（T28 round 510 §3 定的）：**候选唯一才挂**——
            // 候选 = 本单里 class ∈ {switch/router/firewall/gateway/olt/chassis} 的行（AP 不算）。
            //   恰好 1 个 → 挂到那行；≥2 个 → 不挂，出声问「这口给哪台」；0 个 → 维持旧行为。
            {
                let (cu, fi) = sum_ports(seg);
                if (cu > 0 || fi > 0) && !looks_like_ap(seg) {
                    const HOSTS: [&str; 6] = ["switch", "router", "firewall", "gateway", "olt", "chassis"];
                    let hosts_all: Vec<usize> = lines
                        .iter()
                        .enumerate()
                        .filter(|(_, l)| {
                            l.get("class")
                                .and_then(|x| x.as_str())
                                .map(|c| HOSTS.contains(&c))
                                .unwrap_or(false)
                        })
                        .map(|(k, _)| k)
                        .collect();
                    // round 529（D-666）：先按**库里接不接得了**剔人，再谈「唯一才挂」。
                    // 网关全系最大 10 个电口，客户写 24 口时它不是候选，问了也答不出结果。
                    let (need_n, need_slot, need_media) = if cu > 0 {
                        (cu as f64, "copper_ports", "电口")
                    } else {
                        (fi as f64, "fiber_ports", "光口")
                    };
                    let mut dropped: Vec<(String, Option<f64>)> = Vec::new();
                    // round 542（T28 P3-529-2）：第三档——品类在表里、这个槽位却一条都没登记。
                    // 这种情况既不是「接得了」也不是「接不了」，是**不知道**：不许静默挂上去。
                    let mut unknown: Vec<String> = Vec::new();
                    let mut hosts = hosts_all.clone();
                    if !cap.is_empty() && !hosts_all.is_empty() {
                        hosts.retain(|&k| {
                            let cl = lines[k].get("class").and_then(|x| x.as_str()).unwrap_or("");
                            if !cap.has(cl, need_slot) {
                                if !unknown.iter().any(|x| x == cl) {
                                    unknown.push(cl.to_string());
                                }
                                return false;
                            }
                            if cap.can_host(cl, need_slot, need_n) {
                                true
                            } else {
                                dropped.push((cl.to_string(), cap.ceiling(cl, need_slot)));
                                false
                            }
                        });
                    }
                    // round 565（T28 P3-558-*）：纯端口段**紧挨在「设备 + 台数」后面**时，
                    // 这口就是那台的——不再要求「全单唯一」。
                    // 实测 `接入交换机40台，24个电口，核心交换机1台，8个电口`：全单 2 台设备，
                    // 前两段已正确落成「40 台 · 每台 24 口」，最后这 8 口却因为「候选不唯一」
                    // 进 unattached，核心层变成「端口待定、未定价」——客户以为配出来了。
                    let mut by_adjacency = false;
                    if hosts.len() > 1 {
                        if let Some(k) = adjacent_host(seg_i, &segs, &lines, need_slot) {
                            if hosts.contains(&k) {
                                hosts = vec![k];
                                by_adjacency = true;
                            }
                        }
                    }
                    if hosts.is_empty() && !hosts_all.is_empty() {
                        // 本单有能接端口的设备，但没有一类接得了这么多口：说清是「库里没有」，
                        // 不硬贴、也不假装配得出来（用户 2026-12-14 拍板：先按库里接不接得了筛）。
                        let why = dropped
                            .iter()
                            .map(|(c, top)| match top {
                                Some(t) => format!("{c} 最多 {} 个{}", *t as i64, need_media),
                                None => format!("{c} 的上限库里没登记"),
                            })
                            .collect::<Vec<_>>()
                            .join("、");
                        if unknown.is_empty() {
                            notes.push(format!(
                                "「{seg}」要 {need_n} 个{need_media}，但本单这几类设备都接不了（{why}）——没有替你贴到接不了的机器上，这 {need_n} 口没计入：请换形态（比如用交换机堆叠 / 加一台接入交换机）后重出"
                            ));
                        } else {
                            // 一个确证的都没有、全是「没登记」：不能拿「没证据」当「接得了」。
                            let unk = unknown.join("、");
                            let also = if why.is_empty() { String::new() } else { format!("；另有 {why}") };
                            notes.push(format!(
                                "「{seg}」要 {need_n} 个{need_media}，但库里 {unk} 这类的{need_media}数一条都没登记，确认不了接不接得了{also}——没替你贴上去，这 {need_n} 口暂不计入：请写明接在哪台（或补参）后重出"
                            ));
                        }
                        continue;
                    }
                    if hosts.len() == 1 {
                        let k = hosts[0];
                        // round 542：还有品类**没登记**这个槽位时，挂是挂了，但要说清谁没参与比较，
                        // 免得客户以为「都替我算过了」。
                        if !unknown.is_empty() {
                            notes.push(format!(
                                "「{seg}」的 {need_n} 个{need_media}挂到了唯一确证接得了的那台上；{} 这类的{need_media}数库里没登记，没参与比较——若这些口其实要接在它上面，请写明后重出",
                                unknown.join("、")
                            ));
                        }
                        // round 513（T28 P3-510-1）：挂回后必须撤掉那条「未定价」提示，
                        // 否则同一行既说未定价又说已算上。
                        let host_label = lines[k]
                            .get("label")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        // 本单只有这一台 host：那条「未定价」提示必然就是这台的，撤掉。
                        let _ = host_label;
                        let mut dup_all = false;
                        notes.retain(|n| !n.contains("未定价"));
                        if let Some(o) = lines[k].as_object_mut() {
                            let hard = o
                                .entry("hard".to_string())
                                .or_insert_with(|| json!(Vec::<Value>::new()));
                            if let Some(arr) = hard.as_array_mut() {
                                // round 522：`2 台 24 口交换机，24 个电口` 会把同一条硬约束塞两遍
                                // （24 口 ≤ 已写的 24 口），方案页里看着像两项要求。同槽位已有
                                // 不小于它的值就跳过。
                                let already = |arr: &Vec<Value>, slot: &str, n: f64| -> bool {
                                    arr.iter().any(|h| {
                                        h.get("slot").and_then(|x| x.as_str()) == Some(slot)
                                            && h.get("at_least").and_then(|x| x.as_f64()).map(|v| v >= n).unwrap_or(false)
                                    })
                                };
                                let cu_dup = cu > 0 && already(arr, "copper_ports", cu as f64);
                                let fi_dup = fi > 0 && already(arr, "fiber_ports", fi as f64);
                                if cu > 0 && !cu_dup {
                                    arr.push(json!({"slot": "copper_ports", "at_least": cu}));
                                }
                                if fi > 0 && !fi_dup {
                                    arr.push(json!({"slot": "fiber_ports", "at_least": fi}));
                                }
                                // round 530（T28 第 3 步）：这句口数一个字没加进去，就不能再说
                                // 「已算到这台设备上」——那是同一屏第二种说法。说清「和上面重复」。
                                dup_all = (cu == 0 || cu_dup) && (fi == 0 || fi_dup);
                            }
                            o.remove("pending_spec");
                            o.remove("pricing");
                            if let Some(lb) = o.get("label").and_then(|x| x.as_str()).map(|x| x.replace("（端口待定）", "")) {
                                o.insert("label".to_string(), json!(lb));
                            }
                        }
                        if dup_all {
                            let n = if cu > 0 { cu } else { fi };
                            let media = if cu > 0 { "电口" } else { "光口" };
                            notes.push(format!(
                                "「{seg}」和这行上面已经写过的 {n} 个{media}是同一个要求，没有再加（再加会算成 {} 个）——若确实是另一组口，请单独写一行「N 台 … {n} 个{media}」",
                                n * 2
                            ));
                        } else if by_adjacency {
                            notes.push(format!(
                                "「{seg}」紧接在上一段那台设备后面，已按那台算（不是另加一台）——若这 {} 个口其实给另一台设备，请单独写一行「N 台 … {} 口」",
                                if cu > 0 { cu } else { fi },
                                if cu > 0 { cu } else { fi }
                            ));
                        } else {
                            notes.push(format!(
                                "「{seg}」是纯端口要求，已算到本单唯一的这台设备上（不是另加一台）——若这是另一台设备的端口，请单独写一行「N 台 … {} 口」",
                                if cu > 0 { cu } else { fi }
                            ));
                        }
                        continue;
                    } else if hosts.len() > 1 {
                        notes.push(format!(
                            "「{seg}」没说这 {} 口给哪台（交换机 / 网关 / 路由器 / 防火墙 / OLT / 机框都合法，本单有 {} 台候选）——没有替你挑，这口没计入，请写明是给谁的",
                            if cu > 0 { cu } else { fi },
                            hosts.len()
                        ));
                        notes.push(format!(
                            "＠未挂：{} {}（原话「{seg}」，本单有 {} 台候选设备，没说给哪台）",
                            if cu > 0 { "电口" } else { "光口" },
                            if cu > 0 { cu } else { fi },
                            hosts.len()
                        ));
                        continue;
                    } else if !comma_split {
                        // round 519（T28 round 510 §3 的「0 个」那一档）：本单根本没有带端口的设备，
                        // 这句纯端口既挂不上、也不能当一台设备配出去（`2 台 25G 交换机；24 个电口`
                        // 原来就是靠自由文本兜底凭空造了一台 24 口机，25G 也一起没了）。
                        let n = if cu > 0 { cu } else { fi };
                        let media = if cu > 0 { "电口" } else { "光口" };
                        notes.push(format!(
                            "「{seg}」只写了 {n} 口、没说给哪台设备——本单没有可挂的设备，这 {n} 口没计入，请写成「N 台 … {n} 个{media}」"
                        ));
                        notes.push(format!(
                            "＠未挂：{media} {n}（原话「{seg}」，本单没有可挂的设备）"
                        ));
                        continue;
                    }
                }
            }
            // D-588（round 453）：逗号连写拆出来的「机房 4 个光口」这类段——只写了口、没写台数。
            // 以前直接跳过：于是 30 台 AP 那层还在、4 个光口那层凭空消失，客户看到的方案里
            // 机房那台交换机根本不存在。只在「原话确实被逗号拆过」时补，且按 1 台占位并说明，
            // 不去动正常清单里那些本来就该跳过的规格行。
            if comma_split {
                let (cu, fi) = sum_ports(seg);
                if cu > 0 || fi > 0 {
                    let mut hard: Vec<Value> = Vec::new();
                    if cu > 0 {
                        hard.push(json!({"slot": "copper_ports", "at_least": cu}));
                    }
                    if fi > 0 {
                        hard.push(json!({"slot": "fiber_ports", "at_least": fi}));
                    }
                    // round 640 返工（T28 r50 BLOCK）：逗号拆段占位句同样按主导品类标类，
                    // `路由器 4个电口，交换机2台` 的第一段不许硬编码成 switch。
                    // 范围：本轮只对齐防火墙 / 路由器 / 网关；pon 占位不在此改（bom 的 real 计数不含 pon，
                    // 单改 class 会把 `OLT 4个电口，交换机2台` 送到单句路径按 2 台合并，另立轮次收口）。
                    let class = device_clause_class(seg).unwrap_or(if looks_like_ap(seg) { "ap" } else { "switch" });
                    lines.push(json!({
                        "class": class,
                        "qty": 1,
                        "label": format!("{disp}（按 1 台占位）"),
                        "hard": hard,
                        "expect": Vec::<Value>::new()
                    }));
                    notes.push(format!(
                        "「{seg}」只写了口数、没写台数——已按 1 台占位；要几台请补「N 台」"
                    ));
                }
            }
            continue;
        };
        // 招标文件的常见版式：「技术规范（必须满足）：」单独成段、指标写在下一段。
        // 只读本段会把这种单子当普通清单，把废标线当可降项——所以要能看见上一段。
        let prev_seg = seg_i.checked_sub(1).and_then(|k| segs.get(k)).map(|s| s.as_str());
        // D-488：真实清单会重复写同一个数——「24口网络交换机 24口(非POE)」，
        // 直接相加会变成 48 口，选型就选大了一档。相同数值只算一次，不同的才相加。
        // D-489：工程量清单是「名称 + 规格、型号」两段，两段会各写一遍端口数：
        // 「12口接入层交换机POE / 规格:…支持24个电口…4个SFP+」。
        // 原来的做法是把两段相加（12+24+4=40 口），选型跳两档；
        // 而人工成品对这两行选的是 16 口 / 8 口机型——**以名称为准**，规格那段是抄模板的。
        // 所以：名称段有口数就用名称段，名称段没写才用规格段，并保留冲突提示。
        // 「|」是需求表的分段符：名称 | 二层 | Web管理 | 交换容量… | 下行24个GE电口。
        // 名称写 12 口、规格写 24 口时（客户模板没改全，案例 11 有两处这种矛盾），
        // 人工成品按名称配（D-489 同一口径：12 口配 16 口机、48 口配 48 口机，偏离表里注明矛盾）。
        let split_at = seg
            .find("规格")
            .or_else(|| seg.find("参数"))
            .or_else(|| seg.find('|'));
        let ((name_cu, name_fi), (spec_cu, spec_fi)) = match split_at {
            Some(p) => (sum_ports(&seg[..p]), sum_ports(&seg[p..])),
            None => (sum_ports(seg), (0, 0)),
        };
        let cu = if name_cu > 0 { name_cu } else { spec_cu };
        let mut fi = if name_fi > 0 { name_fi } else { spec_fi };
        // D-515：机框的端口不在它自己身上，在紧跟其后的「主控处理单元 / 线卡 / 业务接口板」那一段。
        // 真实清单写法：
        //   `核心外网交换机 框式核心交换机 | 三层 | 容量68.2Tbps | 包转发率51200Mpps 1台；
        //    S770-5 主控处理单元,支持2*10GE(SFP+)+24*GE(SFP),或8*10GE(SFP+) 1个；`
        // 只看本段时端口是 0，整层被当成「另需采购」丢掉——案例 11 因此漏了 4 台框式核心（专家报 95,052）。
        // 这里把后面那段的板卡规格当作这一层的端口需求；找不到板卡段就不猜，仍按原路走。
        // 「框式 / 机框 / 主机箱」= 客户要的是机箱，不是「能过端口的最省机器」。
        // 三个反例（审查 T16）：
        //  ① 框式和端口写在同一句 → 老条件要求 cu==0，于是漏判成普通交换机，配成 1U；
        //  ② 「非框式交换机」也命中「框式」→ 否定词必须排掉；
        //  ③ 24 口接入层写「机框式」→ 会配 16 倍价钱的机箱，至少要留一句提示。
        // D-524（round 182 P1）：招标清单和工程量清单的标准版式是「标题行 + 明细行」——
        //   `框式核心交换机：`
        //   `48个千兆电口，4个万兆光口，1台`
        // 标题行没有台数、被 qty_of 跳过；明细行有台数却没有框式字样。原来两边都不建 chassis 层，
        // 结果配成 1.1 万的 1U 机、零提示。这里沿用 D-518「上一段是短标题行」的做法：
        // 上一段是框式标题（无台数）时，本段按框式层处理，层名取标题那一段。
        let chassis_title_of = |p: &str| {
            (p.contains("框式") || p.contains("机框") || p.contains("主机箱")) && !chassis_negated(p)
        };
        let negate = chassis_negated(seg);
        let prev_chassis_title = prev_seg.is_some_and(|p| chassis_title_of(p) && qty_of(p).is_none());
        let chassis_word = (chassis_title_of(seg) || prev_chassis_title) && !negate;
        if chassis_word {
            // 端口先看本段（同句写法），本段没有再看紧跟着的板卡行。
            // D-521（round 179 ③）：原来把「电口数」当千兆光口、把「光口合计」全当万兆：
            // 「24个千兆光口 4个万兆光口」被读成 28 个万兆，装配 2 块万兆板（多花 7.2 万），
            // 「24个千兆电口 + 机框式」更直接配了 24 口光板。改成按段内「万兆」的份数拆：
            // 万兆 = min(万兆数, 光口合计)，剩下的是千兆光；有速率词才算万兆。
            // round 363（P3-361-1）：与普通交换机分支同一把尺子——万兆词不管写在数字前还是后，
            // 都不许留在千兆光里（`24个万兆光口 4个SFP+` 原来拆成 24 千兆光板 + 4 万兆板）。
            let ten_hint = ten_marked_span(seg, fi, sfp_ports(seg).1.unwrap_or(0));
            // round 365：与普通交换机分支同一条规则——千兆自带标签时两批口是分开写的。
            // round 366：与交换机分支同一条规则——有通用合计时「千兆」只是分项标签。
            let (generic_fiber, explicit_gig) =
                bare_fiber_count(seg).map(|(g, e)| (g, e)).unwrap_or((0, 0));
            let gig_base = if generic_fiber > 0 && ten_hint > 0 {
                generic_fiber
                    .saturating_sub(ten_hint)
                    .max(explicit_gig.min(fi))
            } else if explicit_gig > 0 && ten_hint > 0 {
                explicit_gig.min(fi)
            } else {
                fi.saturating_sub(ten_hint)
            };
            let (mut b_gig, mut b_ten) = (gig_base, ten_hint.max(sum_ten_ports(seg)));
            if b_gig == 0 && b_ten == 0 {
                if let Some(board) = segs[seg_i + 1..]
                    .iter()
                    .take(2)
                    .find(|t| is_board_seg(t))
                {
                    let (g, t) = board_ports(board);
                    b_gig = g;
                    b_ten = t;
                }
            }
            {
                // D-523（round 181 P1）：原来只有光口值才建 chassis 层，「机框式24口核心交换机」这种
                // 只写电口的写法 b_gig/b_ten 全 0，整段跳过框式分支，最后配成 520 元的桌面非管理机，
                // 交付页一个字不提框式——静默产出误导性方案。现在电口也算需求。
                if b_gig > 0 || b_ten > 0 || cu > 0 {
                    // 层名优先用标题行（「框式核心交换机」），明细行开头是端口数，当层名不好认。
                    let label: String = match prev_seg {
                        Some(p) if prev_chassis_title => clip(p.trim_end_matches(['：', ':', ' ', '\u{3000}']), 24),
                        _ => clip(&disp, 24),
                    };
                    let mut hard: Vec<serde_json::Value> = Vec::new();
                    let mut expect: Vec<serde_json::Value> = Vec::new();
                    // round 354（review 353 P2-1）：清单路径与 digest 路径共用一套读法，
                    // 同一句「48 个电口，其中 24 个千兆」两条路必须给同一个答案。
                    let outer = copper_count_with_rate(seg).unwrap_or(0);
                    for (slot, n) in copper_reqs(seg, outer) {
                        hard.push(json!({"slot": slot, "at_least": n}));
                    }
                    if b_gig > 0 {
                        hard.push(json!({"slot": "fiber_ports", "at_least": b_gig}));
                    }
                    if b_ten > 0 {
                        hard.push(json!({"slot": "fiber_10g_ports", "at_least": b_ten}));
                    }
                    if seg.contains("三层") || seg.contains("OSPF") || seg.contains("静态路由") {
                        hard.push(json!({"slot": "layer3", "present": true}));
                    }
                    // D-525：交换容量 / 包转发率排第三，**不再进淘汰线**。
                    // 全部按可降项处理，缺口倍数在结果页分档提示（≤2 倍直接配，>2 倍醒目提醒）。
                    if let Some(g) = value_after(seg, "交换容量") {
                        expect.push(json!({"slot": "switch_capacity_gbps", "demand": g}));
                    }
                    if let Some(m) = value_after(seg, "包转发率") {
                        expect.push(json!({"slot": "forwarding_mpps", "demand": m}));
                    }
                    // D-517：客户写「框式/机框」是要机箱，不是要「能过端口的最省机器」。
                    // 标成 chassis 后候选池只剩机箱，必然走机框装配——否则会拿一台 1U 交换机顶掉
                    // 客户明确要的框式核心（案例 11 实测：1U 432Gbps 对 68.2Tbps 要求，差 158 倍）。
                    // 只有上一段确实是本行的无台数框式标题（如 `框式核心交换机 二层：`）才继承；
                    // 上一行是别的设备（如 `24口二层交换机 1台`）不能把 layer2_only 污染到本行。
                    let layer2_flag = wants_layer2_line(seg)
                        || (prev_chassis_title && prev_seg.is_some_and(wants_layer2_line));
                    lines.push(json!({"label": label, "class": "chassis", "qty": qty, "hard": hard, "expect": expect, "layer2_only": layer2_flag}));
                    if cu == 0 && fi == 0 {
                        notes.push(format!(
                            "「{label}」本身没写端口，按紧随其后那段的板卡规格取需求（千兆光口 {b_gig} / 万兆光口 {b_ten}）——\
                             这是抄清单的写法，按「配一片这样的板卡」理解；实配几片由机框装配按业务板槽位数定"
                        ));
                    } else {
                        let cu_txt = if cu > 0 { format!("电口 {cu} / ") } else { String::new() };
                        notes.push(format!(
                            "「{label}」按框式/机框处理（客户写的就是框式）：端口按本段取（{cu_txt}千兆光口 {b_gig} / 万兆光口 {b_ten}），\
                             整机按机箱 + 线卡 + 电源装配（要不要独立主控看机箱有没有独立管理槽，1U 双槽和「业务板兼管理」的机箱不需要）"
                        ));
                    }
                    // 反例③：小口数却写「机框式」，会配出十几倍价钱的机箱。不拦，但必须让人看见。
                    if b_gig + b_ten + cu <= 26 && !seg.contains("三层") {
                        notes.push(format!(
                            "「{label}」只有 {} 个口却写了框式/机框：框式机箱按「机箱 + 线卡 + 电源」整装配，\
                             同口数下通常比一台 1U 成品交换机贵（贵的幅度按机箱型号从几倍到上百倍不等，1U 双槽的框式机箱也有），\
                             确认是不是确实要机框——不是的话说一句「这台按 1U」即可",
                            b_gig + b_ten + cu
                        ));
                    }
                    continue;
                }
            }
        }
        // round 357（review 356 P2-1）：`24个10GE光口` / `24个10G SFP+` 在 `ports_in` 里是 `TenG`，
        // 既不进 `cu` 也不进 `fi`，于是整层被当成「没写端口」丢进 `out_of_scope`（另需采购），
        // 接入层整层不配。万兆口就是端口需求，这里先探一眼再判空。
        let ten_pre = ten_gig_count(seg)
            .unwrap_or(0)
            .max(sum_ten_ports(seg))
            .max(
                rate_coded_fiber_counts(seg)
                    .into_iter()
                    .filter(|(r, _)| r == "10G")
                    .map(|(_, c)| c)
                    .max()
                    .unwrap_or(0),
            );
        // round 365：数量写在速率后的 25G/40G 电口（「25G电口×4」）在 ports_in 里既不是铜也不是光，
        // 要在这里先认一眼，否则整层掉「另需采购」。
        let hs_copper_pre: u32 = high_speed_copper_counts(seg).iter().map(|(_, c)| *c).sum();
        // P2-367-1（round 368）：不放行「只写了高速电口、口数未知」的层。
        // 上一轮为了让这类层出声把它放进了交换机层，结果「40G 电口模块」「25G电口线缆」
        // 这种**配件行**被当成整机配了一台 1611 元的交换机（R-06：配件不单独推荐）；
        // 「25G电口 2台」也被静默配上最便宜的 5 口机、方案行还写「2 个电口/光口」，
        // 等于告诉客户 25G 已满足。改为留在 out_of_scope（另需采购），但**必须写提示**。
        // round 624（T28 遗留 P3）：`交换机2台主备，4个40G光口` 只写 40G 光口时，
        // `cu/fi` 都是 0——原来整段掉「另需采购/超库能力」，连 2 台主备交换机都没落行。
        // 40G 有真槽位 `fiber_40g_ports`（round 437），带设备词 + 台数时放行走正常交换机行。
        // round 624 返工（T28 r30 回归 A/B）：只放行「交换机」且不带配件词的段。
        // 放宽到路由器/防火墙/网关/机框/OLT 会绕过块内各自的专用分支（防火墙吞吐 D-503、
        // 网关提示、机框 D-517、OLT 出口）；不排配件词会把 `40G光口模块` 落成 2 台交换机（R-06）。
        let has_40g_fiber = high_speed_fiber_count(seg).iter().any(|(r, c)| r == "40G" && *c > 0);
        let switch_here = seg.contains("交换机");
        // round 625（T28 r31 既有 P3）：`双电源` / `40G光纤口` 是合法整机措辞，
        // 不能被旧配件词表里的「电源」「光纤」挡成配件；先剥掉这些整机词再查配件词。
        // 真配件（光纤模块/光纤跳线/光纤配线架/电源模块）仍会被「模块/跳线/配线架/电源」抓住。
        let guard_seg = seg
            .replace("双电源", "")
            .replace("双路电源", "")
            .replace("冗余电源", "")
            .replace("光纤接口", "")
            .replace("光纤端口", "")
            .replace("光纤口", "");
        let acc_guard = ["模块", "线缆", "跳线", "配线架", "光纤", "电源", "板卡", "授权"]
            .iter()
            .any(|k| guard_seg.contains(k));
        if cu == 0
            && fi == 0
            && ten_pre == 0
            && hs_copper_pre == 0
            && !(has_40g_fiber && switch_here && !acc_guard && qty > 0)
        {
            // 「防火墙 1 台」这种：没有端口数，但它是真需求，不能静默丢掉。
            // 只放行出口类（网关/路由/防火墙），其余（摄像机等）仍交给 out_of_scope 那条路。
            // D-487：网桥 2 对、机柜 2 台、硬盘 20 块、电源模块 1 块这类没有端口数的行，
            // 原来直接 continue 丢掉；一旦丢掉的行多了，整单会被判定「不足 2 层」退回自由文本解析，
            // 于是连核心交换机那层的分号分层也白做了。现在统一记成 out_of_scope 占位层，
            // 由 bin 抽出来单列「另需采购」，不参与选型。
            // D-488：AP 行通常只有「型号/速率/台数」，没有网口数。原来一律落进「另需采购」，
            // 库里 33 台 AP 一台都用不上。这里按 AP 品类成层。
            // D-495：网络控制器 / 无线控制器 / 管理平台是**管理和授权**设备，不是 AP。
            // 原来因为段里有「AP」二字，一整台控制器被当成 30 台 AP 配出去。
            if seg.contains("网络控制器")
                || seg.contains("无线控制器")
                || seg.contains("管理平台")
                || seg.contains("AC控制器")
            {
                let label: String = clip(&disp, 24);
                let mut hard = Vec::new();
                // D-508：按官网原字段比，不用「AP 带机量」。
                // 官网页上这一项叫「WLAN / 自组网 / 最大可管理设备数量」，含义是**设备合计**
                // （AP + 交换机）。拿 ap_capacity（纯 AP 带机量）去比，等于用错尺子：
                // 库里四台控制器这一项全空，案例 8 就整层配不出来。
                if let Some(k) = num_after(seg, "管理").or_else(|| num_after(seg, "授权")) {
                    hard.push(json!({"slot": "mesh_managed_devices", "at_least": k}));
                }
                lines.push(json!({"label": label, "class": "ac", "qty": 1, "hard": hard}));
                notes.push(format!(
                    "「{label}」按无线控制器（AC）配 1 台；这里的「管理 N 台」按官网字段「最大可管理设备数量」比（**AP 与交换机合计**），\
                     不是纯 AP 数；License 齐套目前没有校验，实际授权要另核"
                ));
                // round 545（T28 P3-539-2）：`1台无线AC控制器，支持Wi-Fi 6，再要20台AP` 这句里的
                // Wi-Fi 6 原来**静默消失**——AC 层不带 wifi_standard（库里控制器也没这号参数），
                // 又不属于任何 AP 段。客户以为 AP 被卡了 Wi-Fi 6，实际上一台都没卡。
                if let Some(std) = crate::doc::wifi_standard_in(seg) {
                    notes.push(format!(
                        "「{label}」这句里的 Wi-Fi {std} 是写在**控制器**上的：控制器侧没登记无线制式、没拿它卡，\
                         AP 那层也**没有**因此要求 Wi-Fi {std}——要 AP 也上 Wi-Fi {std}，请写在 AP 那一项上"
                    ));
                }
                continue;
            }
            // round 454（review 452 P2-452-1）：这里是**第三处**判类，之前还是裸 `contains("AP")`。
            // 后果比「配不出」重：`机房核心交换机 支持 CAPWAP 管理 2 台` 判成 ap ×2，
            // 方案直接给出两台 AP 的报价（错品类，还带价）。
            // 现在统一走 `looks_like_ap`（字母边界 + 控制器/授权排除 + 段里有交换机不算），
            // 「吸顶 / 面板」这类明确的 AP 形态词仍然算 AP。
            if looks_like_ap(seg)
                || seg.contains("吸顶")
                || seg.contains("面板")
                // round 634 返工（T28 r41 BLOCK）：只放行「无线写在台数前面、句里没有其它设备和端口规格」
                // 的纯无线句（`无线 2台` / `无线 2台，24个理线架`）；`2台无线` 仍走原来的 to_demand，
                // 有交换机 / 防火墙 / OLT 等混合句一律让位给各自原判定，不吞它们的提示和拒答。
                || (seg.contains("无线")
                    && !["交换机", "路由器", "防火墙", "网关", "机框", "面板", "服务器", "存储", "光猫", "网桥", "控制器"]
                        .iter()
                        .any(|d| seg.contains(d))
                    && !olt_word(seg)
                    && !onu_word(seg)
                    && !["电口", "光口", "端口", "接口", "网口", "模块"]
                        .iter()
                        .any(|d| seg.contains(d))
                    && seg
                        .find("无线")
                        .zip(seg.find(|c: char| c.is_ascii_digit()))
                        .is_some_and(|(w, d)| w < d))
            {
                let label: String = clip(&disp, 24);
                let mut hard = Vec::new();
                if let Some(m) = mbps_after(seg, "速率") {
                    hard.push(json!({"slot": "wifi_rate_mbps", "at_least": m}));
                    notes.push(format!("「{label}」按整机速率 ≥ {m} Mbps 卡"));
                }
                // round 539（D-676）：客户写「Wi-Fi 6 / 802.11ax」时原来一个字都没读，
                // 只按速率卡——Wi-Fi 5 的机器跑到同样的速率照样中标。制式是硬指标，单列。
                if let Some(std) = crate::doc::wifi_standard_in(seg) {
                    hard.push(json!({"slot": "wifi_standard", "at_least": std}));
                    notes.push(format!("「{label}」按无线制式 ≥ Wi-Fi {std} 卡（描述里写到的最高制式）"));
                }
                lines.push(json!({"label": label, "class": "ap", "qty": qty, "hard": hard}));
                continue;
            }
            // 网桥是库内有的品类（bridge），不能当库外物料
            if seg.contains("网桥") {
                let label: String = clip(&disp, 24);
                lines.push(json!({"label": label, "class": "bridge", "qty": qty, "hard": []}));
                notes.push(format!("「{label}」按网桥品类配，一台对装算一对，请核配对数量"));
                continue;
            }
            // round 643：无端口分支与单行/带台数路径统一走 `device_clause_class`，
            // `不需要防火墙 2台` / `严禁防火墙 2台` 这类否定句不再误落成防火墙。
            let dev_cls = device_clause_class(seg);
            if dev_cls.is_none() {
                let label: String = clip(&disp, 24);
                // round 368：「另需采购」不等于「不用解释」。这一层如果写了高速率端口，
                // 必须把「库里没有该速率 / 口数未知」说出来，否则客户以为已经配上了。
                // 配件行（模块/线缆/配线架…）另按配件口径说，不冒充端口需求。
                let accessory = ["模块", "线缆", "跳线", "配线架", "光纤", "电源", "板卡", "授权"]
                    .iter()
                    .any(|k| seg.contains(k));
                if accessory {
                    notes.push(format!(
                        "「{label}」按配件处理（随主机配套、不单独推荐）；若它写成端口需求，请按整机重写这一行"
                    ));
                } else {
                    for (rate, cnt) in high_speed_fiber_count(seg) {
                        notes.push(format!(
                            "「{label}」写了 {cnt} 个 {rate} 光口：解析层没有这一档速率的判定槽位，这 {cnt} 个口**没建约束**（库里有对应机型与货期请人工核），{}",
                            high_speed_advice(&rate)
                        ));
                    }
                    for (rate, cnt) in high_speed_copper_counts(seg) {
                        notes.push(format!(
                            "「{label}」写了 {cnt} 个 {rate} 电口：库里没有 {rate} 电口槽位，这一段**没配**（**速率不足**），下单前须人工核或换型号池"
                        ));
                    }
                    for rate in high_speed_copper_unnumbered(seg) {
                        notes.push(format!(
                            "「{label}」写了 {rate} 电口但没写口数（数量可能落在后面的 SFP/万兆字段里）：这一段没法按口数记账，请补口数或人工核"
                        ));
                    }
                    // 兜底：`4个25G SFP28光口` 这种「速率 + 光模块代次 + 光口」的写法，
                    // 上游按代号取不到 25G（代次 28 已判为型号），但这一层仍然是 25G 光口需求，
                    // 不能因为读不出数量就一个字不提。
                    let fiber_rate_unknown = !notes.iter().any(|n| n.contains("光口"))
                        && seg.contains("光口")
                        && ["25G", "40G", "100G"]
                            .iter()
                            .any(|r| seg.to_uppercase().contains(r));
                    if fiber_rate_unknown {
                        let rate = ["25G", "40G", "100G"]
                            .iter()
                            .find(|r| seg.to_uppercase().contains(*r))
                            .unwrap_or(&"25G");
                        notes.push(format!(
                            "「{label}」写了 {rate} 光口：解析层没有这一档速率的判定槽位，这一段**没建约束**，数量、机型与货期请人工核"
                        ));
                    }
                }
                // round 457（review 456 P2-456-1）：这句是**逗号拆出来的**、而且写的是库里明明有的设备
                // （`30 台 AP 和 2 台交换机` 的后半），掉进「另需采购（库里没有）」是错归因——
                // 客户会被劝去别家买两台交换机。缺的只是端口数，走追问。
                // round 459：OLT / 机框 同样在库里（OLT 有 100+ 型号），拆出来缺端口时也不能说「库里没有」。
                // 它们和交换机一样**只缺端口数**，走同一句追问。
                // round 643 返工（T28 r66 B2）：本段里的防火墙 / 路由器 / 网关已判定为否定或
                // 规格旁述（dev_cls 为 None），段里又没有别的设备 —— 整段跳过、只出声：
                // 不落成设备层，也不进「另需采购」（`不需要防火墙 2台` 原来被下方待定行兜成 firewall×2）。
                if ["防火墙", "路由器", "网关"].iter().any(|d| seg.contains(d))
                    && !["交换机", "AP", "无线接入点", "面板", "OLT", "机框"]
                        .iter()
                        .any(|d| seg.contains(d))
                {
                    notes.push(format!(
                        "「{label}」这句里的防火墙 / 路由器 / 网关是否定或规格描述，没有要采购的设备，已跳过"
                    ));
                    continue;
                }
                let is_netdev = [
                    "交换机", "路由器", "防火墙", "网关", "OLT", "机框", "AP", "无线接入点", "面板",
                ]
                .iter()
                .any(|d| seg.contains(d));
                // round 512：这句话（T28 P2-504-1）原来只出声、不落行，`2 台交换机，1 台网关` 的
                // 前半段于是只留在 note 里、报价里根本没有这台交换机。现在交给下面的窄口子统一处理：
                // 有台数 + 是库里有的设备 + 没写端口数 → 落一行 `pricing=excluded` 的待定行，
                // 既不像旧版那样消失，也不像 507 试改那样把配件行 / 标题行一起误判。
                // round 514（T28 P2-504-1 残余）：逗号连写的**两台有线设备**（`2 台交换机，1 台网关`）
                // 旧版只在前半段出声、不落行，报价里没有那台交换机。现在只放宽一种情形：
                // 整句里没有 AP / 面板 / OLT / 机框 / 服务器 / 存储（也就是没有「一台喂另一台」的上下级语境），
                // 且这一段是网关 / 路由 / 防火墙 / 交换机、带台数、无配件词——才落到下面的待定行。
                // `30 台 AP，2 台交换机` 这类维持原口径（只追问）。
                // round 516（T28 round 514 §2）：服务器 / 存储**不是**端口提供方，它们是被接的那一头，
                // 不该把「交换机缺口数」判成上下级语境（`2 台交换机，1 台服务器` 原来整句 ERR）。
                let plain_wired = !["AP", "无线接入点", "面板", "OLT", "机框"]
                    .iter()
                    .any(|k| text.contains(k));
                // round 643 返工（T28 r66 B2）：走到这里说明本段里的防火墙 / 路由器 / 网关
                // 要么被否定、要么只是规格旁述（device_clause_class 判 None），不能再拿裸词
                // 把它们当在场设备（`不需要防火墙 2台` 原来就是靠这三个词落成待定行）。
                let host_here = ["交换机", "AP", "无线接入点", "面板", "OLT", "机框"]
                    .iter()
                    .any(|d| seg.contains(d));
                let acc_here = ["模块", "线缆", "跳线", "配线架", "光纤", "电源", "板卡", "授权"]
                    .iter()
                    .any(|k| seg.contains(k));
                // round 516：写了**高速率**的段不许走「待定行」这条路——`400G` 是「超出产品库能力」，
                // `25G电口 2台` 是「口数未知」，两者各有自己的出声口径，落成待定行会把
                // 「另需采购 / 超出库能力」这条既有出口整段吞掉（两条老用例当场红）。
                // round 518：它同时也**不许进上面那个 continue 丢弃口**（P1-516-1）。
                let rate_word = ["G电口", "G光口", "GBASE", "SFP"]
                    .iter()
                    .any(|k| seg.contains(k))
                    || layer_beyond_capacity(seg);
                // round 518（T28 P1-516-1）：写了高速率的段**不许进这个 continue**——
                // 这里是「本段只出声、不落行」的丢弃口。`2 台 100G 交换机，1 台网关` 原来
                // 交换机整段被吞、方案页照出仅网关价，客户以为交换机不用买。
                // 高速率段有自己的出口（high_speed 提示 + out_of_scope），交给下面的正常路径。
                // 同句里既有 AP 又有明确写出台数的交换机（`26 个面板 AP，还有 1 台 PoE 交换机`）：
                // 交换机只是没写端口数，不能整项丢给「另需采购」，也不能让下游再按无线覆盖
                // 自动补出另一批交换机。按既有「待定行」口径保留台数、标未定价。
                // 只对明确写了 PoE 的交换机放宽；普通交换机维持「只追问不出行」的老口径。
                if comma_split && seg.contains("交换机") && up_contains_poe(seg) && qty > 0 && !acc_here && !rate_word {
                    let dev_label = "PoE交换机";
                    notes.push(format!(
                        "「{dev_label} {qty} 台」没写端口数，已按 {qty} 台保留、未定价——补一句「N 个电口 / N 个光口」就能定价"
                    ));
                    lines.push(json!({
                        "label": format!("{dev_label} {qty} 台（端口待定）"),
                        "class": "switch",
                        "qty": qty,
                        "hard": [],
                        "pending_spec": true,
                        "pricing": "excluded"
                    }));
                    continue;
                }
                if comma_split && is_netdev && !rate_word && !(plain_wired && host_here && !acc_here) {
                    notes.push(format!(
                        "另外「{label}」这一项没写端口数——补一句「N 个电口 / N 个光口」就能和上面几项一起配（本句暂未计入价格）"
                    ));
                    continue;
                }
                let mut had_zaiyao = had_zaiyao;
                // round 516（T28 round 514 §2 / P2-506-2 同族）：分号分段、且没有「再要」字样时，
                // `要 2 台交换机；24 个电口` 的第一段原来被整段丢掉，后半段 24 口再自建一台交换机，
                // 台数于是从 2 折成 1，且零提示。分号在这里和「再要」是同一种「另起一段」，
                // 直接并进窄口子：先落待定行（台数保住），后半段纯端口再挂回它。
                let semi_split = text.contains('；') || text.contains(';');
                if (comma_split || semi_split) && plain_wired && host_here && !acc_here && !rate_word {
                    had_zaiyao = true; // 复用下方窄口子：落待定行、pricing=excluded
                }
                // round 508（T28 P2-506-1 窄口子）：库里有这类设备、只是没写端口数，不许归成
                // 「另需采购（库里没有）」——那会把客户劝去别家买交换机。
                // 只对「再要」拆出来的段生效，且要求有设备词、无配件词、无端口数（三个条件缺一不进），
                // 这样标题行继承 / 配件行 / 裸高速口三条老路径天然不受影响。
                let class_of = |d: &str| -> &'static str {
                    match d {
                        "交换机" => "switch",
                        "网关" => "gateway",
                        "路由器" => "router",
                        "防火墙" => "firewall",
                        "AP" | "无线接入点" | "无线AP" | "面板" => "ap",
                        "OLT" => "olt",
                        "机框" => "chassis",
                        _ => "",
                    }
                };
                let looks_accessory = ["模块", "线缆", "跳线", "配线架", "光纤", "电源", "板卡", "授权"]
                    .iter()
                    .any(|k| seg.contains(k));
                // round 519（T28 P2-516-2）：带速率的段（`2 台 100G 交换机`）也不许落成待定行——
                // 落进去就把「超库能力」这条出口整段吞掉，方案页只出「交换机 2 台（端口待定）」，
                // 客户以为买台千兆机就能顶上 100G。
                if (had_zaiyao || compound_pieces.contains(seg.as_str()))
                    && !looks_accessory
                    && !rate_word
                    && qty > 0
                {
                    // round 643 返工（T28 r66 B2）：dev_cls 为 None 时，防火墙 / 路由器 / 网关
                    // 已被判为否定或旁述，待定行候选只留交换机 / AP / OLT / 机框这些真设备词。
                    if let Some((dev, class)) = ["交换机", "AP", "无线接入点", "面板", "OLT", "机框"]
                        .iter()
                        .filter(|d| seg.contains(**d))
                        .map(|d| (*d, class_of(d)))
                        .find(|(_, c)| !c.is_empty())
                    {
                        notes.push(format!(
                            "「{label}」没写端口数，暂按 {qty} 台保留、未定价——补一句「N 个电口 / N 个光口」就能定价"
                        ));
                        lines.push(json!({
                            "label": format!("{dev} {qty} 台（端口待定）"),
                            "class": class,
                            "qty": qty,
                            "hard": [],
                            "pending_spec": true,
                            // 契约字段（contracts/demand-schema.yaml `line_fields.pricing`）：
                            // excluded 的行只进待定清单，不得进入候选召回 / 打分 / 计价。
                            "pricing": "excluded"
                        }));
                        continue;
                    }
                }
                lines.push(json!({"label": label, "class": "out_of_scope", "qty": qty, "hard": []}));
                continue;
            }
            if let Some(cls) = dev_cls {
                // 长描述句（`定位：…多业务安全出口网关，…推荐一款路由器`）被拆出来当层时，
                // 层名只取设备正名，不能把整段定位文案截断成半句话。
                let label: String = if disp.chars().count() > 14 {
                    match cls {
                        "gateway" if disp.contains("出口") => "安全出口网关".to_string(),
                        "gateway" => "出口网关".to_string(),
                        "router" => "路由器".to_string(),
                        "firewall" => "防火墙".to_string(),
                        _ => clip(&disp, 24),
                    }
                } else {
                    clip(&disp, 24)
                };
                let mut hard: Vec<serde_json::Value> = Vec::new();
                // D-486：防火墙必须按吞吐量卡，否则 189 元的家用无线路由器也能"满足"
                // 防火墙的吞吐**不进硬约束**（D-503）。理由是可机检的事实：
                // 厂商官网规格接口里没有「网络层吞吐量」这一项（实测 1,556 条字段里只有
                // 各类 VPN/SSL 代理吞吐），库内 `fw_throughput_gbps` 的 18 个值全是**网关类**
                // 路由器的「极速模式吞吐」。拿它当硬约束等于用一个不存在的证据淘汰候选，
                // 或者让路由器冒充防火墙。改成软期望：结果页必须把这句要求原文打出来，
                // 由人核对该型号彩页/彩页以外的吞吐是否够。
                let mut expect: Vec<serde_json::Value> = Vec::new();
                if cls == "firewall" {
                    match value_after(seg, "吞吐量") {
                        Some(t) => {
                            expect.push(json!({"slot": "fw_throughput_gbps", "demand": t}));
                            notes.push(format!(
                                "防火墙要求整机吞吐 ≥ {t} Gbps：官网规格接口没有这一项，库里无可信值，**下单前必须按该型号彩页人工核对**"
                            ));
                        }
                        None => {
                            notes.push("防火墙没写吞吐量：按防火墙品类配，吞吐档位请人工确认".to_string());
                        }
                    }
                }
                lines.push(json!({"label": label, "class": cls, "qty": qty, "hard": hard, "expect": expect, "managed_only": wants_managed_line(seg), "layer2_only": wants_layer2_line(seg)}));
                if cls == "gateway" || cls == "router" {
                    notes.push(format!("「{label}」没写端口要求，按{}这一类配", if cls == "gateway" { "出口网关" } else { "路由器" }));
                    // D-869：官网抓取参数表里已有这些字段，接入硬约束参与筛选，不再推给人工核对。
                    let mut mapped: Vec<&str> = Vec::new();
                    if seg.contains("行为审计") {
                        hard.push(json!({"slot": "behavior_audit", "at_least": 1}));
                        mapped.push("行为审计");
                    }
                    if seg.contains("防火墙") {
                        hard.push(json!({"slot": "stateful_firewall", "at_least": 1}));
                        mapped.push("状态防火墙");
                    }
                    if seg.contains("标配硬盘") {
                        // D-870 用户口径：标配硬盘 → 硬盘槽位 + 1 个硬盘（兼容配件按官网表自动补）
                        hard.push(json!({"slot": "storage_expandable", "at_least": 1}));
                        mapped.push("硬盘槽位（自动配 1 个硬盘）");
                        needs_storage_drive = true;
                    } else if seg.contains("内置硬盘") || seg.contains("自带硬盘") {
                        hard.push(json!({"slot": "storage_builtin", "at_least": 1}));
                        mapped.push("标配硬盘");
                    } else if seg.contains("扩展硬盘") || (seg.contains("硬盘") && seg.contains("扩展")) {
                        hard.push(json!({"slot": "storage_expandable", "at_least": 1}));
                        mapped.push("支持扩展硬盘");
                    }
                    if !mapped.is_empty() {
                        notes.push(format!(
                            "「{label}」按官网抓取参数表硬筛：{}（不满足的型号直接淘汰）",
                            mapped.join("、")
                        ));
                    }
                    if seg.contains("内置 AC") || seg.contains("内置AC") || seg.contains("内置AC") {
                        notes.push(format!("「{label}」要求内置 AC：有 AP 层时按网关内置 AC 可管理 AP 数（官网参数）自动校验"));
                    }
                    // 这一行在上面已经先 push 进 lines 了，硬约束是这里才补的，要回写到该行。
                    if let Some(last) = lines.last_mut() {
                        last["hard"] = Value::Array(hard.clone());
                        if needs_storage_drive {
                            last["storage_drive"] = json!(true);
                        }
                    }
                }
            }
            continue;
        }
        // round 543（T28 round 535 的 Combo 裁定）：客户写了「4 个 Combo 电接口」时，
        // 复用口与电口/光口共用物理口，**不能并进电口数**（并进去就是 16+4=20 个电口，
        // 凭空多出一条假冲突），也不能静默丢。这里只出声，不立需求槽。
        if let Some(n) = combo_count(seg) {
            notes.push(format!(
                "「{}」写了 {n} 个 Combo 复用口：复用口与电口/光口二选一，没并进电口数、也没单独当需求卡型号——选完机型后要按官网核这台到底有几个复用口、够不够用",
                clip(&disp, 24)
            ));
        }
        let mut hard = Vec::new();
        // D-517：非招标单里，「交换容量 / 包转发率」进这里（可降项），由结果页写偏离，不进淘汰。
        let mut expect: Vec<serde_json::Value> = Vec::new();
        let outer = copper_count_with_rate(seg).unwrap_or(0);
        for (slot, n) in copper_reqs(seg, outer) {
            hard.push(json!({"slot": slot, "at_least": n}));
        }
        // round 365：「25G电口×4」「25G 电口 4 个」这种数量写在速率后的清单行，
        // 速率词被抹成「电口」后只剩一个没有介质后缀的数字，整层会掉 out_of_scope。
        // 这里按高速电口读法补账；已经有铜口约束的不重复加。
        let hs_copper_total: u32 = high_speed_copper_counts(seg).iter().map(|(_, c)| *c).sum();
        if hs_copper_total > 0 && !hard.iter().any(|h| h["slot"] == "copper_ports") {
            hard.push(json!({"slot": "copper_ports", "at_least": hs_copper_total}));
        }
        // D-530：与框式分支同一个坑（D-521 当时只修了框式那侧，普通交换机漏了）。
        // 「24 个千兆光口 + 4 个万兆光口」原来 fi 直接累加成 28，而库里 fiber_ports 只数千兆口，
        // 等于凭空多要 4 个千兆口——案例3 这种写法会因此把 26 口机型判成不够。
        // 按段内「万兆」份数拆出去，剩下的才是千兆光需求。
        // P3-361-1（round 363）：`24个万兆光口 4个SFP+` 原来只按**后置**读法取到 4，
        // 剩下的 24 个万兆口留在 `fiber_ports` 里当千兆光——万兆需求被摊成「24 千兆 + 4 万兆」，
        // 装配时按千兆光板下单。万兆口不管写成哪一种，都不许记进千兆光：
        // 剔除份数 = 万兆词份数（前置 / 后置两读法取大）+ SFP+ 份数，上限为光口合计。
        let (gig, ten) = sfp_ports(seg);
        let ten_hint = ten_marked_span(seg, fi, ten.unwrap_or(0));
        // P2-363-1（round 365）：千兆光口自己写了「千兆」标签，就是**独立字段**——
        // 「24个千兆光口 4个10GE光口」是 24 千兆 + 4 万兆 = 28 个光口，不是从 24 里再扣 4。
        // 只有「48个光口 4个10G SFP+」这种**通用合计**才需要扣掉其中的万兆。
        // P2-365-1（round 366）：`48个光口 4个千兆光口 4个万兆光口` 是「合计 + 千兆分项 + 万兆分项」
        // 三写，这时「千兆」只是**分项标签**，不是独立字段——按独立字段取会让 44 个千兆光需求整批
        // 静默消失（实测配出 48 口 MG 电口机、一个千兆光口都没有）。判据改成：
        // 有通用合计就以「合计 − 万兆」为主，分项标签只能把它抬高到 `max(合计−万兆, 千兆标签数)`。
        let (generic_fiber, explicit_gig) = bare_fiber_count(seg).map(|(g, e)| (g, e)).unwrap_or((0, 0));
        let mut gig_fi = if generic_fiber > 0 && ten_hint > 0 {
            generic_fiber
                .saturating_sub(ten_hint)
                .max(explicit_gig.min(fi))
        } else if explicit_gig > 0 && ten_hint > 0 {
            explicit_gig.min(fi)
        } else {
            fi.saturating_sub(ten_hint)
        };
        // round 404：`48个光口 4个千兆光口` ——「通用合计 + 千兆分项」不带「其中」也算重。
        //
        // 原来这条只在两个条件同时成立时兜（有合计、有万兆），于是「合计 + 千兆分项」直接
        // 累加成 52：客户要 48 口、系统记 52 口，多要 4 个口。分项本身就是合计的一部分，
        // 只要它没有把合计抬高（explicit_gig ≤ generic_fiber），就按合计算。
        // 反例守门：`24个千兆光口 4个10GE光口` 没有通用合计（generic_fiber=0），不进来。
        if generic_fiber > 0 && explicit_gig > 0 && ten_hint == 0 {
            gig_fi = gig_fi.min(generic_fiber.max(explicit_gig));
        }
        // round 407：`24个SFP+ 4个SFP+` ——模板里把同一句话写了两遍（第二遍只写 4 个），
        // 端口合计把那 4 个当成「4 个千兆光口」记下来，于是方案被多压一条「≥4 个千兆光口」。
        // 判据：**没有任何千兆标签**、没有通用合计，且那个小数字不超过万兆口数——
        // 它只可能是同一句 SFP+ 的残片，不是独立字段。真正的独立字段一定带「千兆」二字。
        if explicit_gig == 0 && generic_fiber == 0 && ten_hint > 0 && gig_fi > 0 && gig_fi <= ten_hint {
            gig_fi = 0;
        }
        // round 185 P2：「48 个光口，其中 4 个万兆」是**合计 + 分项**的写法，
        // 分项已经在合计里了；fi 若把两段都累加就是 52，再扣 4 得 48，多算 4 个千兆。
        // 遇到「其中 / 内含 / 含」时以合计为准：千兆 = 合计 − 万兆。
        if seg.contains("其中") || seg.contains("内含") || seg.contains("（含") || seg.contains("(含") {
            let total = total_fiber_count(seg);
            if total > 0 && ten_hint > 0 && total >= ten_hint {
                gig_fi = total - ten_hint;
            }
        }
        if gig_fi > 0 {
            hard.push(json!({"slot": "fiber_ports", "at_least": gig_fi}));
        }
        // D-483：招标写「≥24 个千兆 SFP」是光口要求，不能当电口。
        // D-539：25G / 40G / 100G 光口在库里没有槽位。原来它被算成「千兆光口已满足」，
        // 客户按方案施工才发现要的是 25G——静默降级比明说不配更危险。这里只记账并写进结果页。
        let two_five = two_point_five_fiber_count(seg);
        let mux = two_point_five_mux_ports(seg);
        if let Some(n) = mux {
            // round 600（T28 R6-2）：`2.5G 光电复用口` 是复用口（D-577 / D-578 要单列、按真实物理口合成），
            // 之前随 `kou_count` 被当成纯光口出方案——一台只有电口的机型会被判不满足，客户也会照「电 4 + 光 4」买成两台。
            notes.push(format!(
                "「{}」里的 {n} 个 2.5G 光电复用口：这是电/光**复用**口——同一批物理口、同一时间只能当光口或电口用；解析层按光口记了这一份（电口侧不重复记），但库里没有 2.5G 槽位、这 {n} 个按千兆顶（**速率不足**）。下单前请人工核实际按哪种用，别当成两批口各买一台（D-577 / D-578）",
                clip(seg, 16)
            ));
        } else if two_five > 0 {
            notes.push(format!(
                "「{}」写了 {two_five} 个 2.5G 光口：库里没有 2.5G 光口槽位，已按千兆光口数顶（**速率不足**），下单前须人工核或换型号池",
                clip(seg, 16)
            ));
        }
        // round 601（T28 R7-1 / R7-2）：2.5G 光口（含复用口）在清单这条路上原来只出声不建约束，
        // 组合句 `8个2.5G光电复用口，24个电口` 的 8 个口整段不进账，提示却说「已按口数计账」。
        // 复用口与普通 2.5G 光口一样按千兆光口数顶（同一批物理口只记这一次，不往电口那边再记一遍）。
        if two_five > 0 {
            let already = hard
                .iter()
                .filter(|r| r["slot"] == "fiber_ports")
                .filter_map(|r| r["at_least"].as_u64())
                .max()
                .unwrap_or(0);
            if already < u64::from(two_five) {
                hard.push(json!({"slot": "fiber_ports", "at_least": two_five}));
            }
        }
        if copper_base_t_with_fiber_word(seg) {
            // P2-360-2：这条提示原来只写在 `to_demand`（digest 路径），而 CLI / 清单路径
            // 走的是 `bom_layers`，交付用的 JSON 正是清单产的——提示等于没人看见。
            notes.push(format!(
                "「{}」里出现「BASE-T（网线标准）＋ 光口/SFP」：这是自相矛盾的写法，BASE-T 只能走网线，光纤那边是 BASE-SR / BASE-LR。这一段按**电口**记，若客户真要光口，请改写成「万兆光口」或「10GBASE-SR」再出一版",
                clip(seg, 16)
            ));
        }
        // round 437（P3-435-1）：40G 有真槽位 `fiber_40g_ports`，不能再写「没建约束」——
        // 435 之前这里只出声不约束，于是「2 个 40G 光口」的单照样出 0 个 40G 口的方案，
        // 合计成本照报、也不标「不含 40G」。现在按口数建约束，25G/100G 仍无槽位（照旧明示）。
        let mut fiber40_built = 0.0_f64;
        // round 438（P2-437-1）：客户自己写了「40G 可用万兆替代」就必须照办。
        // 435 的提示语教客户这么说，但解析层从来不认——照旧硬卡 40G，整单判不可交付，
        // 还把「可用万兆替代」读成「要万兆上联」，多出一条驴唇不对马嘴的提示。
        // 折法：1 个 40G 口按 4 个万兆口顶（同带宽），记进 `fiber_10g_ports`，并明说是降速。
        let allow_ten_for_40g = seg.contains("可用万兆替代") || seg.contains("可用万兆顶");
        let mut ten_from_40g: u32 = 0;
        for (rate, cnt) in high_speed_fiber_count(seg) {
            if rate == "40G" {
                if allow_ten_for_40g {
                    ten_from_40g += cnt.saturating_mul(4);
                    notes.push(format!(
                        "「{}」写了 {cnt} 个 40G 光口，并明说可用万兆替代：已折成 {} 个万兆口（1 个 40G 口按 4 个万兆口顶，**速率下降**，现场需确认能不能接受）",
                        clip(seg, 16),
                        cnt.saturating_mul(4)
                    ));
                    continue;
                }
                hard.push(json!({"slot": "fiber_40g_ports", "at_least": cnt as f64}));
                fiber40_built += cnt as f64;
                notes.push(format!(
                    "「{}」写了 {cnt} 个 40G 光口：已按 40G 口数建约束（槽位 `fiber_40g_ports`；库里只有极少数机型带这个口，选不出来就是真的没有）",
                    clip(seg, 16)
                ));
                continue;
            }
            notes.push(format!(
                "「{}」写了 {cnt} 个 {rate} 光口：解析层没有这一档速率的判定槽位，这 {cnt} 个口没建约束（库里有对应机型与货期请人工核），{}",
                clip(seg, 16),
                high_speed_advice(&rate)
            ));
        }
        if fiber40_built > 0.0 {
            notes.push(format!(
                "40G 光口 {fiber40_built:.0} 个已计入端口账；**合计成本不含 40G 光模块价**（库里没有这一档模块），下单前补价"
            ));
        }
        // D-586（2026-12-12 用户拍板「按建议」）：25G / 40G 电口按 D-584 相加当普通电口记账（不漏单），
        // 但库里没有这两个速率的电口槽位——普通电口跑不到，必须明示，不许静默降级。
        for rate in high_speed_copper_unnumbered(seg) {
            notes.push(format!(
                "「{}」写了 {rate} 电口但没写口数（数量可能落在后面的 SFP/万兆字段里）：这一段没法按口数记账，请补口数或人工核",
                clip(seg, 16)
            ));
        }
        for (rate, cnt) in high_speed_copper_counts(seg) {
            notes.push(format!(
                "「{}」写了 {cnt} 个 {rate} 电口：产品库里没有 {rate} 电口槽位，已按普通电口计入（**速率不足**，普通电口跑不到 {rate}），下单前须人工核或换型号池",
                clip(seg, 16)
            ));
        }
        if let Some(n) = gig {
            // 光口下限已经在上面并进 `fiber_ports` 了，这里只补提示，避免同一个约束写两遍
            notes.push(format!("「{n} 个千兆 SFP」是光口，已按光口数卡（不是电口）"));
        }
        // D-531：万兆需求三路候选（「N个万兆」/「N个万兆SFP+」/「N个10GE光口」），
        // 取能解析到的最大值，只 push 一次——同一个口不能既算千兆又算万兆，
        // 否则「24 电 + 4×1G/10G SFP+」会被读成 4 千兆 + 4 万兆，逼出贵好几倍的机型。
        let ten_from_prefix = sum_ten_ports(seg);
        // round 356（P3-355-2）：`10GE 光口` / `10G 光口` / `10G SFP+` 也是万兆，
        // 与「万兆光口」同槽同答案。原来这三种写法在清单路径一个字都读不出来，整层被丢。
        let coded_ten = rate_coded_fiber_counts(seg)
            .into_iter()
            .filter(|(r, _)| r == "10G")
            .map(|(_, c)| c)
            .max()
            .unwrap_or(0);
        // P2-360-1：这四路是**同一批万兆口的四种写法**，必须取最大值。
        // 原来写成 `.or()` 链＝先到先用：`24个SFP+ 4个10GE光口` 里前缀那 4 口先命中，
        // SFP+ 的 24 口整批被盖掉，输出只剩 `fiber_10g=4`（客户写的 24 个万兆消失）。
        let ten_n = {
            let m = ten_gig_count(seg)
                .unwrap_or(0)
                .max(ten_gig_prefix_count(seg))
                .max(ten_from_prefix)
                .max(ten.unwrap_or(0))
                .max(coded_ten);
            (m > 0).then_some(m)
        };
        // round 438：40G 折成万兆的那部分要并进来（取大，不叠加——同一批口）
        let ten_n = ten_n.max((ten_from_40g > 0).then_some(ten_from_40g));
        // D-477：需求明确写「三层」就真的当硬条件筛，不再只写一行提示。
        // 只有需求侧要求才加，「二层网管」不会被误判（判据是含「三层」，不是含「网管」）。
        if seg.contains("三层") || seg.contains("OSPF") || seg.contains("静态路由") {
            hard.push(json!({"slot": "layer3", "present": true}));
        }
        // D-482：招标单把「交换容量≥598Gbps / 包转发率≥222Mpps」写成废标线。
        // 这不是"建议性能"，达不到直接不合格，因此按硬约束处理。
        // D-525（2026-12-09 用户拍板）：交换容量 / 包转发率是**第三优先级**，不进淘汰线。
        // 原来带「招标/废标」字样就转硬卡（D-482），结果一台便宜机器能顶掉整层的形态判断；
        // 现在不管有没有招标语义，一律当可降项，缺口倍数在结果页分档提示。
        if let Some(g) = value_after(seg, "交换容量") {
            expect.push(json!({"slot": "switch_capacity_gbps", "demand": g}));
            notes.push(format!(
                "交换容量写的是 {g} Gbps，按「可降项」处理（端口与形态先判，性能排第三）；\
                 结果页会标实配差多少，缺口超过 2 倍会醒目提示建议改框式"
            ));
        }
        if let Some(m) = value_after(seg, "包转发率") {
            expect.push(json!({"slot": "forwarding_mpps", "demand": m}));
            notes.push(format!("包转发率写的是 {m} Mpps，按「可降项」处理（同上）"));
        }
        // D-478：「4万兆」不只是「4 个光口」，还得是万兆。光看 fiber_ports 会把 1G 光口放进来。
        if let Some(n) = ten_n {
            hard.push(json!({"slot": "fiber_10g_ports", "at_least": n}));
            notes.push(format!(
                "「{}」要 {} 个万兆口，已按官网「万兆SFP+光口」数筛；没写这个字段的型号会进人工核",
                clip(seg, 16),
                n
            ));
        }
        // 名字里就写着「POE」的层，必须真的带 PoE——库里查不到 poe 的机型不能中标。
        // 案例 1 实测：4 个「24口接入层交换机POE」层的 hard 里一条 poe 都没有，
        // 结果配了不带 PoE 的机型；而自动补 PoE 又补到了防火墙那一段（审查 T16 的 K5/K6）。
        let up = seg.to_uppercase();
        let says_no_poe = up.contains("非POE")
            || up.contains("非 POE")
            || up.contains("不带POE")
            || up.contains("无需POE")
            || up.contains("不需要POE")
            || up.contains("不需要 POE")
            || up.contains("不要POE")
            || up.contains("不用POE")
            || up.contains("不要求POE")
            || up.contains("无POE");
        if (up.contains("POE") || seg.contains("供电交换机")) && !says_no_poe {
            if !hard.iter().any(|r| r["slot"] == "poe") {
                hard.push(json!({"slot": "poe", "present": true}));
            }
        }
        // round 569：客户直接写了功率数字时要当硬约束，不能只记一个「带 PoE」。
        // `单口30W` → poe_port_w；`整机PoE预算400W` / `总功率400W` → poe_budget_w。
        {
            let (port_w, budget_w) = poe_watts(seg);
            if let Some(w) = port_w {
                if !hard.iter().any(|r| r["slot"] == "poe_port_w") {
                    hard.push(json!({"slot": "poe_port_w", "at_least": w}));
                    notes.push(format!(
                        "「{}」写了单口 {w} W，已按「单端口 PoE 供电能力 ≥{w} W」筛；库里这个字段没登记的型号会进人工核",
                        clip(seg, 16)
                    ));
                }
            }
            if let Some(w) = budget_w {
                if !hard.iter().any(|r| r["slot"] == "poe_budget_w") {
                    hard.push(json!({"slot": "poe_budget_w", "at_least": w}));
                    notes.push(format!(
                        "「{}」写了整机 PoE 预算 {w} W，已按「PoE 供电预算 ≥{w} W」筛；给的是机型自带预算，不是把终端功率加起来",
                        clip(seg, 16)
                    ));
                }
            }
        }
        let mut label: String = canonical_switch_label(seg)
            .map(str::to_string)
            .unwrap_or_else(|| clip(&disp, 24));
        // round 576：`24口交换机5台，其中1台做核心` 以前整层叫「核心层 5 台」——客户读到的是
        // 5 台核心。这里只改名 + 出声，不替客户拆层（拆错比不拆贵）。
        if label == "核心层" {
            if let Some(n) = qty_before_word(&seg, "核心") {
                if n < qty as u64 {
                    notes.push(format!(
                        "「{}」说的是 {qty} 台里 {n} 台做核心：现在按同一规格配 {qty} 台，层名写成「核心+接入」——核心与接入常要不同型号，建议拆成两句写（核心交换机 1 台、接入交换机 {} 台）",
                        clip(&disp, 20),
                        qty.saturating_sub(n as u32)
                    ));
                    label = "核心+接入".to_string();
                }
            }
        }
        // D-484：GPON/EPON 光单元不是交换机，标成 pon 让品类准入直接挡掉，
        // 否则会拿一台普通 24 口 PoE 交换机去顶人家的光网络单元。
        // D-486：路由器/防火墙不是交换机。原来一律 class=switch，
        // 「路由器 6 个千兆电口」会配一台交换机过去，端口对得上、东西不对。
        // round 450（review 448 的「最强反对」+ 448 Q4）：带端口的 AP 层原来落到 `switch`——
        // 「AP 要 4 个千兆光口 1 台」判成交换机，447 把 22 台 AP 的 `fiber_ports` 写成 0 之后，
        // 端到端结果一个字都没变（审查方实测 139/35/29 两库一致）。根因不在参数面，在这一跳：
        // AP 分支只写在「本段没写端口」那条路上，写了光口就永远走不到。
        // 判据刻意窄：**只有点名 AP 才算 AP**，控制器 / 授权 / 面板这些同段出现时一律不算，
        // 宁可漏判成交换机（有「端口合计」兜着），也不能把一台控制器当 AP 配 30 台出去（D-495 的教训）。
        // round 452：判据收进 looks_like_ap()，与 to_demand 共用——上面那段「只有点名 AP」的注释
        // 继续有效，边界（CAPWAP / MAP）与排除词（控制器 / 授权 / 交换机）都在函数里。
        let ap_named = looks_like_ap(seg);
        // round 640 返工 3（T28 r52 BLOCK）：带台数写法（`不需要一台防火墙 4个电口`）走的是这条
        // 分层路径，原来仍是整句子串匹配；统一改走 device_clause_class，和单行路径同一把尺子。
        let cls = if let Some(c) = device_clause_class(seg) {
            c
        } else if pon_word(seg)
            || seg.contains("光单元")
            || olt_word(seg)
            || onu_word(seg)
        {
            "pon"
        } else if ap_named {
            "ap"
        } else {
            "switch"
        };
        // round 539（D-676）：AP 层的无线制式。先看本段，本段没写就看整单——「Wi-Fi 6」常常
        // 只在标题或备注里写一次，段内一个字没有；整单写了就当整单的 AP 都要这个档。
        if cls == "ap"
            && !hard.iter().any(|r| r["slot"].as_str() == Some("wifi_standard"))
        {
            if let Some(std) =
                crate::doc::wifi_standard_in(seg).or_else(|| crate::doc::wifi_standard_in(text))
            {
                hard.push(json!({"slot": "wifi_standard", "at_least": std}));
                notes.push(format!(
                    "「{item_label}」按无线制式 ≥ Wi-Fi {std} 卡（写到的最高制式；兼容写法不算上限）",
                    item_label = label
                ));
            }
        }
        // round 402（P3-395-1，清单路径）：多台时把「每台 / 合计」写出来。
        //
        // `to_demand` 那条路已经补了 `port_basis`；但真实需求（`48个电口 3台`）走的是**清单
        // 解析**这条路——不写出来，客户在结果页只看得到「3 台」，看不出系统把 48 当每台
        // 还是当合计。这里不改判定，只把口径随层一起交出去，让结果页照抄。
        // round 556（T28 P2-551-1）：写了「合计 / 共 / 整单」的层，口数是整层合计，不是每台。
        // 本路径的 hard 一律按**每台**存，所以这里先把合计除回每台（向上取整，宁可多要半个口）。
        let whole_total = port_count_is_whole_total(&seg);
        if whole_total && qty > 1 {
            let mut scaled: Vec<String> = Vec::new();
            for h in hard.iter_mut() {
                let slot = h["slot"].as_str().unwrap_or("").to_string();
                if matches!(
                    slot.as_str(),
                    "copper_ports" | "copper_gige_ports" | "fiber_ports" | "fiber_10g_ports"
                ) {
                    if let Some(n) = h["at_least"].as_u64() {
                        let per = ceil_div(n as u32, qty).max(1) as u64;
                        h["at_least"] = json!(per);
                        scaled.push(format!("{slot} 合计 {n} → 每台 {per}"));
                    }
                }
            }
            if !scaled.is_empty() {
                notes.push(format!(
                    "「{}」写的是整单合计口数，已按 {qty} 台平摊成每台（{}）；若其实是每台这么多，请去掉「合计」重出",
                    clip(&disp, 20),
                    scaled.join("、")
                ));
            }
        }
        let per_cap: Option<u64> = hard
            .iter()
            .find(|r| {
                matches!(
                    r["slot"].as_str(),
                    Some("copper_ports" | "copper_gige_ports" | "fiber_ports" | "fiber_10g_ports")
                )
            })
            .and_then(|r| r["at_least"].as_u64());
        // round 416：2.5G 口不能只算进电口合计、把速率吞掉。
        if let Some(n) = two_point_five_g_ports(&seg) {
            notes.push(format!(
                "「{}」里那 {} 个 2.5G 电口只按「电口总数」算进去了、**速率没卡**——\
                 2.5G 这一栏目前只入库、没接判定（要卡得先拍板）；如果要保证真 2.5G 口，请人工核型号",
                clip(&seg, 16),
                n
            ));
        }
        // round 430：「24G口 4个」这种速率前置写法。字面是「4 个 24G 口」，但 `24G口` 会被当
        // 「24 个千兆口」计入，再与后面的数相加——同一批口算两遍，客户按 72 口买多了。
        // 24G 不是库里的速率档，没法按速率卡，也不猜客户原意；把「读成了多少」说清，请改写。
        if let Some((rate, cnt)) = rate_leading_ports(&seg) {
            let now = match per_cap {
                Some(n) => format!("现按每台 {n} 口出"),
                None => "现按解析出的口数出".to_string(),
            };
            notes.push(format!(
                "「{}」里的「{rate}口 {cnt}个」：字面是「{cnt} 个 {rate} 口」，但解析层把 {rate} 读成了口数，本层电口合计里可能把它和后面的口数加了两遍（{now}）；库里没有 {rate} 速率槽位，请改写成「{cnt} 个 {rate} 口」或删掉重复那一段再出一版",
                clip(&seg, 20)
            ));
        }
        // round 431：小数台数（「2.5 台」）向上取整必须说出来，否则客户对不上自己的原话。
        if let Some(f) = fractional_qty(&seg) {
            notes.push(format!(
                "「{}」写了「{f} 台」——整机买不到半台，已按 {} 台向上取整出单，请确认是不是这个意思",
                clip(&seg, 20),
                qty
            ));
        }
        // round 414：写了「主备」的层，口径句不能再说「合计 96 口」——那读起来像要 96 口容量。
        let standby = layer_is_standby(&seg);
        // round 429：写了「主备」却只写 1 台——主备至少要两台，按 1 台出等于把这条要求吞了。
        // 不擅自加倍（客户可能就是让我们建议台数），只出声并说明现在按 1 台出。
        if standby && qty <= 1 {
            notes.push(format!(
                "「{}」写了主备，但只写了 1 台——主备至少要两台，已按 1 台出，请确认是否补第二台",
                clip(&seg, 20)
            ));
        }
        // round 603（T28 R9-1）：清单路径的这句只按「电口那一个数」说，同句写了光口就整段漏掉——
        // `交换机2台，4个2.5G光电复用口，10个万兆光口` 会写成「每台 ≥4 口、合计 8 口」，
        // 那 10 个万兆口一个字没有，客户照这句核对会被误导。只写了光口的句子不追加（免得重复）。
        let has_copper_slot = hard.iter().any(|r| {
            r["slot"]
                .as_str()
                .is_some_and(|slot| slot.starts_with("copper"))
        });
        let fiber_items: Vec<String> = hard
            .iter()
            .filter_map(|r| {
                let slot = r["slot"].as_str()?;
                if !slot.starts_with("fiber") {
                    return None;
                }
                let n = at_least_u64(&r["at_least"])?;
                Some(format!("≥{n} 个{gap}{}", fiber_slot_cn(slot), gap = if fiber_slot_cn(slot).starts_with(|c: char| c.is_ascii_digit()) { " " } else { "" }))
            })
            .collect();
        let basis_text = match per_cap {
            Some(k) if qty > 1 && standby => Some(format!(
                "按 {} 台主备：每台 ≥{} 口，同时在用的只有 {} 口（容量按 {} 口算，不乘台数）",
                qty, k, k, k
            )),
            Some(k) if qty > 1 && whole_total => Some(format!(
                "按 {} 台分：合计 {} 口、每台 ≥{} 口（原文写了「合计」，按整单合计读）",
                qty,
                k.saturating_mul(qty as u64),
                k
            )),
            Some(k) if qty > 1 => Some(format!(
                "按 {} 台分：每台 ≥{} 口、合计 {} 口（原文口数按**每台**读；若那是整单合计，请写「合计 {} 口、{} 台」）",
                qty,
                k,
                k.saturating_mul(qty as u64),
                k,
                qty
            )),
            _ => None,
        };
        let port_basis = match basis_text {
            Some(mut t) => {
                if has_copper_slot && !fiber_items.is_empty() {
                    t.push_str(&format!("；另 {}", fiber_items.join("、")));
                }
                json!(t)
            }
            None => json!(null),
        };
        // 只写光口、而且光口不止一档（`4个2.5G光口 + 10个万兆光口`）：原句只按其中一个数说
        // 「每台 ≥4 口」，另一档一个字没有。改成逐项列，两档都摆出来。
        // round 604（T28 R10-2）：主备那句原来被这里整句盖掉——「主备两台各带满、容量不乘台数」
        // 这个关键语义一个字都不剩（`redundancy` 字段还是 active_standby，是文案退化不是引擎错）。
        let port_basis = if !has_copper_slot && fiber_items.len() > 1 && qty > 1 {
            let listed = fiber_items.join("、");
            if standby {
                // round 605（T28 R11-1）：多档时 `per_cap` 只落其中一档（`4个2.5G光口` 的 4），
                // 同句再说「容量按 4 个口算」就跟「≥10 个万兆光口」打架——单台实际 ≥14 口；
                // 两档速率不同，凑成「容量 14 口」也不成立。多档时索性不点数字，只留口径。
                let _ = per_cap;
                json!(format!(
                    "按 {qty} 台主备：每台 {listed}；每个口只按一台的量算、不乘台数（只写了光口数，电口没写、不计）"
                ))
            } else {
                json!(format!(
                    "按 {qty} 台分：每台 {listed}（只写了光口数，电口没写、不计）"
                ))
            }
        } else {
            port_basis
        };
        lines.push(json!({"label": label, "class": cls, "qty": qty, "hard": hard, "expect": expect, "port_basis": port_basis, "redundancy": if standby && qty > 1 { json!("active_standby") } else { json!(null) }, "managed_only": wants_managed_line(seg), "layer2_only": wants_layer2_line(seg)}));

        // 剩下的功能要求只提示、不判定：这几个词在库里还没有对应槽位，硬套会误杀。
        // （三层路由已升为 hard 判定，见上面 D-477。）
        let mut wants: Vec<&str> = Vec::new();
        if seg.contains("环网") || seg.contains("G.8032") {
            wants.push("环网保护（G.8032）");
        }
        if seg.contains("网管") || seg.contains("管理") {
            wants.push("可管理");
        }
        // round 576：这几种要求以前被整句吞掉，一个字提示都没有。
        if seg.contains("双电源") || seg.contains("冗余电源") || seg.contains("双路电源") {
            wants.push("双电源冗余");
        }
        if seg.contains("BYPASS") || seg.contains("bypass") || seg.contains("旁路") {
            wants.push("断电旁路（BYPASS）");
        }
        if seg.contains("防雷") {
            wants.push("防雷");
        }
        if seg.contains("IPv6") || seg.contains("IPV6") || seg.contains("ipv6") {
            wants.push("IPv6");
        }
        // round 439（P3-438-2）：万兆已经当**端口需求**进 hard 了，就不许再说「万兆上联没有
        // 判定槽位」——同一页一边说「已按万兆 SFP+ 数筛」一边说「没槽位」，客户不知道信哪句。
        // 只有「万兆」没被解析成口数（纯形容上联）时才提示。
        let ten_accounted = hard
            .iter()
            .any(|r| r.get("slot").and_then(|v| v.as_str()) == Some("fiber_10g_ports"));
        if !ten_accounted && (seg.contains("万兆") || seg.contains("SFP+") || seg.contains("10G")) {
            wants.push("万兆上联");
        }
        if !wants.is_empty() {
            notes.push(format!(
                "「{}」还要求 {}——这几项目前没有判定槽位，选型只按端口数与介质，请人工核",
                label,
                wants.join("、")
            ));
        }

        // round 577：并列两种口数（`24口和48口各若干`）——没说是每台都要还是分开配，
        // 这时既不能相加（会变成每台 72 口），也不能替客户挑一种，只能出声要拆开写。
        if bare_alt_ports(&seg) {
            notes.push(format!(
                "「{}」里并列写了几种口数，没说是每台都要这么多还是分开配：已暂不按端口筛，请拆开写（如「24口交换机 2 台，48口交换机 3 台」）",
                clip(&seg, 20)
            ));
        }

        // round 571：堆叠 / 堆叠组网。库里没有任何堆叠（虚拟化）参数，硬套会误杀，
        // 但也不能静默——客户写「其中 2 台需堆叠」，以前一个字都不提，出成 5 台独立设备，
        // 现场发现堆不起来才知道。这里只出声、不改台数。
        if seg.contains("堆叠") {
            let tail = match stack_subset(&seg) {
                Some(n) if n < qty as u64 => format!("原文说其中 {n} 台要堆叠"),
                _ => "原文要求堆叠组网".to_string(),
            };
            notes.push(format!(
                "「{}」{}——堆叠要同型号、同软件版本，还要堆叠口或堆叠模块；已按 {} 台独立设备配，型号是否支持堆叠请人工确认",
                clip(&seg, 20),
                tail,
                qty
            ));
        }
    }
    // D-488：原来要求「至少 2 层」才算按层清单，于是「防火墙 1 台」这种**单行**需求
    // 会被退回自由文本解析，而自由文本通道不认识防火墙，直接报「配不出来」。
    // 改成：只要有一层是能选型的品类就认，单层也走这条通道。
    // round 516（T28 round 514 §2 / P2-513-1）：本单有两台以上「能接端口」的设备，
    // 却只有其中一台带着端口数——那几口到底给谁，客户没写，系统也没资格替他挑。
    // `2 台交换机，1 台网关，24 个电口` 就是这样：24 口按同段贴在网关身上，交换机待定，
    // 以前一句话都不说，客户以为 24 口是给交换机的。这里只出声、不改任何值。
    {
        const HOSTS: [&str; 6] = ["switch", "router", "firewall", "gateway", "olt", "chassis"];
        let hosts: Vec<&Value> = lines
            .iter()
            .filter(|l| {
                l.get("class")
                    .and_then(|v| v.as_str())
                    .map(|c| HOSTS.contains(&c))
                    .unwrap_or(false)
            })
            .collect();
        if hosts.len() >= 2 {
            let with_ports: Vec<&&Value> = hosts
                .iter()
                .filter(|l| l.get("hard").and_then(|h| h.as_array()).map(|a| !a.is_empty()).unwrap_or(false))
                .collect();
            let pending_cnt = hosts
                .iter()
                .filter(|l| l.get("pending_spec").and_then(|v| v.as_bool()) == Some(true))
                .count();
            if with_ports.len() == 1 && pending_cnt >= 1 {
                let owner = with_ports[0]
                    .get("label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("其中一台");
                let (cu, fi) = hosts
                    .iter()
                    .flat_map(|l| {
                        l.get("hard")
                            .and_then(|h| h.as_array())
                            .map(|a| a.as_slice())
                            .unwrap_or(&[])
                    })
                    .fold((0u32, 0u32), |acc, h| {
                        let n = h.get("at_least").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        match h.get("slot").and_then(|v| v.as_str()) {
                            Some("copper_ports") => (acc.0 + n, acc.1),
                            Some("fiber_ports") => (acc.0, acc.1 + n),
                            _ => acc,
                        }
                    });
                let qty = if cu > 0 { cu } else { fi };
                let kind = if cu > 0 { "电口" } else { "光口" };
                notes.push(format!(
                    "本单有 {} 台能接端口的设备，只有「{owner}」带了端口数——这 {qty} 个{kind}是按同段写上去的，是不是给它的请确认；若这些口是给另一台（比如还在待定的那台交换机），请把那台单独写一行"
                    , hosts.len()
                ));
            }
        }
    }
    let real = lines
        .iter()
        .filter(|l| {
            let class = l.get("class").and_then(|v| v.as_str());
            matches!(
                class,
                Some("switch")
                    | Some("gateway")
                    | Some("router")
                    | Some("firewall")
                    | Some("bridge")
                    | Some("ap")
                    | Some("chassis")
            ) || (class == Some("ac")
                && l.get("label")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.to_ascii_uppercase().contains("AC")))
        })
        .count();
    // round 519（T28 P2-516-2）：`real` 只数能选型的品类，可「超出产品库能力」的层（100G/25G…）
    // 也是**读出来的结果**。原来这里一律 None → 上层退回自由文本解析，于是
    // `2 台 25G 交换机；24 个电口` 被重读成「一台 24 口机」：25G 与 2 台一起消失、一个字不提。
    // 有占位层就照结构返回，让「另需采购 / 超库能力」那条出口把话说完。
    // 只认「超出产品库能力」这一种占位层（25G/40G/100G…）：那是**读准了、库里没有**的确定结论。
    // 其余「另需采购」占位层不放行——`接入层交换机 支持 CAPWAP 管理，共 5 台` 这种是
    // 库里有这台机器、只是口数没读出来，交回自由文本才能给出「你写了 5 台交换机，但没写要几个口」
    // 这句可执行的追问，落成「库里没有」反而是错归因（P2-506-1 同族）。
    let beyond = lines
        .iter()
        .filter(|l| {
            l.get("class").and_then(|v| v.as_str()) == Some("out_of_scope")
                && l.get("label")
                    .and_then(|v| v.as_str())
                    .is_some_and(layer_beyond_capacity)
        })
        .count();
    // round 615（T28 r19 §6）：配件段补成占位层（只在已经有真实层时才补——
    // 整句只有配件的由 `to_demand` 走拒答那条，文案更具体）。
    for (name, qty) in accessory_oos {
        lines.push(json!({"label": name, "class": "out_of_scope", "qty": qty, "hard": []}));
    }
    if real == 0 && beyond == 0 {
        return None;
    }
    Some((lines, notes))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Media {
    Copper,
    Fiber,
    /// 万兆光口（`10GE` / `1G/10G SFP+` 这类速率前缀带 10G 的写法）。
    /// 单独一档：它既不该记成电口，也不该记成千兆光口——万兆口径由 `fiber_10g_ports` 单独记账。
    TenG,
    /// D-539：25G / 40G / 100G 光口。库里没有对应槽位，**不计入千兆光口**——
    /// 原来它被归成 `Fiber`，「4 个 25G 光口」就等于「4 个千兆光口」，
    /// 结果页显示「光口 4/4 已满足」，客户以为配了 25G，实际配的是千兆。
    HighSpeed,
    Ambiguous,
}

/// 抽「N 万兆」里的 N。认 `4万兆` / `4 个万兆` / `4×万兆`；`万兆上联` 这种没数字的不算。
/// D-525 / round 183 P1：说「不要框式」不能被当成要框式。
///
/// 原来只排「非框式 / 非机框 / 不用框式」三个定串，实测「不是框式交换机：」「本项目不采用框式：」
/// 都判成了 chassis，否定句还被原样印成层名。这里把常见的否定组合列全：
/// 判据是「框式/机框」前后出现这套说法之一，就按**不是框式**处理。
/// 不写单字「不」，是因为「不超过 24 口的框式机箱」里的「不」是修饰口数，不是否定形态。
fn chassis_negated(p: &str) -> bool {
    // 模式：否定词 +（可选动词：用 / 选 / 配 / 采用 / 使用）+ 框式 / 机框 / 主机箱。
    // 不用单字「不」直接判，避免「不超过 24 口的框式机箱」被误当成否定形态；
    // 也不写死整串，否则「不想要机框 / 不要求框式 / 拒绝机框」这类同义写法会再漏
    // （R-30 第二轮复核 §9.5）。
    const NEG: [&str; 26] = [
        "不是", "非", "不采用", "不使用", "不需要", "不要用", "不要", "不用",
        "不想要", "不要求", "不选", "不配", "取消", "无需", "拒绝", "不支持",
        "没有", "别配", "不能", "不打算", "不准备", "不准", "不许", "不得",
        "禁止", "勿",
    ];
    const VERB: [&str; 5] = ["用", "选", "配", "采用", "使用"];
    for noun in ["框式", "机框", "主机箱"] {
        for neg in NEG {
            if p.contains(&format!("{neg}{noun}")) {
                return true;
            }
            if VERB.iter().any(|v| p.contains(&format!("{neg}{v}{noun}"))) {
                return true;
            }
        }
    }
    false
}

/// D-584（2026-12-12 用户拍板「2.5G / 万兆电口都当普通电口，相加」）：
/// 把「万兆电口 / 10G 电口 / 2.5G 电口」这类**写明电口**的速率写法抹成「电口」，
/// 好让下面所有「光口」计数函数看不见它——不然 `24 个 10G 电口` 会既给电口 24、
/// 又凭空多要 24 个万兆光口（实测把接入层整层判成配不出）。
/// 只抹「速率词 + 电口」紧邻的写法，`10G SFP+` / `万兆光口` 一律不动。
/// 带**左边界**的整词替换：`5GBASE-T` 不许在 `25GBASE-T` 里再匹配一次
/// （P2-359-1：`4 个 25GBASE-T电口` 被替换成「2电口」，凭空多出 2 个口）。
fn replace_token(s: &str, tok: &str, repl: &str) -> String {
    if tok.is_empty() || !s.contains(tok) {
        return s.to_string();
    }
    let b: Vec<char> = s.chars().collect();
    let tk: Vec<char> = tok.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < b.len() {
        if i + tk.len() <= b.len() && b[i..i + tk.len()] == tk[..] {
            // 左边紧贴字母/数字/小数点时不算整词（25GBASE-T 里的 5GBASE-T）
            let prev_ok = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == '.');
            // 右边紧贴字母时也不算（`10G` 不许吃掉 `10GBASE` 的开头，那是另一个整词）
            let next_ok = i + tk.len() >= b.len()
                || !(b[i + tk.len()].is_ascii_alphanumeric() && tk.last().map_or(false, |c| c.is_ascii_alphanumeric()));
            if prev_ok && next_ok {
                out.push_str(repl);
                i += tk.len();
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// P3-359-2：`10GBASE-T 光口` / `10GBASE-T SR` 是自相矛盾的写法——
/// `BASE-T` 是双绞线（网线）标准，光纤那边叫 `BASE-SR` / `BASE-LR`。
/// 这种句子照电口记账是对的（D-584），但交付页必须点出来，不然客户按「光口」理解会缺货。
fn copper_base_t_with_fiber_word(t: &str) -> bool {
    let b: Vec<char> = t.chars().collect();
    for p in ["BASE-TX", "BASE-T"] {
        let pc: Vec<char> = p.chars().collect();
        let mut i = 0usize;
        while i + pc.len() <= b.len() {
            if b[i..i + pc.len()] == pc[..] {
                let tail: String = b[i + pc.len()..(i + pc.len() + 10).min(b.len())].iter().collect();
                let tail = tail.trim_start_matches(|c: char| c == ' ' || c == '-' || c == '/' || c == '、');
                let up = tail.to_uppercase();
                if tail.starts_with("光口")
                    || tail.starts_with("光模块")
                    || up.starts_with("SFP")
                    || up.starts_with("SR")
                    || up.starts_with("LR")
                    || up.starts_with("SX")
                    || up.starts_with("LX")
                {
                    return true;
                }
            }
            i += 1;
        }
    }
    false
}

fn mask_copper_rate(t: &str) -> String {
    let mut s = t.to_string();
    // round 359：`10GBASE-T` / `10G BASE-T` 是电口的**标准写法**（BASE-T = 双绞线），
    // 招标清单常这么写；只抹 -T / -TX，`10GBASE-SR` / `10GBASE-LR`（光纤）一律不动。
    for r in [
        "10GBASE-TX", "10GBASE-T", "10G BASE-TX", "10G BASE-T",
        "5GBASE-T", "2.5GBASE-TX", "2.5GBASE-T", "2.5G BASE-T",
        "10GE", "10G", "10ge", "10g", "2.5GE", "2.5G", "2.5ge", "2.5g",
        "25GE", "25G", "40G", "100G", "万兆", "千兆",
    ] {
        s = replace_token(&s, &format!("{r}电口"), "电口");
        s = replace_token(&s, &format!("{r} 电口"), "电口");
    }
    // 不带「电口」二字的 `10GBASE-T` 也是电口（BASE-T = 双绞线，没有第二种可能）：
    // 招标清单会写「24 个 10GBASE-T」直接接下一项，前面那版只抹带「电口」的写法，
    // 这种裸写法仍被当万兆光口（实测 `24 个 10GBASE-T` 凭空要 24 个万兆光口）。
    for r in [
        "10GBASE-TX", "10GBASE-T", "10G BASE-TX", "10G BASE-T",
        "5GBASE-T", "2.5GBASE-TX", "2.5GBASE-T", "2.5G BASE-T",
    ] {
        s = replace_token(&s, r, "电口");
    }
    s
}

fn ten_gig_count(seg: &str) -> Option<u32> {
    let seg = mask_copper_rate(seg);
    let seg: &str = &seg;
    let b: Vec<char> = seg.chars().collect();
    let key: Vec<char> = "万兆".chars().collect();
    let mut i = 0;
    // D-539（第二轮）：两种写法都要认，且**后置优先**。
    // ① 后置「万兆光口 4 个」「万兆 SFP+ 4 口」：数字紧跟介质词，归属最确定。
    //   先认它，是因为「电口 24个 万兆光口 4个」这种句子里，往前找会取到 24（前一个字段的电口数），
    //   把 24 个电口当成 24 个万兆——配出来贵十倍，这是实测踩到的。
    while i + 1 < b.len() {
        if b[i] == key[0] && b[i + 1] == key[1] {
            let mut j = i + 2;
            let mut guard = 0;
            // 必须真的跳过一个**介质词**（光/口/端/SFP+），否则「4个万兆 2台」里
            // 那个 2 是台数，会被当成 2 个万兆口——实测把三档都算歪了。
            let mut crossed_media = false;
            while j < b.len() && guard < 10 {
                let c = b[j];
                if matches!(c, '光' | '口' | '端' | '+') {
                    crossed_media = true;
                    j += 1;
                    guard += 1;
                    continue;
                }
                if c == ' ' || c == '个' {
                    j += 1;
                    guard += 1;
                    continue;
                }
                let up: String = b[j..(j + 3).min(b.len())]
                    .iter()
                    .collect::<String>()
                    .to_uppercase();
                if up.starts_with("SFP") {
                    crossed_media = true;
                    j += 3;
                    guard += 3;
                    continue;
                }
                break;
            }
            if !crossed_media {
                j = b.len(); // 不算后置写法，交给前置规则
            }
            if j < b.len() && b[j].is_ascii_digit() {
                let st = j;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                // 「万兆光口 2.5G」这类小数不是口数；
                // 「万兆光口 1台」里的 1 是**整机台数**，不是口数——实测它把
                // 「24 千兆 + 4 万兆 1 台」读成「4 千兆 + 1 万兆」，整层配额塌掉。
                let after_unit = b.get(j).copied();
                let counting_unit = matches!(
                    after_unit,
                    Some('台') | Some('块') | Some('套') | Some('条') | Some('人') | Some('间') | Some('层')
                );
                // 「万兆SFP+光口 8个电口」：这个 8 属于**后面的电口字段**，不是万兆口数。
                // 判据：数字后是「个」且再后面紧跟「电」——那就交给电口统计，别抢。
                let looks_like_copper = b.get(j) == Some(&'个') && b.get(j + 1) == Some(&'电');
                // P2-363-1（round 365）：这个数字其实是**后面的 SFP 字段**——「24个万兆光口 4个SFP+」
                // 里那个 4 属于 SFP+，不是万兆词的口数。原来后置读法把它抢走，导致
                // 24 个万兆口留在千兆光里；又和 SFP+ 的份数相加扣两遍，把千兆光需求削掉 4~8 口。
                let sfp_at = {
                    let k = if b.get(j) == Some(&'个') { j + 1 } else { j };
                    let tail: String = b[k..(k + 3).min(b.len())].iter().collect::<String>().to_uppercase();
                    tail.starts_with("SFP")
                };
                if !(j < b.len() && b[j] == '.')
                    && !counting_unit
                    && !looks_like_copper
                    && !sfp_at
                {
                    let n: u32 = b[st..j].iter().collect::<String>().parse().unwrap_or(0);
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
        }
        i += 1;
    }
    // ② 前置「4 个万兆光口」：往前找最近的数字，中间只允许「个/口/×/*/空格」。
    //   遇到介质词（电口/光口/端口）就停——数字属于前一个字段，不能拿过来。
    i = 0;
    while i + 1 < b.len() {
        if b[i] == key[0] && b[i + 1] == key[1] {
            let mut j = i;
            while j > 0 {
                j -= 1;
                let c = b[j];
                if c.is_ascii_digit() {
                    let mut k = j;
                    while k > 0 && b[k - 1].is_ascii_digit() {
                        k -= 1;
                    }
                    let num: String = b[k..=j].iter().collect();
                    return num.parse::<u32>().ok().filter(|n| *n > 0);
                }
                if c == '口' {
                    // 「电口 / 光口 / 端口」的「口」是介质词尾，数字不属于「万兆」；
                    // 「4口万兆」的「口」紧挨数字，属于本字段。
                    if j > 0 && matches!(b[j - 1], '电' | '光' | '端') {
                        break;
                    }
                    continue;
                }
                if !matches!(c, '个' | '×' | '*' | ' ') {
                    break;
                }
            }
        }
        i += 1;
    }
    None
}

/// 抽「K 台」。认 `9台` / `9 台` / `×9` / `*9`。没有就不算层。
/// 中文数字字符集（`两` 按 `二` 算）。
fn is_cn_num(c: char) -> bool {
    matches!(
        c,
        '零' | '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '千'
            | '万' | '两' | '廿' | '卅' | '卌'
    )
}

/// 单个中文数字字（`一`～`九`）——只用来识别「三五个」这种连写区间，不参与取值。
fn cn_single_digit(c: char) -> Option<u32> {
    if c == '两' {
        return Some(2);
    }
    "一二三四五六七八九"
        .chars()
        .position(|x| x == c)
        .map(|i| i as u32 + 1)
}

/// 中文数字串取值（支持 `两 / 十二 / 二十 / 一百二十三 / 一万 / 三千五百`）。
///
/// round 462（review 460 P2-460-2）：原来不认 `千 / 万`——`24 口交换机 一万台` 抽不到台数，
/// 整行按 **1 台** 出，少 9999 台且一个字都不解释，比拒答更危险（客户看着方案挺像回事）。
/// `万` 按「大单位」累加：`一万` = 10000、`十万` = 100000。
fn cn_value(t: &str) -> Option<u32> {
    if t.is_empty() {
        return None;
    }
    // round 490：`廿 / 卅 / 卌` 是**确定值**（20 / 30 / 40），不是区间词——484 交接里把它
    // 混进「区间/模糊不猜」一起拒答，是把词表缺字当成安全边界。这里先展开成标准写法再走同一套取值。
    let s = t
        .replace('两', "二")
        .replace('廿', "二十")
        .replace('卅', "三十")
        .replace('卌', "四十");
    let digit = |c: char| "零一二三四五六七八九".chars().position(|x| x == c).map(|i| i as u32);
    // section 是「万」以下的这一段（如 `三千五百`），total 是已经进位的万级部分。
    let mut total = 0u32;
    let mut section = 0u32;
    let mut num: Option<u32> = None;
    for c in s.chars() {
        match c {
            '十' => section += num.take().unwrap_or(1) * 10,
            '百' => section += num.take().unwrap_or(1) * 100,
            '千' => section += num.take().unwrap_or(1) * 1000,
            '万' => {
                section += num.take().unwrap_or(0);
                total += section.max(1) * 10_000;
                section = 0;
            }
            _ => num = Some(digit(c)?),
        }
    }
    let total = total + section + num.unwrap_or(0);
    if total == 0 {
        None
    } else {
        Some(total)
    }
}

/// 前缀形式的中文数字：返回 (值, 用掉的字节数)。
fn cn_numeral_prefix(s: &str) -> Option<(u32, usize)> {
    let mut used = 0usize;
    let mut take = String::new();
    for c in s.chars() {
        if is_cn_num(c) {
            take.push(c);
            used += c.len_utf8();
        } else {
            break;
        }
    }
    cn_value(&take).map(|v| (v, used))
}


/// round 512：把一个段里「多处设备 + 台数」切开。
/// 判据：出现「数字(+个)台」且其后紧跟设备词，并且它**前面还有别的设备词**时，就在这个数字处切。
/// 只认这几种设备词，判不出来不切——切错会把一台设备的端口拆给另一台。
fn split_compound_device(seg: &str, disp: &str) -> Vec<String> {
    const DEVS: [&str; 11] = ["交换机", "网关", "路由器", "防火墙", "AP", "无线接入点", "面板", "OLT", "服务器", "存储", "机框"];
    let body: Vec<char> = seg.chars().collect();
    let mut cuts: Vec<usize> = Vec::new();
    let mut i = 0usize;
    let mut seen_dev = false;
    while i < body.len() {
        if body[i].is_ascii_digit() {
            let mut j = i;
            while j < body.len() && body[j].is_ascii_digit() { j += 1; }
            let mut k = j;
            while k < body.len() && body[k].is_whitespace() { k += 1; }
            let mut ge_unit = false;
            if k < body.len() && body[k] == '个' { ge_unit = true; k += 1; }
            while k < body.len() && body[k].is_whitespace() { k += 1; }
            if k < body.len() && body[k] == '台' {
                let mut m = k + 1;
                while m < body.len() && body[m].is_whitespace() { m += 1; }
                let tail: String = body[m..(m + 6).min(body.len())].iter().collect();
                if seen_dev && DEVS.iter().any(|d| tail.starts_with(d)) {
                    cuts.push(i);
                }
            } else if ge_unit && k < body.len() {
                // `26 个面板 AP`：单位是「个」、后面直接跟设备名，同样算另一台设备。
                let tail: String = body[k..(k + 6).min(body.len())].iter().collect();
                if seen_dev && DEVS.iter().any(|d| tail.starts_with(d)) {
                    cuts.push(i);
                }
            }
            i = j;
            continue;
        }
        let tail: String = body[i..(i + 6).min(body.len())].iter().collect();
        if DEVS.iter().any(|d| tail.starts_with(d)) {
            seen_dev = true;
        }
        i += 1;
    }
    if cuts.is_empty() {
        return vec![disp.to_string()];
    }
    let mut out = Vec::new();
    let mut prev = 0usize;
    for c in cuts {
        let piece: String = body[prev..c].iter().collect();
        let piece = piece.trim().to_string();
        if !piece.is_empty() {
            out.push(piece);
        }
        prev = c;
    }
    let last: String = body[prev..].iter().collect();
    let last = last.trim().to_string();
    if !last.is_empty() {
        out.push(last);
    }
    if out.is_empty() {
        vec![disp.to_string()]
    } else {
        out
    }
}

fn seg_of(t: &str) -> &str { t }

fn qty_of(seg: &str) -> Option<u32> {
    let chars: Vec<char> = seg.chars().collect();
    // D-489：整机优先按「台」认。清单里「配置3块48万兆板卡…1台」会先撞上「3块」，
    // 把板卡数当成台数。
    for want in [true, false] {
        if let Some(n) = qty_of_with(&chars, want) {
            return Some(n);
        }
    }
    let _ = &chars;
    for (sym, _) in [('×', 0), ('*', 0)] {
        if let Some(i) = chars.iter().position(|c| *c == sym) {
            let digits: String = chars[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<u32>() {
                if n > 0 {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// 一台设备自己的台数：只在**提到这台设备的那一段**里找「N 台」。
///
/// round 462（review 461 P2-461-1）：拒答原来拿全句的 `qty_of` 和「句里有交换机」拼在一起，
/// `30 台无线AP楼，2 台交换机` 于是被回成「你写了 30 台交换机」——台数是 AP 的、设备名是交换机的，
/// 一句里两处都说错。设备名和台数必须来自同一段。
fn qty_of_device(title: &str, device: &str) -> Option<u32> {
    /// 「共 5 台」「合计 5 台」这种只剩数量的尾巴段：台数仍属于上一段那台设备。
    fn is_pure_qty_seg(seg: &str) -> bool {
        let mut rest = seg.trim();
        for p in ["共", "合计", "总共", "一共"] {
            if let Some(t) = rest.strip_prefix(p) {
                rest = t.trim_start();
            }
        }
        rest.chars().any(|c| c.is_ascii_digit())
            && rest.chars().all(|c| {
                c.is_ascii_digit()
                    || c.is_whitespace()
                    || matches!(c, '台' | '只' | '套' | '块' | '条' | '对' | '根' | '箱' | '张' | '片')
            })
    }
    let segs: Vec<&str> = title
        .split(['，', ',', '、', '；', ';', '和', '与', '及', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    for (i, seg) in segs.iter().enumerate() {
        if !seg.contains(device) {
            continue;
        }
        if let Some(q) = qty_of(seg) {
            return Some(q);
        }
        // `接入层交换机 支持 CAPWAP 管理，共 5 台`：台数落在下一段的纯数量尾巴里。
        if let Some(next) = segs.get(i + 1) {
            if is_pure_qty_seg(next) {
                if let Some(q) = qty_of(next) {
                    return Some(q);
                }
            }
        }
    }
    None
}

/// 「2.5 台」这种小数台数，返回原文数字串（用于出声「已向上取整」）。
fn fractional_qty(t: &str) -> Option<String> {
    let b: Vec<char> = t.chars().collect();
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let st = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i < b.len() && b[i] == '.' {
            let mut k = i + 1;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            if k > i + 1 {
                let mut j = k;
                while j < b.len() && b[j] == ' ' {
                    j += 1;
                }
                if j < b.len() && b[j] == '台' {
                    return Some(b[st..k].iter().collect());
                }
            }
        }
        i = st + 1;
    }
    None
}

fn qty_of_with(chars: &[char], only_tai: bool) -> Option<u32> {
    for i in 0..chars.len() {
        // D-487：量词不止「台」——网桥按「对」、硬盘按「块」、线缆按「条」、机柜按「台」。
        // 只认「台」会把这些行整条丢掉（qty 抽不到 → 段被跳过）。
        // **刻意不含「个」**：招标里「24 个千兆 SFP」的「个」是端口，不是整机台数。
        if only_tai {
            if chars[i] != '台' {
                continue;
            }
        } else if !matches!(
            chars[i],
            '套' | '对' | '块' | '条' | '根' | '箱' | '只' | '张' | '片' | '款'
        ) {
            continue;
        }
        // D-489：数字必须紧贴量词。原来允许跨空格回退，
        // 「600*600*600 3台」会拼成 6003 台。
        let mut j = i;
        while j > 0 && chars[j - 1] == ' ' {
            j -= 1;
        }
        let mut digits = String::new();
        while j > 0 && chars[j - 1].is_ascii_digit() {
            j -= 1;
            digits.insert(0, chars[j]);
        }
        // round 431：「2.5 台」原来只回读到小数点后面的 5，台数变成 5 台（实际要 3 台）。
        // 小数部分照收，整机台数向上取整——半台机器买不到。
        if j > 1 && chars[j - 1] == '.' && chars[j - 2].is_ascii_digit() {
            let mut k = j - 1;
            let mut whole = String::new();
            while k > 0 && chars[k - 1].is_ascii_digit() {
                k -= 1;
                whole.insert(0, chars[k]);
            }
            if let Ok(w) = whole.parse::<u32>() {
                if w > 0 {
                    return Some(w + 1);
                }
            }
        }
        if let Ok(n) = digits.parse::<u32>() {
            if n > 0 {
                return Some(n);
            }
        }
        // round 460（review 457 Q4 的方向）：**中文数字台数进 qty**。
        // `交换机 两台` 原来 qty 抽不到 → 整行被当 1 台，客户写「两台」等于没写。
        let mut k = j;
        while k > 0 && is_cn_num(chars[k - 1]) {
            k -= 1;
        }
        if k < j {
            let t: String = chars[k..j].iter().collect();
            if let Some(n) = cn_value(&t) {
                // round 464（review 462 P2-462-1）：从「台」往前只扫中文，`20 万台` 只吃到「万」=10000，
                // 前面的 20 被丢掉——20 万台读成 1 万台，金额差 19 倍且不出声。
                // 「只有单位」的中文段（十/百/千/万）要跟紧贴的阿拉伯数字（可带小数点）相乘。
                let scale_only = t.chars().all(|c| matches!(c, '十' | '百' | '千' | '万'));
                if scale_only {
                    // `二十 万台`：中文数字与「万」之间隔了个空格，回扫会断成「二十」+「万」，
                    // 只读到「万」=10000。跨空格拼回去整段再读一次（`二十万`=200000）。
                    let mut k2 = k;
                    while k2 > 0 && chars[k2 - 1] == ' ' {
                        k2 -= 1;
                    }
                    if k2 > 0 && is_cn_num(chars[k2 - 1]) {
                        let mut k3 = k2;
                        while k3 > 0 && is_cn_num(chars[k3 - 1]) {
                            k3 -= 1;
                        }
                        let whole: String =
                            chars[k3..j].iter().filter(|c| **c != ' ').collect();
                        if let Some(v) = cn_value(&whole) {
                            return Some(v);
                        }
                    }
                    let mut d = k;
                    while d > 0 && chars[d - 1] == ' ' {
                        d -= 1;
                    }
                    let mut tail: Vec<char> = Vec::new();
                    while d > 0 && (chars[d - 1].is_ascii_digit() || chars[d - 1] == '.') {
                        tail.push(chars[d - 1]);
                        d -= 1;
                    }
                    tail.reverse();
                    let num: String = tail.iter().collect();
                    if !num.is_empty() && num != "." {
                        if let Ok(f) = num.parse::<f64>() {
                            let total = (f * n as f64).round();
                            if (1.0..1e9).contains(&total) {
                                return Some(total as u32);
                            }
                        }
                    }
                }
                return Some(n);
            }
        }
    }
    for (sym, _) in [('×', 0), ('*', 0)] {
        if let Some(i) = chars.iter().position(|c| *c == sym) {
            let digits: String = chars[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<u32>() {
                if n > 0 {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// 抽「N 口 / N 个」。介质看数字前后一小段窗口里的词。

/// 一段文字里的「电口下限 / 光口下限」：相同数值只算一次（清单会重复写同一个数），
/// 不同数值相加（"24 电口 + 4 光口"）。
/// 「主控处理单元 / 线卡 / 业务接口板 / 引擎」这类**板卡**段，不是独立设备。
///
/// 判据只认板卡报名词，不认「交换机」——否则会把下一台交换机误当成本机的板卡。
fn is_board_seg(seg: &str) -> bool {
    const KEYS: [&str; 5] = ["主控处理单元", "主控板", "线卡", "业务接口板", "接口板"];
    KEYS.iter().any(|k| seg.contains(k))
}

/// 板卡规格里的端口数：`2*10GE(SFP+)+24*GE(SFP)` → (千兆光 24, 万兆光 2)。
///
/// 不能用 `sfp_ports`：它按「SFP 后面最近的数」取值，`2*10GE(SFP+)+24*GE(SFP)` 会把
/// 24 读成万兆数（案例 11 实测），于是「24 个千兆光」变成了「24 个万兆光」。
/// 板卡规格的写法是固定的「N*速率GE」，直接按这个形状读，比找 SFP 稳。
/// 「或」是二选一（本机可选配 2 万兆+24 千兆，或 8 万兆），取**第一个**分支（配置最小、不虚高）。
fn board_ports(seg: &str) -> (u32, u32) {
    let head = seg.split('或').next().unwrap_or(seg);
    let b: Vec<char> = head.chars().collect();
    let (mut gig, mut ten) = (0u32, 0u32);
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let mut k = i;
        while k < b.len() && b[k].is_ascii_digit() {
            k += 1;
        }
        let num: u32 = b[i..k].iter().collect::<String>().parse().unwrap_or(0);
        // 数字与速率之间只允许 * × 和空格
        let mut j = k;
        while j < b.len() && matches!(b[j], '*' | '×' | ' ') {
            j += 1;
        }
        let tail: String = b[j..b.len().min(j + 4)].iter().collect();
        if tail.starts_with("10GE") {
            ten = ten.max(num);
        } else if tail.starts_with("GE") {
            gig = gig.max(num);
        }
        i = k;
    }
    (gig, ten)
}

/// 招标语义：只有这种需求才把「交换容量 / 包转发率」当废标线（D-482 的原文就是「招标单」）。
///
/// 普通清单里这两个数是抄模板的规格描述。当硬约束的代价是实测出来的：
/// 案例 11 明确写着「容量 396Gbps / 转发 110Mpps」，把这两条当废标线，
/// 整单 738,077（成本 225,617）；降为「可降项 + 说明偏离」后 257,867（成本 64,256）。
/// 而专家成品对这 42 项里的 11 项都写的是负偏离——说明它本来就不是废标线。
/// 反过来，真招标单（出现「废标 / 投标 / 技术规范」等字样）该否就否，不能靠偏离糊过去。
/// 这段是不是「废标线」口径。
///
/// 判据只能落在**明确的强制语义**上，不能落在「招标」这个泛词上：
/// 项目名常写「XX招标中心弱电工程」，用单字「招标」判会把普通清单整单判成招标单，
/// 两率变硬约束、白贵几千块（审查 T16 抓的反例）。
/// 反过来，「≥396Gbps」「不低于 396Gbps」是同一句话，前者更常见，
/// 漏了 `≥` 就等于把废标线当可降项（同一轮审查抓的：一字之差 7 倍价差）。
fn bid_spec(seg: &str, prev: Option<&str>) -> bool {
    const KEYS: [&str; 8] = [
        "废标",
        "投标",
        "技术规范",
        "必须满足",
        "不低于",
        "不得低于",
        "招标文件",
        "招标要求",
    ];
    let hit = |t: &str| KEYS.iter().any(|k| t.contains(k));
    if hit(seg) {
        return true;
    }
    // 符号写法：`交换容量≥396Gbps` / `包转发率 >= 110Mpps`。
    // 只认紧跟在指标名后面的那一个符号，避免别的 `≥`（如「≥24 口」）误把整段判成招标。
    let sym_after = |key: &str| {
        seg.find(key).map_or(false, |i| {
            let tail: String = seg[i + key.len()..].chars().take(6).collect();
            tail.contains('≥') || tail.contains('≧') || tail.contains(">=")
        })
    };
    if sym_after("交换容量") || sym_after("包转发率") {
        return true;
    }
    // 上一段是标题行：「技术规范（必须满足）：」这种短行，指标在下一段。
    prev.map_or(false, |p| {
        let p = p.trim();
        p.chars().count() <= 24 && hit(p)
    })
}

/// 高速率裸口改写的**两种用法**（round 412 合并）。
enum UltraMask {
    /// 改写成「速率 + 光口」：光口账（`rate_coded_fiber_counts`）要看到「光口」才记账。
    AsFiber,
    /// 改写成「高速」：端口合计（`ports_in`）看到「口」就会当成一个普通口，必须抹掉。
    AsSkip,
}

/// round 392 / 412：把 `400GE口` / `50GE口` 这类**≥50G 速率代号 + 裸口**改写掉。
///
/// 50G 以上没有商用铜介质，`400GE 口` 只可能是光口；不改写，下游三条路径
/// （`grab_num` 的「口」、`ports_in` 的端口合计、`gige_copper_count` 的千兆词）
/// 都会把它当铜口：实测 `4 个 400GE 口` 出的是「4 个千兆电口」。
///
/// 原来这里有两个函数，靠「谁先调」分工（一个保「光口」、一个抹成「高速」），
/// 改一个忘另一个就会在另一条路上复发。合并成一个带参函数，两种改写并排写死。
fn mask_ultra_rate(t: &str, mode: UltraMask) -> String {
    const RATES: [&str; 4] = ["50", "200", "400", "800"];
    let mut s = t.to_string();
    for r in RATES {
        for suffix in ["GE口", "G口", "GE 口", "G 口"] {
            let from = format!("{r}{suffix}");
            let mut out = String::with_capacity(s.len());
            let mut rest = s.as_str();
            while let Some(pos) = rest.find(&from) {
                let (head, tail) = rest.split_at(pos);
                // 前面紧贴数字/字母的（`2400GE口`）不是整词，不碰
                let prev_ok = !head
                    .chars()
                    .last()
                    .map(|c| c.is_ascii_alphanumeric())
                    .unwrap_or(false);
                out.push_str(head);
                match mode {
                    UltraMask::AsFiber if prev_ok => out.push_str(&format!("{r}G光口")),
                    UltraMask::AsSkip => out.push_str("高速"),
                    _ => out.push_str(&from),
                }
                rest = &tail[from.len()..];
            }
            out.push_str(rest);
            s = out;
        }
    }
    s
}

fn mask_ultra_rate_as_fiber(t: &str) -> String {
    mask_ultra_rate(t, UltraMask::AsFiber)
}

fn mask_ultra_rate_as_skip(t: &str) -> String {
    mask_ultra_rate(t, UltraMask::AsSkip)
}

/// 这一层是不是「超出产品库能力」而不是「另买一台就行」。
///
/// round 410（392 判词 nit 2）：400G / 100G 这类层原来和「网线、机柜」一起列在
/// 「另需采购（库里没有）」下面。文案方向是错的：网线是去五金店买，400G 交换机是
/// 产品池里根本没有、要单独立项另找供应商——混在一句里，客户会以为「再买一台」就完事。
/// 这一层明说了「主备 / 热备 / 冗余」吗（round 414）。
///
/// 实测：`核心交换机 48个千兆电口 2台（主备）` 原来给的口径是「每台 ≥48、合计 96 口」——
/// 数字没错（两台各自都得能带 48 口），但「合计 96」读起来像「要 96 口的容量」，
/// 主备的心思是「一台倒了另一台顶」，容量只算 48。交出口径要说出这一点。
/// 这一段写了几个 2.5G 电口（round 416）。
///
/// 实测：`4个2.5G电口 24个千兆电口` 里那 4 个 2.5G 口只被算进「电口合计 28」，
/// **速率被吞掉了**——一台 28 口全千兆的机器照样能满足「电口 ≥28、千兆 ≥24」，
/// 客户要的 2.5G 口一个都没有。2.5G 槽位（`copper_2_5g_ports`）目前是 `rule_only`
/// （D-347 定的「只入库、未接判定」），**不能在本轮私自接进淘汰线**（属口径变更，
/// 要人拍板）；但也不能继续静默——至少把话说出来，让人知道这条单子 2.5G 没被卡。
pub fn two_point_five_g_ports(seg: &str) -> Option<u32> {
    let b: Vec<char> = seg.chars().collect();
    let mut i = 0usize;
    while i + 3 < b.len() {
        let is_25 = b[i] == '2' && b[i + 1] == '.' && b[i + 2] == '5' && matches!(b[i + 3], 'G' | 'g');
        if !is_25 {
            i += 1;
            continue;
        }
        // round 599（T28 R5-1）：介质不止「紧挨着」一种写法。`2.5G的光口` / `2.5G全光口` /
        // `2.5G SFP光口` 都是光口，原来只跳过空格看**一个**字符，这几种一律判成电口——
        // 同一批口被说成「只按电口总数算、速率没卡」，而「按千兆顶、速率不足」那条整条没了。
        // 复用口（`2.5G光电复用口`）两侧各记一份：这里照记电口，光口由光口侧另记
        let is_mux = {
            let at = |k: usize, c: char| b.get(k) == Some(&c);
            let mut t2 = i + 4;
            let mut steps = 0usize;
            let mut hit = false;
            while t2 < b.len() && steps < 12 {
                if at(t2, '光') && at(t2 + 1, '电') && at(t2 + 2, '复') && at(t2 + 3, '用') {
                    hit = true;
                    break;
                }
                // round 601：`2.5G复用口` 不写「光电」也是复用口。
                if at(t2, '复') && at(t2 + 1, '用') {
                    hit = true;
                    break;
                }
                if b[t2].is_ascii_digit() || matches!(b[t2], '口' | '，' | ',' | '。' | '；' | ';' | '、') {
                    break;
                }
                t2 += 1;
                steps += 1;
            }
            hit
        };
        if is_mux {
            // 复用口有专有提示（见 `two_point_five_mux_ports` 的调用点），这里不再叠一条「2.5G 电口」，
            // 否则同一批口被说两次、还一次说电一次说光。
            i += 4;
            continue;
        }
        if two_point_five_media_at(&b, i + 4) == Some(true) {
            i += 4;
            continue;
        }
        // 数量在代号前（可能隔着「个」「口」「空格」）
        let mut m = i;
        while m > 0 && matches!(b[m - 1], '个' | '口' | ' ' | '\u{3000}') {
            m -= 1;
        }
        let mut k = m;
        while k > 0 && b[k - 1].is_ascii_digit() {
            k -= 1;
        }
        if k < m {
            let num: String = b[k..m].iter().collect();
            if let Ok(n) = num.parse::<u32>() {
                return Some(n);
            }
        }
        return None;
    }
    None
}

/// `from` 往后的介质：`Some(true)` = 光口，`Some(false)` = 电口，`None` = 判不出。
///
/// 中间允许夹空格、「的」、「全」、`SFP` 之类的修饰（`2.5G SFP+ 光口`），
/// 遇「口」「模块」、数字、标点就停——再往后就不是这批口的定语了。
fn two_point_five_media_at(b: &[char], from: usize) -> Option<bool> {
    let at = |i: usize, c: char| b.get(i) == Some(&c);
    let mut t = from;
    let mut steps = 0usize;
    while t < b.len() && steps < 12 {
        // round 600（T28 R6-1）：`多模光模块` / `单模光口` 里的「模 + 光」原来被当成「模块」的停止符，
        // 整句判成电口，`2.5G多模光模块` 连槽位都落 copper——光模块是本行标准写法（D-493 按单模/多模挑）。
        // 现在只有「模 + 块」才停。
        // round 600（T28 R6-2）：`光电复用口` 是复用口（D-577 / D-578 要求单列），
        // 不能只记成纯光口，也不能只记成纯电口；这里认成光口，电口侧另外也记一份、并出声。
        if at(t, '光') && at(t + 1, '电') && at(t + 2, '复') && at(t + 3, '用') {
            return Some(true);
        }
        if at(t, '模') && at(t + 1, '块') {
            return None;
        }
        match b[t] {
            '光' => return Some(true),
            '电' => return Some(false),
            c if c.is_ascii_digit()
                || matches!(c, '口' | '，' | ',' | '。' | '；' | ';' | '、' | '）' | ')' | '：' | ':') =>
            {
                return None
            }
            _ => {}
        }
        t += 1;
        steps += 1;
    }
    None
}

/// `2.5G 光电复用口` 的数量：复用口的物理口就一套，电、光两侧各记一份（D-577 / D-578），
/// 由这里数一次交上层出声，免得客户照「电 4 + 光 4」买成两台。
pub fn two_point_five_mux_ports(t: &str) -> Option<u32> {
    let b: Vec<char> = t.chars().collect();
    let at = |i: usize, c: char| b.get(i) == Some(&c);
    let mut i = 0usize;
    while i + 3 < b.len() {
        let is_25 = b[i] == '2' && b[i + 1] == '.' && b[i + 2] == '5' && matches!(b[i + 3], 'G' | 'g');
        if !is_25 {
            i += 1;
            continue;
        }
        let mut t2 = i + 4;
        let mut steps = 0usize;
        let mut found = false;
        while t2 < b.len() && steps < 12 {
            if at(t2, '光') && at(t2 + 1, '电') && at(t2 + 2, '复') && at(t2 + 3, '用') {
                found = true;
                break;
            }
            // round 601（T28 R7-2 连带）：`2.5G复用口` 不写「光电」也是复用口——同一批口只能当一边用。
            // 原来只认「光电复用」，这种写法落到电口侧、还挂了句「2.5G 电口只按总数算」的错提示。
            if at(t2, '复') && at(t2 + 1, '用') {
                found = true;
                break;
            }
            if b[t2].is_ascii_digit() || matches!(b[t2], '口' | '，' | ',' | '。' | '；' | ';' | '、') {
                break;
            }
            t2 += 1;
            steps += 1;
        }
        if found {
            let mut m = i;
            while m > 0 && matches!(b[m - 1], ' ' | '\u{3000}' | '个' | '口') {
                m -= 1;
            }
            let mut s2 = m;
            while s2 > 0 && b[s2 - 1].is_ascii_digit() {
                s2 -= 1;
            }
            if s2 < m {
                return b[s2..m].iter().collect::<String>().parse::<u32>().ok();
            }
            return None;
        }
        i += 4;
    }
    None
}

/// 光口侧同理：`24个2.5G的光口` / `24个2.5G全光口` 里的「光口」离速率有修饰字，
/// `two_point_five_media_count` 只认 `SFP` / `光模块` 两个锚点，这几种漏成「没写 2.5G 光口」。
fn two_point_five_kou_count(t: &str) -> u32 {
    let b: Vec<char> = t.chars().collect();
    let mut best = 0u32;
    let mut i = 0usize;
    while i + 3 < b.len() {
        let is_25 = b[i] == '2' && b[i + 1] == '.' && b[i + 2] == '5' && matches!(b[i + 3], 'G' | 'g');
        if !is_25 {
            i += 1;
            continue;
        }
        if two_point_five_media_at(&b, i + 4) == Some(true) {
            let mut m = i;
            while m > 0 && matches!(b[m - 1], ' ' | '\u{3000}' | '个' | '口') {
                m -= 1;
            }
            let mut s = m;
            while s > 0 && b[s - 1].is_ascii_digit() {
                s -= 1;
            }
            if s < m {
                if let Ok(n) = b[s..m].iter().collect::<String>().parse::<u32>() {
                    best = best.max(n);
                }
            }
        }
        i += 4;
    }
    best
}

pub fn layer_is_standby(seg: &str) -> bool {
    ["主备", "热备", "一主一备", "1主1备", "双机", "冗余", "备份", "容灾"]
        .iter()
        .any(|k| seg.contains(k))
}

pub fn layer_beyond_capacity(label: &str) -> bool {
    ["25G", "40G", "50G", "100G", "200G", "400G", "800G", "高速"]
        .iter()
        .any(|k| label.contains(k))
}

/// round 406：`125G电口` 这类「三位数 + G」既不是口数也不是合法速率，整段被当 125 个电口。
///
/// 已知速率档（10/25/40/50/100/200/400/800）之外的 3 位及以上数字紧跟 `G`，
/// 只可能是笔误（`125G`≈`12.5G`？）或库里根本没有的速率。抹成「未知高速率」：
/// 端口账不再把它当口数，`unknown_huge_rate_tokens` 另外负责把它报给客户。
fn mask_unknown_huge_rate(t: &str) -> String {
    const KNOWN: [&str; 8] = ["100", "200", "400", "800", "10", "25", "40", "50"];
    let b: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len());
    let mut i = 0usize;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let st = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let digits: String = b[st..i].iter().collect();
            let is_g = matches!(b.get(i), Some('G') | Some('g'));
            let big = digits.len() >= 3 && !KNOWN.contains(&digits.as_str());
            if is_g && big {
                out.push_str("未知高速率");
                i += 1; // 吃掉 G
                continue;
            }
            out.push_str(&digits);
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// 给客户报「这几个数不是速率」的清单（`125G` / `150G` …）。只 3 位以上，避免误报 `24G`。
fn unknown_huge_rate_tokens(t: &str) -> Vec<String> {
    const KNOWN: [&str; 8] = ["100", "200", "400", "800", "10", "25", "40", "50"];
    let b: Vec<char> = t.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let st = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let digits: String = b[st..i].iter().collect();
            if matches!(b.get(i), Some('G') | Some('g'))
                && digits.len() >= 3
                && !KNOWN.contains(&digits.as_str())
                && !out.contains(&format!("{digits}G"))
            {
                out.push(format!("{digits}G"));
            }
            continue;
        }
        i += 1;
    }
    out
}

/// 截断给人看的标签 / 引文，超长补一个「…」——半句话不带省略号，客户会以为漏读。
///
/// round 408（392 判词 nit）：原来一律 `take(18)`，结果页出现「核心交换机 4个400GE口 24个 × 2」
/// 这种断在半截的标签，客户分不清是「原文就这么短」还是「系统读丢了」。
/// 「24口和48口」「24口或48口」这种并列的裸口数——不累加，也不猜每台要哪个。
///
/// 判据刻意窄：数字**紧贴**「口」才算裸口数；`24个电口和4个光口` 两边都带介质，不算。
fn bare_alt_ports(seg: &str) -> bool {
    let chars: Vec<char> = seg.chars().collect();
    for i in 0..chars.len() {
        if chars[i] != '口' {
            continue;
        }
        if i == 0 || !chars[i - 1].is_ascii_digit() {
            continue;
        }
        let mut j = i + 1;
        if j >= chars.len() || !matches!(chars[j], '和' | '或' | '与' | '跟' | '、') {
            continue;
        }
        j += 1;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        if j > i + 2 && j < chars.len() && chars[j] == '口' {
            return true;
        }
    }
    false
}

/// 把「口数 + 设备名 + 台数」统一成解析层读得最稳的顺序（round 573）。/// 把「口数 + 设备名 + 台数」统一成解析层读得最稳的顺序（round 573）。
///
/// `48个电口接入交换机2台` / `接入交换机48口2台` → `48口接入交换机2台`；
/// 光口保留介质（`48个光口` → `48光口`）。带「合计 / 整单」的句子不动——
/// 那是客户明说按整单读，改成每台读会翻车。
fn canon_port_phrase(seg: &str) -> String {
    if seg.contains("合计") || seg.contains("整单") {
        return seg.to_string();
    }
    let chars: Vec<char> = seg.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let s0 = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let mut j = i;
        let mut mid = String::new();
        while j < chars.len() && chars[j] != '口' && !chars[j].is_ascii_digit() && j - i < 6 {
            mid.push(chars[j]);
            j += 1;
        }
        if j >= chars.len() || chars[j] != '口' {
            i = s0 + 1;
            continue;
        }
        let ports: String = chars[s0..i].iter().collect();
        let media = if mid.contains('光') { "光口" } else { "口" };
        let phrase = format!("{ports}{media}");
        let before: String = chars[..s0].iter().collect();
        let after: String = chars[j + 1..].iter().collect();
        let dev_before = before.trim();
        if !dev_before.is_empty() {
            // 只有「口数后面紧跟台数」（`接入交换机48口2台`）才挪到句首；
            // 口数后面是设备名（`厂房10台48口交换机`）时动它会把台数读坏，原样返回。
            let qty_follows = chars.get(j + 1).is_some_and(|c| c.is_ascii_digit());
            if !qty_follows {
                return seg.to_string();
            }
            return format!("{phrase}{dev_before}{after}");
        }
        if mid.is_empty() {
            return seg.to_string();
        }
        return format!("{phrase}{after}");
    }
    seg.to_string()
}

/// 「交换机5台，其中2台48口，3台24口」/「交换机：5台（2台48口，3台24口）」→ 改写句 + 说明。
///
/// 只在分项台数**正好等于**总数、且至少两组时改写；对不上就不猜（维持原句，不静默改数）。
/// 设备名必须认得出（`has_device`），避免把「楼层5台，其中…」这类改坏。
/// 拆出来的每一行：能交给文本解析的走 `Clause`；带速率限定（千兆 / 万兆）的
/// 文本里读不稳，直接给槽位与口数，绕开解析层（round 575）。
enum Seed {
    Clause(String),
    Line {
        label: String,
        qty: u64,
        slot: &'static str,
        ports: u64,
    },
}

fn subset_port_split(text: &str) -> Option<(Vec<Seed>, Option<(String, u64)>, String)> {
    // round 585：「另一台 48 口」里的「另一」就是 1 台，先归一成阿拉伯数字再切分项。
    // 摘录给客户看的提示仍用原话（`orig`）。
    // round 588：`交换机2台，一台24口一台48口` 的分项用中文数字写「一台」，
    // `port_pairs` 只认阿拉伯数字 → 一个分项都读不出，整句回主循环把 24+48 加成每台 72 口。
    // 这里先把中文数字归一成阿拉伯数字（「另一台」也按 1 台），摘录给客户看的提示仍用原话。
    let orig = text;
    let normalized = cn_to_arabic(&text.replace("另一台", "1台").replace("另1台", "1台"));
    let text = normalized.as_str();
    if text.contains('；') || text.contains('。') || text.contains(';') || text.contains('\n') {
        // round 597（T28 P3 r3）：`交换机3台，其中2台48口，3台24口；核心交换机1台，8个电口`
        // 这种分号 / 句号连写的句子原来整句 return None，段内矛盾一声不响、照样按 3×≥48 配。
        // 这里只做**矛盾扫描**：拿第一段再走一遍（第一段没有终止符，不会递归）；
        // 只有「分项台数超过总数」这一种情况才把提示交出去，别的跨段情形仍维持原样。
        let head = text.split(['；', ';', '。', '\n']).next().unwrap_or(text);
        if head.trim() != text.trim() {
            if let Some((c, p, n)) = subset_port_split(head) {
                if c.is_empty() && p.is_none() {
                    return Some((c, p, n));
                }
            }
        }
        return None;
    }
    const NAMES_EARLY: [&str; 9] = [
        "交换机", "路由器", "防火墙", "网关", "AP", "无线", "OLT", "机框", "网桥",
    ];
    let (head_s, tail_s): (String, String) = match ["其中", "其余", "剩余", "含", "（", "("]
        .iter()
        .find_map(|m| text.find(m).map(|i| (*m, i)))
    {
        Some((marker, mi)) => (
            text[..mi].to_string(),
            text[mi + marker.len()..]
                .trim_end_matches(|c: char| c == '）' || c == ')' || c == '，' || c == ',' || c == ' ')
                .to_string(),
        ),
        None => {
            // round 578：没有「其中 / 含」这类标记词，也认「总数 + 逗号分项 N 台 P 口」。
            // 反例护栏：分项里再出现设备名（`交换机5台，2台48口交换机`）、
            // 分项没带口数（`交换机5台，2台需堆叠`）都不走这条路，保持原样。
            let segs: Vec<&str> = text
                .split(['，', ','])
                .map(|x| x.trim())
                .filter(|x| !x.is_empty())
                .collect();
            if segs.len() < 2 {
                return None;
            }
            if segs[1..].iter().any(|x| NAMES_EARLY.iter().any(|n| x.contains(n))) {
                return None;
            }
            if segs[1..].iter().any(|x| !x.contains('台')) {
                return None;
            }
            (segs[0].to_string(), segs[1..].join("、"))
        }
    };
    let head = head_s.as_str();
    let tail = tail_s.as_str();
    let hchars: Vec<char> = head.chars().collect();
    let t_end = hchars.iter().rposition(|c| *c == '台')?;
    let mut d = t_end;
    while d > 0 && hchars[d - 1].is_ascii_digit() {
        d -= 1;
    }
    if d == t_end {
        return None;
    }
    let total: u64 = hchars[d..t_end].iter().collect::<String>().parse().ok()?;
    let dev: String = hchars[..d].iter().collect();
    let dev = dev
        .trim()
        .trim_end_matches(|c: char| c == '：' || c == ':' || c == ' ' || c == '，' || c == '共')
        .trim()
        .to_string();
    // `has_device` 是主循环里的局部函数，这里用同一份设备词表兜住。
    const NAMES: [&str; 9] = [
        "交换机", "路由器", "防火墙", "网关", "AP", "无线", "OLT", "机框", "网桥",
    ];
    if !NAMES.iter().any(|n| dev.contains(n)) {
        return None;
    }
    // round 585：头里常在设备名前写口数——`24口交换机2台，其中1台48口`。
    // 这个 24 口是**其余那台**的规格，不是那台 48 口的规格。以前整串 dev 跟着 clause 走，
    // 被改写成「48口24口交换机1台」，回头再解析就是 48+24=72 口，1 台被配成 72 口。
    let dev_chars: Vec<char> = dev.chars().collect();
    let mut dk = 0;
    while dk < dev_chars.len() && dev_chars[dk].is_ascii_digit() {
        dk += 1;
    }
    let base_ports: Option<u32> = if dk > 0 && dev_chars.get(dk) == Some(&'口') {
        let after: String = dev_chars[dk + 1..].iter().collect();
        if NAMES.iter().any(|n| after.contains(n)) {
            dev_chars[..dk].iter().collect::<String>().parse().ok()
        } else {
            None
        }
    } else {
        None
    };
    let dev_name: String = if base_ports.is_some() {
        dev_chars[dk + 1..].iter().collect()
    } else {
        dev.clone()
    };
    // round 596（T28 P1 r2）：`交换机3台，其中2台48口，3台24口，核心交换机1台，8个电口`
    // 这类「一句里多种设备」的写法，尾巴会连到下一台设备上（`核心交换机1台`）——
    // `port_pairs` 在那一句上直接 None，整段拆行与矛盾提示一起消失。
    // 先把尾巴截到「下一台设备」之前：只认**段首不是数字、却含设备名**的那一段
    // （`2台24口交换机` 段首是数字，属于本句分项，不截）。
    let tail = trim_tail_at_next_device(tail);
    let pairs = port_pairs(tail)?;
    let asked: u64 = pairs.iter().map(|p| p.0).sum();
    // 只有「分项加起来正好等于总数」才能整体拆；少写了剩余台数就拆成「已知分项 + 端口待定」，
    // 多写了不猜——但也不能一声不响地按更贵那档配（见下面 asked > total 分支）。
    let listed_early: String = pairs
        .iter()
        .map(|(q, ports, mid)| format!("{q} 台 {ports}{mid}口"))
        .collect::<Vec<_>>()
        .join(" / ");
    let mut pending: Option<(String, u64)> = if asked < total {
        if asked == 0 || !dev.contains("交换机") {
            return None;
        }
        Some((dev.clone(), total - asked))
    } else {
        None
    };
    if asked > total {
        // round 595（D-729）：`交换机3台，其中2台48口，3台24口`（2+3=5 > 3）是客户自相矛盾的写法。
        // 以前这里 `return None`，调用方退回主循环读成「3 台 ≥48 口」——24 口那档无声消失、
        // 全按更贵的那档配。现在交回空切分 + 一句提示：不按分项拆、不改台数，先把矛盾说清楚。
        return Some((
            Vec::new(),
            None,
            format!(
                "「{}」分项写了 {listed_early}，加起来 {asked} 台，比总数 {total} 台多——前后对不上，不按分项拆，先按原句 {total} 台处理；请核对究竟哪几台是哪种口数",
                clip(orig, 24)
            ),
        ));
    }
    // 改写成「48口交换机2台」这种形式——口数紧贴「口/光口」、设备名在后、台数在最后，
    // 这是解析层读得最稳的顺序。
    let mut clauses: Vec<Seed> = Vec::new();
    let mut hundred = false;
    // round 595（D-732）：子集路径里写了「万兆电口 / 25G 电口」这类库内没有判定槽位的速率，
    // 以前塞回自然语言就把速率吃掉了、`parse_notes` 一句不提；同样的意思单独写
    // `8个万兆电口交换机2台` 会出声。两条路径必须一样出声（D-584 / D-586）。
    let mut rate_unjudged: Vec<String> = Vec::new();
    let mut two_5g: Vec<String> = Vec::new();
    let mut two_5g_fiber: Vec<String> = Vec::new();
    for (q, ports, mid) in &pairs {
        // 速率限定 → 直接落槽位：万兆光口、千兆电口各自是不同的槽位，
        // 塞回自然语言再解析会把速率读丢（round 575）。
        let slot = if mid.contains("万兆") || mid.contains("10G") {
            if mid.contains('光') {
                Some("fiber_10g_ports")
            } else {
                None
            }
        } else if mid.contains("千兆") {
            if mid.contains('光') {
                Some("fiber_ports")
            } else {
                Some("copper_gige_ports")
            }
        } else {
            // round 596（T28 P2 r2）：`2.5G` 原来落 `copper_2_5g_ports`——那是 `rule_only` 槽位，
            // 不参与判定；AGENTS §4.2 / D-584 的口径是**按普通电口相加记账、速率出声**。
            // 落进 rule_only 槽位等于既没记账、也没出声（实测 8 口整批消失）。
            None
        };
        match slot {
            Some(slot) => clauses.push(Seed::Line {
                label: dev_name.clone(),
                qty: *q,
                slot,
                ports: ports.parse().ok()?,
            }),
            None => {
                if mid.contains("百兆") {
                    // round 580：百兆电口没有独立槽位，原来这里 `return None` 会把**整句**
                    // 的分项拆解全丢掉——`交换机2台，其中1台12个百兆电口，1台24个千兆电口`
                    // 于是一个分项都不拆，合并成「2 台 24 千兆」，12 口那台无声消失。
                    // 现在百兆按普通电口口数落 copper_ports（≥12 口），速率不判、出声让人复核。
                    hundred = true;
                    clauses.push(Seed::Line {
                        label: dev_name.clone(),
                        qty: *q,
                        slot: "copper_ports",
                        ports: ports.parse().ok()?,
                    });
                    continue;
                }
                if mid.contains("2.5") {
                    // round 597（T28 P1 r3）：`2.5G光口` 与 `2.5G电口` 是两件不同的事，
                    // 记账都按千兆落槽（光口落 fiber_ports、电口落 copper_ports），
                    // 但提示必须各说各的——把光口说成「2.5G 电口」等于把「速率不足」的警示说反。
                    if mid.contains('光') {
                        two_5g_fiber.push(format!("{q} 台 {ports}{mid}口"));
                    } else {
                        two_5g.push(format!("{q} 台 {ports}{mid}口"));
                    }
                } else if let Some(r) =
                    ["万兆", "10G", "25G", "40G", "100G"].iter().find(|r| mid.contains(*r))
                {
                    rate_unjudged.push(format!("{q} 台 {ports}{mid}口（{r}）"));
                }
                let media = if mid.contains('光') { "光口" } else { "口" };
                clauses.push(Seed::Clause(format!("{ports}{media}{dev_name}{q}台")));
            }
        }
    }
    let listed = pairs
        .iter()
        .map(|(q, ports, mid)| format!("{q} 台 {ports}{mid}口"))
        .collect::<Vec<_>>()
        .join(" / ");
    // round 585：头里已经写了口数（`24口交换机2台`），剩下那几台就按头里的口数配，
    // 不再当「端口待定、不参与计价」的占位——客户其实已经把规格说清了。
    let mut base_rest: Option<(u32, u64)> = None;
    if let (Some(bp), Some((_, rest))) = (base_ports, &pending) {
        clauses.push(Seed::Clause(format!("{bp}口{dev_name}{rest}台")));
        base_rest = Some((bp, *rest));
        pending = None;
    }
    let note = if let Some((bp, rest)) = base_rest {
        format!(
            "「{}」里写了 {listed}，其余 {rest} 台按头里的 {bp} 口算（共 {total} 台），已拆成 {} 行配",
            clip(orig, 24),
            clauses.len()
        )
    } else {
        match &pending {
            Some((_, rest)) => format!(
                "「{}」里只写了 {listed}（共 {total} 台，其余 {rest} 台端口没写），已把这 {listed} 按口数拆出，剩下 {rest} 台先占位",
                clip(orig, 24)
            ),
            None => format!(
                "「{}」里分了两种口数（{listed}），已按各自口数拆成 {} 行配，合计 {total} 台",
                clip(orig, 24),
                pairs.len()
            ),
        }
    };
    let note = if hundred {
        format!(
            "{note}；其中写了「百兆电口」的分项，库里没有百兆专用槽位，先按电口口数（≥N 口）选、速率没卡——若必须百兆，请人工确认机型"
        )
    } else {
        note
    };
    let note = if two_5g.is_empty() {
        note
    } else {
        format!(
            "{note}；其中 {} 是 2.5G 电口：按普通电口口数记账、**速率没卡**（2.5G 这一栏只入库、没接判定）——要保证真 2.5G 口，请人工核型号",
            two_5g.join(" / ")
        )
    };
    // round 602（T28 R8-2）：拆行路径原来对复用口也说「是 2.5G 光口」，客户拿不到
    // 「这是同一批物理口、别买两台」这个关键信息（单句那条已经说了，两种写法两套说法）。
    let note = if two_5g_fiber.is_empty() {
        note
    } else {
        let (mux_fiber, plain_fiber): (Vec<&String>, Vec<&String>) =
            two_5g_fiber.iter().partition(|s| s.contains("复用"));
        let mut tail = String::new();
        if !plain_fiber.is_empty() {
            let listed = plain_fiber
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            tail.push_str(&format!(
                "；其中 {listed} 是 2.5G 光口：库里没有 2.5G 光口槽位，已按千兆光口数顶（**速率不足**：千兆口跑不到 2.5G），下单前须人工核或换型号池"
            ));
        }
        if !mux_fiber.is_empty() {
            let listed = mux_fiber
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            tail.push_str(&format!(
                "；其中 {listed} 是电/光**复用口**（同一批物理口、同一时间只能当光口或电口用）：已按光口记了这一份、按千兆顶（**速率不足**），别当成两批口各买一台（D-577 / D-578）"
            ));
        }
        format!("{note}{tail}")
    };
    let note = if rate_unjudged.is_empty() {
        note
    } else {
        format!(
            "{note}；其中 {} 写的是电口速率（万兆及以上），库里电口只有千兆/2.5G 的判定槽位，先按普通电口口数选、速率没卡——若必须这个速率，请人工确认机型",
            rate_unjudged.join(" / ")
        )
    };
    Some((clauses, pending, note))
}

/// 把「其中 2台48口，3台24口，核心交换机1台，8个电口」的尾巴截到「下一台设备」之前。
/// 段首是数字的段（`3台24口`）属于本句分项，继续留；段首不是数字却含设备名的段
/// （`核心交换机1台`）是另一样设备，从它开始整段不要。
fn trim_tail_at_next_device(tail: &str) -> &str {
    const NAMES: [&str; 9] = [
        "交换机", "路由器", "防火墙", "网关", "AP", "无线", "OLT", "机框", "网桥",
    ];
    let mut end = tail.len();
    let mut off = 0usize;
    for seg in tail.split_inclusive(['，', ',']) {
        let s = seg.trim_matches(|c: char| c == '，' || c == ',' || c == ' ');
        let digit_first = s.chars().next().is_some_and(|c| c.is_ascii_digit());
        if !digit_first && NAMES.iter().any(|n| s.contains(n)) {
            end = off;
            break;
        }
        off += seg.len();
    }
    tail[..end].trim_end_matches(['，', ',', ' '])
}

/// 从「2台48口，3台24口」「2 台 48 个电口」里抠 (台数, 口数原文)。
fn port_pairs(tail: &str) -> Option<Vec<(u64, String, String)>> {
    let chars: Vec<char> = tail.chars().collect();
    let mut out: Vec<(u64, String, String)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let q_start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let q: u64 = chars[q_start..i].iter().collect::<String>().parse().ok()?;
        let mut j = i;
        while j < chars.len() && (chars[j] == ' ' || chars[j] == '台') {
            j += 1;
        }
        let p_start = j;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        if j == p_start {
            return None;
        }
        let ports: String = chars[p_start..j].iter().collect();
        // 口数后面到「口」之间可夹「个 / 电 / 光 / 千兆 / 万兆」，最多 12 字
        // （round 601，T28 R7-1：`个2.5G光电复用` 有 9 个字，卡在 8 字上整次拆行不发生——
        //  `其中1台4个2.5G光电复用口，1台24个电口` 那 4 个口一个字都没记，台数还被并成 2×24）。
        // round 596（T28 P2 r2）：还要能夹**带数字的速率**——`8个2.5G电口` / `4个100G电口`。
        // 原来 `!chars[k].is_ascii_digit()` 让 mid 在「2.5G」的第一个数字就停住、
        // 随后 `chars[k] != '口'` 整句返回 None：拆行整个不发生（8 口无声消失），
        // 提示却照旧说「已按电口总数算进去了」——说的和做的不一致，比不出声更糟。
        let mut k = j;
        let mut mid = String::new();
        while k < chars.len() && chars[k] != '口' && k - j < 12 {
            if chars[k].is_ascii_digit() {
                // 只有当这串数字后面紧跟 G/g 时才是速率（2.5G / 10G / 25G / 100G），吃进 mid；
                // 否则说明是下一组「台数 + 口数」，就此收尾。
                let mut kk = k;
                while kk < chars.len() && (chars[kk].is_ascii_digit() || chars[kk] == '.') {
                    kk += 1;
                }
                if kk < chars.len() && (chars[kk] == 'G' || chars[kk] == 'g') {
                    mid.extend(chars[k..=kk].iter());
                    k = kk + 1;
                    continue;
                }
                break;
            }
            mid.push(chars[k]);
            k += 1;
        }
        if k >= chars.len() || chars[k] != '口' {
            return None;
        }
        out.push((q, ports, mid.to_string()));
        i = k + 1;
    }
    Some(out)
}

/// 「其中2台需堆叠」→ Some(2)；「其中1台做核心」→ Some(1)。
/// 只认关键词前 12 字内紧挨着「台」的数字——再远就不是这句话的主语了。
fn qty_before_word(seg: &str, word: &str) -> Option<u64> {
    let i = seg.find(word)?;
    let head: Vec<char> = seg[..i].chars().collect();
    let start = head.len().saturating_sub(12);
    let win: Vec<char> = head[start..].to_vec();
    let end = win.iter().rposition(|c| *c == '台')?;
    let mut d = end;
    while d > 0 && win[d - 1].is_ascii_digit() {
        d -= 1;
    }
    if d == end {
        return None;
    }
    win[d..end].iter().collect::<String>().parse().ok()
}

fn stack_subset(seg: &str) -> Option<u64> {
    qty_before_word(seg, "堆叠")
}

fn clip(t: &str, n: usize) -> String {
    let count = t.chars().count();
    if count <= n {
        return t.to_string();
    }
    let mut out: String = t.chars().take(n.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// round 543：`4 个 Combo 电接口` / `4个复用口` 里的复用口数。数不出来返回 None。
fn combo_count(seg: &str) -> Option<u32> {
    let b: Vec<char> = seg.chars().collect();
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let num: String = b[start..i].iter().collect();
        let mut k = i;
        while k < b.len() && (b[k] == ' ' || b[k] == '个' || b[k] == '\u{3000}') {
            k += 1;
        }
        let tail: String = b[k..(k + 6).min(b.len())].iter().collect::<String>().to_lowercase();
        if tail.starts_with("combo") || tail.starts_with("复用") {
            if let Ok(n) = num.parse::<u32>() {
                if n > 0 && n <= 96 {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// 「N 口」是不是**贴在设备名前面**写成规格的（`10 台 48 口交换机`、`2 台 24 口接入`）。
///
/// round 551（T28 P1-549-1）：口数和台数同时出现时，引擎原来只按一个魔数判：
/// `口数 ≤ 24` 当每台、`> 24` 当整层合计。于是同一句里 `10台24口交换机` 读成每台 24 口，
/// `10台48口交换机` 读成「合计 48 → 每台 5 口」——客户要 10 台 48 口，方案给 10 台 5 口，
/// 静默、价格还自洽。24 这个门槛是 `per`（按口数反推台数时用的典型口数）顺手挪过来的，
/// 跟「客户是怎么写的」没关系。
///
/// 现在看写法：`口` 后面紧跟（允许空格）`交换机 / 接入 / 汇聚 / 核心 / 设备`，且 `口` 前面是数字
/// → 这是「每台 N 口」的规格写法。`60 个网口 3 台`（口后面是「3」）与 `60 个点位` 都不算。
/// 口数前面紧贴「合计 / 共 / 整单 / 总共 / 一共」——这个数是**整层合计**，不是每台。
///
/// round 556（T28 P2-551-1）：`办公楼10台交换机，合计60个电口` 原来按每台 60 口读（合计 600 口），
/// 10 台机按 60 口配，合计成本 279950；按整单 60 口只需要每台 6 口。
/// 更要紧的是同一份输出里还写着「若那是整单合计，请写「合计 60 口、10 台」」——照它改一句重跑，结果一字不差。
/// 判据刻意窄：标记必须**紧挨着端口数字**（`共 2 台，24 个电口` 里的「共」管的是台数，不算）。
fn port_count_is_whole_total(text: &str) -> bool {
    const MARKS: [&str; 6] = ["合计", "总共", "一共", "整单", "整层", "共"];
    let cs: Vec<char> = text.chars().collect();
    for m in MARKS {
        let mc: Vec<char> = m.chars().collect();
        let mut i = 0;
        while i + mc.len() <= cs.len() {
            if cs[i..i + mc.len()] == mc[..] {
                let mut j = i + mc.len();
                while j < cs.len() && cs[j].is_whitespace() {
                    j += 1;
                }
                let mut k = j;
                let mut digits = 0;
                while k < cs.len() && (cs[k].is_ascii_digit() || cs[k] == '.') {
                    if cs[k].is_ascii_digit() {
                        digits += 1;
                    }
                    k += 1;
                }
                if digits > 0 {
                    while k < cs.len() && cs[k].is_whitespace() {
                        k += 1;
                    }
                    let tail: String = cs[k..].iter().take(4).collect();
                    let rest = tail.strip_prefix('个').unwrap_or(&tail);
                    let rest = rest.strip_prefix('电').or_else(|| rest.strip_prefix('光')).unwrap_or(rest);
                    if rest.starts_with('口') {
                        return true;
                    }
                }
            }
            i += 1;
        }
    }
    false
}

fn port_spec_attached_to_device(text: &str) -> bool {
    let cs: Vec<char> = text.chars().collect();
    for (i, c) in cs.iter().enumerate() {
        if *c != '口' {
            continue;
        }
        let mut j = i + 1;
        while j < cs.len() && cs[j].is_whitespace() {
            j += 1;
        }
        let rest: String = cs[j..].iter().take(4).collect();
        let device_follows = ["交换机", "接入", "汇聚", "核心", "设备", "机"]
            .iter()
            .any(|w| rest.starts_with(w));
        if !device_follows {
            continue;
        }
        // 口前面必须是数字（允许中间夹空格）
        let mut k = i;
        let mut seen_digit = false;
        while k > 0 {
            k -= 1;
            if cs[k].is_ascii_digit() {
                seen_digit = true;
            } else if cs[k].is_whitespace() {
                continue;
            } else {
                break;
            }
        }
        if seen_digit {
            return true;
        }
    }
    false
}

fn sum_ports(seg: &str) -> (u32, u32) {
    let mut cu = 0u32;
    let mut fi = 0u32;
    let mut cu_seen: Vec<u32> = Vec::new();
    for (n, kind) in ports_in(seg) {
        match kind {
            Media::TenG => {}
            Media::HighSpeed => {}
            Media::Fiber => fi += n,
            Media::Copper => {
                // 同值重复相加是 **D-355 的既定口径**（`千兆电口24个，百兆电口24个` 必须合计 48），
                // 不能在这里按数值去重。代价：`2 台 24 口交换机，24 个电口` 这种同一要求写两遍的句子
                // 会被读成 48（round 523 实测，见 D-660 的未闭项）。
                cu_seen.push(n);
                cu += n;
            }
            Media::Ambiguous if n >= 8 => {
                if !cu_seen.contains(&n) {
                    cu_seen.push(n);
                    cu += n;
                }
            }
            Media::Ambiguous => {}
        }
    }
    (cu, fi)
}

/// 「24 个 GE 电口」「24个千兆电口」这种**前面带速率词的电口数**。
///
/// `grab_num` 只认「个网口 / 个端口 / 个口 / 口」这几种连续写法，
/// 「24 个 GE 电口」中间被速率词隔开就抓不到——digest 路径于是连电口需求都没有。
fn copper_count_with_rate(t: &str) -> Option<u32> {
    let b: Vec<char> = t.chars().collect();
    let mut best: Option<u32> = None;
    let mut i = 0usize;
    while i + 1 < b.len() {
        if b[i] == '电' && b[i + 1] == '口' {
            // ① 先找「个」：「24 个 2.5G 电口」的口数是 **个前面的 24**，
            //    2.5 只是速率，不是口数（round 187：原来读到 5）。
            // 往前最多看 32 个字，找离得最近的「个」——中间允许夹速率、自协商、自适应这类修饰词
            // （「24 个 10/100/1000M 自适应电口」原来卡在「自适应」上整句识别不出；
            // 「10/100/1000BASE-T」本身就有 17 个字符，窗口开小了会把 BASE-T 写法整句弄丢）。
            // 碰到句读就停，避免跨到上一个分句去借数字。
            let mut j = i;
            let mut seen_ge = false;
            let mut seen = 0usize;
            while j > 0 && seen < 32 {
                let c = b[j - 1];
                if c == '个' {
                    seen_ge = true;
                    break;
                }
                if c == '，' || c == '。' || c == '；' || c == '、' || c == ',' || c == ';' || c == '|' {
                    break;
                }
                j -= 1;
                seen += 1;
            }
            if seen_ge {
                let mut e = j - 1; // j 已越过「个」，回退一格指向「个」本身
                while e > 0 && b[e - 1] == ' ' {
                    e -= 1;
                }
                let mut k = e;
                while k > 0 && (b[k - 1].is_ascii_digit() || b[k - 1] == ' ') {
                    k -= 1;
                }
                let n: u32 = b[k..e]
                    .iter()
                    .collect::<String>()
                    .trim()
                    .parse()
                    .unwrap_or(0);
                if n > 0 {
                    best = Some(best.map_or(n, |x: u32| x.max(n)));
                }
                i += 2;
                continue;
            }
            // ② 没有「个」：退化为「紧邻数字」，如「GE电口 24」
            let mut k = i;
            while k > 0 && (b[k - 1] == ' ' || b[k - 1].is_ascii_alphabetic()) {
                k -= 1;
            }
            let mut m = k;
            while m > 0 && b[m - 1].is_ascii_digit() {
                m -= 1;
            }
            if m < k {
                let n: u32 = b[m..k].iter().collect::<String>().parse().unwrap_or(0);
                // round 365（D-586 缺口）：`25G电口×4` 里的 25 是**速率**，不是 25 个电口。
                // 数字与「电口」之间只隔一个速率字母 G/GE、且数字是 10/25/40/100 时按速率跳过；
                // `24GE电口`（= 24 个千兆口）不在这个集合里，照旧算 24 口。
                let gap: String = b[k..i]
                    .iter()
                    .filter(|c| c.is_ascii_alphabetic())
                    .collect::<String>()
                    .to_uppercase();
                let rate_prefix = gap.starts_with('G') && matches!(n, 10 | 25 | 40 | 100);
                if n > 0 && !rate_prefix {
                    best = Some(best.map_or(n, |x: u32| x.max(n)));
                }
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    best
}

/// 「千兆电口 / GE 电口 / 1000M 电口」这种**明确写了千兆**的电口数。
///
/// D-577（round 351，用户拍板口径「只认千兆电口那一列」）：
/// 客户写「24 个千兆电口」时，`copper_ports` 是「千兆+百兆」的合计，速率被抹平，
/// 「16 个百兆口 + 1 个千兆口」也能过 24 口千兆需求（D-514 记录的洞）。
/// 所以把**带千兆速率词**的电口单独数一份，交给 `copper_gige_ports` 判。
///
/// 只认「数字与电口之间 / 数字前紧邻处」写了千兆速率的写法：
/// 「24 个电口」不带速率词不算（不知道要的是千兆还是百兆，仍走总电口口径，避免把
/// 只说「电口」的需求判成必须千兆，凭空淘汰一批机器）。
/// `24G口`（G 后面直接是「口」、数字紧贴在 G 前）与 `24GE口` 是同一件事。
///
/// round 394：`GE` 有词表、`G口` 没有——`24G口` 一直整段读不出。判据：
/// 数字 + 单个 `G/g` + 紧接「口」，且那串数字**不是**已知速率档
/// （`10G口` / `25G口` 这类是速率，不是口数）。只改写成 `GE口`，后续判据一套到底。
fn mask_gig_g_with_port_as_ge(t: &str) -> String {
    const RATE_DIGITS: [&str; 9] = ["5", "10", "25", "40", "50", "100", "200", "400", "800"];
    let b: Vec<char> = t.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(b.len() + 4);
    let mut i = 0usize;
    while i < b.len() {
        let c = b[i];
        let is_g = matches!(c, 'G' | 'g');
        // `G口` / `G 口`，且 G 前面是数字、数字前不是字母/小数点（`2.5G` 走浮点判定，别碰）
        if is_g
            && i > 0
            && b[i - 1].is_ascii_digit()
            && (i < 2 || !b[i - 2].is_ascii_alphanumeric() || b[i - 2].is_ascii_digit())
            && !(i >= 2 && b[i - 2] == '.')
        {
            let mut next = i + 1;
            while next < b.len() && b[next] == ' ' {
                next += 1;
            }
            let port_next = matches!(b.get(next), Some('口'));
            // 数字段
            let mut st = i - 1;
            while st > 0 && b[st - 1].is_ascii_digit() {
                st -= 1;
            }
            let digits: String = b[st..i].iter().collect();
            let is_rate = RATE_DIGITS.contains(&digits.as_str());
            let left_ok = st == 0 || !b[st - 1].is_ascii_alphanumeric();
            if port_next && !is_rate && left_ok {
                out.push('G');
                out.push('E');
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out.into_iter().collect()
}

fn gige_copper_count(t: &str) -> u32 {
    // 千兆速率词（按长度降序，长的先匹配：「1000Mbps」不要被「1000M」截走）。
    let __masked = mask_gig_g_with_port_as_ge(&mask_ultra_rate_as_fiber(&mask_unknown_huge_rate(t)));
    let t: &str = &__masked;
    const TOKENS: [&str; 6] = ["10/100/1000", "1000mbps", "1000base", "1000m", "千兆", "ge"];
    let b: Vec<char> = t.chars().collect();
    // 只把 ASCII 字母折成小写，字符数不变（`to_lowercase` 可能改变长度，索引就对不上了）
    let low: Vec<char> = b.iter().map(|c| c.to_ascii_lowercase()).collect();
    let starts_with = |i: usize, pat: &str| -> bool {
        let p: Vec<char> = pat.chars().map(|c| c.to_ascii_lowercase()).collect();
        i + p.len() <= b.len() && p.iter().enumerate().all(|(k, pc)| low[i + k] == *pc)
    };
    let mut seen: Vec<u32> = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let Some(tok) = TOKENS.iter().find(|t| starts_with(i, t)) else {
            i += 1;
            continue;
        };
        // 「ge」可能是英文单词的一部分（page / huge），要求前面不是字母
        if *tok == "ge" && i > 0 && b[i - 1].is_ascii_alphabetic() {
            i += 2;
            continue;
        }
        // P2-362：`10GE` / `25GE` / `40GE` / `100GE` / `2.5GE` 里的 `GE` 是**万兆级速率代号**
        // 的一部分，不是「千兆」二字——`24 个 10GE电口` 原来落 `copper_gige_ports=24`
        // （D-577 的千兆列），按 D-584 该落 `copper_ports`；`24 个 10GE口` 更被双记成
        // 千兆 24 + 万兆 24。只挡这几个已知速率前缀，`24GE`（=24 个千兆口）照旧认。
        if *tok == "ge" && i > 0 && b[i - 1].is_ascii_digit() {
            let mut st = i;
            while st > 0 && b[st - 1].is_ascii_digit() {
                st -= 1;
            }
            let mut num: String = b[st..i].iter().collect();
            if st >= 2 && b[st - 1] == '.' && b[st - 2].is_ascii_digit() {
                num = format!("{}.{}", b[st - 2], num);
            }
            // round 392：`400GE 口` / `50GE 口` 里的 `GE` 同样是速率代号，
            // 不挡就会被当「400 个千兆口 / 50 个千兆口」——前者离谱，后者与真实口数撞车。
            if matches!(num.as_str(), "5" | "10" | "25" | "40" | "50" | "100" | "200" | "400" | "800" | "2" | "2.5") {
                i += 2;
                continue;
            }
        }
        let j = i + tok.chars().count();
        // ① 介质归属：速率词**后面**紧跟介质词 → 以介质为准（光/ SFP 一律不算铜口）
        let mut k = j;
        while k < b.len() && (b[k] == ' ' || b[k] == '个') {
            k += 1;
        }
        // 「-T / -TX / -SX / -LX」这类接口后缀先跳过（「1000BASE-T电口」「GE-SX光口」）
        // round 354（review 352 P2-1）：只跳 T/TX 时，`GE-SX光口` 的 S、`1000BASE-LX光口`
        // 的 L 留在后面，向后看 3 个字符落在「SX光」「LX光」上判不出光口——介质判反，
        // 24 个光口被当成 24 个千兆电口，交给客户一台没有光口的机器。
        if k < b.len() && b[k] == '-' {
            k += 1;
            while k < b.len() && b[k].is_ascii_alphabetic() {
                k += 1;
            }
        }
        // 速率词后可能先跟「多模 / 单模」再跟「光模块」（`2个千兆多模光模块`）：
        // 不剥掉这层修饰，tail 以「多模」开头会被误当成铜口（D-299 / D-583）。
        let mut k_media = k;
        if b[k_media..].starts_with(&['多', '模']) || b[k_media..].starts_with(&['单', '模']) {
            k_media += 2;
        }
        let tail: String = b[k_media..(k_media + 4).min(b.len())].iter().collect();
        let fiber_after = tail.starts_with('光')
            || tail.to_ascii_uppercase().starts_with("SFP")
            || tail.starts_with("光纤");
        // ② 速率词**前面**紧挨着「口 / 个」也算端口数载体（「24口千兆」「24个千兆」）
        let unit_before = i > 0 && matches!(b[i - 1], '口' | '个');
        let media_after = tail.starts_with("电口") || tail.starts_with("端口") || tail.starts_with('口');
        if fiber_after {
            i = j;
            continue;
        }
        // round 354：「千兆24个」这类**只有速率词 + 数量**的写法，前面没有「口/个」、
        // 后面也没有介质词，但数量后面跟着「个/口」，仍然是口数。先往后探一次，
        // 探到就认（「千兆上联」「千兆 4 台」探到的是「上联」「台」，不认）。
        let mut fnum: u32 = 0;
        {
            let mut k2 = j;
            loop {
                if k2 + 1 < b.len() && b[k2] == '端' && b[k2 + 1] == '口' {
                    k2 += 2;
                } else if matches!(b.get(k2), Some('口') | Some('个') | Some(' ') | Some('电') | Some('端')) {
                    k2 += 1;
                } else {
                    break;
                }
            }
            let st = k2;
            while k2 < b.len() && b[k2].is_ascii_digit() {
                k2 += 1;
            }
            if k2 > st {
                let v: u32 = b[st..k2].iter().collect::<String>().parse().unwrap_or(0);
                // 数字后面要跟「个 / 口」才算口数（「4 台」是台数、「4 个万兆」是别的介质）
                let mut k3 = k2;
                while k3 < b.len() && b[k3] == ' ' {
                    k3 += 1;
                }
                if matches!(b.get(k3), Some('个') | Some('口')) || k3 >= b.len() {
                    fnum = v;
                }
            }
        }
        // 「N 个是千兆 / N 个为千兆」也算端口数载体（判断词落在千兆前一位）
        let copula_before = i > 0 && matches!(b[i - 1], '是' | '为');
        if !media_after && !unit_before && !copula_before && fnum == 0 {
            // 「千兆上联」这种不是端口数：既没介质词、前面也没有「口/个」，不认
            i = j;
            continue;
        }
        // ③ 往前找**真正的口数**：跳过「个 / 口 / 空格」和速率自身的数字段
        //    （「24个1000BASE-T电口」里紧贴电口的 1000 是速率，不是口数——round 352 修）
        let mut k = i;
        let mut n: u32 = 0;
        let mut steps = 0usize;
        while k > 0 && steps < 24 {
            let c = b[k - 1];
            if matches!(c, '，' | '。' | '；' | '、' | ',' | ';' | '|') || c == '\n' {
                break;
            }
            if c.is_ascii_digit() {
                let end = k;
                let mut st = k;
                while st > 0 && b[st - 1].is_ascii_digit() {
                    st -= 1;
                }
                // 这段数字后面紧跟字母 / 点 / 斜杠 → 它本身就是速率，继续往前找
                let next = b.get(end).copied().unwrap_or(' ');
                let is_rate = next.is_ascii_alphabetic() || next == '.' || next == '/';
                // round 393：`24GE口`（无「个」）——数字紧贴的是**千兆词自己**，
                // 数字就是口数，不是速率前缀的一部分。原来一律按「速率」跳过去，
                // 24 被丢掉，整段连层都出不来（长期挂账）。≥50G 的 `400GE` 已在上面守卫里挡掉，
                // 走不到这里；`1000BASE` 这类数字后面跟的不是 G/E，也走不到这里。
                if *tok == "ge" && matches!(next, 'G' | 'g') {
                    let digits: String = b[st..end].iter().collect();
                    if digits.parse::<u32>().map(|v| v > 0).unwrap_or(false) {
                        n = digits.parse().unwrap_or(0);
                        break;
                    }
                }
                if is_rate {
                    k = st;
                    steps += 1;
                    continue;
                }
                n = b[st..end].iter().collect::<String>().parse().unwrap_or(0);
                break;
            }
            // round 355：「48 个电口，24 个是千兆」（是不是千兆的写法）——往前找数时穿过「是 / 为」
            if c == ' ' || c == '个' || c == '口' || c == '.' || c == '/' || c == '-' || c == '是' || c == '为' || c.is_ascii_alphabetic() {
                k -= 1;
                steps += 1;
                continue;
            }
            break;
        }
        // round 353：「千兆口 4 个」——速率词写在「口」**前面**、数量写在后面，
        // 往前找不到数字就往后找一次（跳过「口 / 个 / 空格」）。
        // 「千兆口 4 个」「千兆电口24个」：数量写在速率词后面，往前找不到就用正查值
        if n == 0 {
            n = fnum;
        }
        if n > 0 && !seen.contains(&n) {
            seen.push(n);
        }
        i = j;
    }
    seen.iter().sum()
}

/// 「24G口 4个」这种「速率在前、数量在后」的写法，返回 (速率, 数量)。
///
/// round 430：这句的字面意思是「4 个 24G 口」，但解析层把 `24G口` 当成了「24 个千兆口」，
/// 再与后面的数和成 28 / 72，等于把同一批口算两遍。24G 不是库里的速率档（2.5/10/25/40/100G），
/// 引擎没法按速率卡，也不该猜——只把「我读成了多少」说出来，请客户改写成明确写法。
fn rate_leading_ports(t: &str) -> Option<(String, u32)> {
    let b: Vec<char> = t.chars().collect();
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let st = i;
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
            i += 1;
        }
        let num: String = b[st..i].iter().collect();
        let mut k = i;
        while k < b.len() && b[k] == ' ' {
            k += 1;
        }
        if k >= b.len() || !matches!(b[k], 'G' | 'g') {
            continue;
        }
        let mut m = k + 1;
        while m < b.len() && b[m] == ' ' {
            m += 1;
        }
        if m >= b.len() || b[m] != '口' {
            continue;
        }
        let mut n = m + 1;
        while n < b.len() && b[n] == ' ' {
            n += 1;
        }
        if n >= b.len() || !b[n].is_ascii_digit() {
            continue;
        }
        let qs = n;
        while n < b.len() && b[n].is_ascii_digit() {
            n += 1;
        }
        let qty: String = b[qs..n].iter().collect();
        let mut q = n;
        while q < b.len() && b[q] == ' ' {
            q += 1;
        }
        if q < b.len() && b[q] == '个' {
            if let Ok(qty) = qty.parse::<u32>() {
                if qty > 0 {
                    return Some((format!("{num}G"), qty));
                }
            }
        }
        i = st + 1;
    }
    None
}

/// 一段文字里的电口：(总电口数, 其中千兆口数)。round 354 统一 digest 与清单两条路径。
///
/// D-577 原本写的是「混写回落总电口口径」，实际执行下来那条回落会**抹掉千兆**：
/// 「24 个 GE 口 + 4 个电口」只留 `copper_ports=28`，一台 28 口百兆机能过 24 口千兆的需求。
/// 现在改成两条约束并存，代价是可能更严（配不出），换来的是不把百兆机当千兆机交付。
///
/// 合计怎么算（这是 review 353 P2-1 的洞：`48 个电口（24 个千兆）` 被加成 72）：
/// - 有加法连接词（+ / 和 / 另有 / 、）→ 两段是并列的，合计 = 各段相加；
/// - 有子集标记（其中 / 包含 / 括号 / 冒号）或「千兆数 < 已解析总数」→ 是「合计 + 分项」，
///   合计 = 总数（`sum` 里把分项又加了一遍，减掉千兆那份才是真合计）；
/// - 其余（整段都是千兆）→ 合计就是千兆数。
fn copper_pair(seg: &str, stated: u32) -> (u32, u32) {
    let g = gige_copper_count(seg);
    if g == 0 {
        // 完全没写千兆：总电口就是逐段合计（清单路径传进来的 `stated` 可能是 0）
        //
        // round 405：「48 个电口，其中 24 个万兆电口」也是**合计 + 分项**，分项（万兆电口）
        // 没有千兆词，所以 `g == 0` 走到这里，逐段加成 72。判据与下面那条 `mark` 分支同源：
        // 有明确总数 + 有「其中/含」标记 → 以总数为准，分项只算「这 24 个是万兆」。
        let mark = ["其中", "里有", "当中", "包含", "内含", "（", "(", "【", "：", ":"]
            .iter()
            .any(|k| seg.contains(k));
        let outer = outer_total(seg);
        if mark && outer > 0 {
            return (outer.max(stated), 0);
        }
        return (stated.max(sum_ports(seg).0), 0);
    }
    let sum = sum_ports(seg).0;
    let p = stated.max(outer_total(seg)).max(
        ports_in(seg)
            .iter()
            .filter(|(_, k)| matches!(k, Media::Copper | Media::Ambiguous))
            .map(|(n, _)| *n)
            .max()
            .unwrap_or(0),
    );
    let mark = ["其中", "里有", "当中", "包含", "内含", "（", "(", "【", "：", ":"]
        .iter()
        .any(|k| seg.contains(k));
    let plus = ["+", "＋", "和", "以及", "另有", "还有", "、", "加"]
        .iter()
        .any(|k| seg.contains(k));
    // 只当分项用的写法：「24 个千兆」「24 个百兆」——数字后面直接跟速率词，没有再跟「口」
    let bare = bare_breakdown_sum(seg);
    let outer = outer_total(seg);
    let total = if plus {
        // 「24 个千兆 + 24 个百兆」「24 个 GE 口，4 个电口」：两段并列，相加
        sum.max(g)
    } else if outer >= g {
        // 有明确的总数写法（`48 口` / `48 个电口`）且不比千兆数小：以它为准
        outer.max(g)
    } else if mark {
        // 「48 个电口，其中 24 个千兆」= 合计 + 分项：把分项从逐段合计里减回来
        sum.saturating_sub(bare.max(g)).max(g)
    } else {
        // 没有总数、也没有并列词：逐段合计（分项已经各自算过，不能再减）
        sum.max(p).max(g)
    };
    (total, g)
}

/// 这一句里「总数」是多少：`48 口` / `48 个电口` / `48 个网口` 这类**不带速率词**的口数写法。
/// 返回 0 表示没有明确总数（只有分项）。
fn outer_total(seg: &str) -> u32 {
    let b: Vec<char> = seg.chars().collect();
    let mut best = 0u32;
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let st = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let n: u32 = b[st..i].iter().collect::<String>().parse().unwrap_or(0);
        // 数字前面紧贴「口」的是「千兆口 4 个」里的分项，不是总数
        let before = if st > 0 { b[st - 1] } else { ' ' };
        let mut j = i;
        while j < b.len() && b[j] == ' ' {
            j += 1;
        }
        let mut is_total = false;
        if before != '口' {
            if j < b.len() && b[j] == '口' {
                // 「48口」：数字后直接是口
                is_total = true;
            } else if j < b.len() && b[j] == '个' {
                let t: String = b[j + 1..(j + 3).min(b.len())].iter().collect();
                // 「48 个电口 / 网口 / 端口」；「48 个千兆口」是分项
                is_total = t.starts_with("电口") || t.starts_with("网口") || t.starts_with("端口");
            }
        }
        if is_total && n > best {
            best = n;
        }
    }
    best
}

/// 「24 个千兆」「24 个是千兆」「24 个百兆」这类**只能当分项**的口数之和：
/// 数字后面跟的是速率词，而不是「口」。
fn bare_breakdown_sum(seg: &str) -> u32 {
    let b: Vec<char> = seg.chars().collect();
    let mut sum = 0u32;
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let st = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let n: u32 = b[st..i].iter().collect::<String>().parse().unwrap_or(0);
        let mut j = i;
        while j < b.len() && (b[j] == ' ' || b[j] == '个' || b[j] == '是' || b[j] == '为') {
            j += 1;
        }
        let t: String = b[j..(j + 2).min(b.len())].iter().collect();
        let rate = t.starts_with("千兆") || t.starts_with("百兆") || t.starts_with("十兆");
        if rate {
            // 速率词后面紧跟「口」的是独立一段（`24 个千兆口`），不是分项
            let mut k = j + 2;
            while k < b.len() && b[k] == ' ' {
                k += 1;
            }
            if !(k < b.len() && b[k] == '口') {
                sum += n;
            }
        }
    }
    sum
}

/// 电口需求该落哪几条约束（D-577，用户拍板 + round 354 混写修正）。
///
/// - 整段都是千兆口 → 只落 `copper_gige_ports`（只认千兆那一列，百兆机不许进来）；
/// - 混写（有千兆分项也有普通口）→ `copper_ports` 与 `copper_gige_ports` **并存**，
///   既卡总口数也卡千兆口数；
/// - 完全没写千兆 → 只落 `copper_ports`。
fn copper_reqs(seg: &str, stated: u32) -> Vec<(&'static str, u32)> {
    let (total, g) = copper_pair(seg, stated);
    if total == 0 {
        return Vec::new();
    }
    if g >= total {
        return vec![("copper_gige_ports", total)];
    }
    let mut v = vec![("copper_ports", total)];
    if g > 0 {
        v.push(("copper_gige_ports", g));
    }
    v
}

/// 「48 个光口」这种**不带速率的通用光口总数**。
///
/// round 186 P2 抓到的塌点：digest 这条路径（客户整段描述、不带「N 台」）从来没解析过
/// 通用光口总数——`sfp_ports` 只认 SFP 前后的数字，而客户写的是「光口」两个字。
/// 于是「48 个光口，其中 4 个万兆」只剩万兆 4 个，48 个千兆整段消失，方案少配一大截。
///
/// 只认「数字 + 个? + 光口」，并且**数字与「光口」之间、以及数字前面**不许出现速率词——
/// 否则「4 个万兆光口」「24 个千兆光口」会被当成通用总数重复计一遍。

fn rate_coded_fiber_counts(t: &str) -> Vec<(String, u32)> {
    let __m = mask_copper_rate(t);
    let t: &str = &__m;
    // 返回 [(速率, 口数)]，速率为 `2.5G` / `10G` / `25G` / `40G` / `100G`。
    // 千兆（`GE` / `1000BASE`）不在这里——它有槽位，走 `coded_fiber_count`，混进来会重复记账。
    // round 356（review 355 P3-1 / P3-2）：
    // ① `2.5G 光口` 原来被当千兆落 `fiber_ports`——库里没有 2.5G 光口槽位，
    //    必须跟 25G 一样明示配不出，不能静默降成「24 个千兆光口」；
    // ② `10GE 光口` / `10G 光口` 原来整句报「既没说端口」，而 `fiber_10g_ports` 槽就在、
    //    「万兆光口」也能认——同一件事两种写法两个结果，这里统一认成万兆；
    // ③ 扫法是**从「光口」往回取代号**（口数写在代号前）。先前的写法把速率数字当口数，
    //    「24 个 10GE 光口」会读成 10 个，方向本身就反了。
    let b: Vec<char> = t.chars().collect();
    let mut out: Vec<(String, u32)> = Vec::new();
    let mut i = 0usize;
    while i + 1 < b.len() {
        // round 392：`4 个 400GE 口` / `24 个 50GE 口` 只写「口」不写「光口」。
        // 50G 以上没有铜介质（50GBASE-T 不在产品库与任何常见商用规格里），
        // 「<速率≥50G>口」只可能是光口——原来这种写法被当「千兆电口」，
        // 4 个 400G 口读成 4 个千兆口，方向反得很彻底。
        // round 625：`40G光纤口` 是口语里的合法写法（光纤 + 口），与「光口」同义。
        // round 626（T28 r32 P3）：`光纤口` / `光纤接口` / `光纤端口` 同义，后置口数要按
        // 实际 token 长度跳（`40G光纤口 4个` 原来从 i+2 起跳，跳过「口」后读不到 4）。
        let (fiber_word, tok_len) = if b[i] == '光' && b[i + 1] == '口' {
            (true, 2)
        } else if b[i] == '光'
            && i + 2 < b.len()
            && b[i + 1] == '纤'
            && b[i + 2] == '口'
        {
            (true, 3)
        } else if b[i] == '光'
            && i + 3 < b.len()
            && b[i + 1] == '纤'
            && ((b[i + 2] == '接' && b[i + 3] == '口') || (b[i + 2] == '端' && b[i + 3] == '口'))
        {
            (true, 4)
        } else {
            (false, 1)
        };
        let bare_port = b[i] == '口' && !fiber_word;
        if !fiber_word && !bare_port {
            i += 1;
            continue;
        }
        // ① 代号串：紧贴「光口」的字母/数字/点/连字符/斜杠/加号（不含中文，遇到「个」就断）。
        // 代号与「光口」之间可能有一个空格（「4 个 2.5GE 光口」），先退掉空格再取代号，
        // 否则代号串是空的，整句被当成「没写速率」——round 356 实测踩到。
        let mut k = i;
        while k > 0 && b[k - 1] == ' ' {
            k -= 1;
        }
        while k > 0 && (b[k - 1].is_ascii_alphanumeric() || matches!(b[k - 1], '.' | '-' | '/' | '+')) {
            k -= 1;
        }
        let code: String = b[k..i].iter().collect::<String>().trim().to_string();
        let rate = rate_of_code(&code);
        if bare_port
            && !matches!(
                rate,
                Some("25G" | "40G" | "50G" | "100G" | "200G" | "400G" | "800G")
            )
        {
            // 裸「口」只有**库里不存在对应速率电口**的那几档才算光口；
            // `24 个 GE 口` / `24 个 10G 口`（有专用判据）这类仍归原路，不许在这里截走。
            //
            // round 403（P3-392-1）：原来白名单只有 ≥50G，25/40/100G 的裸口整段静默——
            // 客户写「24 个 40G 口」得到的是「没认出任何可配单的信息」，利润最高的一层丢了。
            // 40G 铜口在商用产品里不存在（40GBASE-T 极罕见），所以「40G 口」只能是光口。
            i += 1;
            continue;
        }
        if let Some(rate) = rate {
            // ② 口数：代号前最近的数字（中间可以隔「个 / 空格」）
            let mut m = k;
            while m > 0 && (b[m - 1] == ' ' || b[m - 1] == '个') {
                m -= 1;
            }
            let mut end = m;
            while m > 0 && b[m - 1].is_ascii_digit() {
                m -= 1;
            }
            let mut cnt: u32 = 0;
            if end > m {
                cnt = b[m..end].iter().collect::<String>().parse().unwrap_or(0);
            }
            if cnt == 0 {
                // ③ 后置写法「10GE 光口 24 个」
                let mut q = i + tok_len;
                while q < b.len() && (b[q] == ' ' || b[q] == '个') {
                    q += 1;
                }
                let mut e2 = q;
                while e2 < b.len() && b[e2].is_ascii_digit() {
                    e2 += 1;
                }
                if e2 > q && !count_unit_is_ports(&b, e2) {
                    cnt = 0; // 「10GE 光口 48 台」的 48 是台数（P2-357-1）
                } else if e2 > q {
                    cnt = b[q..e2].iter().collect::<String>().parse().unwrap_or(0);
                }
            }
            if cnt > 0 {
                if let Some(e) = out.iter_mut().find(|(r, _)| *r == rate) {
                    e.1 = e.1.max(cnt);
                } else {
                    out.push((rate.to_string(), cnt));
                }
            }
        }
        i += tok_len;
    }
    out
}

/// 高速光口（无槽位、只能记账）：25G 及以上。`10G` 有槽位，由调用方鉴出；
/// `2.5G` 单独走 `two_point_five_fiber_count`——它是「按千兆顶 + 明示速率不足」，不改判定。
fn high_speed_fiber_count(t: &str) -> Vec<(String, u32)> {
    rate_coded_fiber_counts(t)
        .into_iter()
        .filter(|(r, _)| r != "2.5G" && r != "10G")
        .collect()
}

/// `N 个 25G / 40G 电口` 的记账（D-586，2026-12-12 用户拍板「按建议」）。
/// D-584 已把这类写法按普通电口相加（不漏单），但库里没有 25G / 40G 电口槽位：
/// 普通电口跑不到这个速率，必须明示「速率不足、下单前人工核」，不许静默降级。
/// 判据只看**电口侧**——25G / 40G 光口走 `high_speed_fiber_count`，两条账不许互相抢。
/// 写了 25G / 40G 电口、但**没写口数**的层（「25G电口 4个SFP+」这种，4 属于 SFP 字段）。
///
/// round 366：守卫住「前向抢数」之后，这类层会彻底不出声——口数未知又不提示，
/// 客户以为 25G 已经算进去了。所以单独返回速率名，让两条路径都能写一句「没写口数、请人工核」。
fn high_speed_copper_unnumbered(t: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (rate, _) in high_speed_copper_counts(t) {
        if !out.contains(&rate) {
            out.push(rate);
        }
    }
    if !out.is_empty() {
        return Vec::new();
    }
    // P2-366-1（round 367）：判据必须是「速率词**紧接**电口」，不能是全段子串碰撞——
    // 原来 `24个千兆电口 4个25G光口` 也会命中 `contains("25G") && contains("电")`，
    // 于是一台纯千兆机 + 4 个 25G 光口的单子被写成「写了 25G 电口但没写口数」，客户根本没写。
    let b: Vec<char> = t.chars().collect();
    let mut i = 0usize;
    while i < b.len() {
        let up: String = b[i..(i + 7).min(b.len())]
            .iter()
            .collect::<String>()
            .to_uppercase();
        let (rate, tok_len) = if up.starts_with("25GBASE") {
            ("25G", 7)
        } else if up.starts_with("40GBASE") {
            ("40G", 7)
        } else if up.starts_with("25GE") {
            ("25G", 4)
        } else if up.starts_with("40GE") {
            ("40G", 4)
        } else if up.starts_with("25G") {
            ("25G", 3)
        } else if up.starts_with("40G") {
            ("40G", 3)
        } else {
            i += 1;
            continue;
        };
        let end = i + tok_len;
        let left_ok = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        let right_ok = end >= b.len() || !b[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            // 速率后只许跳过空格与量词「个」，必须紧跟「电口」才算这一段说的是电口
            let mut k = end;
            while k < b.len() && matches!(b[k], ' ' | '\u{3000}' | '个') {
                k += 1;
            }
            let tail: String = b[k..(k + 2).min(b.len())].iter().collect();
            if tail.starts_with("电口") && !out.iter().any(|r| r == rate) {
                out.push(rate.to_string());
            }
        }
        i = end;
    }
    out
}

fn high_speed_copper_counts(t: &str) -> Vec<(String, u32)> {
    let b: Vec<char> = t.chars().collect();
    let mut out: Vec<(String, u32)> = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let up: String = b[i..(i + 7).min(b.len())]
            .iter()
            .collect::<String>()
            .to_uppercase();
        let (rate, tok_len) = if up.starts_with("25GBASE") {
            ("25G", 7)
        } else if up.starts_with("40GBASE") {
            ("40G", 7)
        } else if up.starts_with("25GE") {
            ("25G", 4)
        } else if up.starts_with("40GE") {
            ("40G", 4)
        } else if up.starts_with("25G") {
            ("25G", 3)
        } else if up.starts_with("40G") {
            ("40G", 3)
        } else {
            i += 1;
            continue;
        };
        let end = i + tok_len;
        // 左右边界：`125G` / `A40G` / `25GBASE` 内部都不算整词，避免一个词记两遍
        let left_ok = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        let right_ok = end >= b.len() || !b[end].is_ascii_alphanumeric();
        if !left_ok || !right_ok {
            i = end;
            continue;
        }
        // 后缀窗口：先撞到「光 / SFP」就不是电口账；「电口 / 铜」才是
        let win: String = b[end..(end + 10).min(b.len())].iter().collect();
        let win = win.to_lowercase();
        let fiber_at = win.find('光').into_iter().chain(win.find("sfp")).min();
        let copper_at = win.find("电口").into_iter().chain(win.find('电')).min();
        let is_copper = match (copper_at, fiber_at) {
            (Some(_), None) => true,
            (Some(c), Some(f)) => c <= f,
            _ => false,
        };
        if !is_copper {
            i = end;
            continue;
        }
        // 数量在速率词前面（「24个25G电口」），只跳 个/空格/≥
        let mut n = 0u32;
        let mut j = i;
        while j > 0 {
            j -= 1;
            let c = b[j];
            if c.is_ascii_digit() {
                let mut k = j;
                while k > 0 && b[k - 1].is_ascii_digit() {
                    k -= 1;
                }
                if !(k > 0 && b[k - 1] == '.') {
                    n = b[k..=j].iter().collect::<String>().parse().unwrap_or(0);
                }
                break;
            }
            if matches!(c, '个' | ' ' | '\u{3000}' | '≥' | '>' | '=') {
                continue;
            }
            break;
        }
        // 数量写在速率后面（「25G电口×4」「25G 电口 4 个」）：清单抄写常见这种语序。
        // 只跳空白 / × / 个 / 电口，读到数字后还要排除「台/块/套/条」这类整机量词。
        if n == 0 {
            let mut k = end;
            while k < b.len()
                && matches!(
                    b[k],
                    ' ' | '\u{3000}' | '×' | '*' | 'x' | 'X' | '个' | '口' | '电' | '≥' | '>' | '='
                        | '（' | '(' | '）' | ')'
                )
            {
                k += 1;
            }
            if k < b.len() && b[k].is_ascii_digit() {
                let st = k;
                while k < b.len() && b[k].is_ascii_digit() {
                    k += 1;
                }
                let counting_unit = matches!(
                    b.get(k).copied(),
                    Some('台') | Some('块') | Some('套') | Some('条') | Some('人') | Some('间') | Some('层')
                );
                let mut m = k;
                while m < b.len() && b[m] == ' ' {
                    m += 1;
                }
                let unit_after_space = matches!(
                    b.get(m).copied(),
                    Some('台') | Some('块') | Some('套') | Some('条') | Some('人') | Some('间') | Some('层')
                );
                // P3-365-1：后面这个数字属于**下一个介质字段**时不许抢——
                // 「25G电口 4个SFP+」「25G电口 其中4个万兆」里的 4 是 SFP/万兆 的口数，
                // 抢过来会让页面写「写了 4 个 25G 电口」，事实是错的。
                let tail: String = b[k..(k + 5).min(b.len())].iter().collect();
                let tail = tail.trim_start_matches([' ', '\u{3000}']);
                let next_field = tail.starts_with("个SFP")
                    || tail.starts_with("SFP")
                    || tail.starts_with("个万兆")
                    || tail.starts_with("万兆")
                    || tail.starts_with("个光")
                    || tail.starts_with("光口")
                    || tail.starts_with("光");
                if !counting_unit && !unit_after_space && !next_field {
                    n = b[st..k].iter().collect::<String>().parse().unwrap_or(0);
                }
            }
        }
        if n > 0 {
            match out.iter_mut().find(|(r, _)| r == rate) {
                Some((_, v)) => *v = (*v).max(n),
                None => out.push((rate.to_string(), n)),
            }
        }
        i = end;
    }
    out
}

/// 需求写了几个 `2.5G` 光口。库里没有 2.5G 光口槽位：当前口径是**按千兆光口顶**
/// （判定面不动，等用户拍板再决定是否视为配不出），但必须在结果页说清速率不足（round 356）。
fn two_point_five_fiber_count(t: &str) -> u32 {
    let by_kou = rate_coded_fiber_counts(t)
        .into_iter()
        .filter(|(r, _)| r == "2.5G")
        .map(|(_, c)| c)
        .max()
        .unwrap_or(0);
    by_kou
        .max(two_point_five_media_count(t))
        .max(two_point_five_kou_count(t))
        // round 601（T28 R7-2）：复用口按光口记一份（电口侧不重复记），
        // 否则 `4个2.5G光电复用口` 只出声、光口数一个都没进账。
        .max(two_point_five_mux_ports(t).unwrap_or(0))
}

/// 取硬约束里的 `at_least`：有的槽位写整数，有的写浮点（`fiber_40g_ports` 是 `cnt as f64`），
/// 只认 `as_u64()` 会把 4.0 整档丢掉。
///
/// round 604（T28 R10-1）：round 603 说「`fiber*` 全收」，实际只收得到整数型槽位，
/// `交换机2台，4个40G光口，10个万兆光口` 的 40G 那一档在 `port_basis` 里仍然一个字没有。
fn at_least_u64(v: &serde_json::Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_f64().map(|f| f.round() as u64))
}

/// 光口槽位名换成客户能读懂的口径（`port_basis` 里用）。
///
/// round 603（T28 R9-1）：`port_basis` 是给客户核对「每台还是合计」的一句话，
/// 里面塞 `fiber_10g_ports` 这种内部槽位名等于没说。
fn fiber_slot_cn(slot: &str) -> &'static str {
    match slot {
        "fiber_ports" => "光口",
        "fiber_10g_ports" => "万兆光口",
        "fiber_25g_ports" => "25G 光口",
        "fiber_40g_ports" => "40G 光口",
        "fiber_100g_ports" => "100G 光口",
        _ => "光口",
    }
}

/// `2.5G` 写在 `SFP` / `光模块` 前的写法：`24个2.5G SFP`、`2.5G SFP 24个`、`24个2.5G光模块`。
///
/// round 357（review 356 P2-2）：D-580 只说「写了 2.5G 光口要明示」，实际清单里这几种写法
/// 一个都没被认成 2.5G —— `24个2.5G SFP` 静默给出 24 个铜口 + 1 个光口、零提示。
/// 口径不变（千兆顶 + 明示），只是把「2.5G 光口」的同义写法补齐。
fn two_point_five_media_count(t: &str) -> u32 {
    let b: Vec<char> = t.chars().collect();
    let mut best = 0u32;
    let mut i = 0usize;
    while i < b.len() {
        // 锚点：SFP / 光模块
        let sfp = i + 2 < b.len() && b[i].eq_ignore_ascii_case(&'S') && b[i + 1].eq_ignore_ascii_case(&'F') && b[i + 2].eq_ignore_ascii_case(&'P');
        let module = i + 2 < b.len() && b[i] == '光' && b[i + 1] == '模' && b[i + 2] == '块';
        if !(sfp || module) {
            i += 1;
            continue;
        }
        // 往前取代号（可能隔着空格）
        let mut k = i;
        while k > 0 && b[k - 1] == ' ' {
            k -= 1;
        }
        let mut cs = k;
        while cs > 0 && (b[cs - 1].is_ascii_alphanumeric() || matches!(b[cs - 1], '.' | '-' | '+' | '/')) {
            cs -= 1;
        }
        let code: String = b[cs..k].iter().collect::<String>().trim().to_string();
        let matched = rate_of_code(&code) == Some("2.5G");
        if matched {
            // 数量在代号前
            let mut m = cs;
            while m > 0 && (b[m - 1] == ' ' || b[m - 1] == '个') {
                m -= 1;
            }
            let mut end = m;
            while m > 0 && b[m - 1].is_ascii_digit() {
                m -= 1;
            }
            let mut cnt = 0u32;
            if end > m {
                cnt = b[m..end].iter().collect::<String>().parse().unwrap_or(0);
            }
            if cnt == 0 {
                // 数量在介质词后：「2.5G SFP 24个」
                let mut q = i + if sfp { 3 } else { 3 };
                while q < b.len() && (b[q] == ' ' || b[q] == '个' || b[q] == '口' || b[q] == '+') {
                    q += 1;
                }
                let mut e2 = q;
                while e2 < b.len() && b[e2].is_ascii_digit() {
                    e2 += 1;
                }
                if e2 > q && !count_unit_is_ports(&b, e2) {
                    cnt = 0; // 「2.5G SFP 48 台」的 48 是台数（P2-357-1）
                } else if e2 > q {
                    cnt = b[q..e2].iter().collect::<String>().parse().unwrap_or(0);
                }
            }
            best = best.max(cnt);
        }
        i += 3;
    }
    best
}

/// 光口代号里的速率：`2.5G` / `10GE` / `25G` / `40G` / `100G` 才算高速。
/// 千兆代号（`GE` / `1000BASE-LX`）与普通接口代号（`GE-SX` 的 SX 段）返回 `None`，
/// 它们走 `coded_fiber_count`，两头都认会重复记账。
fn rate_of_code(code: &str) -> Option<&'static str> {
    let digits: String = code.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    if digits.is_empty() {
        return None;
    }
    let rest = &code[digits.len()..];
    let unit = rest.chars().next()?.to_ascii_uppercase();
    if unit != 'G' {
        return None;
    }
    match digits.parse::<f64>().unwrap_or(0.0) {
        n if (n - 2.5).abs() < 0.01 => Some("2.5G"),
        n if (n - 10.0).abs() < 0.01 => Some("10G"),
        n if (n - 25.0).abs() < 0.01 => Some("25G"),
        n if (n - 40.0).abs() < 0.01 => Some("40G"),
        n if (n - 50.0).abs() < 0.01 => Some("50G"),
        n if (n - 100.0).abs() < 0.01 => Some("100G"),
        n if (n - 200.0).abs() < 0.01 => Some("200G"),
        n if (n - 400.0).abs() < 0.01 => Some("400G"),
        n if (n - 800.0).abs() < 0.01 => Some("800G"),
        _ => None,
    }
}

/// 高速光口配不出时的下一步：2.5G 的替代方向是**千兆**（速率下降），
/// 25G 及以上才是「按万兆顶」。原来一句话写死「降到万兆」，
/// 对着 2.5G 的需求说「降到万兆」是往上走，客户看了只会更糊涂（round 356）。
fn high_speed_advice(rate: &str) -> String {
    // round 392：400G / 200G / 800G / 50G 说「按万兆顶」是把客户往低处引且根本顶不住——
    // 这几档与万兆不是一档货（400G 一般是框式线卡），只能明说超出库能力、单独立项核。
    if matches!(rate, "50G" | "200G" | "400G" | "800G") {
        return format!(
            "这已高于万兆一档，产品库里没有任何 {rate} 光口机型，换型号池也顶不住；请按「超出库能力、需单独立项人工核」处理"
        );
    }
    if rate == "2.5G" {
        "若能接受按千兆光口配（速率下降），请明说「2.5G 可用千兆替代」".to_string()
    } else {
        format!("若要按万兆顶，请明说「{rate} 可用万兆替代」")
    }
}


fn bare_fiber_count(t: &str) -> Option<(u32, u32)> {
    let __m = mask_copper_rate(&mask_ultra_rate_as_fiber(t));
    let t: &str = &__m;
    // 返回 (通用光口总数, 明确写了「千兆 / 2.5GE / SFP」这类等速或更低速的光口数)。
    // 前者要扣掉其中说好的万兆（「48 个光口，其中 4 个万兆」= 44+4），
    // 后者本身就是千兆账，不能再扣（「24 个千兆光口」= 24，不是 20）。
    let b: Vec<char> = t.chars().collect();
    // round 392：≥50G 的代号也要算「快」（从千兆光口账里扣掉）。不列进这张表，
    // 「4 个 400G 光口」会被 `bare_fiber_count` 记成 4 个**千兆**光口，
    // 于是既产生了「≥4 个千兆 SFP」这条假硬约束，又在提示里说「没建约束」——两头都对不上。
    let fast = [
        "万兆", "10G", "10g", "25G", "25g", "40G", "40g", "50G", "50g", "100G", "100g", "200G",
        "200g", "400G", "400g", "800G", "800g",
    ];
    let gig_prefix = ["千兆", "2.5GE", "2.5G", "2.5g", "1GE", "1G", "1g", "GE", "ge", "SFP", "sfp"];
    let mut generic: Option<u32> = None;
    let mut explicit: Option<u32> = None;
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i < b.len() && b[i] == '.' {
            continue; // 2.5 这类小数不是口数
        }
        if start > 0 && b[start - 1] == '.' {
            continue; // 小数点后面那一段（2.5 里的 5）也不是口数
        }
        let n: u32 = b[start..i].iter().collect::<String>().parse().unwrap_or(0);
        // D-539：数字后面紧跟 G/GE/Gbps 说明它是**速率**（「4个25GE光口」里的 25），
        // 不是口数。原来 25 被当成「25 个千兆光口」，一张 4 口 25G 的单子被配成 25 口机。
        let unit_head: String = b[i..(i + 3).min(b.len())].iter().collect();
        let uh = unit_head.to_uppercase();
        if uh.starts_with('G') || uh.starts_with("TB") {
            continue;
        }
        // 「SFP28」「SFP+」里的 28 是型号代次，不是口数（「24 个 25G SFP28 光口」）。
        // 判据看**数字前面**：紧邻 SFP/QSFP 时，这个数字属于型号而不是口数。
        let prev: String = b[start.saturating_sub(4)..start]
            .iter()
            .collect::<String>()
            .to_uppercase();
        if prev.ends_with("SFP") || prev.ends_with("QSFP") || uh.starts_with("SFP") {
            continue;
        }
        let mut j = i;
        while j < b.len() && (b[j] == ' ' || b[j] == '个') {
            j += 1;
        }
        let mut explicit_gig = false;
        for p in gig_prefix {
            if b[j..].starts_with(&p.chars().collect::<Vec<_>>()[..]) {
                j += p.chars().count();
                explicit_gig = true;
                break;
            }
        }
        // 「4 个 2.5GE 光口」速率词与介质词之间可能还有空格，漏跳这一步整句就识别不出来
        while j < b.len() && (b[j] == ' ' || b[j] == '个') {
            j += 1;
        }
        // round 546：「4个千兆光接口」这种写法原来整条跳过（只认「光口」两个字），
        // 于是 fi 里只剩万兆那 6 个、ten_hint 也是 6，`gig_fi = 4 ≤ 6` 被 round 407 那条
        // 「SFP+ 残片」守卫抹成 0——4 个千兆光口静默消失，方案只按电口 16 + 万兆 6 选。
        // 现在认「光口」与「光接口」两种写法；「光接入」这类不算（要求第三个字是「口」）。
        let tl: String = b[j..(j + 3).min(b.len())].iter().collect();
        // round 621（T28 r25 P3）：`2个光纤口 / 2个光纤接口 / 2个光纤跳线接口`——「光纤…」也是端口口径；
        // 配件词（`光纤跳线` 没跟接口）用 `fiber_word_is_port` 挡掉，不当成光口需求。
        let tl_full: String = b[j..(j + 10).min(b.len())].iter().collect();
        if !(tl.starts_with("光口") || tl.starts_with("光接口") || fiber_word_is_port(&tl_full)) {
            continue;
        }
        let bridge: String = b[i..j].iter().collect();
        // D-539：`before` 原来固定回看 6 个字，会把**上一个字段**的速率词算进来：
        // 「2个40G光口 24个千兆光口」里 24 的回看窗口是「40G光口」，命中 fast 词「40G」
        // 于是 24 个千兆光口整段被跳过。回看必须有边界：遇到介质词 / 标点就从那里切开。
        let before_chars: Vec<char> = b[start.saturating_sub(6)..start].to_vec();
        let before: String = match before_chars.iter().rposition(|c| {
            matches!(c, '光' | '电' | '端' | '口' | '，' | ',' | '、' | '；' | ';')
        }) {
            Some(p) => before_chars[p + 1..].iter().collect(),
            None => before_chars.iter().collect(),
        };
        if fast.iter().any(|k| bridge.contains(k) || before.contains(k)) {
            continue; // 万兆及以上单独记 fiber_10g，别混进千兆
        }
        if explicit_gig {
            explicit = Some(explicit.map_or(n, |x: u32| x.max(n)));
        } else {
            generic = Some(generic.map_or(n, |x: u32| x.max(n)));
        }
    }
    match (generic, explicit) {
        (None, None) => None,
        (g, e) => Some((g.unwrap_or(0), e.unwrap_or(0))),
    }
}

/// 「48 个光口，其中 4 个万兆」里的**合计** 48。
/// 只认「数字 + 个? + 光口」，且取段内最大的那个——分项写法是「4 个万兆光口」，数值更小。
/// 「N 个 + 接口代号 + 光口」的千兆光口数（`24 个 GE-SX 光口`、`4 个 1000BASE-LX 光口`）。
///
/// round 355（review 354 P2-1）：`bare_fiber_count` 只认「数字 + 光口」紧挨着，
/// 中间夹了 `GE-SX` / `1000BASE-LX` 这种接口代号就整段跳过。结果自然语言路径
/// `24 个 GE-SX 光口 4 个千兆电口` 只读出 4 个电口，光口整段消失，实跑配一台 5 口机。
/// 这里只认「数字 + 个? + 含字母或连字符的代号 + 光口」，不会和「24 个千兆光口」
/// （中文速率词）、「24 个万兆光口」撞车。

fn coded_fiber_count(seg: &str) -> u32 {
    let __m = mask_copper_rate(seg);
    let seg: &str = &__m;
    let b: Vec<char> = seg.chars().collect();
    let mut sum = 0u32;
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let st = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let n: u32 = b[st..i].iter().collect::<String>().parse().unwrap_or(0);
        // `2.5GE光口`：小数速率的整数部分（`5`）不算口数
        if st > 0 && b[st - 1] == '.' && st >= 2 && b[st - 2].is_ascii_digit() {
            continue;
        }
        let mut j = i;
        while j < b.len() && (b[j] == ' ' || b[j] == '个') {
            j += 1;
        }
        // 代号段：字母 / 数字 / 连字符 / 斜杠 连续串，且必须含字母（防把纯数字当代号）
        let cs = j;
        let mut has_alpha = false;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == '-' || b[j] == '/' || b[j] == '+') {
            has_alpha |= b[j].is_ascii_alphabetic();
            j += 1;
        }
        if j > cs && has_alpha {
            let code: String = b[cs..j].iter().collect::<String>().to_ascii_lowercase();
            // `25G` / `25GE` / `40G` / `100G` 是速率代号，不是千兆光口；
            // `1000BASE-X` 这种才是千兆（rest 不是以 g 开头）
            let lead: String = code.chars().take_while(|c| c.is_ascii_digit()).collect();
            // 速率代号两种写法：`4 个 25G 光口`（代号自带 25G）、`4个25GE光口`（25 与 GE 紧贴）。
            // 「24 个 GE-SX」代号以 g 开头但中间隔着「个」，是接口代号，照算千兆。
            let glued = cs == i;
            let is_rate = (code.starts_with('g') && glued)
                || (!lead.is_empty() && code[lead.len()..].starts_with('g'))
                // `1000BASE-LX光口`：1000 是速率前段（紧贴 base…），不是口数
                || (glued && n >= 100 && code.starts_with("base"));
            let tail: String = b[j..(j + 2).min(b.len())].iter().collect();
            if !is_rate && tail == "光口" && n > 0 {
                sum += n;
            }
        }
    }
    sum
}

fn total_fiber_count(seg: &str) -> u32 {
    let b: Vec<char> = seg.chars().collect();
    let mut best = 0u32;
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let n: u32 = b[start..i].iter().collect::<String>().parse().unwrap_or(0);
        let mut j = i;
        while j < b.len() && (b[j] == ' ' || b[j] == '个') {
            j += 1;
        }
        let tail: String = b[j..(j + 2).min(b.len())].iter().collect();
        if tail == "光口" && n > best {
            best = n;
        }
    }
    best
}

/// 段内「速率前缀带 10G」的口数（`4个10GE光口` / `4个1G/10G SFP+端口`）。
/// 段内「万兆口」的份数，用来从光口合计里剔出去（P3-361-1，round 363）。
/// 万兆词有两种写法：`4个万兆光口`（前置）与 `万兆光口4个`（后置），同一处取大；
/// `SFP+` / `10G SFP+` 是另一处字段，单独相加。上限 `fi`——同一批口不许重复剔。
fn ten_marked_span(seg: &str, fi: u32, sfp_ten: u32) -> u32 {
    // P2-363-1（round 365）：`sum_ten_ports` 与 `sfp_ten` 是**同一批 SFP 口**的两种读法，
    // 相加会把 `4个10G SFP+` 扣两遍（24 个千兆光 + 4 个 10G SFP+ 被削成 16 个千兆光）。
    // 万兆词（万兆/10G光口）与 SFP 家族各算一处，互不叠加。
    let by_word = ten_gig_count(seg)
        .unwrap_or(0)
        .max(ten_gig_prefix_count(seg));
    let sfp_family = sum_ten_ports(seg).max(sfp_ten);
    by_word.saturating_add(sfp_family).min(fi)
}

/// 「N个万兆…」写法里的 N（P3-361-1）。
/// `ten_gig_count` 后置优先，`24个万兆光口 4个SFP+` 会先拿到后面那 4；
/// 这里只认数字在「万兆」**前面**、中间只隔「个/空格/≥」的那种，两者取大才不丢量。
fn ten_gig_prefix_count(seg: &str) -> u32 {
    let masked = mask_copper_rate(seg);
    let b: Vec<char> = masked.chars().collect();
    let key: Vec<char> = "万兆".chars().collect();
    let mut best = 0u32;
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == key[0] && b[i + 1] == key[1] {
            let mut j = i;
            let mut steps = 0;
            while j > 0 && steps < 10 {
                j -= 1;
                let c = b[j];
                if c.is_ascii_digit() {
                    let mut k = j;
                    while k > 0 && b[k - 1].is_ascii_digit() {
                        k -= 1;
                    }
                    // 小数是速率（「2.5万兆」不成立，但「2.5」这种前缀不能当口数）
                    if k > 0 && b[k - 1] == '.' {
                        break;
                    }
                    let n: u32 = b[k..=j].iter().collect::<String>().parse().unwrap_or(0);
                    best = best.max(n);
                    break;
                }
                if matches!(c, '个' | ' ' | '\u{3000}' | '≥' | '>' | '=' | '*') {
                    steps += 1;
                    continue;
                }
                break; // 中间夹着实词（电口 / 光口 / 端口）就不是这一处的数字
            }
        }
        i += 1;
    }
    best
}

fn sum_ten_ports(seg: &str) -> u32 {
    ports_in(seg)
        .iter()
        .filter(|(_, k)| matches!(k, Media::TenG))
        .map(|(n, _)| *n)
        .sum()
}

/// 仅供测试：`ports_in` 的只读入口（round 561 排查粘连写法用）。
/// round 607（T28 r12 挂账 2）：`光纤跳线 / 光纤配线架 / 光纤收发器 / 光纤尾纤 / 光纤光缆`
/// 是耗材或配件；客户写「24 个光纤跳线」说的是 24 根线，不是「机器要有 24 个光口」。
/// 原来 `光纤` 一律当光口介质，硬约束落成 `fiber_ports 24`，纯电口机型直接被淘汰。
/// `光纤模块` 不在此列——那是插在光口上的，仍按光口需求算。
const FIBER_ACCESSORIES: [&str; 11] = [
    "跳线", "配线架", "配线箱", "尾纤", "收发器", "光缆", "耦合器", "终端盒", "插座", "熔接",
    "理线架",
];

/// `配件词` 后面紧跟的是不是**端口**口径：`光纤跳线接口 / 光纤配线架端口` 说的是要这些口，
/// 不是要一堆线材（round 609，T28 R14-2：`8个光纤跳线接口` 被吃成「这是耗材」属欠配）。
fn fiber_port_suffix(after: &str) -> bool {
    let a = after.trim_start();
    a.starts_with("口") || a.starts_with("接口") || a.starts_with("端口")
}

/// `光纤…` 这串字是不是**端口**口径：只有「光纤 + 口/接口/端口」或
/// 「光纤 + 配件词 + 口/接口/端口」（`光纤跳线接口`、`光纤配线架端口`）才算。
/// round 622（T28 r26 观察项）：`光纤宽带 / 光纤到户 / 光纤接入 / 光纤信号 / 裸光纤` 是业务描述、不是端口需求，
/// 不再因为「非配件词」就一律当成光口。
fn fiber_word_is_port(rest: &str) -> bool {
    let Some(tail) = rest.strip_prefix("光纤") else {
        return false;
    };
    if tail.is_empty() || fiber_port_suffix(tail) || tail.starts_with("模块") {
        return true;
    }
    // 业务描述不是端口需求（`光纤宽带 / 光纤到户 / 光纤入户 / 光纤接入 / 光纤信号 / 光纤专线`）。
    const NON_PORT: [&str; 7] = ["宽带", "到户", "入户", "接入", "信号", "专线", "上网"];
    if NON_PORT.iter().any(|w| tail.starts_with(w)) {
        return false;
    }
    for w in FIBER_ACCESSORIES {
        if let Some(after) = tail.strip_prefix(w) {
            // round 623（T28 挂账）：`光纤插座口` 是墙面信息插座，不是机器的光口——插座永不算端口。
            if w == "插座" {
                return false;
            }
            return fiber_port_suffix(after);
        }
    }
    false
}

/// 数字后面那一截里，是不是「（口 / 接口 / 端口）? + 光纤 + 配件词」。
/// round 610（T28 R16-1）：607 的跳过只认 `N个光纤X`；`24口光纤配线架` 走的是数字后直接跟「口」
/// 那条分支，先被认成 24 个光口——一边落硬约束、一边说「已不计入」，同一页自相矛盾。
/// 数字后面这一小段（0–12 字）里有没有配件词——**不要求前面写「光纤」**。
/// round 612（T28 R17-1）：真实清单写的是「48口LC光纤配线架」「24口RJ45配线架」
/// 「12芯LC端口配线架」，量词与「光纤」之间夹着型号码/芯数；原来要求剥完量词就紧接着
/// 「光纤」，这几种一律判不中，48 口照样被当成 48 个光口（或 24 口被当成 24 个电口）。
/// 配件词后面跟「口/接口/端口」（`光纤跳线接口`）是**端口**口径，不算配件。
fn accessory_after_qty(head: &str) -> Option<&'static str> {
    const STOP: [&str; 11] = [
        "，", ",", "；", ";", "。", "、", "（", "(", "交换机", "路由器", "防火墙",
    ];
    let mut w: &str = head;
    for st in STOP {
        if let Some(p) = w.find(st) {
            w = &w[..p];
        }
    }
    let take: String = w.chars().take(12).collect();
    for acc in FIBER_ACCESSORIES {
        let mut from = 0usize;
        while let Some(p) = take[from..].find(acc) {
            let hit = from + p;
            let after = &take[hit + acc.len()..];
            // 「跳线接口」这类是端口需求，不是耗材；继续找下一个词。
            // round 623：`插座` 除外——`光纤插座口` 仍是配件。
            if !fiber_port_suffix(after) || acc == "插座" {
                return Some(acc);
            }
            from = hit + acc.len();
        }
    }
    None
}

fn fiber_accessory_head(head: &str) -> bool {
    accessory_after_qty(head).is_some()
}

/// 已输出的文本尾巴是不是「光纤 + 配件词」——挡住「光纤配线架24口」这种数字在后的语序。
fn ends_with_fiber_accessory(out: &str) -> bool {
    // 尾巴是「…光纤配线架」或直接「…配线架」都算（`光纤配线架24口` / `配线架 24 个`）。
    let t = out.trim_end();
    FIBER_ACCESSORIES.iter().any(|w| t.ends_with(w))
}

/// 把「24口光纤配线架 / 12个光纤配线箱」里的**数字**整段抹掉（保留配件词）。
/// 只在 `ports_in` 里 `continue` 不够——`24口` 还会从铜口那条路记成 24 个电口
/// （客户要配线架，引擎却卡 24 个电口，换个方向还是错）。文本上先抹掉，下游所有口径都看不到它。
fn strip_fiber_accessory_qty(text: &str) -> String {
    let cs: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < cs.len() {
        if !cs[i].is_ascii_digit() {
            out.push(cs[i]);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < cs.len() && (cs[j].is_ascii_digit() || cs[j] == '.' || cs[j] == '/') {
            j += 1;
        }
        let mut k = j;
        while k < cs.len() && (cs[k] == ' ' || cs[k] == '个') {
            k += 1;
        }
        // round 619（T28 r23 P3）：`2架光纤配线架` / `20根光纤跳线` 的数字是**购买台数**，
        // 不是配件规格口数——后面跟台数量词时不抹，留给台数解析（抹了会变成「架光纤配线架」、台数按 1）。
        // round 620（T28 r24 P3）：量词为「个」（`2个光纤终端盒`）也算台数——原来被当规格抹掉、台数按 1。
        let had_ge = cs[j..k].iter().any(|c| *c == '个');
        if had_ge || matches!(cs.get(k), Some(c) if "架根条个套台块片对".contains(*c)) {
            out.extend(cs[i..j].iter());
            i = j;
            continue;
        }
        // round 617（T28 R21-1）：`24芯LC端口配线架` 的 24 是芯数，属配件名字的一部分，
        // 不像 `24口配线架` 那样是规格口数——抹掉名字就残缺了。
        if k < cs.len() && cs[k] == '芯' {
            out.extend(cs[i..j].iter());
            i = j;
            continue;
        }
        // 紧贴字母的数字是型号码的一部分（`RJ45配线架` 的 45、`LC` 后面的数字），
        // 抹掉会把客户原话改写成「口RJ配线架」——拒答要引用原话，不能自己改字。
        let glued_to_code = i > 0 && cs[i - 1].is_ascii_alphabetic();
        let head: String = cs[k..(k + 24).min(cs.len())].iter().collect();
        if !glued_to_code && fiber_accessory_head(&head) {
            // 数字和量词一起丢掉，配件词留着（出声要用）；紧跟的「口 / 接口 / 端口」是配件的
            // 规格单位（24口配线架），也一并吞掉，否则名字里会剩一个孤零零的「口」。
            let mut m = k;
            for p in ["接口", "端口", "口"] {
                let pc: Vec<char> = p.chars().collect();
                if cs[m..].starts_with(&pc) {
                    m += pc.len();
                    break;
                }
            }
            i = m;
            continue;
        }
        // 数字在配件词之后：「光纤配线架24口 / 光纤配线架 24 个」——24 是配线架的规格，
        // 跟着的「口」也一并吞掉（留着会变成「配线架口」，再被当成端口）。
        if ends_with_fiber_accessory(&out) {
            // 只吞「配件的规格口数」：`光纤配线架24口` / `配线架 24 个口`。
            // `光纤配线架2架` 的 2 是**台数**（客户要买几架），必须留给台数解析。
            let mut m = j;
            while m < cs.len() && (cs[m] == ' ' || cs[m] == '个') {
                m += 1;
            }
            let mut ate = false;
            for p in ["接口", "端口", "口"] {
                let pc: Vec<char> = p.chars().collect();
                if cs[m..].starts_with(&pc) {
                    m += pc.len();
                    ate = true;
                    break;
                }
            }
            if ate {
                i = m;
                continue;
            }
            out.extend(cs[i..j].iter());
            i = j;
            continue;
        }
        out.extend(cs[i..j].iter());
        i = j;
    }
    out
}

/// 找句子里命中的配件词（用于出声，别让那几个数字静默消失）。
/// `光纤跳线接口` 这种「配件词 + 端口词」不算配件，不出声。
/// 用户可见的配件引用片段：`8个光纤插座口` 里 `fiber_accessory_word` 只截到「8个光纤插座」，
/// 引用片段补回紧跟在后面的「口 / 接口 / 端口」，不改任何识别与切分逻辑。
fn fiber_accessory_shown(raw: &str, w: &str) -> String {
    if let Some(pos) = raw.find(w) {
        let after = &raw[pos + w.len()..];
        if after.starts_with("接口") {
            return format!("{w}接口");
        }
        if after.starts_with("端口") {
            return format!("{w}端口");
        }
        if after.starts_with('口') {
            return format!("{w}口");
        }
    }
    w.to_string()
}

fn fiber_accessory_word(seg: &str) -> Option<(String, String)> {
    // 出声用的展示串**照抄客户原话那一段**（最多往前 8 个字，遇标点/空格停）。
    // round 614（T28 R19-1）：原来拼 `「光纤{w}」`，而 w 自己已含「光纤」→ 文案成了
    // 「光纤光纤配线架」；`24口RJ45配线架` 又被改写成「光纤配线架」（客户根本没写光纤）。
    // round 618（T28 R22-1）：按**出现位置**找配件，不按词表顺序——原来 `光纤跳线` 排在
    // `光纤配线架` 前面，句子先写的配线架被挤掉，残留的「光纤」还把前面的电口带成光口。
    let mut best: Option<(usize, &'static str)> = None;
    for acc in FIBER_ACCESSORIES {
        let mut from = 0usize;
        while let Some(p) = seg[from..].find(acc) {
            let hit = from + p;
            let after = &seg[hit + acc.len()..];
            if fiber_port_suffix(after) && acc != "插座" {
                from = hit + acc.len();
                continue;
            }
            if best.is_none_or(|(b, _)| hit < b) {
                best = Some((hit, acc));
            }
            break;
        }
    }
    let (hit, acc) = best?;
    let before = &seg[..hit];
    let mut start = hit;
    let mut taken = 0usize;
    for (i, c) in before.char_indices().rev() {
        if matches!(c, '，' | ',' | '；' | ';' | '。' | '、' | '（' | '(' | ' ' | '和' | '及' | '与') {
            break;
        }
        taken += 1;
        if taken > 8 {
            break;
        }
        start = i;
    }
    let disp: String = seg[start..hit + acc.len()].trim().to_string();
    // 第二个值只给「配件另按「X N 根」」这句用：别把台数再拼一遍（「24个光纤跳线 N 根」）。
    let bare = if disp.contains(&format!("光纤{acc}")) {
        format!("光纤{acc}")
    } else {
        acc.to_string()
    };
    Some((disp, bare))
}

/// round 619（T28 r23 P3）：`2架光纤配线架` / `20根光纤跳线` —— 数量写在配件词前面时，
/// 把「数字 + 台数量词」拆出来当台数，名字还原成「光纤配线架」「光纤跳线」。
fn peel_leading_qty(name: &str) -> (String, Option<u64>) {
    let cs: Vec<char> = name.chars().collect();
    let mut k = 0usize;
    while k < cs.len() && cs[k].is_ascii_digit() {
        k += 1;
    }
    if k == 0 {
        return (name.to_string(), None);
    }
    let mut u = k;
    while u < cs.len() && cs[u] == ' ' {
        u += 1;
    }
    if u < cs.len() && "架根条个套台块片对".contains(cs[u]) {
        let ds: String = cs[..k].iter().collect();
        if let Ok(v) = ds.parse::<u64>() {
            if v > 0 && v < 20000 {
                let rest: String = cs[u + 1..].iter().collect();
                return (rest.trim().to_string(), Some(v));
            }
        }
    }
    (name.to_string(), None)
}

/// round 620（T28 r24 P3）：`2架 光纤配线架` / `2 架光纤配线架` —— 数量写在配件名前面、
/// 数字与量词之间或量词与配件名之间带空格时，从名字前头往回剥「数字 + 空格* + 台数量词 + 空格*」当台数。
fn peel_prefix_qty_before(seg: &str, name_start: usize) -> Option<(usize, u64)> {
    let cs: Vec<char> = seg[..name_start].chars().collect();
    let mut e = cs.len();
    while e > 0 && cs[e - 1] == ' ' {
        e -= 1;
    }
    if e == 0 || !"架根条个套台块片对".contains(cs[e - 1]) {
        return None;
    }
    let u = e - 1;
    let mut d = u;
    while d > 0 && cs[d - 1] == ' ' {
        d -= 1;
    }
    let end_digits = d;
    while d > 0 && cs[d - 1].is_ascii_digit() {
        d -= 1;
    }
    if d == end_digits {
        return None;
    }
    if d > 0 && cs[d - 1].is_ascii_alphanumeric() {
        return None;
    }
    let num: String = cs[d..end_digits].iter().collect();
    let v: u64 = num.parse().ok()?;
    if v == 0 || v >= 20000 {
        return None;
    }
    let byte_start: usize = cs[..d].iter().map(|c| c.len_utf8()).sum();
    Some((byte_start, v))
}

/// round 620（T28 r24 P3）：`2 架光纤配线架` —— 数字与量词之间有空格时，反扫窗口在空格处断，
/// 量词「架」被卷进配件名；名字以台数量词开头、且前面紧跟数字时，把量词从名字里摘掉、数字当台数。
fn peel_space_split_qty(seg: &str, name_start: usize, name: &str) -> Option<(usize, String, u64)> {
    let first = name.chars().next()?;
    if !"架根条个套台块片对".contains(first) {
        return None;
    }
    let cs: Vec<char> = seg[..name_start].chars().collect();
    let mut e = cs.len();
    while e > 0 && cs[e - 1] == ' ' {
        e -= 1;
    }
    let end_digits = e;
    let mut d = e;
    while d > 0 && cs[d - 1].is_ascii_digit() {
        d -= 1;
    }
    if d == end_digits {
        return None;
    }
    if d > 0 && cs[d - 1].is_ascii_alphanumeric() {
        return None;
    }
    let num: String = cs[d..end_digits].iter().collect();
    let v: u64 = num.parse().ok()?;
    if v == 0 || v >= 20000 {
        return None;
    }
    let byte_start: usize = cs[..d].iter().map(|c| c.len_utf8()).sum();
    let rest = name[first.len_utf8()..].trim().to_string();
    if rest.is_empty() {
        return None;
    }
    Some((byte_start, rest, v))
}

/// round 617（T28 R21-1 / R21-3）：设备与配件同段时，把配件那半截连名字带台数切出来。
/// 返回 (配件名, 台数, 剩下的设备那半截)。
/// 台数只认**紧挨量词前**那串数字（`24口RJ45配线架10架` 的 10）——
/// 616 把整片里的数字拼起来，RJ45 的 45 与 10 拼成了 4510。
fn split_accessory_clause(seg: &str) -> Option<(String, u64, String)> {
    let (disp, _) = fiber_accessory_word(seg)?;
    let pos = seg.find(&disp)?;
    let end_of_name = pos + disp.len();
    // 配件名可能连前面的设备词/连接词一起卷进来（`24口交换机和光纤配线架`）：
    // 从最后一个分隔符之后才算配件名。
    let mut name_start = pos;
    for (i, c) in disp.char_indices() {
        if matches!(c, '，' | ',' | '；' | ';' | '、' | ' ' | '和' | '及' | '与') {
            name_start = pos + i + c.len_utf8();
        }
    }
    // round 619（T28 r23 P3）：`2架光纤配线架` 的 2 架写在前面，剥出来当台数、名字还原成「光纤配线架」。
    let (mut name, lead_qty) = peel_leading_qty(seg[name_start..end_of_name].trim());
    let mut qty: u64 = lead_qty.unwrap_or(1);
    if lead_qty.is_none() {
        // round 620（T28 r24 P3）：`2架 光纤配线架` / `2 架光纤配线架`——台数在名字前头、带空格。
        if let Some((ns, q)) = peel_prefix_qty_before(seg, name_start) {
            name_start = ns;
            qty = q;
        } else if let Some((ns, nm, q)) = peel_space_split_qty(seg, name_start, &name) {
            name_start = ns;
            name = nm;
            qty = q;
        }
    }
    let tail: Vec<char> = seg[end_of_name..].chars().collect();
    let mut take = 0usize;
    let mut k = 0usize;
    while k < tail.len() {
        let c = tail[k];
        if matches!(c, '，' | ',' | '；' | ';' | '。') {
            break;
        }
        if c.is_ascii_digit() {
            let mut e = k;
            while e < tail.len() && tail[e].is_ascii_digit() {
                e += 1;
            }
            let num: String = tail[k..e].iter().collect();
            let mut u = e;
            while u < tail.len() && tail[u] == ' ' {
                u += 1;
            }
            if u < tail.len() && "架根条个套台块片对".contains(tail[u]) {
                if let Ok(v) = num.parse::<u64>() {
                    if v > 0 && v < 20000 {
                        qty = v;
                    }
                }
                take = u + 1;
                break;
            }
            k = e;
            continue;
        }
        k += 1;
    }
    let mut end_byte = end_of_name
        + tail
            .iter()
            .take(take)
            .map(|c| c.len_utf8())
            .sum::<usize>();
    // round 633（T28 r39 观察项）：`4个光纤插座口` 的「口/接口/端口」是配件名的一部分，
    // 切配件时一并吃掉，别在层名里留下孤零零一个「口」（`AP 2台，口`）。
    if name.ends_with("插座") {
        if let Some(suf) = ["接口", "端口", "口"]
            .iter()
            .find(|s| seg[end_byte..].starts_with(**s))
        {
            end_byte += suf.len();
        }
        // round 636（T28 r40 观察项）：`4个光纤插座口模块` 的「模块」也是配件名尾巴，
        // 不一起吃会在层名里留「AP 2台，模块」；配件本身仍按光纤插座 × N 进另需采购。
        if seg[end_byte..].starts_with("模块") {
            end_byte += "模块".len();
        }
    }
    let left_head = seg[..name_start].trim_end_matches(['，', ',', '、', '；', ';', ' ', '和', '及', '与']);
    let left_tail = seg[end_byte..].trim_start_matches(['，', ',', '、', '；', ';', ' ', '和', '及', '与']);
    let left = if left_head.is_empty() || left_tail.is_empty() {
        format!("{left_head}{left_tail}")
    } else {
        format!("{left_head}，{left_tail}")
    };
    Some((name, qty, left))
}

pub fn ports_in_for_test(seg: &str) -> Vec<(u32, bool)> {
    ports_in(seg)
        .into_iter()
        .map(|(n, m)| (n, matches!(m, Media::Fiber)))
        .collect()
}

/// 属性否定（第六轮复核 §19.3-D）：`不需要光口 / 非光口 / 无光口 / 不带光口`（及电口同型）
/// 是对端口的否定，不是端口需求；在抽端口前抹掉这些短语，免得 `24口 不需要光口的…`
/// 把后面「光口」当成 24 口的介质、反向落成 `fiber_ports>=24`。
fn mask_negated_port_words(seg: &str) -> String {
    // 否定词 + 可选数量词/速率词 + 光口/电口；例：`不需要24个光口`、`不需要 24 个光口`、
    // `不需要万兆光口`、`不需要千兆光口`、`非光口`、`无光口`、`不带光口`。
    const NEGS: [&str; 10] = [
        "不需要", "不要", "不用", "不带", "不要求", "无需", "没有", "不含", "非", "无",
    ];
    let cs: Vec<char> = seg.chars().collect();
    let mut out = cs.clone();
    let mut i = 0usize;
    'outer: while i < cs.len() {
        for neg in NEGS {
            let nlen = neg.chars().count();
            if i + nlen <= cs.len() {
                let piece: String = cs[i..i + nlen].iter().collect();
                if piece == neg {
                    let mut j = i + nlen;
                    // 允许夹在否定词与端口词之间的量词 / 速率词 / 空格，以及常见动词短语
                    // （`不需要额外采购光口` / `无需另配光口` / `不含单独购买光口`）。
                    const VERB_PHRASES: [&str; 13] = [
                        "额外采购", "另外采购", "单独采购", "额外购买", "单独购买", "另配", "另购",
                        "额外配置", "单独配置", "额外", "配置", "采购", "购买",
                    ];
                    loop {
                        let before = j;
                        while j < cs.len()
                            && (cs[j].is_ascii_digit()
                                || cs[j].is_ascii_whitespace()
                                || matches!(
                                    cs[j],
                                    '个' | '多' | '万' | '千' | '兆' | '百' | '十' | '几' | '数' | '余' | '两'
                                        | '一' | '二' | '三' | '四' | '五' | '六' | '七' | '八' | '九'
                                ))
                        {
                            j += 1;
                        }
                        let mut advanced = j != before;
                        for vp in VERB_PHRASES {
                            let vl = vp.chars().count();
                            if j + vl <= cs.len() {
                                let piece: String = cs[j..j + vl].iter().collect();
                                if piece == vp {
                                    j += vl;
                                    advanced = true;
                                    break;
                                }
                            }
                        }
                        if !advanced {
                            break;
                        }
                    }
                    let tail: String = cs[j..].iter().take(2).collect();
                    if tail == "光口" || tail == "电口" {
                        let end = j + 2;
                        for slot in &mut out[i..end] {
                            *slot = ' ';
                        }
                        i = end;
                        continue 'outer;
                    }
                }
            }
        }
        i += 1;
    }
    out.into_iter().collect()
}

fn ports_in(seg: &str) -> Vec<(u32, Media)> {
    let masked = mask_negated_port_words(seg);
    let seg = masked.as_str();
    // round 577：`24口和48口各若干` 这类**并列的裸口数**不能相加（相加变成每台 72 口）。
    // 只有两边都是「数字直接 + 口」才算并列；`24个电口和4个光口` 介质不同，照常拆两槽。
    if bare_alt_ports(seg) {
        return Vec::new();
    }
    // D-584：`24 个 10G 电口` 里的 10G 是速率、介质是电口，端口要落铜口，
    // 不能因为带 `10G` 就判成万兆光口（实测同时给铜口 24 + 万兆光口 24）。
    // round 392：≥50G 的「N 个 400GE 口」在端口合计里**整段跳过**——它不是千兆光口，
    // 也不是电口。改写成「高速」抹掉「口」字，下面按非端口跳过；
    // 库内没有这些速率的槽位，缺口由 `high_speed_fiber_count` 单独出声。
    let seg = mask_copper_rate(&mask_ultra_rate_as_skip(&mask_unknown_huge_rate(seg)));
    let chars: Vec<char> = seg.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        // 速率串整体跳过：「1G/10G」「10/100/1000」拆成数字会凭空多出 1、10、100、1000 个端口。
        {
            let mut j = i;
            let mut saw_rate = false;
            loop {
                let s0 = j;
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j == s0 {
                    break;
                }
                if j < chars.len() && matches!(chars[j], 'G' | 'M' | 'K') {
                    j += 1;
                }
                if j < chars.len() && chars[j] == '/' {
                    j += 1;
                    saw_rate = true;
                    continue;
                }
                break;
            }
            if saw_rate {
                i = j;
                continue;
            }
        }
        // 斜杠也要吞进来：「10/100/1000BASE-T」是速率列表，拆开会得到 10、100、1000 三个假端口。
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == '/') {
            i += 1;
        }
        let raw_num: String = chars[start..i].iter().collect();
        // D-531：带小数点的数字是**速率/容量**，不是端口数——
        // 「4个2.5GE光口」里的 2.5 被读成 25 个光口，整层需求变 29 个光口。
        // 「10/100/1000BASE-T」是速率列表，斜杠只出现在这里，端口数不会写斜杠。
        if raw_num.contains('.') || raw_num.contains('/') {
            continue;
        }
        // 数字与字母直连（「4个10GE光口」里的 10）是速率前缀，不是端口数——
        // 端口数后面跟的是「个」或直接介质词。
        if i < chars.len() && chars[i].is_ascii_alphabetic() {
            continue;
        }
        // round 367：`25G SFP28光口 4个` 里的 28 是光模块代次，不是 28 个口。
        // 判据同 `bare_fiber_count`：数字紧贴 SFP/QSFP 时属型号。
        {
            let prev: String = chars[start.saturating_sub(4)..start]
                .iter()
                .collect::<String>()
                .to_uppercase();
            if prev.ends_with("SFP") || prev.ends_with("QSFP") {
                i += 1;
                continue;
            }
        }
        let num: String = chars[start..i].iter().filter(|c| c.is_ascii_digit()).collect();
        // 数字后面允许跟 " 个" 或直接 "口"
        let mut k = i;
        while k < chars.len() && (chars[k] == ' ' || chars[k] == '≥' || chars[k] == '>') {
            k += 1;
        }
        // 「4光口 / 2电口」这种数字直接跟介质的写法（真实需求里最常见）。
        // round 366（P3-365-1）：`4个万兆` 里的「个」只是个量词，介质词在它后面——
        // 不跳过去时这一段会被回退到前一个「电口」字段，4 个万兆口被记成 4 个电口。
        let k_media = if chars.get(k) == Some(&'个') { k + 1 } else { k };
        // round 547（T28 P2-543-1）：`4个Combo口` 原来落到默认铜口——`24口 + 4 个 Combo` 读成 28 口，
        // 正好是 536 判掉的「把复用口并进电口」B 方案，还和 543 自己那句「没并进电口数」自相矛盾。
        // 复用口与电口/光口二选一，不并进任何一边：这里整段跳过，只由 `combo_count()` 记提示。
        {
            // round 601（T28 R7-2）：`2.5G光电复用口` 也属复用口，同一批物理口不能两边都记。
            // 原来只认 `Combo` / `复用` 开头，`2.5G光电复用口` 落到默认铜口 → 组合句读成 32 口
            // （8 复用 + 24 电），与单句的 `fiber 4` 是两套账。这里一并跳过，只由光口侧记一份。
            let combo_head: String = chars[k_media..(k_media + 12).min(chars.len())]
                .iter()
                .collect::<String>()
                .to_lowercase();
            if combo_head.starts_with("combo")
                || combo_head.starts_with("复用")
                || combo_head.contains("光电复用")
                || combo_head.contains("复用口")
            {
                continue;
            }
        }
        // round 607（T28 r12 挂账 2）：`24个光纤跳线 / 8个光纤配线架 / 8个光纤收发器`
        // 说的是耗材/配件，不是「机器要有这么多光口」。这里整段跳过，不落任何端口账；
        // 出声由 `to_demand` 末尾统一递一条 parse_notes（不静默）。
        {
            let head20: String = chars[k_media..(k_media + 20).min(chars.len())]
                .iter()
                .collect::<String>();
            if head20.starts_with("光纤") && !fiber_word_is_port(&head20) {
                continue;
            }
        }
        // round 607 / 610：配件口径的数字整段跳过（文本层已抹一遍，这里兜住拼接路径）。
        {
            let head20: String = chars[k_media..(k_media + 20).min(chars.len())]
                .iter()
                .collect::<String>();
            if fiber_accessory_head(&head20) {
                continue;
            }
        }
        let suffix3: String = chars[k_media..(k_media + 3).min(chars.len())].iter().collect();
        // round 543：清单/技术规格里写的是「4个千兆光接口」「16个千兆电接口」——
        // 只认「光口/电口」时这两种写法一个字都抓不到（案例1 的 4 个千兆光就这么消失的）。
        // round 621（T28 r25 P3）：`2个光纤口 / 2个光纤接口 / 2个光纤跳线接口`——只认「光口/光接」，
        // 多了个「纤」字就整条落空；「光纤…」是端口口径（配件词已在上面按 fiber_word_is_port 挡过）。
        let direct_media = if suffix3.starts_with("光口")
            || suffix3.starts_with("万兆")
            || suffix3.starts_with("光纤")
        {
            Some(Media::Fiber)
        } else if suffix3.starts_with("电口") {
            Some(Media::Copper)
        } else if suffix3.starts_with("光接") {
            Some(Media::Fiber)
        } else if suffix3.starts_with("电接") {
            Some(Media::Copper)
        } else {
            None
        };
        let unit = chars.get(k).copied();
        // D-495：介质词也可能写在数字**前面**——「千兆SFP光口≥24 电口≥4」。
        // 这不是少见写法，是招标文件的标准写法：几十个字段用空格排开，每个都是「口径≥数字」。
        // 只看数字后面时，24 后面的「电口≥4」会被当成 24 的介质，于是
        // 「24 个千兆光口 + 4 个电口」被读成「24 个电口」——核心交换机就此选错档。
        let pre_raw: String = chars[start.saturating_sub(8)..start].iter().collect();
        // 只有「口径≥数字」这种带比较符的才算是**同一字段**（「电口≥8」）；
        // 纯空格隔开的「…电口 4个SFP光口」里的「电口」属于上一个字段，认了就把 4 算成电口。
        let same_field = pre_raw.trim_end().ends_with(['≥', '>', '=', ':']);
        let pre_trim = pre_raw.trim_end_matches(['≥', '>', '=', ':', ' ', '\u{3000}', '个']);
        let pre_media = if !same_field {
            None
        } else if pre_trim.ends_with("电口") {
            Some(Media::Copper)
        } else if pre_trim.ends_with("光口")
            || pre_trim.ends_with("SFP")
            || pre_trim.ends_with("SFP+")
        {
            Some(Media::Fiber)
        } else {
            None
        };
        // D-531：「24个GE电口」「4个2.5GE光口」——数字和介质词之间夹着速率前缀，
        // 旧逻辑只认「个」后面紧跟 1/2/4/8/S/万/千/电/光，遇到 G 直接判「不是端口」，
        // 于是 24 被丢掉；紧接着的 4 又因为窗口截断回退到前一子句的「电口」被算成电口，
        // 整层需求变成「4 个电口」——案例11 那 20 层接入机全是这么错的。
        let speed_media = {
            let tail: String = chars[k..(k + 32).min(chars.len())].iter().collect();
            let t = tail.trim_start_matches(['个', ' ']);
            let mut idx = 0usize;
            for ch in t.chars() {
                if ch.is_ascii_alphanumeric() || ch == '.' || ch == '/' {
                    idx += ch.len_utf8();
                } else {
                    break;
                }
            }
            // 速率前缀后面可能还跟着别的词（「1G/10G BASE-X SFP+端口」），
            // 只要这一小段里出现介质词就算本数字的介质，别再回退到前一子句。
            let rest_raw = t[idx..].trim_start();
            // round 600（T28 R6-1）：速率和介质之间会夹「多模 / 单模」——
            // `8个2.5G多模光模块` 原来 rest 以「多模」开头，`starts_media` 一律不中，
            // 8 个光模块被记成 8 个电口，选型直接跑偏一个介质。这里先剥掉这层修饰再判。
            let rest = rest_raw
                .strip_prefix("多模")
                .or_else(|| rest_raw.strip_prefix("单模"))
                .unwrap_or(rest_raw);
            let head: String = rest.chars().take(20).collect();
            // 两种可信情形：
            //  ① 速率前缀后**紧跟**介质词 → 归本数字（「24个GE电口」「4个2.5GE光口」）；
            //  ② 前缀与介质词间还夹着接口标准（「4个1G/10G BASE-X SFP+端口」）→ 只要这段没再出现数字
            //    （出现数字即已跨到下一字段，如「电口+上行4个2.5GE光口」），也归本数字。
            // round 353：裸「口」也算介质载体（「24个GE口+4个电口」的 `GE` 后面就是「口」）。
            // 只认「口」本身，不认「端口」以外的长词；介质仍由后面 judge 判，认不出就是 Ambiguous。
            let rest_up = rest.to_uppercase();
            let starts_media = rest.starts_with("电口")
                || rest.starts_with("光口")
                || rest.starts_with("端口")
                || rest.starts_with("光模块")
                // round 604（T28 r9 顺带）：`8个2.5G多模光纤` 剥完「多模」后是「光纤」，
                // 原来既不认介质也不认「这是个口」，同一批 8 口被记成 copper 8 + fiber 8 两套账，
                // 纯光机型和纯电机型各被一条硬约束淘汰。
                || fiber_word_is_port(rest)
                || rest_up.starts_with("SFP")
                || rest.starts_with('口');
            // 只检查首个介质词**之前**有没有数字：台数写在后面（「…端口 1台」）不影响归属。
            let first_media = ["电口", "光口", "端口"]
                .iter()
                .filter_map(|w| head.find(w).map(|p| (p, *w)))
                .min_by_key(|(p, _)| *p);
            let near_media = match first_media {
                Some((p, _)) => !head[..p].chars().any(|c| c.is_ascii_digit()),
                None => false,
            };
            // 速率前缀里带 10G（`1G/10G SFP+`、`10GE 光口`）：这是万兆口，
            // 交给万兆口径计一次就够；这里再算一遍千兆，等于同一个口要两遍（案例 1 因此把
            // 24 电 + 4 万兆的层逼到「4 千兆 + 4 万兆」，配成 3.7 万的机型）。
            let prefix: String = t[..idx].to_uppercase();
            // D-584（round 359 补写法）：速率前缀后面跟的是**电口介质**时，速率不改变介质——
            // `24 个 10GBASE-T电口` 是 24 个万兆**电**口，按普通电口记；
            // 接口后缀（`-T` / `-TX` / `-SR`）要先剥掉再判。
            let after_suffix = rest.trim_start_matches(|c: char| c == '-' || c.is_ascii_uppercase());
            let copper_media = rest.starts_with("电口") || after_suffix.starts_with("电口");
            // D-539：25G/40G/100G 单独一档，既不进千兆光也不进万兆光
            if copper_media {
                Some(Media::Copper)
            } else if ["25G", "40G", "100G"].iter().any(|k| prefix.contains(k)) {
                Some(Media::HighSpeed)
            } else if prefix.contains("10G") {
                Some(Media::TenG)
            } else if idx > 0 && (starts_media || near_media) {
                // 按**最近的那个介质词**判，不能整段找「光口」——
                // 「…BASE-T电口 4个SFP+光口」里 24 的介质是「电口」，扫全段会把光口算到它头上。
                // round 357（review 356 P2-2）：「2.5G SFP」「2.5G 光模块」是光口，
                // 原来只认「光口」二字，SFP 写法落到电口，24 个 2.5G 上联被配成铜口机。
                let fiber = if starts_media {
                    rest.starts_with("光口")
                        || rest.starts_with("光模块")
                        || fiber_word_is_port(rest)
                        || rest_up.starts_with("SFP")
                } else {
                    match first_media {
                        Some((_, "光口")) => true,
                        Some((_, "端口")) => {
                            head.to_uppercase().contains("SFP") || starts_media
                        }
                        _ => false,
                    }
                };
                Some(if fiber { Media::Fiber } else { Media::Copper })
            } else {
                None
            }
        };
        // round 353：「千兆口 4 个」「普通口 20 个」——数字写在「口」**后面**，
        // 旧逻辑只看数字后面跟着什么，这类整句读不出端口。判据：单位是「个」且数字前一位是「口」。
        let num_after_kou = unit == Some('个') && start > 0 && chars[start - 1] == '口';
        // round 357（review 356 P2-1/P2-2）：「10G SFP+ 24个」「2.5G SFP 24个」这类
        // **介质词在前、数量在后**的写法，`num_after_kou` 只认「口 N 个」，SFP/光模块
        // 一律读不出来：万兆整层被当「没写端口」丢掉，2.5G 落到铜口槽。
        let post_media: Option<Media> = if matches!(unit, Some('个') | Some('口')) {
            let mut k = start;
            while k > 0 && matches!(chars[k - 1], ' ' | '个' | '+' | '口') {
                k -= 1;
            }
            let pre: String = chars[k.saturating_sub(20)..k].iter().collect();
            let up = pre.to_uppercase();
            let media_word = up.ends_with("SFP") || pre.ends_with("光模块") || pre.ends_with("光口");
            if media_word {
                if up.contains("10G") {
                    Some(Media::TenG)
                } else {
                    // 千兆 / 2.5G / GE / 无速率词的 SFP 都按千兆光口算（2.5G 按 D-580 拍板「千兆顶」）
                    Some(Media::Fiber)
                }
            } else {
                None
            }
        } else {
            // 「… SFP 2 台」里的 2 是台数，不是口数：只在单位是「个 / 口」时才算介质后置
            None
        };
        let is_port = speed_media.is_some()
            || direct_media.is_some()
            || pre_media.is_some()
            || post_media.is_some()
            || num_after_kou
            || unit == Some('口')
            || (unit == Some('个')
                && (matches!(
                    chars.get(k + 1),
                    Some('1') | Some('2') | Some('4') | Some('8') | Some('S') | Some('s') | Some('万')
                        | Some('千') | Some('百') | Some('十')
                ) || matches!(chars.get(k + 1), Some('电') | Some('光'))));
        if !is_port {
            // "≤50ms"、"1000Mbps" 之类不是端口
            continue;
        }
        let Some(n) = num.parse::<u32>().ok().filter(|n| *n > 0) else { continue };
        // 介质词的归属：单位是「口」时，介质只能写在数字之前（"48口" 后面的 "+4光口" 是另一项）；
        // 单位是「个」时，介质通常跟在后面（"4个SFP光口"），找不到再看前面。
        // D-489：「4个1G/10G BASE-X SFP+端口」这种写法，SFP 距离数字有 12 个字符，
        // 8 字符窗口看不到，于是回退看前面、"支持24个10/100/1000BASE-T电口,支持" 里的「电口」
        // 把 4 判成了电口（24+4=28）。这里：after 放大到 16 字符；
        // before 先按分隔符截断，只留紧邻本数字的那一小段，避免前一子句串味。
        let before_raw: String = chars[start.saturating_sub(10)..start].iter().collect();
        let before: String = match before_raw
            .char_indices()
            .rev()
            .find(|(_, c)| matches!(c, ',' | '，' | '、' | ';' | '；'))
        {
            Some((p, c)) => before_raw[p + c.len_utf8()..].to_string(),
            None => before_raw,
        };
        // 窗口必须先按「口」截断，否则会串到下一项去：
        // 「8个千兆POE端口 2个1G SFP光口」里 8 的 16 字符窗口能看到下一项的 SFP，
        // 于是 8 个电口被算成 8 个光口，需求变成「10 个光口」——案例 8 的 8 口 POE 层
        // 就是这么被整层淘汰的（用户指出库里 3100-8GT2SFP-P V2 明明够用）。
        let after_raw: String = chars[(k + 1).min(chars.len())..(k + 17).min(chars.len())]
            .iter()
            .collect();
        // 截断点取「第一个口」和「第一个数字」中更靠前的那个：
        // 「48口+4光口」若只按「口」截，会把下一项的「4光」当成 48 的介质，
        // 于是 48 个电口变成 48 个光口（bom 清单用例实测 52 个光口）。
        let after: String = {
            let cut = after_raw
                .char_indices()
                .find(|(_, c)| *c == '口' || c.is_ascii_digit())
                .map(|(p, c)| p + c.len_utf8())
                .unwrap_or(after_raw.len());
            after_raw[..cut].to_string()
        };
        let judge = |w: &str| -> Option<Media> {
            let up = w.to_uppercase();
            if up.contains("SFP") || w.contains('光') {
                Some(Media::Fiber)
            } else if w.contains('电')
                || w.contains("千兆")
                || w.contains("百兆")
                || w.contains("十兆")
                || up.contains("BASE-T")
                || up.contains("RJ45")
                || up.contains("POE")
            {
                // 「8个千兆POE端口」：PoE 只做在电口上，是铜口不是光口
                Some(Media::Copper)
            } else {
                None
            }
        };
        // round 561（T28 P2-556-1）：`8个电口24个光口` 的 24 被算成电口，光口归零。
        // 24 前面紧挨着「口」，于是进了「介质写在口的另一边」这条分支，往前看抓到「电口」→ 铜口，
        // 而它自己后面明明写着「个光口」。规矩：数字后面**自己有介质词**时，不往前借。
        // 加空格或逗号的写法一直是对的——错的只是这种连写，而连写在清单里更常见。
        let media = if num_after_kou
            && speed_media.is_none()
            && pre_media.is_none()
            && direct_media.is_none()
        {
            // 「千兆口 4 个」：介质/速率写在数字前面那个「口」之前，往前多看几个字。
            // 只写了速率（千兆 / 百兆 / GE）没写「电口」的，按铜口算——光口会写「光」。
            let pre2: String = chars[start.saturating_sub(6)..start].iter().collect();
            let up2 = pre2.to_uppercase();
            // round 357（review 356 P2-1）：「10GE 光口 24 个」这类数量后置写法，
            // 介质是「光口」但速率是万兆，原来只判成 Fiber，于是 24 个万兆口又被算一遍千兆（双算）。
            if up2.contains("10G") {
                Media::TenG
            } else {
                let speed_copper = pre2.contains("千兆")
                    || pre2.contains("百兆")
                    || pre2.contains("十兆")
                    || up2.contains("GE");
                judge(&pre2)
                    .or(if speed_copper { Some(Media::Copper) } else { None })
                    .unwrap_or(Media::Ambiguous)
            }
        } else if let Some(m) = speed_media {
            // 「个GE电口 / 个2.5GE光口」：介质词与数字之间只有速率前缀，归属最确定
            m
        } else if let Some(m) = pre_media {
            m // 紧邻数字的介质词最可信（「光口≥24」），优先于后面可能属于下一字段的词
        } else if let Some(m) = post_media {
            m // 「10G SFP+ 24个」「2.5G SFP 24个」：介质与速率都在数量前面
        } else if let Some(m) = direct_media {
            m
        } else if unit == Some('个') || unit == Some('口') {
            // D-521：「48口全光」的介质写在数字后面（「口」之后），只看前面会当铜口。
            // 「24口网络交换机」后面没有介质词，仍回落到 Ambiguous，不影响原判。
            judge(&after).or_else(|| judge(&before)).unwrap_or(Media::Ambiguous)
        } else {
            judge(&before).unwrap_or(Media::Ambiguous)
        };
        out.push((n, media));
    }
    out
}

/// 解析出的需求画像。字段全为 `Option` 是刻意的：没提到就是没提到。
#[derive(Clone, Debug, Default)]
pub struct Nlq {
    pub scene: Option<String>,
    pub rooms: Option<u32>,
    pub aps: Option<u32>,
    /// D-858：AP 台数由「房间数 × 每间 1 台」推出来时，按面板 AP 处理（不按吸顶 AP 的 D-349 估算）。
    pub ap_is_panel: bool,
    pub ports: Option<u32>,
    /// D-577：全段电口里「明确写了千兆」的那部分口数（`gige_copper_count` 的结果）。
    /// 与 `ports` 相等时，需求侧改落 `copper_gige_ports`（用户拍板：只认千兆那一列）。
    pub gige_copper: Option<u32>,
    pub people: Option<u32>,
    pub wifi: bool,
    pub poe: bool,
    pub outdoor: bool,
    pub auth: bool,
    pub hits: Vec<Hit>,
    pub unsure: Vec<String>,
    /// D-482：招标单写死的资质线（交换容量 Gbps / 包转发率 Mpps）。
    /// 这两项在"分号分层"和"自由文本"两条解析路径上都要能被抽到，
    /// 否则同一句话加不加分号，结果一个卡一个不卡。
    pub capacity_gbps: Option<f32>,
    pub forward_mpps: Option<f32>,
    /// P3-359-2：原文出现「BASE-T（网线标准）+ 光口/SFP」的自相矛盾写法，交付页要提示
    pub copper_contra: bool,
    /// D-478 的万兆口数，同样两条路径都要有
    pub ten_gig: Option<u32>,
    /// D-483：招标写「24 个千兆 SFP」时的光口下限
    pub fiber_min: Option<u32>,
    /// D-484：这段要的是 GPON/EPON 光单元（ONU/OLT），库里没有这个品类
    pub pon: bool,
    /// D-490：客户明说「非POE / 不走网线供电」。这是**声明**，用来关掉 PoE 校验，
    /// 与「客户没提」完全不同——没提不能当成不用电。
    pub no_poe: bool,
    /// D-485：监控摄像机这类库外物料的台数（写进方案的"另需采购"，不参与选型）
    pub cameras: Option<u32>,
    /// D-484：客户明写「12 台」时的整机台数。原先把 12 台报成 1 台，
    /// 因为只按端口数推台数——「12 台 24 口」被推成 ceil(24/24)=1。
    pub units: Option<u32>,
    /// D-493：需求写明「满配光模块 / 配齐光模块 / 光模块全套」。
    /// 这个词决定光模块是**每个光口都配**（案例 3：16 台 × 4 个万兆口 = 64 个模块），
    /// 还是只按实际链路人工确认（案例 8 只配了 5 个）。两种口径差十几万，不能猜。
    pub modules_full: bool,
    /// D-539：需求里写的 25G / 40G / 100G 光口数。库里只有千兆（`fiber_ports`）
    /// 与万兆（`fiber_10g_ports`）两个光口槽位，25G 及以上**没有槽位**。
    /// 解析层原来按「万兆及以上一律跳过」处理，于是「4 个 25G 光口」整段消失、
    /// 结果页一个字不提——客户以为配了，实际没配。这里只**记账**、不建硬约束：
    /// 建了会把所有候选全淘汰（库里没有能配的机型），整单直接不可交付，比明示缺口更糟。
    pub high_speed: Vec<(String, u32)>,
    /// D-586：需求里写的 25G / 40G **电口**数（库内无该速率电口槽位，按普通电口记账并明示速率不足）。
    pub high_speed_copper: Vec<(String, u32)>,
    /// 需求里写的 `2.5G` 光口数（库内无该速率槽位，当前按千兆顶并明示速率不足）。
    pub two_five_fiber: u32,
}

/// 「3 栋公寓楼，每栋 7 层，每层 6 个房间」这类**楼栋 × 楼层 × 每层房间数**的写法。
///
/// 原实现只抓第一个「6 个房间」当总房间数，3 栋 × 7 层整段丢失（6 间而不是 126 间）——
/// 无线 AP 跟着少配 21 倍。这里只在同一句里同时写明「每层 N 个房间」和楼层/栋数时相乘，
/// 并把算式写进证据；读不出层数就返回 None，保留原来的单值口径，不凭空放大。
fn num_before_index(chars: &[char], unit_idx: usize) -> Option<u32> {
    let mut j = unit_idx;
    while j > 0 && (chars[j - 1] == ' ' || chars[j - 1] == '\t') {
        j -= 1;
    }
    let end = j;
    while j > 0 && chars[j - 1].is_ascii_digit() {
        j -= 1;
    }
    if j < end {
        return chars[j..end].iter().collect::<String>().parse::<u32>().ok();
    }
    let mut k = end;
    while k > 0 && is_cn_num(chars[k - 1]) {
        k -= 1;
    }
    if k < end {
        return cn_value(&chars[k..end].iter().collect::<String>());
    }
    None
}

fn number_before_any(text: &str, units: &[char]) -> Option<u32> {
    let chars: Vec<char> = text.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if units.contains(c) {
            if let Some(v) = num_before_index(&chars, i).filter(|v| *v > 0) {
                return Some(v);
            }
        }
    }
    None
}

fn room_count_before_tail(seg: &str) -> Option<u32> {
    const TAILS: [&str; 4] = ["个房间", "间客房", "间", "套"];
    for tail in TAILS {
        if let Some(byte_pos) = seg.find(tail) {
            let chars: Vec<char> = seg[..byte_pos].chars().collect();
            if let Some(v) = num_before_index(&chars, chars.len()).filter(|v| *v > 0) {
                return Some(v);
            }
        }
    }
    None
}

fn room_space_multiplier(text: &str) -> Option<(u32, String)> {
    let segs: Vec<&str> = text
        .split(['，', ',', '；', ';', '。'])
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .collect();
    let per_floor_seg = segs
        .iter()
        .copied()
        .find(|s| s.contains("每层") && room_count_before_tail(s).is_some())?;
    let per_floor = room_count_before_tail(per_floor_seg)?;
    if per_floor == 0 {
        return None;
    }
    let buildings = number_before_any(text, &['栋', '幢', '座']).unwrap_or(1);
    let (floors_total, formula) = if let Some(fpb) = segs
        .iter()
        .copied()
        .find(|s| s.contains("每栋") || s.contains("每幢") || s.contains("每座"))
        .and_then(|s| number_before_any(s, &['层']))
    {
        let total = fpb.checked_mul(buildings)?;
        (
            total,
            format!("{buildings} 栋 × {fpb} 层 × {per_floor} 间/层"),
        )
    } else if let Some(layer_seg) = segs
        .iter()
        .copied()
        .find(|s| !s.contains("每层") && number_before_any(s, &['层']).is_some())
        .or_else(|| {
            let p = per_floor_seg.find("每层")?;
            let prefix = &per_floor_seg[..p];
            if number_before_any(prefix, &['层']).is_some() {
                Some(prefix)
            } else {
                None
            }
        })
    {
        let layers = number_before_any(layer_seg, &['层'])?;
        // 「3 栋 7 层」通常指每栋 7 层；写了「共 7 层」则按总层数，不再乘栋数。
        let total_floors = if layer_seg.contains('共') {
            layers
        } else {
            layers.checked_mul(buildings)?
        };
        let desc = if layer_seg.contains('共') || buildings == 1 {
            format!("{total_floors} 层 × {per_floor} 间/层")
        } else {
            format!("{buildings} 栋 × {layers} 层 × {per_floor} 间/层")
        };
        (total_floors, desc)
    } else {
        return None;
    };
    let total = per_floor.checked_mul(floors_total)?;
    if total <= per_floor {
        return None;
    }
    Some((total, format!("{formula} = {total} 间")))
}

fn grab_num(text: &str, tails: &[&str]) -> Option<(u32, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            // round 431：「2.5 台」原来把小数点和整数切开，只读到后面的 5，台数变成 5 台。
            // 台数没有半台，向上取整到 3；证据保留原文，别让客户以为我们凭空加了一台。
            let mut stop = i;
            if stop + 1 < chars.len() && chars[stop] == '.' {
                let mut k = stop + 1;
                while k < chars.len() && chars[k].is_ascii_digit() {
                    k += 1;
                }
                if k > stop + 1 {
                    stop = k;
                }
            }
            let num: String = chars[start..stop].iter().collect();
            let rest: String = chars[stop..].iter().take(4).collect();
            for t in tails {
                if rest.starts_with(t) {
                    let ev: String = chars[start..(stop + t.chars().count()).min(chars.len())]
                        .iter()
                        .collect();
                    if let Ok(f) = num.parse::<f64>() {
                        let n = if (f - f.floor()).abs() > f64::EPSILON {
                            f.ceil() as u32
                        } else {
                            f as u32
                        };
                        return Some((n, ev));
                    }
                    return num.parse().ok().map(|n| (n, ev));
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

/// 抓 AP 台数：在 `grab_num` 的基础上排除「一个无线覆盖 / 无线方案 / 无线网络」这类描述性短语，
/// 避免把「做一个无线覆盖方案」的「1 个无线」误认成 1 台 AP（房间数推导面板 AP 的分支因此不触发）。
fn grab_ap_num(text: &str) -> Option<(u32, String)> {
    const EXCLUDE_AFTER_WIRELESS: &[&str] = &[
        "覆盖", "方案", "网络", "需求", "工程", "场景", "信号", "区域", "改造", "项目",
        "部署", "组网", "连接", "环境", "系统",
    ];
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let mut stop = i;
            if stop + 1 < chars.len() && chars[stop] == '.' {
                let mut k = stop + 1;
                while k < chars.len() && chars[k].is_ascii_digit() {
                    k += 1;
                }
                if k > stop + 1 {
                    stop = k;
                }
            }
            let num: String = chars[start..stop].iter().collect();
            let rest: String = chars[stop..].iter().take(6).collect();
            for t in ["台AP", "个AP", "台无线", "个无线", "个接入点"] {
                if rest.starts_with(t) {
                    if t == "个无线" || t == "台无线" {
                        let after: String = chars[stop + t.chars().count()..]
                            .iter()
                            .take(4)
                            .collect();
                        if EXCLUDE_AFTER_WIRELESS.iter().any(|w| after.starts_with(w)) {
                            continue;
                        }
                    }
                    let ev: String = chars[start..(stop + t.chars().count()).min(chars.len())]
                        .iter()
                        .collect();
                    if let Ok(f) = num.parse::<f64>() {
                        let n = if (f - f.floor()).abs() > f64::EPSILON {
                            f.ceil() as u32
                        } else {
                            f as u32
                        };
                        return Some((n, ev));
                    }
                    return num.parse().ok().map(|n| (n, ev));
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn first_word(text: &str, words: &[(&str, &str)]) -> Option<(String, String)> {
    for (w, v) in words {
        if let Some(pos) = text.find(w) {
            let ev: String = text[pos..(pos + w.len()).min(text.len())].to_string();
            return Some((v.to_string(), ev));
        }
    }
    None
}

/// 场景词表。与 `config/ask-flow.json` 的 `q_place` 选项保持同一套取值。
const SCENES: &[(&str, &str)] = &[
    ("写字楼", "office"),
    ("办公室", "office"),
    ("办公区", "office"),
    ("教学楼", "school"),
    ("教室", "school"),
    ("学校", "school"),
    ("校园", "school"),
    ("客房", "hotel"),
    ("酒店", "hotel"),
    ("宾馆", "hotel"),
    ("公寓", "hotel"),
    ("门店", "mall"),
    ("商铺", "mall"),
    ("超市", "mall"),
    ("车间", "factory"),
    ("工厂", "factory"),
    ("仓库", "factory"),
    ("多栋", "campus"),
    ("园区", "campus"),
    ("别墅", "residential"),
    ("住宅", "residential"),
    ("家里", "residential"),
    ("电竞", "other"),
    ("网咖", "other"),
];

/// 中文数字 + 量词 → 阿拉伯数字（「四十八个光口」= 48 个光口、「一台」= 1 台）。
///
/// 只换算**紧跟量词**的中文数字，不动「千兆 / 百兆 / 三层 / 万兆」这类速率与层级词：
/// 它们后面跟的是 兆 / 层，不在量词表里，原样保留。
/// 把「四十八个光口」「一台」这类中文数字换成阿拉伯数字，后面所有解析共享一份口径。
///
/// round 462（review 460 的另一个点）：这里原来**自己算了一遍**中文数字（`DIGITS` 表 + 百），
/// 和 `cn_value` 是两套实现——`cn_value` 认得的一改，这里就跟不上（`一万台` 正是这么漏的）。
/// 现在统一调 `cn_value`：只有一个读数口径，单位词表仍按「后面紧跟量词才换」这条老规则。
///
/// round 464（review 462 P2-462-1）：**阿拉伯数字 + 千/万 要相乘**。
/// `24 口交换机 20 万台` 原来把「万」当成独立的 10000，输出「20 10000台」，`qty_of_with`
/// 从「台」往前只吃到紧贴的 10000 → 读成 10000 台、金额 349 万（应 6980 万），**静默少 19/20**。
/// 判据：中文段只剩单位字（千/万/十/百）且前面紧挨 ASCII 数字（可带小数点）时，按倍数相乘。
/// 「N 个」当**整机量词**时改写成「N 台」（round 486，review 484 P3-484-2）。
///
/// `九个 24 口交换机` 原来把「9」当端口数：24 + 9 = 33 口，台数再从 33/24 反推出 2 台——
/// 客户要 9 台 24 口，拿到 2 台 33 口。「个」在中文里既可以是端口量词（`24 个电口`），
/// 也可以是台数量词（`三个交换机`），唯一的判据是**「个」后面跟的是什么**：
///
/// - 后面是「数 + 口」（`9 个 24 口交换机`）→ 台数（这层的主人是那台交换机，不是 24 口里的 24）；
/// - 后面直接是设备名（`5 个交换机` / `3 个 AP`）→ 台数；
/// - 后面是口族（`口 / 电口 / 千兆电口 / 网口 / 端口 / 信息点`）→ 端口，保留原样；
/// - 后面是速率词再接板卡（`3 个 48 万兆板卡`）→ 板卡数，不动（改台数会把板卡算成整机）。
///
/// 只改「阿拉伯数字 + 个」这一种（`九个` 已在 `cn_to_arabic` 里变成 `9个`）；
/// 区间词（`几个 / 十几个 / 二十来个`）不在这里猜，另走提示线。
/// 中文数字与量词之间的空格（`九 个` / `十 台`）先合上（round 487，review 486 P3-486-2）。
///
/// `cn_to_arabic` 要求数字与量词**紧邻**，`九 个` 于是不转换，后面 `ge_unit_to_tai`
/// 也只看阿拉伯数字，两边都漏 → 9 台读成 1 台、零提示。空格是人手打字的噪声，不是语义。
fn collapse_unit_space(t: &str) -> String {
    let b: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len());
    let mut pending_space = false;
    let mut last_nonspace: Option<char> = None;
    for i in 0..b.len() {
        let c = b[i];
        if c == ' ' {
            pending_space = true;
            continue;
        }
        let unit = matches!(c, '个' | '台' | '口' | '块' | '套' | '条' | '只');
        // 判「空格前是数字」要看**空格之前的那个非空格字符**，不是 b[i-1]（那是空格本身）。
        // 只合**纯中文数字**（`九 个` / `十 台`）：`20 万个电口` 这种「阿拉伯数字 + 中文量级」
        // 合上会把「20 万」的乘法拆掉（round 487 回归：8334 台变 1 台）。
        let tight = pending_space && last_nonspace.is_some_and(is_cn_num) && {
            // 中文数字段之前若是阿拉伯数字，就是混合写法，不合
            let mut q = i;
            while q > 0 && (b[q - 1] == ' ' || is_cn_num(b[q - 1])) {
                q -= 1;
            }
            !(q > 0 && (b[q - 1].is_ascii_digit() || b[q - 1] == '.'))
        };
        if pending_space && !(unit && tight) {
            out.push(' ');
        }
        pending_space = false;
        last_nonspace = Some(c);
        out.push(c);
    }
    if pending_space {
        out.push(' ');
    }
    out
}

/// 交换机段的**规范层名**（round 488，review 487 P3-487-1）。
///
/// 层名不是展示字段：`plan.rs::effective_layer(&label)` 靠「接入 / 汇聚 / 核心」判层位，
/// `onu_layer_block_reason` 又据此决定「要不要拿 ONU 顶接入层」（D-559）。
/// 487 把层名换成客户原句（「需要十个 24 口接入交换机」），层位于是从 `Some(access)` 变 `None`。
/// 判据：**写了设备名 + 台数**（是一句需求）才给规范名；清单式规格行（`24口+4光口 9台`）保留原文——
/// 那些行常常一层一种口数，canonical 化会把不同层并成同一个名字。
fn canonical_switch_label(seg: &str) -> Option<&'static str> {
    const DEV: [&str; 8] = [
        "交换机", "路由器", "网关", "防火墙", "网桥", "OLT", "服务器", "机框",
    ];
    if !DEV.iter().any(|d| seg.contains(d)) || !seg.contains('台') {
        return None;
    }
    // 写了层级词（二层 / 三层 / 接入层 / 汇聚层 / 核心层）的段保留原文——那是最值钱的信息，
    // canonical 成「有线接入」等于把「二层」丢了（round 408 的截断测试就是这条）。
    if ["二层", "三层", "接入层", "汇聚层", "核心层"]
        .iter()
        .any(|k| seg.contains(k))
    {
        return None;
    }
    if seg.contains("核心") {
        Some("核心层")
    } else if seg.contains("汇聚") {
        Some("汇聚层")
    } else {
        Some("有线接入")
    }
}

/// 「量词 `个` 后面跟的是设备名还是口数」这一条判据。
///
/// 只在**紧贴**的上下文里判（`N 个 M 口` / `N 个 交换机`），不做整句语义推断：
/// 「N 个 M 口」（数字 + 口）是台数；「N 个 48 万兆板卡」是板卡数；后面直接是设备名也是台数。
///
/// round 489 从 `ge_unit_to_tai` 抽出来：区间词（`几个 / 十几个`）必须复用同一份判据，
/// 否则两条通道各判各的，同一句话迟早给出两个答案。
fn unit_is_tai(b: &[char], i: usize) -> bool {
    const DEVICES: [&str; 14] = [
        "交换机", "路由器", "网关", "防火墙", "机柜", "网桥", "OLT", "服务器", "面板", "摄像机",
        "光猫", "无线", "AC", "AP",
    ];
    let mut j = i + 1;
    while j < b.len() && b[j] == ' ' {
        j += 1;
    }
    if b.get(j).is_some_and(|c| c.is_ascii_digit()) {
        let mut d = j;
        while d < b.len() && (b[d].is_ascii_digit() || b[d] == '.') {
            d += 1;
        }
        let mut e = d;
        while e < b.len() && b[e] == ' ' {
            e += 1;
        }
        return b.get(e) == Some(&'口');
    }
    let rest: String = b[j..b.len().min(j + 8)].iter().collect();
    const WIRELESS_DESC: &[&str] = &[
        "覆盖", "方案", "网络", "需求", "工程", "场景", "信号", "区域", "改造", "项目",
        "部署", "组网", "连接", "环境", "系统",
    ];
    DEVICES.iter().any(|dw| {
        if !rest.starts_with(dw) {
            return false;
        }
        // 「一个无线覆盖方案 / 一个无线网络」的「个」不是设备台数，别归一成「1台无线」。
        if *dw == "无线" {
            let tail: String = rest.chars().skip(2).take(4).collect();
            if WIRELESS_DESC.iter().any(|w| tail.starts_with(w)) {
                return false;
            }
        }
        true
    })
}

/// 区间 / 模糊量词（`几个` / `十几个` / `二十来个`）→ 按下限折成明确台数，并出声。
///
/// round 489（review 485 P3-485 后半）：485 只把文档里的「几个→2 台」改成「追问 / ≥2 台 + 提示」，
/// 解析层一个字没动——`来几个 24 口交换机` 读出 qty=1、零提示。区间词**不猜上限**
/// （猜错就是几倍价差），只取下限并明写「这是下限」，要准数写「N 台」即可。
/// 只改「量词后面确实是设备」的位置：`48 个口，其中几个千兆` 这种口数语境不动。
/// 区间 / 模糊量词的词表与下限（round 489）。
///
/// 词里**不带量词**（`二十来个` = 词「二十来」+ 个）：带进去会让「十几个 8 口交换机」里那个「个」
/// 被词吃掉、后面再找不到量词而漏判。
/// 拆段（`starts_qty_device`）与改写（`expand_fuzzy_qty`）共用这一份——两处各写一份迟早漂。
const FUZZY_QTY: [(&str, u32); 10] = [
    // round 502（T28 P2-500-1）：`几十来台` 里的 `十来` 会被当成 11 台（比 `几十` 下限 20 还低）。
    // 长词优先放在最前，同时把「词条起点前一位是量级字」纳入下面的守卫。
    ("几十来", 20),
    ("二十来", 20),
    ("三十来", 30),
    ("二十几", 21),
    ("三十几", 31),
    ("十来", 11),
    ("十几", 11),
    ("几十", 20),
    ("百来", 100),
    ("几", 2),
];


/// `个` 后面紧跟「信息点 / 点位」时，这个「个」记的是口数（`几十个信息点`）。
fn is_info_point_tail(b: &[char], j: usize) -> bool {
    let mut k = j + 1;
    while k < b.len() && b[k] == ' ' {
        k += 1;
    }
    let tail: String = b[k..(k + 4).min(b.len())].iter().collect();
    tail.starts_with("信息点") || tail.starts_with("点位")
}

fn expand_fuzzy_qty(t: &str) -> (String, Vec<String>) {
    // 长的先匹配（`二十几个` 不能被 `几` 抢走）；下限取「至少这么多台」里最保守的一个。
    const FUZZY: [(&str, u32); 10] = FUZZY_QTY;
    let b: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len());
    let mut notes: Vec<String> = Vec::new();
    let mut i = 0usize;
    'outer: while i < b.len() {
        // round 491（review 489 P3-489-2）：`三五个 / 四五个 / 五六台 / 七八个` 是两个数字连写的区间说法。
        // 原来交给 `cn_to_arabic` 取值，它只认末位 —— 实测「三五个」读出 5 台、「三四个」读出 4 台，
        // 静默取大数、零提示。这里先按区间吃掉：两个数字都必须是单字数字且升序，
        // 后面紧跟量词且量词后确实是设备，才按下限出声。
        if let Some(mut lo) = cn_single_digit(b[i]) {
            let mut j = i + 1;
            while j < b.len() && b[j] == ' ' {
                j += 1;
            }
            if let Some(mut hi) = b.get(j).and_then(|c| cn_single_digit(*c)) {
                j += 1;
                while j < b.len() && b[j] == ' ' {
                    j += 1;
                }
                if hi < lo {
                    std::mem::swap(&mut lo, &mut hi);
                }
                if matches!(b.get(j), Some('个') | Some('台')) && unit_is_tai(&b, j) {
                    let w: String = b[i..j].iter().collect::<String>().replace(' ', "");
                    out.push_str(&lo.to_string());
                    out.push('台');
                    notes.push(format!(
                        "「{w}」是两头都能读的区间说法（{lo}～{hi} 台）——台数已按下限 {lo} 台算，实际请确认；要准数请直接写「{lo} 台」或「N 台」重出"
                    ));
                    i = j + 1;
                    continue 'outer;
                }
            }
        }
        // round 506（T28 P2-505-2 / P2-502-1）：`一百五十来个` / `一千两百来台` 是三数连写。
        // 505 只加了守卫（不再误读成 50/200），但没补词条 → 整句回落成 1 台（比错读更糟）。
        // 这里按「区间宽度＝最低已述数位」补两条：d百d十来（150～159）、d千d百来（1200～1299）。
        {
            let mut base: Option<u32> = None;
            let mut end = i;
            if let Some(d1) = cn_single_digit(b[i]) {
                let mut k = i + 1;
                while k < b.len() && b[k] == ' ' { k += 1; }
                match b.get(k) {
                    Some('百') => {
                        if let (Some(d2), Some('十')) = (
                            b.get(k + 1).and_then(|c| cn_single_digit(*c)),
                            b.get(k + 2),
                        ) {
                            base = Some(d1 * 100 + d2 * 10);
                            end = k + 2;
                        }
                    }
                    Some('千') => {
                        if let (Some(d2), Some('百')) = (
                            b.get(k + 1).and_then(|c| cn_single_digit(*c)),
                            b.get(k + 2),
                        ) {
                            base = Some(d1 * 1000 + d2 * 100);
                            end = k + 2;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(base) = base {
                let mut k2 = end + 1;
                while k2 < b.len() && b[k2] == ' ' { k2 += 1; }
                if matches!(b.get(k2), Some('来') | Some('多')) {
                    let mut after = k2 + 1;
                    while after < b.len() && b[after] == ' ' { after += 1; }
                    if matches!(b.get(after), Some('个') | Some('台')) && unit_is_tai(&b, after) {
                        // round 507（T28 P3-506-4）：区间宽度＝最低已述数位。
                        // `一百五十来` 最低是十 → 宽 10（159）；`一千两百来` 最低是百 → 宽 100（1299）。
                        let width = if base % 100 == 0 { 100 } else { 10 };
                        let hi = base + width - 1;
                        let w: String = b[i..=k2].iter().collect::<String>().replace(' ', "");
                        out.push_str(&base.to_string());
                        out.push('台');
                        i = after + 1;
                        notes.push(format!(
                            "「{w}」是区间说法（{base}～{hi} 台）——台数已按下限 {base} 台算，实际请确认"
                        ));
                        continue 'outer;
                    }
                }
            }
        }
        // round 500：`五十来台 / 四十多个` 这类「数位 + 十 + 来/多」同样按区间取下限。
        if let Some(d) = cn_single_digit(b[i])
            // round 505（T28 P2-502-1）：`一百五十来` / `一千两百来` 里十位族会把前面的
            // 「一百 / 一千」吞掉，读成 50 / 200（3～6 倍低估）。前一位是量级字就跳过，
            // 让百/千族去处理整段。
            && !(i > 0 && matches!(b[i - 1], '十' | '百' | '千' | '万'))
        {
            let mut k = i + 1;
            while k < b.len() && b[k] == ' ' {
                k += 1;
            }
            if matches!(b.get(k), Some('十')) {
                let mut k2 = k + 1;
                while k2 < b.len() && b[k2] == ' ' {
                    k2 += 1;
                }
                if matches!(b.get(k2), Some('来') | Some('多')) {
                    let mut after = k2 + 1;
                    while after < b.len() && b[after] == ' ' {
                        after += 1;
                    }
                    // round 505（T28 P2-502-2）：`三十多个信息点` / `五十多个` 原来整句读不出，
                    // 十位族也要认「个 + 信息点/点位」这种口数语境。
                    if matches!(b.get(after), Some('个')) && is_info_point_tail(&b, after) {
                        let base = d * 10;
                        let w: String = b[i..=k2].iter().collect::<String>().replace(' ', "");
                        out.push_str(&base.to_string());
                        out.push('个');
                        i = after + 1;
                        notes.push(format!(
                            "「{w}」是区间说法、没说准数——信息点/口数已按「≥ {base}」起算，实际数量请确认"
                        ));
                        continue 'outer;
                    }
                    if matches!(b.get(after), Some('个') | Some('台')) && unit_is_tai(&b, after) {
                        let base = d * 10;
                        let w: String = b[i..=k2].iter().collect::<String>().replace(' ', "");
                        out.push_str(&base.to_string());
                        out.push('台');
                        i = after + 1;
                        notes.push(format!(
                            "「{w}」是区间说法（{base}～{} 台）——台数已按下限 {base} 台算，实际请确认；要准数请直接写「{base} 台」或「N 台」重出",
                            base + 9
                        ));
                        continue 'outer;
                    }
                }
            }
        }
        // round 498 / 500（T28 P2-497-1、P2-498-1、P2-498-2、P3-498-3）：`X百来/多`、`X千来/多`、`几百`
        // 这一族不能靠枚举字面（497 只盖住「一百/几百」）。这里按「数位 + 百|千 + 来|多」取
        // 下限并出声。**只有「量词是 个/台 且后面确实是设备」才改写**；否则整段原样不动，
        // 交回既有守卫按原样拒答——半改写（只换数字不换量词）会拼出 `100 8 口交换机` 这种
        // 非法串，下游把 100 和 8 胡乱折成 5 台 24 口（T28 P2-498-2 实测）。
        {
            let digit: Option<u32> = if i > 0 && matches!(b[i - 1], '十' | '百' | '千' | '万') {
                None
            } else if b[i] == '几' {
                Some(1)
            } else {
                cn_single_digit(b[i])
            };
            if let Some(d) = digit {
                let mut k = i + 1;
                while k < b.len() && b[k] == ' ' {
                    k += 1;
                }
                let m = match b.get(k) {
                    Some('百') => 100u32,
                    Some('千') => 1000u32,
                    _ => 0,
                };
                if m > 0 {
                    let mut k2 = k + 1;
                    while k2 < b.len() && b[k2] == ' ' {
                        k2 += 1;
                    }
                    let has_fuzzy_word = matches!(b.get(k2), Some('来') | Some('多'));
                    let bare_ji = b[i] == '几';
                    // `几百` 不带模糊字也算区间；`一百` 不带就不算（那是准数）。
                    if has_fuzzy_word || bare_ji {
                        let base = d * m;
                        // 上限取「下一个整档之前」：两百来 = 200～299，一千来 = 1000～1999，
                        // 几百 = 100～999（T28 P3-498-3：原公式 base*2-1 只在一百时才等 299 前的 199）。
                        let hi = if bare_ji && !has_fuzzy_word {
                            base * 10 - 1
                        } else {
                            base + m - 1
                        };
                        let w_end = if has_fuzzy_word { k2 } else { k };
                        let mut after = if has_fuzzy_word { k2 + 1 } else { k + 1 };
                        while after < b.len() && b[after] == ' ' {
                            after += 1;
                        }
                        let w: String = b[i..=w_end].iter().collect::<String>().replace(' ', "");
                        // 只改「个/台 + 后面确实是设备」这一种；信息点/米/块/口一律原样不动。
                        if matches!(b.get(after), Some('个')) && is_info_point_tail(&b, after) {
                            out.push_str(&base.to_string());
                            out.push('个');
                            i = after + 1;
                            notes.push(format!(
                                "「{w}」是区间说法（≥ {base} 个信息点/口）——数量已按下限 {base} 起算，实际请确认"
                            ));
                            continue 'outer;
                        }
                        if matches!(b.get(after), Some('个') | Some('台')) && unit_is_tai(&b, after) {
                            out.push_str(&base.to_string());
                            out.push('台');
                            i = after + 1;
                            notes.push(format!(
                                "「{w}」是区间说法（{base}～{hi} 台）——台数已按下限 {base} 台算，实际请确认；要准数请直接写「{base} 台」或「N 台」重出"
                            ));
                            continue 'outer;
                        }
                    }
                }
            }
        }
        for (w, lo) in FUZZY {
            let wc: Vec<char> = w.chars().collect();
            if i + wc.len() > b.len() || b[i..i + wc.len()] != wc[..] {
                continue;
            }
            // 前面紧贴数字的不算区间词（`一百二十几个` 由 cn_to_arabic 处理）
            // round 502（T28 P2-500-1）：`几十来台` 的 `十来` 前面是量级字「十」，
            // 旧守卫只挡数字/数位，于是 `十来` 被当独立词条命中 → 11 台（低于 `几十` 的 20）。
            // 量级字（十百千万）紧贴前面，说明这个区间词是更大数的一部分，不算独立区间词。
            if i > 0
                && (b[i - 1].is_ascii_digit()
                    || is_cn_num(b[i - 1])
                    || matches!(b[i - 1], '十' | '百' | '千' | '万'))
            {
                continue;
            }
            let mut j = i + wc.len();
            while j < b.len() && b[j] == ' ' {
                j += 1;
            }
            // round 502（T28 P3-500-4 / P3-500-5）：`几十个信息点` 原来被读成 10 口（`十` 顶上来、
            // `几` 丢掉），`一百多个信息点` 整句 ERR。信息点本质是端口数，同样按区间下限出声。
            if matches!(b.get(j), Some('个')) && is_info_point_tail(&b, j) {
                out.push_str(&lo.to_string());
                out.push('个');
                i = j + 1;
                notes.push(format!(
                    "「{w}」是区间说法、没说准数——信息点/口数已按「≥ {lo}」起算，实际数量请确认；要准数请直接写「{lo} 个」重出"
                ));
                continue 'outer;
            }
            if !matches!(b.get(j), Some('个') | Some('台')) || !unit_is_tai(&b, j) {
                continue;
            }
            out.push_str(&lo.to_string());
            out.push('台');
            notes.push(format!(
                "「{w}」是区间说法、没说准数——台数已按下限 {lo} 台算，实际台数请确认；要准数请直接写「{lo} 台」或「N 台」重出"
            ));
            i = j + 1;
            continue 'outer;
        }
        out.push(b[i]);
        i += 1;
    }
    (out, notes)
}

fn ge_unit_to_tai(t: &str) -> String {
    let b: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len());
    for i in 0..b.len() {
        if b[i] != '个' {
            out.push(b[i]);
            continue;
        }
        // 往前找紧贴的数字（允许中间有空格）
        let mut k = i;
        while k > 0 && b[k - 1] == ' ' {
            k -= 1;
        }
        let num_end = k;
        while k > 0 && b[k - 1].is_ascii_digit() {
            k -= 1;
        }
        if k == num_end {
            out.push('个');
            continue;
        }
        out.push(if unit_is_tai(&b, i) { '台' } else { '个' });
    }
    out
}

fn cn_to_arabic(t: &str) -> String {
    let units = ['个', '台', '款', '口', '条', '只', '块', '套'];
    let b: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len());
    let mut i = 0usize;
    while i < b.len() {
        if !is_cn_num(b[i]) {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && is_cn_num(b[i]) {
            i += 1;
        }
        let seg: String = b[start..i].iter().collect();
        let next_is_unit = i < b.len() && units.contains(&b[i]);
        let Some(v) = cn_value(&seg) else {
            out.push_str(&seg);
            continue;
        };
        if !next_is_unit {
            out.push_str(&seg);
            continue;
        }
        // `万` / `千` / `十万` 这种「只有单位、没有个位」的段：前面紧挨阿拉伯数字就相乘。
        let scale_only = seg.chars().all(|c| matches!(c, '十' | '百' | '千' | '万'));
        if scale_only {
            // `二十 万个口`：中文数字与「万」之间隔空格时会断成两段，跨空格拼回来读。
            let out_chars: Vec<char> = out.chars().collect();
            let mut p = out_chars.len();
            while p > 0 && out_chars[p - 1] == ' ' {
                p -= 1;
            }
            if p > 0 && is_cn_num(out_chars[p - 1]) {
                let mut q = p;
                while q > 0 && is_cn_num(out_chars[q - 1]) {
                    q -= 1;
                }
                let mut merged: String = out_chars[q..p].iter().filter(|c| **c != ' ').collect();
                merged.push_str(&seg);
                if let Some(v) = cn_value(&merged) {
                    let prefix: String = out_chars[..q].iter().collect();
                    out = prefix;
                    out.push_str(&v.to_string());
                    continue;
                }
            }
            let chars: Vec<char> = out.chars().collect();
            let mut d = chars.len();
            while d > 0 && chars[d - 1] == ' ' {
                d -= 1;
            }
            let mut e = d;
            while e > 0 && (chars[e - 1].is_ascii_digit() || chars[e - 1] == '.') {
                e -= 1;
            }
            let tail: String = chars[e..d].iter().collect();
            if !tail.is_empty() && tail != "." {
                if let Ok(f) = tail.parse::<f64>() {
                    let total = (f * v as f64).round();
                    if (1.0..1e9).contains(&total) {
                        let prefix: String = chars[..e].iter().collect();
                        out = prefix;
                        out.push_str(&format!("{}", total as u64));
                        continue;
                    }
                }
            }
        }
        out.push_str(&v.to_string());
    }
    out
}

pub fn digest(text: &str) -> Nlq {
    // round 610（T28 R16-1）：先抹掉「24口光纤配线架」这类配件规格数字，再解析。
    // 抹在这一层，`n.ports` / 硬约束 / 「读到了什么」三处口径才同源——只在 `ports_in` 里跳过，
    // `n.ports` 仍带 24，拒答页会一边说「ports = 24」一边说「已不计入光口数」。
    let text_stripped = strip_fiber_accessory_qty(text);
    // D-251：「8+2 口」按第一个数 8 口算（只用于解析，不改原句/标题）。
    let text_rewritten = rewrite_plus_port_spec(&text_stripped);
    let text: &str = &text_rewritten;
    let mut n = Nlq::default();
    // 「四十八个光口」「一台」这类中文数字先换成阿拉伯数字，后面所有解析共享一份口径
    // D-588（round 453）：逗号连写的两种设备先拆成两段再解析（只在「左边提到口 + 右边 N 台设备」这个边界上拆）。
    let mut fuzzy_notes: Vec<String> = Vec::new();
    let owned = {
        // round 486：`九个 24 口交换机` 的「个」是台数，先统一成「台」再拆段/解析
        let (fuzzy_text, fnotes) = expand_fuzzy_qty(&collapse_unit_space(text.trim()));
        fuzzy_notes = fnotes;
        let joined = ge_unit_to_tai(&cn_to_arabic(&fuzzy_text));
        let (split, _) = split_comma_layers(&joined);
        // round 612（T28 R17-2）：`二十四口光纤配线架` 的中文数字在抹除之后才转成 24，
        // 于是抹除看不见它。转完再抹一遍（幂等）。
        strip_fiber_accessory_qty(&split)
    };
    // round 406：先把「125G」这类非速率数抹掉再解析；提示用未抹的原文生成（见下）。
    let masked = mask_unknown_huge_rate(&owned);
    let t = masked.as_str();
    if t.is_empty() {
        n.unsure.push("需求是空的".into());
        return n;
    }
    for note in fuzzy_notes {
        n.unsure.push(note);
    }
    // round 406：`125G电口` 这种不是速率的数，先当面问一句，别静默当 125 个口。
    for tok in unknown_huge_rate_tokens(&owned) {
        n.unsure.push(format!(
            "「{tok}」不是常见以太网速率（常见为 10G / 25G / 40G / 100G / 400G），这几位数没当口数用，请确认是速率还是笔误"
        ));
    }

    n.copper_contra = copper_base_t_with_fiber_word(t);
    if let Some((v, ev)) = first_word(t, SCENES) {
        n.hits.push(Hit {
            slot: "scene".into(),
            value: v.clone(),
            evidence: ev,
            how: "stated",
        });
        n.scene = Some(v);
    }

    if let Some((v, ev)) = grab_num(t, &["个房间", "间客房", "间", "套"]) {
        let (rooms_total, evidence, how) = match room_space_multiplier(t) {
            Some((total, desc)) => (
                total,
                format!("{desc}（原话先读到 {v} 间）"),
                "derived",
            ),
            None => (v, ev, "stated"),
        };
        n.hits.push(Hit {
            slot: "rooms".into(),
            value: rooms_total.to_string(),
            evidence: evidence.clone(),
            how,
        });
        n.rooms = Some(rooms_total);
    }
    if let Some((v, ev)) = grab_ap_num(t) {
        n.hits.push(Hit {
            slot: "aps".into(),
            value: v.to_string(),
            evidence: ev,
            how: "stated",
        });
        n.aps = Some(v);
    }
    // round 634（T28 r40 后续观察）：台数写在「无线」后面（`无线 2台` / `无线 2台，24个理线架`）
    // 时上面只认「台无线」这种数字在前的写法，于是明明写了 2 台还被拒答「没写几台」。
    // 与 `2台无线` 同一口径：按 2 台成 AP 层；控制器 / 网桥不是 AP，不套用。
    // round 634 返工（T28 r41 BLOCK）：只在「这句确实是无线需求」时取台数——
    // 句里还写了交换机 / 路由 / 防火墙 / 网关 / OLT 等其它设备，或写了电口 / 光口 / 模块等端口规格时，
    // 这个台数可能是别的设备的，不能抢成 AP（否则混合句的防火墙吞吐提示 / 交换机拒答会被吞）。
    let other_dev_here = [
        "交换机", "路由器", "防火墙", "网关", "机框", "面板", "服务器", "存储",
        "光猫", "网桥", "控制器",
    ]
    .iter()
    .any(|d| t.contains(d))
        || olt_word(t)
        || onu_word(t);
    let port_spec_here = ["电口", "光口", "端口", "接口", "网口", "模块"]
        .iter()
        .any(|d| t.contains(d));
    if n.aps.is_none()
        && t.contains("无线")
        && !other_dev_here
        && !port_spec_here
    {
        if let Some(v) = qty_of_device(t, "无线") {
            n.hits.push(Hit {
                slot: "aps".into(),
                value: v.to_string(),
                evidence: "无线 N台".into(),
                how: "stated",
            });
            n.aps = Some(v);
        }
    }
    if n.ports.is_none() {
        // round 186 P2 同族缺口：「24 个 GE 电口」被速率词隔开，grab_num 抓不到
        if let Some(v) = copper_count_with_rate(t) {
            n.hits.push(Hit {
                slot: "ports".into(),
                value: v.to_string(),
                evidence: "电口".into(),
                how: "stated",
            });
            n.ports = Some(v);
        }
    }
    // D-577：全段「带千兆速率词的电口」数量。只在它**覆盖了全部电口需求**时才换槽，
    // 混写（「24 个千兆电口 + 4 个电口」）仍走总电口口径。
    let gige_cu = gige_copper_count(t);
    if gige_cu > 0 {
        n.gige_copper = Some(gige_cu);
        // round 352（review 351 P2-1）：「24个千兆口」「24口千兆」这类**没写「电口」**的写法，
        // `copper_count_with_rate` 一个字都不认，整段连层都出不来。千兆口数本身就是端口数，
        // 补一条回落：还没解析出端口数时，用它顶上（光口已在 gige_copper_count 里被排除）。
        if n.ports.is_none() {
            n.hits.push(Hit {
                slot: "ports".into(),
                value: gige_cu.to_string(),
                evidence: "千兆口".into(),
                how: "stated",
            });
            n.ports = Some(gige_cu);
        }
    }
    if let Some((v, ev)) = grab_num(t, &["个网口", "个端口", "个口", "口", "点位", "个信息点"]) {
        n.hits.push(Hit {
            slot: "ports".into(),
            value: v.to_string(),
            evidence: ev,
            how: "stated",
        });
        n.ports = Some(v);
    }
    // round 352（review 351 P2-3）：同一句话走两条路给了两个答案——
    // 「24个千兆电口+4个电口」在清单路径是 28 落总电口，在自然语言路径却是 24 落千兆槽、
    // 那 4 个普通电口被静默丢掉。这里对齐清单路径：全段还有不带速率词的电口时，
    // 数量取合计（`sum_ports`），槽位回落总电口。
    // 只在「千兆数已经盖住了已解析的端口数」时才动——「48个电口，其中24个千兆」这种
    // 「合计 + 分项」写法不能把 48+24 加成 72。
    // round 353：三件事一起判，顺序不能反。
    // ① 有非千兆电口（合计 > 千兆数）且已解析的口数没超过千兆数 → 回落总电口（D-577 混写口径）；
    // ② 千兆数比已解析口数还多 → 千兆数就是漏掉的口数下限，顶上去（「24个GE口+4个电口」原来只留 4）；
    // ③ 「48个电口，其中24个千兆」这种合计+分项：合计 72 是重复计数，`g >= p` 不成立，保持 48。
    if let Some(g) = n.gige_copper {
        // round 354：合计与千兆分项统一走 `copper_pair`（与清单路径同一套判据），
        // 不再把 `gige_copper` 清空——清空等于丢掉「这层必须有 24 个千兆口」这条硬约束。
        let p = n.ports.unwrap_or(0);
        let (total_cu, _g) = copper_pair(t, p);
        n.ports = Some(total_cu.max(g));
    }
    // round 356（P3-355-3，review 355 发现的 digest 侧裂缝）：两个**总数**并列时
    // （「24 个电口 + 48 个电口」），`grab_num` 只留最后一个 48，逐段合计 72 被丢，
    // 于是「每台 ≤24 口」的拆分也按 48 走（应 72 → 3 台），清单路径反而是对的。
    // 判据与 `copper_pair` 的并列分支一致：有并列词、没有子集标记、合计比已解析大。
    if n.gige_copper.is_none() {
        let sum = sum_ports(t).0;
        let p = n.ports.unwrap_or(0);
        let plus = ["+", "＋", "和", "以及", "另有", "还有", "、", "加"]
            .iter()
            .any(|k| t.contains(k));
        let mark = ["其中", "里有", "当中", "包含", "内含", "（", "(", "【", "：", ":"]
            .iter()
            .any(|k| t.contains(k));
        if sum > p && plus && !mark {
            n.hits.push(Hit {
                slot: "ports".into(),
                value: sum.to_string(),
                evidence: "并列合计".into(),
                how: "derived",
            });
            n.ports = Some(sum);
        }
    }
    // round 353：「千兆口 4 个」「普通口 20 个」这类数字写在「口」后面的写法，
    // 没有任何一条既有通道会产出 `ports`（`copper_count_with_rate` 只认「电口」、
    // `grab_num` 只认「个口 / 口」），整句连层都出不来。铜口合计是零风险的下限：
    // 只在还没解析出端口数时用它顶上，不覆盖任何已解析的值。
    if n.ports.is_none() {
        let total_cu = sum_ports(t).0;
        if total_cu > 0 {
            n.hits.push(Hit {
                slot: "ports".into(),
                value: total_cu.to_string(),
                evidence: "端口合计".into(),
                how: "stated",
            });
            n.ports = Some(total_cu);
        }
    }
    if let Some((v, ev)) = grab_num(t, &["个员工", "个人", "位员工", "名学生", "人"]) {
        n.hits.push(Hit {
            slot: "people".into(),
            value: v.to_string(),
            evidence: ev,
            how: "stated",
        });
        n.people = Some(v);
    }

    // D-482：招标资质线。digest 这条路径原来只有端口/AP/人数几个槽位，
    // 招标单里最硬的「交换容量≥598Gbps」被整句忽略，于是引擎选了个 520 元的接入交换机交差。
    n.capacity_gbps = value_after(t, "交换容量");
    n.forward_mpps = value_after(t, "包转发率");
    n.ten_gig = ten_gig_count(t);
    n.cameras = num_after(t, "摄像机").or_else(|| num_after(t, "摄像头"));
    if n.aps.is_none() {
        // round 456（review 455 P3-455-1）：注释原来挂在上面那个**空 `if` 块**里（块内只有注释、
        // 没有语句），真正兜底的是这一句。台账点得对，已挪下来。
        // 「吸顶AP 3 台」这种写法（案例 2 就是）
        // round 455（review 451 P3-451-3 + 452 Q4）：**这是防御性冗余**，当前 317 条探针里
        // 走不到——含「N 台」的句子都先被 `bom_layers` 接走了（452 实测：去掉这四条重编译，
        // 307 条 + 10 句手写全零差异）。保留是因为它兜的是「`num_after` 没抓到但 `grab_num` 抓到了」
        // 这一类未来写法；**不要把它当成已验证的护栏**。
        n.units = grab_num(t, &["台"]).map(|x| x.0);
    }
    // D-493：「满配光模块等全套」（案例 3 原文）——每口都要配，不是随机器送几个
    n.modules_full = ["满配光模块", "配齐光模块", "光模块全套", "满配SFP", "满配光", "配齐光"]
        .iter()
        .any(|k| t.contains(k));
    // round 635（T28 r43 观察项）：原来裸 `contains("ONU"/"OLT")` 会把 BOLTON / BONUS 这类英文词
    // 误判成光单元，凭空多一条「GPON/EPON 光单元（ONU/OLT）」另需采购；改用字母边界 + 大小写无关。
    n.pon = pon_word(t)
        || t.contains("光单元")
        || olt_word(t)
        || onu_word(t);
    // D-539：25G/40G/100G 光口没有槽位，先记账并明示，不许静默丢
    n.high_speed = high_speed_fiber_count(t);
    // D-586：25G / 40G 电口同样没有槽位，按普通电口记账但必须在结果页说清速率不足
    n.high_speed_copper = high_speed_copper_counts(t);
    // round 366：写了速率没写口数时也要出声，否则「25G电口 4个SFP+」整段静默
    for rate in high_speed_copper_unnumbered(t) {
        n.unsure.push(format!(
            "需求写了 {rate} 电口但没写口数（数量可能属于后面的 SFP/万兆字段）：这一段没法按口数记账，请补口数或人工核"
        ));
    }
    for (rate, cnt) in n.high_speed_copper.clone() {
        n.unsure.push(format!(
            "需求写了 {cnt} 个 {rate} 电口，产品库里没有 {rate} 电口槽位（普通电口跑不到 {rate}）——已按普通电口计入，下单前须人工核或换型号池"
        ));
    }
    // round 356（P3-355-2）：`10GE 光口` / `10G 光口` 有槽位（`fiber_10g_ports`），
    // 不能再当「库里没有的速率」报配不出——先摘出来并进万兆，其余才进缺口记账。
    for (rate, cnt) in n.high_speed.clone() {
        n.unsure.push(format!(
            "需求写了 {cnt} 个 {rate} 光口，解析层没有这一档速率的判定槽位——这 {cnt} 个口没建约束（不是漏读；库里是否有货请人工核）；{}",
            high_speed_advice(&rate)
        ));
    }
    // round 356（P3-355-1）：2.5G 光口不改判定（仍按千兆光口数顶，等用户拍板再定），
    // 但必须说清「按千兆顶 = 速率不足」，否则客户以为 24 个 2.5G 上联被满足了。
    let two_five = two_point_five_fiber_count(t);
    n.two_five_fiber = two_five;
    // round 600（T28 R6-2）：复用口和纯光口要分开说——同一批物理口被两侧各记一份，
    // 客户按「电 4 + 光 4」会买成两台。
    let mux_25 = two_point_five_mux_ports(t);
    if let Some(mux) = mux_25 {
        n.unsure.push(format!(
            "需求写了 {mux} 个 2.5G 光电复用口：这是电/光**复用**口——同一批物理口、同一时间只能当光口或电口用；解析层按光口记了这一份（电口侧不重复记），但库里没有 2.5G 槽位、这 {mux} 个按千兆顶（**速率不足**）。下单前请人工核实际按哪种用，别当成两批口各买一台（D-577 / D-578）"
        ));
    } else if two_five > 0 {
        n.unsure.push(format!(
            "需求写了 {two_five} 个 2.5G 光口：产品库里没有 2.5G 光口槽位，当前按千兆光口数顶（千兆口跑不到 2.5G，速率不足），下单前须人工核；若要严格按 2.5G 配，需另行确认型号池"
        ));
    }
    // round 356（P3-355-2）：`10GE 光口` / `10G 光口` / `10G SFP+` 有槽位（`fiber_10g_ports`），
    // 不能再当「库里没有的速率」报配不出。`万兆光口` 一直走 `ten_gig_count`，
    // 两种写法必须同答案——这里把代号写法并进万兆。
    let coded_ten = rate_coded_fiber_counts(t)
        .into_iter()
        .filter(|(r, _)| r == "10G")
        .map(|(_, c)| c)
        .max()
        .unwrap_or(0);
    if coded_ten > 0 {
        n.ten_gig = Some(n.ten_gig.map_or(coded_ten, |v| v.max(coded_ten)));
    }
    let (gsfp, tsfp) = sfp_ports(t);
    n.fiber_min = gsfp;
    if n.ten_gig.is_none() {
        n.ten_gig = tsfp;
    }
    // round 186 P2：通用「N 个光口」也要算进千兆光口，并扣掉其中说好的万兆数。
    // 「48 个光口，其中 4 个万兆」→ 千兆 44；「48 个光口」→ 千兆 48。
    let coded = coded_fiber_count(t);
    if coded > 0 {
        n.fiber_min = Some(n.fiber_min.map_or(coded, |f| f.max(coded)));
    }
    if let Some((generic, explicit)) = bare_fiber_count(t) {
        let ten = n.ten_gig.unwrap_or(0);
        let gig = explicit.max(generic.saturating_sub(ten));
        if gig > 0 {
            n.fiber_min = Some(n.fiber_min.map_or(gig, |f| f.max(gig)));
        }
    }
    // round 357（P3-356-4）：「2.5G 光口 24 个」这种数量后置写法，`bare_fiber_count` 只认
    // 「数字 + 光口」，digest 侧整句报「既没说端口」。2.5G 已按 D-580 拍板「千兆顶」，
    // 这里把它当作千兆光口的下限补上（只补不覆盖）。
    if n.two_five_fiber > 0 {
        n.fiber_min = Some(n.fiber_min.map_or(n.two_five_fiber, |f| f.max(n.two_five_fiber)));
    }
    if n.capacity_gbps.is_some() {
        n.hits.push(Hit { slot: "switch_capacity_gbps".into(), value: format!("{}", n.capacity_gbps.unwrap()), evidence: "交换容量".into(), how: "stated" });
    }
    if n.forward_mpps.is_some() {
        n.hits.push(Hit { slot: "forwarding_mpps".into(), value: format!("{}", n.forward_mpps.unwrap()), evidence: "包转发率".into(), how: "stated" });
    }

    // D-485：清单只写「吸顶AP / 墙面AP」，不会写「无线」两个字。
    // 没有这一条，整张单子会被判「没说无线还是有线」，直接配不出来。
    for kw in ["无线", "wifi", "WiFi", "WIFI", "Wi-Fi", "wi-fi", "AP", "ap"] {
        if t.contains(kw) {
            n.wifi = true;
            break;
        }
    }
    // 「监控」两个字不等于要 PoE：「监控核心三层交换机」是核心设备，不用网线供电。
    // 真正决定要不要 PoE 的是「摄像头/摄像机」这类受电终端。
    // D-490：「非POE / 不支持POE」是否定，不能当成要 PoE——真实清单里
    // 「24口网络交换机 24口(非POE)」这种写法很常见，看漏一个"非"就把非 PoE 机判成 PoE 机。
    for kw in ["poe", "PoE", "POE", "网线供电", "摄像头", "摄像机"] {
        if let Some(p) = t.find(kw) {
            let pre: String = t[..p].chars().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
            if pre.contains('非') || pre.contains('不') {
                continue;
            }
            n.poe = true;
            break;
        }
    }
    for kw in ["非poe", "非POE", "非PoE", "不支持poe", "不支持POE", "不走poe", "不走POE", "不供电"] {
        if t.contains(kw) {
            n.no_poe = true;
            n.poe = false;
            break;
        }
    }
    for kw in ["室外", "户外", "停车场", "园区外", "露天"] {
        if t.contains(kw) {
            n.outdoor = true;
            break;
        }
    }
    for kw in ["认证", "portal", "Portal", "扫码登录", "实名"] {
        if t.contains(kw) {
            n.auth = true;
            break;
        }
    }
    if n.wifi {
        n.hits.push(Hit {
            slot: "need_wireless".into(),
            value: "true".into(),
            evidence: "无线".into(),
            how: "stated",
        });
    }
    if n.poe {
        n.hits.push(Hit {
            slot: "poe".into(),
            value: "true".into(),
            evidence: "供电/摄像头".into(),
            how: "stated",
        });
    }

    // 房间数 → 每间一台 AP：这是行业常规做法，属推论，必须标出来。
    if n.aps.is_none() && n.wifi {
        if let Some(r) = n.rooms {
            n.aps = Some(r);
            n.ap_is_panel = true;
            n.hits.push(Hit {
                slot: "aps".into(),
                value: r.to_string(),
                evidence: format!("{r} 间 × 每间 1 台（按面板 AP）"),
                how: "derived",
            });
        }
    }

    if n.wifi && n.ports.is_some() && n.aps.is_some() {
        n.hits.push(Hit {
            slot: "switch_ports".into(),
            value: format!("{}", n.ports.unwrap() + n.aps.unwrap()),
            evidence: format!("说的 {} 口 + {} 台 AP 各占 1 口", n.ports.unwrap(), n.aps.unwrap()),
            how: "derived",
        });
    }
    // 「要快」这件事一直没被接进判定：`wifi_rate_mbps` 有 48 个型号有值，
    // 但需求侧从来没有一条约束会用到它，于是 AP 层只能比价格，三档自然同单。
    // 这里把客户明确说的「要快」记成一条软期望（expect，加分不淘汰），
    // 并且只在原话里说了才算——没说不替他猜。
    const FAST_WORDS: [&str; 8] = [
        "要快", "高速", "千兆无线", "大带宽", "视频会议", "高清视频", "wifi6", "wifi 6",
    ];
    if n.wifi {
        if let Some(w) = FAST_WORDS.iter().find(|w| t.to_lowercase().contains(*w)) {
            n.hits.push(Hit {
                slot: "wifi_rate_mbps".into(),
                value: "1200".into(),
                evidence: (*w).to_string(),
                how: "stated",
            });
        }
    }

    if n.scene.is_none() {
        n.unsure.push("没说是什么场所——同一套端口数，酒店和车间要的机型不一样".into());
    }
    if !n.wifi && !n.poe && n.ports.is_none() {
        n.unsure.push("没说无线还是有线，也没说几个点——这样定不出要配什么".into());
    }
    if n.wifi && n.rooms.is_none() && n.aps.is_none() {
        n.unsure.push("要无线，但没说多少个房间或多少台 AP——台数定不下来".into());
    }
    n
}

fn ceil_div(a: u32, b: u32) -> u32 {
    if b == 0 {
        return a;
    }
    a.div_ceil(b)
}

/// 转成引擎吃的需求 JSON。
///
/// 只在有依据时才生成层：说了端口才出交换层，说了无线才出 AP 层。
/// 一层都出不来就返回 `Err`，让调用方去问人，而不是配一个空方案。
/// 「办公楼10台无线AP，厂房10台无线AP」这种**每段都写了台数和设备**的句子。
///
/// round 547（T28 P2-NLQ-量）：这句原来整句当一层读，台数只取第一个 10，
/// 第二段「厂房10台无线AP」整段消失——报价链条完全自洽，看的人根本发现不了少配 10 台。
/// 比 round 526 的「台数重复」更糟：那是多算，这是少配。
/// 判据只有两条：逗号（或分号/顿号）切出 ≥2 段，且每段都同时有「设备词」和「N 台」。
/// 「机房 24 个电口，2 台交换机」左段没有「台」→ 不归这里，仍走 D-485 的并段口径。
/// 一句话里「地点 + 数字」以外的部分（round 549）。
///
/// 用来判两段是不是**同一层写了两遍**：`办公楼10台24口交换机` 与 `厂房10台24口交换机`
/// 抹掉地点与数字后都是 `N台N口交换机`，算同构；`接入交换机 48个电口` 与
/// `核心交换机 48个千兆电口` 骨架不同，不算。
fn skeleton(part: &str) -> String {
    let head_end = part.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
    // round 551（自查，T28 未覆）：上一版把数字之前的**整段**当"地点名"抹掉，
    // 于是 `核心交换机 1 台，8 个电口 24 个光口` 与 `接入交换机 40 台，24 个电口 1 个光口`
    // 抹完骨架一模一样 → 并成一层，40 台接入整段静默消失，方案只出 1 台核心、
    // 端口账还是自洽的。地点和角色必须分开处理：只抹「地点」，角色词（接入/核心/汇聚…）留下。
    // 地点靠后缀认（楼/栋/座/号/层/区/厂/房/园/馆/室/城/站/店/院/校/车间…），
    // 没地点后缀的头原样保留。
    let head = &part[..head_end];
    let site_chars = "楼栋座号层区厂房园馆室城站店院校";
    // 注意按**字符**下标切，不能拿 str 的字节 rfind 去切片（中文一个字三字节，会 panic）。
    let last_site = head
        .chars()
        .enumerate()
        .filter(|(_, c)| site_chars.contains(*c))
        .map(|(i, _)| i)
        .last();
    let head_keep: String = match last_site {
        Some(i) => head.chars().skip(i + 1).collect(),
        None => head.to_string(),
    };
    let rest_owned = format!("{}{}", head_keep, &part[head_end..]);
    let rest: &str = &rest_owned;
    // round 551（T28 P2-549-2）：括号里的补充说明不算骨架——`办公楼10台24口交换机（含光口），
    // 厂房10台24口交换机` 一段带括号、一段不带，原来因此不拆，第二段整段静默消失。
    // 括号内容通常是「含光口 / POE / 万兆」这类补充，改不改不改变「同一层写了两遍」这个事实。
    let mut body = String::new();
    let mut depth = 0usize;
    for c in rest.chars() {
        match c {
            '（' | '(' => depth += 1,
            '）' | ')' => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            _ => body.push(c),
        }
    }
    body.chars()
        .map(|c| if c.is_ascii_digit() { 'N' } else { c })
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn qty_device_segments(text: &str) -> Option<Vec<String>> {
    const DEV: [&str; 12] = [
        "交换机", "无线接入点", "无线AP", "AP", "路由器", "防火墙", "网关", "面板", "OLT", "机框",
        "服务器", "存储",
    ];
    let parts: Vec<String> = text
        .split(['，', ',', '、', '；', ';'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() < 2 {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    // 每段认出来的设备词；最后取交集——**同一品类**才算「同一件事分几处写」。
    // 混品类（`30 台 AP，2 台交换机`）不归这里：那有 D-485 的并段/端口主人口径，
    // 拆了会把 AP 的上联口从交换机身上剥走（review 456/457 的老账）。
    let mut common: Option<Vec<&'static str>> = None;
    for p in &parts {
        let devs: Vec<&'static str> = DEV.iter().copied().filter(|d| p.contains(d)).collect();
        if devs.is_empty() {
            return None;
        }
        let has_qty = p.contains('台') && p.chars().any(|c| c.is_ascii_digit());
        if !has_qty {
            return None;
        }
        // round 549（T28 P2-547-3）：547 为了躲 25 条老用例，把「带口」的段整段排除在拆分之外，
        // 于是 `办公楼10台24口交换机，厂房10台24口交换机` 只配 1 层 10 台——客户要 20，方案给 10，
        // 一句提示都没有，价格链条还完全自洽。可这恰恰是最常见的写法。
        // 判据换成「**同构**」：把地点与数字都抹掉之后，各段的骨架必须一模一样，才算
        // 「同一层按地点写了两遍」。写法不同的两段（`接入交换机 48个电口（24个千兆）2台；
        // 核心交换机 48个千兆电口 1台`）骨架不同，不拆——那是两行不同设备，交给原有逻辑。
        common = Some(match common {
            None => devs,
            Some(prev) => prev.into_iter().filter(|d| devs.contains(d)).collect(),
        });
        if common.as_ref().map(|c| c.is_empty()).unwrap_or(true) {
            return None;
        }
        out.push(p.clone());
    }
    // 骨架必须一致：只差地点与台数的重复写法才算同一层写了两遍
    let first = skeleton(&out[0]);
    if out.iter().any(|p| skeleton(p) != first) {
        return None;
    }
    Some(out)
}

pub fn to_demand(n: &Nlq, title: &str) -> Result<Value, String> {
    // round 644（T28 r67 观察项）：混合句里的否定设备小句先摘掉再解析，
    // 否则整句台数会把否定句里的「N 台」串到后面要买的设备上（`…需要交换机 4个电口` 变 ×2）。
    let (clean, neg_notes) = strip_negated_device_clauses(title);
    if neg_notes.is_empty() {
        return to_demand_inner(n, title);
    }
    let mut clean = clean;
    let mut extra: Vec<String> = Vec::new();
    // 摘完剩下一个写了设备、没写台数也没写端口的小句（`需要网关`）：按 1 台占位并说明，
    // 不然会因为「没写台数」退回通用拒答，客户看不出为什么后面这台没算。
    if qty_of(&clean).is_none()
        && !["电口", "光口", "口", "端口", "接口"]
            .iter()
            .any(|k| clean.contains(k))
        && ["路由器", "网关"].iter().any(|d| clean.contains(d))
    {
        clean.push_str(" 1台");
        extra.push(
            "剩下的这句没写台数，按 1 台占位；要几台请补「N 台」".to_string(),
        );
    }
    let d = digest(&clean);
    let parsed = if !extra.is_empty() {
        // 「没写台数的设备」按层清单这条路才出得了无端口设备行（网关 1台）；
        // to_demand 本身只认带端口的单行需求，直接调它会退成「没写要几个口」。
        match bom_layers_core(&clean, &PortCapacity::default(), true) {
            Some((lines, notes)) => Ok(json!({"title": clean, "lines": lines, "parse_notes": notes})),
            None => to_demand_inner(&d, &clean),
        }
    } else {
        to_demand_inner(&d, &clean)
    };
    let mut v = match parsed {
        Ok(v) => v,
        Err(e) => {
            // round 647（T28 r69 观察项）：拒答走 Err 路径时也要把「否定小句已跳过」说出来，
            // 否则同一句里的防火墙被摘掉这件事只躺在拿不到的 notes 里。
            let mut msg = e;
            for n in neg_notes.iter().chain(extra.iter()) {
                msg.push_str(&format!("\n· {n}"));
            }
            return Err(msg);
        }
    };
    v["title"] = json!(title);
    if let Some(notes) = v.get_mut("parse_notes").and_then(|x| x.as_array_mut()) {
        for n in neg_notes.iter().chain(extra.iter()) {
            notes.insert(0, json!(n));
        }
    }
    Ok(v)
}

fn to_demand_inner(n: &Nlq, title: &str) -> Result<Value, String> {
    // round 610（T28 R16-1）：`24口光纤配线架 / 12个光纤配线箱` 里的数字是配件规格，不是端口需求。
    // 先在整句上抹掉，光口/铜口/合计三条口径都看不到它；配件词留着，出声照旧。
    // 硬约束是从 `n`（调用方按原句 digest 出来的）读的，抹了文本还得重算一次，否则
    // `24口光纤配线架` 的 24 会从 `n.ports` 原样漏回来——实测就是这么变成「24 个电口」的。
    let title_raw: &str = title;
    let title_stripped = strip_fiber_accessory_qty(title_raw);
    let title: &str = &title_stripped;
    let n_restripped: Nlq;
    let n: &Nlq = if title_stripped == title_raw {
        n
    } else {
        n_restripped = digest(title);
        &n_restripped
    };
    // round 577：并列两种裸口数不许猜（见 bom 入口同款判据）。
    if bare_alt_ports(title) {
        return Err(format!(
            "「{}」里并列写了几种口数（比如「24口和48口」），没说是每台都要这么多还是分开配——请拆开写，例如「24口交换机 2 台，48口交换机 3 台」",
            clip(title, 30)
        ));
    }
    // round 547（T28 P2-NLQ-量）：每段各带台数的多段句，按段各算一层再合并。
    // 递归只有两层：每段自身不再含逗号，第二次进来 `qty_device_segments` 返回 None。
    if let Some(segs) = qty_device_segments(title) {
        let mut lines: Vec<Value> = Vec::new();
        let mut notes: Vec<Value> = Vec::new();
        let mut oos: Vec<Value> = Vec::new();
        let mut base: Option<Value> = None;
        for seg in &segs {
            let d = digest(seg);
            let v = to_demand(&d, seg)?;
            if let Some(a) = v["lines"].as_array() {
                lines.extend(a.iter().cloned());
            }
            if let Some(a) = v["parse_notes"].as_array() {
                notes.extend(a.iter().cloned());
            }
            if let Some(a) = v["out_of_scope"].as_array() {
                oos.extend(a.iter().cloned());
            }
            if base.is_none() {
                base = Some(v);
            }
        }
        let mut out = base.unwrap_or_else(|| json!({"title": title, "lines": []}));
        out["title"] = json!(title);
        out["lines"] = json!(lines);
        let total: f64 = out["lines"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|l| l["qty"].as_f64())
                    .sum::<f64>()
            })
            .unwrap_or(0.0);
        let mut all = vec![json!(format!(
            "这句被逗号切成了 {} 段，每段各写了台数和设备（{}），按段各算一层、合计 {:.0} 台；若其实是一层分两地放，写成「共 N 台…」重出",
            segs.len(),
            segs.join(" / "),
            total
        ))];
        all.extend(notes);
        out["parse_notes"] = json!(all);
        if !oos.is_empty() {
            out["out_of_scope"] = json!(oos);
        }
        return Ok(out);
    }
    // round 464（review 462 P3-462-2）：句尾只有台数、没写设备的段不能静默丢。
    // bom_layers 走不到时（单层直读路径）这条提示由这里出，两处同文案。
    let tail_qty_note: Option<String> = {
        let parts: Vec<&str> = title
            .split(['，', ',', '、', '；', ';'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        match parts.last() {
            Some(last) if parts.len() > 1 && tail_only_qty_seg(last) => {
                Some(format!(
                    "句尾「{last}」只写了台数、没写是哪样设备，没算进任何一层——若它就是上面那批的合计，请写成一句（如「5 台交换机」）重出"
                ))
            }
            _ => None,
        }
    };
    // round 464（review 462 P3-462-3）：台数读不出来就拒答，不许当 1 台往下算。
    let (guard_title, _) = expand_fuzzy_qty(title);
    if let Some(tok) = unreadable_cn_qty(&guard_title) {
        return Err(format!(
            "这句的台数写法认不出来（「{tok}」）——几 / 几十 / 上百 / 廿 / 俩 / 壹佰 / 〇 / 半 这类写法给不出一个确定的台数，请改成阿拉伯数字（如「20 台」）后重出"
        ));
    }
    // round 465（review 464 P3）：`20 万个` 没说清是台还是口——不许静默按 1 台出价。
    // round 466（review 465 Q1 ①）：原来这道守卫挂在「全句一个台数都没读出来」之下，
    // 于是 `2 台 24 口交换机，20 万个` 里那个「20 万个」被静默丢掉（698 元的单子里凭空少一句）。
    // 「读不出来」跟「别处有没有能读的数」是两件事，前置条件拆掉——只要有没说清单位的量，
    // 就拒答问清，跟别处能不能读无关。
    if let Some(tok) = ambiguous_ge_units(title) {
        return Err(format!(
            "「{tok}」没写清是「多少个什么」——若是设备台数请写「{}台」，若是端口请写「{}个电口 / 光口」，两种读法价差上千倍",
            tok.trim_end_matches('个'), tok.trim_end_matches('个')
        ));
    }
    let mut lines: Vec<Value> = Vec::new();
    // D-588（round 453）：原话里逗号连写了两种设备时，必须让客户知道这句被读成了两段。
    let (_, comma_split) = split_comma_layers(title);
    // round 416：2.5G 电口数——只在函数末尾随 notes 提示，不参与淘汰（DUY：槽位 rule_only）
    let two_five_copper = two_point_five_g_ports(title);
    // D-485：客户要了摄像机，库里没有这个品类。**不能悄悄不配**——那等于让客户以为方案含摄像机。
    // 写进 `ctx.out_of_scope`，由 plan_network 在结果里单列「另需采购」。
    let mut out_of_scope: Vec<String> = Vec::new();
    // round 429：写了主备却只写 1 台——to_demand 的提示统一在末尾拼，这里先记一笔
    let mut standby_single = false;
    // round 452：AP 只写了端口没写台数时切成 ap 层并 qty=1，这个占位要在 parse_notes 里说清。
    let mut ap_only_line_used = false;
    // round 465（review 464 P2-463-1）：`AP 楼 24 个电口` / `AP 24 个电口` 这类**单段句**，
    // 463 的换账 note 只挂在 `bom_layers`（要有右半「2 台交换机」才走那条），单段走的是这里，
    // 于是方案里凭空出现一台 24 口交换机、349 元、零提示——客户问的是 AP。
    // 一条判据：点名 AP、只有电口、没写台数 → 这台交换机是「接 AP 用的」，必须说出来。
    let ap_copper_placeholder = looks_like_ap(title)
        && sum_ports(title).0 > 0
        && sum_ports(title).1 == 0
        && n.units.is_none();
    // round 430：速率前置写法（「24G口 4个」）也要进结果页
    let rate_leading = rate_leading_ports(title);
    if let Some(c) = n.cameras {
        out_of_scope.push(format!("监控摄像机 × {c}"));
    }
    if n.pon {
        out_of_scope.push("GPON/EPON 光单元（ONU/OLT）".to_string());
    }

    // D-483：招标单可能只写光口（「24 个千兆 SFP」），一个字电口都不提。
    // 原来这里以电口为门槛，于是这种单子连"层"都生不出来，只能报「配不出来」。
    if n.ports.is_some() || n.fiber_min.is_some() || n.ten_gig.is_some() {
        let ports = n.ports.unwrap_or(0);
        // 客户说的「60 个网口」通常是给电脑/摄像头的点位，**AP 上联还要另外占口**。
        // 不加上这部分，130 台 AP 配 3 台 24 口交换机会被端口账直接拦掉，
        // 而客户看着会莫名其妙——他明明说了 60 个口。所以这里并入并标注是推的。
        let ap_ports = if n.wifi { n.aps.unwrap_or(0) } else { 0 };
        let total = ports + ap_ports;
        // 每台按 24 口算台数；单台至少要能容纳 min(需求, 24) 口，
        // 否则 96 个点会被推成「4 台 8 口交换机」这种能通过校验但现场没法用的方案。
        let per = 24u32;
        // 框式整机（D-829）：口数是「这一台机箱要装多少个口」，不是「总口数 ÷ 24 拆成几台」。
        // 「48口框式交换机」= 一台机箱 + 2 块 24 口业务板；原先按普通交换机 ceil(48/24) 推成 2 台，
        // 每台硬约束又被压成 24 口，结果配出 2 台各 1 块 24 口板的机箱（多买一台机箱、多一套电源）。
        let frame_wanted = (title.contains("框式") || title.contains("机框") || title.contains("主机箱"))
            && !chassis_negated(title)
            && matches!(device_clause_class(title), None | Some("switch") | Some("chassis"));
        // 客户写明了「12 台」就按 12 台，不再拿端口数反推（反推会把 12 台 24 口压成 1 台）
        let qty = match n.units {
            Some(u) if u > 0 => u,
            _ if total == 0 => 1,
            _ if frame_wanted => 1,
            _ => ceil_div(total, per),
        };
        // 单台至少要能装下「总口数 ÷ 台数」：客户写「一台 48 口」时 qty=1，
        // 若还按 min(总口数, 24) 卡，就会配一台 24 口出来——round 187 实测踩到。
        // round 395：客户**写明台数**且口数不超过单台典型口数（24）时，口数是「每台口数」——
        // 「12G口 2台」= 每台 12、合计 24。原来把它当「合计 12」，每台又因 24 的下限被抬到 12，
        // demand 12 / at_least 12 / qty 2 三个数互相矛盾（12≠12×2）。
        let explicit_qty = matches!(n.units, Some(u) if u > 0);
        let mut total = total;
        // round 419（P2-418-1）：主备是「两台各带满」，不是「两台分 48」。
        // 原来只有「口数 ≤ 24」才按每台读，`48GE口 2台（主备）` 落进 ceil(48/2)=24 那一支，
        // 每台只要 24 口——主备最关键的那个双份能力被腰斩，而且两条入口给的 BOM 不一样
        // （清单路径 48/台、单行路径 24/台）。主备标记在，就按「客户写的数是每台」读。
        let standby_here = layer_is_standby(title);
        // round 551（T28 P1-549-1）：「N 口」贴在设备名前当规格写时，一律按**每台**读，
        // 不再看 24 那个门槛——`10台48口交换机` 曾经被读成「合计 48 → 每台 5 口」。
        let spec_per_unit = port_spec_attached_to_device(title);
        // round 556（T28 P2-551-1）：写了「合计 / 共 / 整单」的，口数是整层合计——
        // 不许再乘台数（这条与上面的 spec_per_unit 打架时，明写的「合计」优先）。
        let whole_total = port_count_is_whole_total(title);
        if explicit_qty && qty > 1 && !whole_total && (total <= per || standby_here || spec_per_unit) {
            total *= qty;
        }
        let per_cap = if qty > 0 {
            let q = ceil_div(total.max(1), qty);
            // 台数写明时不再套「单台至少 min(总口数,24)」的下限——那条是为**按口数反推台数**
            // 准备的（96 个点不许推成 4 台 8 口），客户自己写了台数就该按他写的分。
            if explicit_qty {
                q
            } else {
                q.max(total.min(per))
            }
        } else {
            total
        };
        let mut hard: Vec<serde_json::Value> = Vec::new();
        if ports > 0 {
            // D-577（用户拍板）：客户明确写「千兆电口 / GE 电口」时，只按千兆那一列判；
            // 全段都是千兆口时不落总电口槽，否则百兆机会从总口数那一侧混进来。
            // round 354（review 353 P2-2）：混写时原来只落 `copper_ports`，把千兆这条硬约束
            // 抹平了——28 口百兆机能过「24 个千兆口」的需求。现在两条并存。
            let gige = n.gige_copper.unwrap_or(0).min(ports);
            if gige >= ports {
                hard.push(json!({"slot": "copper_gige_ports", "at_least": per_cap}));
            } else {
                hard.push(json!({"slot": "copper_ports", "at_least": per_cap}));
                if gige > 0 {
                    // 每台摊到的千兆口数（整层合计不缩水即可；多台时可以混编，
                    // 不能要求每台都带满整层的千兆数——48 口里 24 个千兆配 2 台时，
                    // 每台要 24 个千兆会把总千兆抬到 48，凭空贵一倍）
                    let per_gige = ceil_div(gige.max(1), qty.max(1));
                    hard.push(json!({"slot": "copper_gige_ports", "at_least": per_gige}));
                }
            }
        }
        if n.poe {
            hard.push(json!({"slot": "poe", "present": true}));
        }
        // D-251：单口 / 整机最大 PoE 功率直接写成硬约束（与清单路径同口径）。
        {
            let (port_w, budget_w) = poe_watts(title);
            if let Some(w) = port_w {
                if !hard.iter().any(|r| r["slot"] == "poe_port_w") {
                    hard.push(json!({"slot": "poe_port_w", "at_least": w}));
                }
            }
            if let Some(w) = budget_w {
                if !hard.iter().any(|r| r["slot"] == "poe_budget_w") {
                    hard.push(json!({"slot": "poe_budget_w", "at_least": w}));
                }
            }
        }
        // D-525：容量 / 转发率排第三，统一进可降项（端口与形态先判）
        let mut expect: Vec<serde_json::Value> = Vec::new();
        if let Some(g) = n.capacity_gbps {
            expect.push(json!({"slot": "switch_capacity_gbps", "demand": g}));
        }
        if let Some(m) = n.forward_mpps {
            expect.push(json!({"slot": "forwarding_mpps", "demand": m}));
        }
        // 电口数放在可降项最前面（原来就是它，别丢）
        // round 602（T28 R8-1）：`demand: 0` 不是客户提的需求——scoring 里 expect 缺值直接判 unmet，
        // coverage 照扣，等于偷偷给「纯光口机型」加了「必须有铜口」的偏好（20 分）。
        // 只有真的写了电口才记这一项。
        if total > 0 {
            expect.push(json!({"slot": "copper_ports", "demand": total}));
        }
        if let Some(k) = n.ten_gig {
            hard.push(json!({"slot": "fiber_10g_ports", "at_least": k}));
        }
        if let Some(f) = n.fiber_min {
            hard.push(json!({"slot": "fiber_ports", "at_least": f}));
        }
        // round 402（P3-395-1）：多台时「口数按每台还是按合计」客户读不出来。
        //
        // 实测同一句法两侧相反：`24GE口 2台` 读成「每台 24 → 合计 48」，`48口 3台` 读成
        // 「合计 48 → 每台 16」，客户的 48 口 3 台（144 口）会被按 48 口选型，少算三倍，
        // 而交付页一个数字都不解释。这里不改猜测规则（改成「一律按每台」会把「60 个网口
        // 3 台」这种说点位的单子放大三倍），只把**怎么读的**写出来给人看：
        // 结果页照抄这句，客户一眼能看出口径不对、改一句话再说。
        let standby = standby_here;
        if standby && qty <= 1 {
            standby_single = true;
        }
        // round 602（T28 R8-1）：这句只在真有电口账时按电口说。
        // 纯复用口句（`交换机2台，4个2.5G光电复用口`）电口合计是 0，原来会写成
        // 「合计 0 口、每台 1 口（…请写「每台 0 口」）」——客户写的 4 个口一个字没体现，
        // 那个「每台 1 口」还是 `ceil_div(0.max(1), 2)` 对 0 的兜底，纯属凭空。
        // round 603（T28 R9-1 / R9-2）：不能用一个 max 冒充「光口数」——
        // `2.5G 复用口 4 个 + 万兆光口 10 个` 取 max 会说成「每台 ≥10 个光口」（把两批口混成一个数）；
        // 白名单只认 `fiber_ports` / `fiber_10g_ports`，25G / 40G 那几档全漏，纯高速光口句又退回乱码。
        // 现在按槽位逐项列（`fiber*` 前缀全收），项名换成客户能读懂的口径。
        let fiber_items: Vec<(String, u64)> = hard
            .iter()
            .filter_map(|r| {
                let slot = r["slot"].as_str()?;
                if !slot.starts_with("fiber") {
                    return None;
                }
                let n = at_least_u64(&r["at_least"])?;
                Some((fiber_slot_cn(slot).to_string(), n))
            })
            .collect();
        let basis = if qty > 1 && standby && total > 0 {
            json!(format!(
                "按 {} 台主备：每台 ≥{} 口，同时在用的只有 {} 口（容量按 {} 口算，不乘台数）",
                qty, per_cap, per_cap, per_cap
            ))
        } else if qty > 1 && total > 0 {
            json!(format!(
                "按 {} 台分：合计 {} 口、每台 {} 口（原文口数按合计读；若那是每台口数，请写「每台 {} 口」）",
                qty, total, per_cap, total / qty.max(1)
            ))
        } else if qty > 1 && !fiber_items.is_empty() {
            let listed = fiber_items
                .iter()
                .map(|(name, n)| format!("≥{n} 个{name}"))
                .collect::<Vec<_>>()
                .join("、");
            // round 606（T28 r12 挂账 1）：复用口把电口账跳成 0，上面那条主备分支（`total > 0`）
            // 不成立，于是「主备 / 不乘台数」整段掉进「按 N 台分」——`交换机2台主备，4个2.5G光电复用口`
            // 的 `redundancy` 明明写着 active_standby，文案里一个「主备」都没有。
            if standby {
                json!(format!(
                    "按 {qty} 台主备：每台 {listed}；每个口只按一台的量算、不乘台数（这句只写了光口数，电口没写、不计）"
                ))
            } else {
                json!(format!(
                    "按 {qty} 台分：每台 {listed}（这句只写了光口数，电口没写、不计）"
                ))
            }
        } else {
            json!(null)
        };
        // round 451（450 自己留的自问点 4：另一条文本路径没验过）：
        // `办公区无线覆盖，AP 要 4 个千兆光口` 走的是 to_demand（没有「N 台」→ bom_layers 不接），
        // 这一跳原来只会生成 switch 层，于是「AP 要几个光口」被当成一台交换机的端口需求，
        // 450 刚接通的判类在这条路上等于没接。
        // 判据同 450 那跳同一把尺子、再收紧一格：**点名 AP**且**没写交换机/网口/电口**且**没给台数**，
        // 才把这条端口需求记成 AP 层（qty=1，并在 notes 里请补台数）；只要提到交换机就仍按 switch 算，
        // 因为「机房里 4 个光口 + 30 台 AP」里的 4 个光口是交换机的。
        let ap_named_t = looks_like_ap(title);
        let switch_named_t = title.contains("交换机")
            || title.contains("网口")
            || title.contains("电口")
            || title.contains("接入口");
        let ap_only_line = ap_named_t && !switch_named_t && n.aps.is_none();
        // round 452：这个占位要写进 parse_notes（见函数末尾），所以提到外层记一笔。
        ap_only_line_used = ap_only_line;
        // 单行路径同样要认「框式 / 核心 / 汇聚」：原实现只抽端口就硬写「有线接入」、品类靠缺省 switch，
        // 于是「24 口核心框式交换机」（没写「N 台」）会掉成一台普通接入交换机。
        // frame_wanted 已在前面算台数时判定（框式不按 24 口反推台数）。
        let declared_cls = device_clause_class(title);
        let single_cls = if frame_wanted
            && matches!(declared_cls, None | Some("switch") | Some("chassis"))
        {
            "chassis"
        } else if let Some(c) = declared_cls {
            c
        } else if n.pon {
            "pon"
        } else if ap_only_line {
            "ap"
        } else {
            "switch"
        };
        // 与 plan::norm_layer 同顺序：接入优先（`核心机房接入交换机` 仍算接入），再汇聚、核心。
        // 否定写法先剥掉：`非接入核心交换机` / `核心交换机 不是接入` 不能把核心降成接入
        // （与 plan::norm_layer 的否定保守口径一致，只是这里保留同一句里剩下的真实层名）。
        //
        // 第六轮复核 A：不能对整句做 `contains("接入")`——`24口核心交换机 接入现有网络` /
        // `接入二层交换机` / `下联接入交换机` 里的「接入」是拓扑动词，整行会从核心层掉成有线接入。
        // 先找**贴着设备名**（交换机 / 框式 / 机框 / 主机箱）的层位词，取句中最靠前的那个；
        // 没有贴着设备的层位词时才退回原来的整句优先顺序（兼容 `核心机房接入` 等历史口径）。
        let layer_txt = {
            let mut low = title.to_ascii_lowercase();
            for neg in [
                "非接入", "不是接入", "非汇聚", "不是汇聚", "非核心", "不是核心",
                "not access", "not aggregation", "not core",
            ] {
                low = low.replace(neg, " ");
            }
            let device_at = |s: &str| {
                s.starts_with("交换机")
                    || s.starts_with("框式")
                    || s.starts_with("机框")
                    || s.starts_with("主机箱")
            };
            let is_break = |c: char| matches!(c, '，' | ',' | '。' | '；' | ';' | '：' | ':' | '\n');
            let attached_pos = |keys: &[&str]| -> Option<usize> {
                let mut best: Option<usize> = None;
                for k in keys {
                    let mut off = 0usize;
                    while let Some(rel) = low[off..].find(k) {
                        let p = off + rel;
                        let after = &low[p + k.len()..];
                         
                        let mut dp: Option<usize> = None;
                        for (ci, _) in after.char_indices().take(13) {
                            if is_break(after[ci..].chars().next().unwrap_or(' ')) {
                                break;
                            }
                            if device_at(&after[ci..]) {
                                dp = Some(ci);
                                break;
                            }
                        }
                        if let Some(dp) = dp {
                            let between = &after[..dp];
                            let stops = [
                                "机房", "现有", "网络", "下联", "下挂", "连接", "作为",
                                "级联", "上联", "支持", "用于", "接入", "汇聚", "核心",
                            ];
                            if between.chars().count() <= 12
                                && !stops.iter().any(|s| between.contains(s))
                            {
                                best = Some(best.map_or(p, |b| b.min(p)));
                            }
                        }
                        off = p + k.len();
                    }
                }
                best
            };
            let access_pos = attached_pos(&["接入", "access", "edge", "边缘"]);
            let agg_pos = attached_pos(&["汇聚", "聚合", "aggregation", "distribution", "dist"]);
            let core_pos = attached_pos(&["核心", "core"]);
            if let Some(ap) = access_pos {
                if agg_pos.map_or(true, |p| ap <= p) && core_pos.map_or(true, |p| ap <= p) {
                    "接入"
                } else if agg_pos.map_or(false, |p| core_pos.map_or(true, |c| p <= c)) {
                    "汇聚层"
                } else {
                    "核心层"
                }
            } else if let Some(ap) = agg_pos {
                if core_pos.map_or(true, |p| ap <= p) { "汇聚层" } else { "核心层" }
            } else if core_pos.is_some() {
                "核心层"
            } else {
                let any = |keys: &[&str]| keys.iter().any(|k| low.contains(k));
                if any(&["接入", "access", "edge", "边缘"]) {
                    "接入"
                } else if any(&["汇聚", "聚合", "aggregation", "distribution", "dist"]) {
                    "汇聚层"
                } else if any(&["核心", "core"]) {
                    "核心层"
                } else {
                    ""
                }
            }
        };
        let label = if ap_only_line {
            "AP（按端口写的）".to_string()
        } else if frame_wanted {
            if layer_txt == "核心层" {
                "核心层（框式）".to_string()
            } else if layer_txt == "汇聚层" {
                "汇聚层（框式）".to_string()
            } else {
                "框式交换机".to_string()
            }
        } else if layer_txt.is_empty() {
            "有线接入".to_string()
        } else if layer_txt == "接入" {
            "有线接入".to_string()
        } else {
            layer_txt.to_string()
        };
        lines.push(json!({
            "label": label,
            // round 640（D-486 / D-503）：单行带端口这条路原来只认 pon / ap / switch，
            // `路由器 4个电口`、`防火墙 4个电口`（没写台数）被并成一台交换机；与有台数的
            // `路由器2台，4个电口` 同口径——防火墙自成一类、路由器/网关归 gateway。
            // 返工（T28 r50 BLOCK）：改走 device_clause_class，否定/旁述小句不算主导设备。
            // 2026-12-18：显式「框式/机框」且主导品类是交换机/未定 → chassis（走机框装配）。
            "class": single_cls,
            "qty": qty,
            "hard": hard,
            "expect": expect,
            "port_basis": basis,
            // round 415：单行路径也带主备标记——两条路同一个字段，下游才不用猜「这句是哪种写法」
            "redundancy": if qty > 1 && standby { json!("active_standby") } else { json!(null) },
            "managed_only": wants_managed_line(title),
            "layer2_only": wants_layer2_line(title)
        }));
    }

    if n.wifi {
        if let Some(aps) = n.aps {
            let mut hard = Vec::new();
            // 有人数才谈带机量：人数 / 台数 = 每台要带多少
            if let Some(p) = n.people {
                let per_ap = (p as f64 / aps as f64).ceil() as u32;
                hard.push(json!({"slot": "ap_capacity", "at_least": per_ap}));
            }
            // D-858：由房间数推出来的 AP 是面板 AP（每间 1 台），按形态锁住面板；
            // 出口网关带机量另按面板 AP 分档估算（见 plan.rs::apply_terminal_capacity）。
            if n.ap_is_panel {
                hard.push(json!({"slot": "form", "at_least": 1}));
                hard.push(json!({"slot": "form", "at_most": 1}));
            }
            let mut expect = if n.outdoor {
                vec![json!({"slot": "form", "demand": "outdoor"})]
            } else {
                Vec::new()
            };
            // 客户明确说了要快，就让它参与打分（软期望）：速率高的加权，但不淘汰。
            if n.hits.iter().any(|h| h.slot == "wifi_rate_mbps") {
                expect.push(json!({"slot": "wifi_rate_mbps", "demand": 1200}));
            }
            lines.push(json!({
                "label": if n.outdoor { "室外无线覆盖" } else { "无线覆盖" },
                "class": "ap",
                "qty": aps,
                "hard": hard,
                "expect": expect
            }));
        }
    }

    if lines.is_empty() {
        // D-539：只写「4 个 25G 光口」这种，原话报「既没说端口也没说无线」——
        // 客户明明说了光口，只是库里没有那个速率，报错要说到点子上，否则他会以为是自己没说清。
        if !n.high_speed.is_empty() {
            let what: Vec<String> = n
                .high_speed
                .iter()
                .map(|(r, c)| format!("{c} 个 {r} 光口"))
                .collect();
            return Err(format!(
                "这段话只写了 {}，解析层没有这一档速率的判定槽位。\
                 请补一句电口/千兆光口数，或{}",
                what.join("、"),
                high_speed_advice(&n.high_speed[0].0)
            ));
        }
        // round 623（T28 r25 P3）：整句只有配件（`24口理线架` / `2架光纤配线架，20根光纤跳线`）
        // 原来返回通用句「没能从这段话里定出要配什么」；明明认出了配件就点名，别答非所问。
        if let Some((w, bare)) = fiber_accessory_word(title_raw) {
            let shown = fiber_accessory_shown(title_raw, &w);
            // round 629（T28 r31 既有观察项）：`交换机2台，24个理线架` 已经写了设备与台数，
            // 别再回「要配主机请补一句 N 台交换机」——缺的是端口数，把缺哪一样说准。
            let what = if title.contains("交换机") {
                Some("交换机")
            } else if title.contains("路由器") {
                Some("路由器")
            } else if title.contains("防火墙") {
                Some("防火墙")
            } else {
                None
            };
            if let Some(what) = what {
                if let Some(q) = qty_of_device(&title, what) {
                    return Err(format!(
                        "你写了 {q} 台{what}，但没写要几个口——补一句「24 个电口 / 8 个光口」就能配；你写的「{shown}」是耗材/配件，配件另按「{bare} N 根」单列一行"
                    ));
                }
            }
            // round 630（T28 r36 观察项）：同句写了 OLT / AP 却回「要配主机请补 N 台交换机」也是答非所问。
            if olt_word(&title) {
                return Err(format!(
                    "你写的「{shown}」是耗材/配件，不是可配单设备——配件另按「{bare} N 根」单列一行；要配 OLT 请补一句「N 台 OLT，每台 N 个 PON 口 / N 个光口」"
                ));
            }
            if ap_word(title) || title.contains("无线") {
                return Err(format!(
                    "你写的「{shown}」是耗材/配件，不是可配单设备——配件另按「{bare} N 根」单列一行；要配 AP 请补一句「N 台 AP」，台数写在 AP 前面（如「2 台 AP」）"
                ));
            }
            return Err(format!(
                "你写的「{shown}」是耗材/配件，不是可配单设备——配件另按「{bare} N 根」单列一行；要配主机请补一句「N 台交换机，每台 N 个电口 / N 个光口」"
            ));
        }
        // round 456（review 454 第 3 条）：客户写了「5 台接入交换机」却被回「既没说端口，也没说无线」——
        // 他明明说了设备和台数，缺的只是端口数。拒答没问题，说错话才是问题。
        // round 644（T28 r67 观察项）：网关也归这一支——`不需要网关 2台` / `严禁网关 2台` /
        // `不需要无线网关 2台` 原来落到通用「没说无线还是有线」的提示，答非所问。
        if title.contains("交换机")
            || title.contains("路由器")
            || title.contains("防火墙")
            || title.contains("网关")
        {
            // 台数取「台」前面那串数字（`共 5 台` / `5 台交换机` / `两台` 都认）。
            // round 460：这里原来自己抄了一份「只认阿拉伯数字」的扫描，`交换机 两台` 于是一直回
            // 「你写了 这台交换机」；改成和 qty 同一个实现，中文数字也认。
            // round 460：取不到台数就别硬说「这台」——「你写了交换机，但没写要几个口」更直白，
            // 也不会在客户写了 2 台时冒出单数。
            // 没写台数就只写设备名（`你写了交换机`），写了台数才拼「2 台交换机」——
            // 直接用 `"你写了 {qty}{what}"` 会在空台数时留下「你写了 交换机」这种多出来的空格。

            let what = if title.contains("交换机") {
                "交换机"
            } else if title.contains("路由器") {
                "路由器"
            } else if title.contains("防火墙") {
                "防火墙"
            } else {
                "网关"
            };
            // round 462（review 461 P2-461-1）：台数只从**这台设备自己那一段**取。
            // 拿全句台数配这台设备名，`30 台无线AP楼，2 台交换机` 会被写成「你写了 30 台交换机」。
            let qty = qty_of_device(&title, what)
                .map(|v| format!("{v} 台"))
                .unwrap_or_default();
            let subject = if qty.is_empty() {
                what.to_string()
            } else {
                format!(" {qty}{what}")
            };
            let load = match terminal_qty_watts(&title) {
                (Some(q), Some(w)) => format!(
                    "；（受电终端 {q} 台 × {w} W = {:.0} W 的 PoE 需求先记下了）",
                    q as f64 * w
                ),
                (Some(q), None) => format!("；（受电终端 {q} 台先记下了）"),
                _ => String::new(),
            };
            // round 607（T28 r12 挂账 2）：写的是「光纤跳线 / 配线架 / 收发器」时，
            // 上面那句「你没写要几个口」就是答错题——客户写了 24，只是那 24 是线材不是端口。
            // round 614（T28 R19-1）：引用**未抹除的原话**——抹除后的 title 里数字已经没了，
            // 照它引用会把「48口LC光纤配线架」写成「口LC光纤配线架」，等于替客户改了字。
            if let Some((w, bare)) = fiber_accessory_word(title_raw) {
                let shown = fiber_accessory_shown(title_raw, &w);
                return Err(format!(
                    "你写的「{shown}」是耗材/配件，不是端口需求——引擎不拿这个数去选机型。要配交换机请补一句「每台 N 个电口 / N 个光口」，配件另按「{bare} N 根」单列一行{load}"
                ));
            }
            let negated_subject = [("防火墙", "firewall"), ("路由器", "gateway"), ("网关", "gateway")]
                .iter()
                .any(|(w, c)| what == *w && device_clause_class(&title) != Some(*c));
            if negated_subject
                && ["不", "禁", "勿", "没", "无", "免", "排除", "拒绝", "放弃"]
                    .iter()
                    .any(|k| title.contains(k))
            {
                return Err(format!(
                    "你这句话里没有要采购{what}——若要配交换机等其他设备，请补一句「N 台交换机，每台 N 个电口 / N 个光口」"
                ));
            }
            if what == "网关" && qty.is_empty() {
                return Err(
                    "你写了网关，但没写要几台——补一句「N 台网关」就能配；若只是要出口路由这一类，写「1 台网关」也行"
                        .into(),
                );
            }
            return Err(format!(
                "你写了{subject}，但没写要几个口——补一句「24 个电口 / 8 个光口」就能配；若只是要这批机器、端口由现场定，写「按 XX 口」或直接说型号也行{load}"
            ));
        }
        // round 465（review 464 P3，旧账）：`AP 几个口` 被回「既没说端口，也没说无线」——
        // 客户问的就是端口，这句自相矛盾。按「说了哪一半」分别作答。
        if ap_word(title) || title.contains("无线") {
            return Err(
                "你写了要 AP / 无线，但没写几台（也没写几个点位）——补一句「N 台 AP」或「N 个房间」就能配；若要指定端口，再写「每台 N 个电口 / 光口」"
                    .into(),
            );
        }
        if title.contains("口") {
            return Err(
                "你写了要几个口，但没写这些口是什么设备上的、要几台——补一句「N 台交换机，每台 N 个电口」就能配"
                    .into(),
            );
        }
        if let Some(load) = terminal_load_summary(title) {
            return Err(format!(
                "{load}——要配的是这些终端背后的交换机：补一句「N 台 PoE 交换机，每台 N 个电口」就行"
            ));
        }
        return Err("没能从这段话里定出要配什么（既没说端口，也没说无线）".into());
    }

    let mut out = json!({
        "title": title,
        "lines": lines,
    });
    if let Some(s) = &n.scene {
        out["context"] = json!({"scene": s});
    }
    if n.modules_full {
        let mut ctx = out["context"].clone();
        if !ctx.is_object() {
            ctx = json!({});
        }
        ctx["modules"] = json!("full");
        out["context"] = ctx;
    }
    if n.no_poe {
        let mut ctx = out["context"].clone();
        if !ctx.is_object() {
            ctx = json!({});
        }
        ctx["poe"] = json!("false");
        out["context"] = ctx;
    }
    if !out_of_scope.is_empty() {
        // 库外物料单列，不参与选型、不参与自洽判定（D-024），但必须出现在结果里
        out["out_of_scope"] = json!(out_of_scope);
    }
    // round 515（T28 P2-502-2）：解析阶段的软提示原来只打屏（`explain` 的「还需要问客户」）、
    // 不进需求 JSON，交付页于是看不到。`三十多个信息点` 就是典型：值按 ≥30 起算是对的，
    // 但「这是区间说法、请确认」这句一句都没带下去。
    // 现在把 `n.unsure` 里的解析软提示一起收进 `parse_notes`，并且**无条件**写这个字段
    // （空就写空数组，D-524 的口径：分得清「本来没提示」和「提示丢了」）。
    let mut notes: Vec<String> = Vec::new();
    for u in &n.unsure {
        if !notes.contains(u) {
            notes.push(u.clone());
        }
    }
    if !n.high_speed.is_empty()
        || !n.high_speed_copper.is_empty()
        || n.two_five_fiber > 0
        || n.copper_contra
        || two_five_copper.is_some()
        || standby_single
        || rate_leading.is_some()
        // round 452：AP 只写端口没写台数也要出声——这个「1 台」是占位，会带出「不用配 AC」的结论。
        || ap_only_line_used
        // round 453：逗号连写被拆成两段，也要在结果页说一句。
        || comma_split
        // round 464：句尾只有台数的段被丢掉时也要出声。
        || tail_qty_note.is_some()
        // round 465：AP 只写电口、没写台数时的占位也要出声。
        || ap_copper_placeholder
    {
        // D-539：解析窗口的提示原来进不了结果页（D-523 同一个坑）。
        // 高速光口配不出来必须写在交付页上，否则客户按方案施工会当场缺口。
        for (rate, cnt) in &n.high_speed {
            notes.push(format!(
                "{cnt} 个 {rate} 光口：解析层没有这一档速率的判定槽位，未建约束、未配；已计入缺口（库里有货请人工核），{}",
                high_speed_advice(rate)
            ));
        }
        for (rate, cnt) in &n.high_speed_copper {
            notes.push(format!(
                "{cnt} 个 {rate} 电口：产品库里没有 {rate} 电口槽位，已按普通电口计入（**速率不足**：普通电口跑不到 {rate}），下单前须人工核或换型号池"
            ));
        }
        // round 601：2.5G 光口这句在 `note_two_five_fiber` 那边已经无条件进 `n.unsure`，
        // 这里再写一遍会在交付页出现两条同义提示（`8个2.5G光口` 实测就是两条）。
        if let Some(cnt) = two_five_copper {
            notes.push(format!(
                "「{}」里那 {cnt} 个 2.5G 电口只按「电口总数」算进去了、**速率没卡**——\
                 2.5G 这一栏目前只入库、没接判定（要卡得先拍板）；要保证真 2.5G 口，请人工核型号",
                title
            ));
        }
        if let Some((rate, cnt)) = &rate_leading {
            notes.push(format!(
                "需求里的「{rate}口 {cnt}个」：字面是「{cnt} 个 {rate} 口」，但解析层把 {rate} 读成了口数，                 可能与后面的口数加了两遍；库里没有 {rate} 速率槽位，请改写成「{cnt} 个 {rate} 口」或删掉重复那一段再出一版"
            ));
        }
        if standby_single {
            notes.push(
                "需求写了主备，但只写了 1 台——主备至少要两台，已按 1 台出，请确认是否补第二台"
                    .to_string(),
            );
        }
        // round 452（review 451 P3）：「AP 要 4 个千兆光口」没写台数，我按 1 台占位；
        // 结果页那句「本方案 1 台 AP，不到 100 台，所以不配控制器」把编出来的 1 台当事实用了。
        // 不改默认（拒出方案更糟，这种写法太常见），但必须让客户看见这个 1 是占位。
        if ap_only_line_used {
            notes.push(
                "这一层只写了 AP 要几个口，**没写几台**——已按 1 台占位算价；请补「N 台」或按现场点位核，台数变了无线管理（要不要 AC）的结论也会变"
                    .to_string(),
            );
        }
        if comma_split {
            notes.push(
                "这句原话用逗号连写了两种设备（一边说口、一边说台数），已按两段分别算——若本来就指同一样东西，请改成一句重出"
                    .to_string(),
            );
        }
        if n.copper_contra {
            notes.push(
                "需求里出现「BASE-T（网线标准）＋ 光口/SFP」：这是自相矛盾的写法，BASE-T 只能走网线，光纤那边是 BASE-SR / BASE-LR。这一段按**电口**记，若客户真要光口，请改写成「万兆光口」或「10GBASE-SR」再出一版"
                    .to_string(),
            );
        }
        if ap_copper_placeholder {
            let (cu, _) = sum_ports(title);
            notes.push(format!(
                "这句只写了 AP 和 {cu} 个电口，没写几台、也没写是哪台交换机——已按 1 台 {cu} 口交换机（接 AP 用）出价；一台 AP 只有 1～2 个网口，{cu} 口不是 AP 的口。若现场是一次装好几台，请写「N 台 {cu} 口交换机」后重出"
            ));
        }
        if let Some(t) = &tail_qty_note {
            notes.push(t.clone());
        }
    }
    // round 607（T28 r12 挂账 2）：光纤跳线 / 配线架 / 收发器这类配件已在 `ports_in` 里跳过，
    // 不能静默——统一说一句，客户才知道那几个数字去哪了。
    if let Some((w, _)) = fiber_accessory_word(title) {
        let shown = fiber_accessory_shown(title, &w);
        notes.push(format!(
            "「{shown}」是耗材/配件，不是端口需求——已不计入端口数（配主机时随附；若要单独采购请另列一行说明数量）"
        ));
    }
    {
        let mut uniq: Vec<String> = Vec::new();
        for x in notes.drain(..) {
            if !uniq.contains(&x) {
                uniq.push(x);
            }
        }
        // round 548（T28 P3-542-1）：`＠未挂：` 开头的提示是「口数没挂到任何设备上」，
        // 除了在解析提示里说，还要结构化带进 `unattached_ports`——方案页的缺口区
        // 要能列出来，否则客户翻到报价页只会觉得那 24 口不翼而飞。
        let (un, rest): (Vec<String>, Vec<String>) =
            uniq.into_iter().partition(|n| n.starts_with("＠未挂："));
        out["parse_notes"] = json!(rest);
        if !un.is_empty() {
            out["unattached_ports"] = json!(un
                .into_iter()
                .map(|n| n.trim_start_matches("＠未挂：").to_string())
                .collect::<Vec<_>>());
        }
    }
    if n.poe {
        // 摄像头按常见 8W 估：这是假设，必须标出来，否则会被当成客户说的。
        // D-490：原来用 `n.ports`（端口数）当摄像头台数，语义完全不同——
        // 「60 个网口」会算成 60 台摄像头。现在只认真正的摄像头台数。
        // D-545：反向入口。需求里明说要全光/PON/易光，就把它标出来，让引擎放易光族进候选池。
        // 不做这条，族隔离就是单向的：以太网单挡住了易光，全光单却一台也配不出来
        // （round 190 实测：一份标题写「全光PON组网：OLT 1 台、ONU 32 台」的需求，OLT 层「可选 0」）。
        // 原文在 `Nlq` 里不留全文，所以按「识别结果 + 标题」判：PON 词命中、或标题/命中词里有
        // 全光 / 易光 / 分光。宁可这里宽一点——放宽的只是「允许易光族参与」，易光本身仍要过
        // 全部硬约束和自洽校验，不会因为宽判而乱配。
        let kw = crate::plan::OPTICAL_DEMAND_KEYWORDS;
        let optical_word = kw.iter().any(|k| title.contains(k))
            || n.hits.iter().any(|h| kw.iter().any(|k| h.value.contains(k)));
        if n.pon || optical_word {
            out["optical"] = json!(true);
        }
        // 利旧（D-549）：全光单默认全用易光，以太网设备只作备选。
        // 只有客户原网络已有以太网设备、要沿用，才允许以太网产品在易光有货的层里参与竞争。
        // 识别不出来也照样跑（默认不掺以太网），所以这里宁可窄一点——宽判会把「以太网方案」
        // 误当成利旧单，等于又放开了混用。
        let legacy_kw = ["利旧", "沿用现有", "已有以太网", "原有以太网", "原有设备继续用"];
        if legacy_kw.iter().any(|k| title.contains(k)) {
            out["legacy_ethernet"] = json!(true);
        }
        let cams = n.cameras.unwrap_or(0) as f64;
        // round 579：客户自己写了「20 台摄像头，每台 8 W」——用他给的数，不套 8 W 假设；
        // 原来这种句子负载是空的，PoE 预算环节只能说「型号参数里没有受电功率」。
        let (tq, tw) = terminal_qty_watts(title);
        if out.get("poe_load_w").is_none() {
            if let (Some(q), Some(w)) = (tq, tw) {
                out["poe_load_w"] = json!(q as f64 * w);
                let mut ctx = out["context"].clone();
                if !ctx.is_object() {
                    ctx = json!({});
                }
                ctx["poe_load_basis"] = json!("stated_per_unit_w");
                out["context"] = ctx;
            }
        }
        if cams > 0.0 {
            out["poe_load_w"] = json!(cams * 8.0);
            let mut ctx = out["context"].clone();
            if !ctx.is_object() {
                ctx = json!({});
            }
            ctx["poe_load_basis"] = json!("assumed_8w_per_camera");
            out["context"] = ctx;
        }
    }
    Ok(out)
}

/// round 584：带拒答原因出的核对清单——两段话不许自相矛盾。
/// `交换机6台` 这类只写台数、没写端口的句子 `hits` 是空的，清单会说「没有认出任何可配单的信息」，
/// 而拒答那句话又说「你写了 6 台交换机」；客户会以为引擎前后打架。
pub fn explain_after_refusal(n: &Nlq, err: &str) -> String {
    let mut s = explain(n);
    // round 647（T28 r71 BLOCK）：Err 末尾可能附有「· 「…」…已跳过」尾注，里面引用了原句的
    // 「N 台」；摘要判定只看拒答正文首段，别把尾注里的台数当成客户写了台数。
    let err_head = err.split("\n· ").next().unwrap_or(err);
    // round 609（T28 R14-1）：原来只认「你写了」四个字，配件那句写的是「你写**的**」，
    // 一字之差守卫不成立，同一页于是又说「没有认出任何可配单的信息」。口径不该靠一个字撑着。
    if s.contains("没有认出任何可配单的信息") {
        if err_head.contains("配件") {
            // 配件拒答：认出的确实是数字，但它说的是耗材，别再说「没认出任何东西」。
            s = s.replace(
                "· 这段需求里没有认出任何可配单的信息\n",
                "· 认出了你写的那些数字，但它们说的是耗材/配件、不算端口需求——下面是还差什么\n",
            );
        } else if err_head.contains("你写") {
            // round 645（T28 r68 观察项）：`需要网关` 这类「没写台数」的拒答，上面别再
            // 说「认出了设备类型和台数」——台数根本没写，前后两句自相矛盾。
            // round 646（T28 r69 观察项）：`需要交换机/需要防火墙/需要路由器` 同样没写台数，
            // 拒答停在「没写要几个口」，首行也不能说认出了台数。
            let line = if err_head.contains("没写要几台") {
                "· 认出了设备类型，但没写台数——下面是还差什么\n"
            } else if err_head.contains("没写要几个口") && !err_head.contains(" 台") {
                "· 认出了设备类型，但没写端口/规格——下面是还差什么\n"
            } else {
                "· 认出了设备类型和台数，但端口/规格不够定型号——下面是还差什么\n"
            };
            s = s.replace("· 这段需求里没有认出任何可配单的信息\n", line);
        }
    }
    s
}

/// round 648（T28 r72 观察项）：成功路径的核对清单——摘句后按 1 台占位的网关句
///（`不需要防火墙 2 台，需要网关`）`digest` 本身 hits 为空，`explain` 会说「没有认出任何可配单的信息」，
/// 但需求 JSON 已经建出 gateway×1；首行要承认设备类型并说明占位。
pub fn explain_for_demand(n: &Nlq, v: &serde_json::Value) -> String {
    let mut s = explain(n);
    let has_lines = v
        .get("lines")
        .and_then(|x| x.as_array())
        .is_some_and(|a| !a.is_empty());
    if has_lines && s.contains("· 这段需求里没有认出任何可配单的信息\n") {
        let placeholder = v
            .get("parse_notes")
            .and_then(|x| x.as_array())
            .is_some_and(|a| {
                a.iter()
                    .any(|x| x.as_str().is_some_and(|t| t.contains("按 1 台占位")))
            });
        let line = if placeholder {
            "· 认出了设备类型，但没写台数，已按 1 台占位——下面是还差什么\n"
        } else {
            "· 认出了设备类型，已按清单建层——下面是还差什么\n"
        };
        s = s.replace("· 这段需求里没有认出任何可配单的信息\n", line);
    }
    s
}

/// 给人看的核对清单。用户看这个决定「是不是我要的」，比看 JSON 快。
pub fn explain(n: &Nlq) -> String {
    let mut s = String::new();
    if n.hits.is_empty() {
        s.push_str("· 这段需求里没有认出任何可配单的信息\n");
    }
    for h in &n.hits {
        s.push_str(&format!(
            "· {} = {}（{}：{}）\n",
            h.slot,
            h.value,
            if h.how == "stated" { "原话" } else { "按常识推的" },
            h.evidence
        ));
    }
    if !n.unsure.is_empty() {
        s.push_str("\n还需要问客户：\n");
        for u in &n.unsure {
            s.push_str(&format!("· {u}\n"));
        }
    }
    s
}

/// 抽「关键词后面紧跟的那个数」，用于招标单写死的资质指标：
///   `交换容量≥598Gbps` / `包转发率≥222Mpps` / `交换容量：1.2Tbps`
/// 中间只允许符号与空白（≥ > = : 空格），夹了别的字就认为不是这个写法，返回 None——
/// 宁可不出约束，也不许把「支持 100 条静态路由」这种描述当成容量。
fn value_after(seg: &str, key: &str) -> Option<f32> {
    let pos = seg.find(key)?;
    let tail: Vec<char> = seg[pos + key.len()..].chars().collect();
    let mut i = 0usize;
    while i < tail.len() && i < 8 {
        let c = tail[i];
        if c.is_ascii_digit() {
            break;
        }
        if !matches!(c, '≥' | '>' | '=' | ':' | '：' | ' ' | '\u{3000}' | '约' | '不' | '小' | '低' | '于') {
            return None;
        }
        i += 1;
    }
    if i >= tail.len() || !tail[i].is_ascii_digit() {
        return None;
    }
    let mut num = String::new();
    while i < tail.len() && (tail[i].is_ascii_digit() || tail[i] == '.') {
        num.push(tail[i]);
        i += 1;
    }
    let mut v: f32 = num.parse().ok()?;
    // 单位：紧跟 t/T 开头就是 Tbps，换算成 Gbps
    let unit: String = tail[i.min(tail.len())..(i + 4).min(tail.len())].iter().collect();
    let unit_l = unit.to_ascii_lowercase();
    // 单位必须精确判断：`Mpps` 是包转发率（包/秒），不是 Mbps；
    // 用 starts_with('m') 会把「222Mpps」除成 0.222，等于把要求降低了 1000 倍。
    if unit_l.starts_with("tbps") || unit_l.starts_with("tb/") {
        // 1Tbps = 1000Gbps（厂商按十进制标）；用 1024 会和机箱侧差出 2.4%，
        // 让「76.8Tbps 的机箱」满足不了「76.8Tbps 的需求」
        v *= 1000.0;
    } else if unit_l.starts_with("mbps") || unit_l.starts_with("mb/") {
        v /= 1000.0;
    }
    (v > 0.0).then_some(v)
}

/// D-483：招标单的「≥24 个千兆 SFP，≥8 个万兆 SFP+」。
/// 这两项都是**光口**，而 `digest` 原来只认「个口」，把 24 个 SFP 当成 24 个电口，
/// 于是要求 24 个光口的核心交换机被塞进一台 24 电口的接入机。
/// 返回 (千兆光口下限, 万兆光口下限)。

fn sfp_ports(seg: &str) -> (Option<u32>, Option<u32>) {
    let __m = mask_copper_rate(seg);
    let seg: &str = &__m;
    let b: Vec<char> = seg.chars().collect();
    let mut gig: Option<u32> = None;
    let mut ten: Option<u32> = None;
    let mut i = 0usize;
    while i + 2 < b.len() {
        if !(b[i] == 'S' && b[i + 1] == 'F' && b[i + 2] == 'P') {
            i += 1;
            continue;
        }
        // 数字可能在 SFP **前面**（「4 个 1G SFP」），也可能在**后面**
        // （「SFP+端口≥4」「SFP 光口 4 个」——案例 3 就是这种写法）。
        // 只认前面的时候，后半句的「≥4」整句丢掉，最后选了个没有光口的 520 元交换机。
        let mut num: Option<u32> = None;
        let mut from_front = false;
        let mut j = i;
        let mut steps = 0usize;
        while j > 0 && steps < 24 {
            j -= 1;
            let c = b[j];
            if c.is_ascii_digit() {
                let mut k = j;
                while k > 0 && b[k - 1].is_ascii_digit() {
                    k -= 1;
                }
                // 「10G」「1G」是速率，不是口数：跳过整个数字
                let nxt: String = b[(j + 1).min(b.len())..(j + 3).min(b.len())].iter().collect();
                if matches!(nxt.chars().next(), Some('G') | Some('M') | Some('g') | Some('m')) {
                    steps += 1;
                    j = k;
                    continue;
                }
                num = b[k..=j].iter().collect::<String>().parse::<u32>().ok();
                from_front = true;
                break;
            }
            if !matches!(
                c,
                '个' | '口' | '≥' | '>' | '=' | ' ' | '+' | '×' | '*' | '兆' | '千' | '万'
                    | '/' | '-' | '、' | '，' | ','
            ) && !c.is_ascii_alphabetic()
            {
                break; // 中间夹着实词就不是「数量 SFP」的写法
            }
            steps += 1;
        }
        if num.is_none() {
            num = count_after_sfp(&b, i + 3);
        }
        if let Some(n) = num.filter(|n| *n > 0) {
            // 速率判定：SFP+ 是万兆；前面窗口里有 10G/万兆 也是万兆；
            // 从前面扫到的沿用原口径（数字前面带「万」）。
            let plus = b.get(i + 3) == Some(&'+');
            // D-495：窗口从 20 收到 8——「10G上行1G下行 千兆SFP光口≥24」里的 10G 是
            // **上联链路速率**，不是这个光口的速率；窗口放宽到 20 会把它判成万兆。
            let win: String = b[i.saturating_sub(8)..i].iter().collect();
            let is_ten = plus
                || win.contains("10G")
                || win.contains("10g")
                || win.contains("万兆");
            let pre_wan = if from_front {
                let stop = i;
                let back: String = b[stop.saturating_sub(14)..stop].iter().collect();
                back.contains('万')
            } else {
                false
            };
            if is_ten || pre_wan {
                ten = Some(ten.map_or(n, |m: u32| m.max(n)));
            } else {
                gig = Some(gig.map_or(n, |m: u32| m.max(n)));
            }
        }
        i += 3;
    }
    (gig, ten)
}

/// SFP 后面的数量：「SFP+端口≥4」「SFP 光口 4 个」「SFP ×2」。
/// 只跳过连词符号与「端口/光口/个」，遇到别的实词就停——否则
/// 「SFP+；GE/10GE 自适应」会把后面某层的数字抓过来当光口数。
/// P2-357-1（round 360）：介质词后面那个数字**是不是口数**。
/// `2.5G SFP 48台` 的 48 是整机台数、`SFP+ 2块` 是板卡数——不是口数。
/// 只有紧接「台 / 块 / 套 / 条 / 层 / 人 / 间」时才否掉；「个」和「口」是口数单位，照收。
/// 数字后面跟的是不是**台数 / 数量**而不是口数。
///
/// P2-360-3：只看紧邻一个字符会漏两种写法——`48 台`（数字与量词之间有空格）、
/// `48 pcs`（英文量词）。先跳过空白，再看中文量词或英文单位。
fn count_unit_is_ports(b: &[char], end: usize) -> bool {
    let mut k = end;
    while k < b.len() && matches!(b[k], ' ' | '\u{3000}' | '\t') {
        k += 1;
    }
    if matches!(
        b.get(k).copied(),
        Some('台') | Some('块') | Some('套') | Some('条') | Some('层') | Some('人') | Some('间')
    ) {
        return false;
    }
    // 英文单位（大小写不敏感）：pcs / pc / set(s) / unit(s) / box(es)
    let mut e = k;
    while e < b.len() && b[e].is_ascii_alphabetic() && e - k < 8 {
        e += 1;
    }
    if e > k {
        let w: String = b[k..e].iter().collect::<String>().to_ascii_lowercase();
        if matches!(
            w.as_str(),
            "pcs" | "pc" | "set" | "sets" | "unit" | "units" | "box" | "boxes" | "p"
        ) {
            return false;
        }
    }
    true
}

fn count_after_sfp(b: &[char], from: usize) -> Option<u32> {
    const SKIP: &[char] = &[
        '+', ' ', '\u{3000}', '个', '口', '端', '光', '≥', '>', '=', ':', '：', '×', '*', '（', '）',
        '(', ')',
    ];
    let mut k = from;
    let mut steps = 0usize;
    while k < b.len() && steps < 16 {
        let c = b[k];
        if c.is_ascii_digit() {
            let nxt: String = b[(k + 1).min(b.len())..(k + 3).min(b.len())].iter().collect();
            if matches!(nxt.chars().next(), Some('G') | Some('M') | Some('g') | Some('m')) {
                k += 1;
                steps += 1;
                continue;
            }
            let mut e = k;
            while e < b.len() && b[e].is_ascii_digit() {
                e += 1;
            }
            // 48 台 / 2 块：台数不是口数（P2-357-1）
            if !count_unit_is_ports(b, e) {
                return None;
            }
            let s: String = b[k..e].iter().collect();
            return s.parse().ok();
        }
        if SKIP.contains(&c) || c.is_ascii_alphabetic() {
            k += 1;
            steps += 1;
            continue;
        }
        return None;
    }
    None
}

/// D-485：真实施工清单的写法是「吸顶AP | 台 | 3」，数字在名词**后面**。
/// `grab_num` 只认「3台AP」这种数字在前，于是案例 2 那种单子 AP 台数总是抓不到。
/// 规则收紧到：名词后 8 字符内出现数字，且数字后紧跟「台/个/套」，才算数。
fn num_after(text: &str, key: &str) -> Option<u32> {
    let b: Vec<char> = text.chars().collect();
    let k: Vec<char> = key.chars().collect();
    let mut sum = 0u32;
    let mut hit = false;
    let mut i = 0usize;
    while i + k.len() <= b.len() {
        // 型号名里也含 AP（EAP/RAP 之类），前面是字母的直接跳过，免得把型号数字当台数
        let prev_is_alpha = i > 0 && b[i - 1].is_ascii_alphabetic();
        if !prev_is_alpha && b[i..i + k.len()] == k[..] {
            let mut j = i + k.len();
            let mut steps = 0;
            while j < b.len() && steps < 8 {
                if b[j].is_ascii_digit() {
                    let mut n = String::new();
                    while j < b.len() && b[j].is_ascii_digit() {
                        n.push(b[j]);
                        j += 1;
                    }
                    // 数字和量词之间通常有空格：「AP 3 台」
                    let mut t = j;
                    while t < b.len() && (b[t] == ' ' || b[t] == '\u{3000}') {
                        t += 1;
                    }
                    let nxt: String = b[t..(t + 1).min(b.len())].iter().collect();
                    if nxt == "台" || nxt == "个" || nxt == "套" {
                        if let Ok(v) = n.parse::<u32>() {
                            if v > 0 {
                                sum += v;
                                hit = true;
                            }
                        }
                    }
                    break;
                }
                if !matches!(b[j], ' ' | '|' | '：' | ':' | '\t' | '，' | ',' | '\u{3000}') {
                    break;
                }
                j += 1;
                steps += 1;
            }
            i += k.len();
            continue;
        }
        i += 1;
    }
    hit.then_some(sum)
}

/// 抽「速率 1775Mbps」这类以 Mbps 计的指标（WiFi 整机速率）。
/// 与 `value_after` 不同：这里单位就是 Mbps，不要换算成 Gbps；写成 Gbps 时才乘 1000。
fn mbps_after(seg: &str, key: &str) -> Option<u32> {
    let pos = seg.find(key)?;
    let tail: Vec<char> = seg[pos + key.len()..].chars().collect();
    let mut i = 0usize;
    while i < tail.len() && i < 12 {
        if tail[i].is_ascii_digit() {
            break;
        }
        if !matches!(tail[i], '≥' | '>' | '=' | ':' | '：' | ' ' | '\u{3000}' | '约') {
            return None;
        }
        i += 1;
    }
    if i >= tail.len() || !tail[i].is_ascii_digit() {
        return None;
    }
    let mut num = String::new();
    while i < tail.len() && (tail[i].is_ascii_digit() || tail[i] == '.') {
        num.push(tail[i]);
        i += 1;
    }
    let mut v: f32 = num.parse().ok()?;
    let unit: String = tail[i.min(tail.len())..(i + 4).min(tail.len())].iter().collect();
    if unit.to_ascii_lowercase().starts_with('g') {
        v *= 1000.0;
    }
    (v > 0.0).then_some(v.round() as u32)
}

/// 异地组网是否走 SD-WAN（D-874，用户 2026-12-20 拍板）：
/// 没写「总部有公网 IP」、也没点名 IPsec VPN 时，跨门店/跨点组网优先按 SD-WAN 处理；
/// 明确写 SD-WAN 时一律按 SD-WAN。返回 true 后，规划层会给所有网关/路由行补 `sdwan >= 1` 硬约束。
pub fn wants_sdwan(text: &str) -> bool {
    let lower = text.to_lowercase();
    if lower.contains("sd-wan") || lower.contains("sdwan") {
        return true;
    }
    if lower.contains("ipsec") || text.contains("总部有公网") || text.contains("公网ip") || text.contains("公网 IP") {
        return false;
    }
    [
        "异地组网",
        "数据回传总部",
        "跨点组网",
        "多门店",
        "多个门店",
        "连锁店",
        "分支组网",
        "总部上墙",
    ]
    .iter()
    .any(|k| text.contains(k))
}

fn count_before_keyword(text: &str, keywords: &[&str]) -> Option<u32> {
    for kw in keywords {
        let mut from = 0usize;
        while let Some(rel) = text[from..].find(kw) {
            let pos = from + rel;
            let mut p = text[..pos].trim_end();
            for m in ["个", "家", "间", "处", "所", "座", "条"] {
                if let Some(x) = p.strip_suffix(m) {
                    p = x.trim_end();
                    break;
                }
            }
            let bytes = p.as_bytes();
            let mut i = bytes.len();
            while i > 0 && bytes[i - 1].is_ascii_digit() {
                i -= 1;
            }
            if i < bytes.len() {
                if let Ok(n) = p[i..].parse::<u32>() {
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
            let chars: Vec<char> = p.chars().collect();
            let mut j = chars.len();
            let mut got = false;
            while j > 0 && is_cn_num(chars[j - 1]) {
                j -= 1;
                got = true;
            }
            if got {
                let tail: String = chars[j..].iter().collect();
                if let Some(n) = cn_value(&tail) {
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
            from = pos + kw.len();
        }
    }
    None
}

fn per_site_camera_count(text: &str) -> Option<u32> {
    for m in [
        "每个地方",
        "每个门店",
        "每个店",
        "每一个门店",
        "每一家",
        "每家店",
        "每家",
        "每店",
        "每处",
        "每个分支",
        "各",
        "每个",
    ] {
        let mut from = 0usize;
        while let Some(rel) = text[from..].find(m) {
            let pos = from + rel;
            let tail = &text[pos + m.len()..];
            if let Some(n) = count_before_keyword(tail, &["摄像头", "摄像机", "监控摄像头"]) {
                return Some(n);
            }
            from = pos + m.len();
        }
    }
    None
}

pub struct MultiSiteCctv {
    pub stores: u32,
    pub cameras_per_store: u32,
    pub total_cameras: u32,
    pub demand: Value,
    pub human: String,
}

/// D-874：多门店组网 + 每店摄像头回传总部上墙的规则解析。
///
/// 例：「7个连锁店需要组网，每个地方7个摄像头需要在总部上墙」
/// 规则口径（用户已确认）：
/// - 门店：每店 1 台支持 SD-WAN 的网关 + 1 台 PoE 接入交换机（按每店摄像头数定 PoE 口数与 8W/路预算）；
/// - 总部：只 1 台支持 SD-WAN 的网关（按门店数 / 总摄像头数卡 SD-WAN 能力），不加汇聚交换机；
/// - 摄像头、NVR、硬盘、解码器、上墙大屏、线材机柜库内没有，单列「另需采购」；
/// - 未说明总部有公网 IP：按 SD-WAN 口径，不按普通 VPN 出口配。
pub fn multi_site_cctv_demand(text: &str) -> Option<MultiSiteCctv> {
    let stores = count_before_keyword(text, &["连锁店", "门店", "分店", "店铺", "网点"])?;
    let cameras_per_store = per_site_camera_count(text)?;
    multi_site_cctv_demand_with_counts(text, stores, cameras_per_store)
}

/// D-876：语义兜底与原句核对通过后的确定性建单入口。
/// 模型只提供候选数字；真正的门店数 / 每店摄像头数来自原句核对，
/// 行结构、槽位、硬约束与另需采购全部由这里固定生成，模型不写业务行。
pub fn multi_site_cctv_demand_with_counts(
    text: &str,
    stores: u32,
    cameras_per_store: u32,
) -> Option<MultiSiteCctv> {
    if crate::semantic::looks_like_local_only_cctv(text) {
        return None;
    }
    let total_cameras = stores.checked_mul(cameras_per_store)?;
    if stores == 0 || cameras_per_store == 0 || total_cameras == 0 {
        return None;
    }
    let per_store_poe_w = cameras_per_store * 8;
    let store_gw_label = "门店出口网关（SD-WAN，每店 1 台）";
    let store_sw_label = format!(
        "门店 PoE 接入交换机（每店 {} 路摄像头，按 8W/路 × {} = {}W 配）",
        cameras_per_store, cameras_per_store, per_store_poe_w
    );
    let hub_gw_label = "总部出口网关（SD-WAN，接 NVR / 解码器 / 办公，不另加汇聚交换机）";
    let lines = vec![
        json!({
            "label": store_gw_label,
            "class": "gateway",
            "qty": stores,
            "hard": [
                {"slot": "sdwan", "at_least": 1},
                {"slot": "sdwan_camera_endpoints", "at_least": cameras_per_store}
            ]
        }),
        json!({
            "label": store_sw_label,
            "class": "switch",
            "qty": stores,
            "hard": [
                {"slot": "copper_ports", "at_least": cameras_per_store + 1},
                {"slot": "poe", "at_least": cameras_per_store},
                {"slot": "poe_budget_w", "at_least": per_store_poe_w}
            ]
        }),
        json!({
            "label": hub_gw_label,
            "class": "gateway",
            "qty": 1,
            "hard": [
                {"slot": "sdwan", "at_least": 1},
                {"slot": "sdwan_branches", "at_least": stores},
                {"slot": "sdwan_camera_endpoints", "at_least": total_cameras}
            ]
        }),
    ];
    let out_of_scope = vec![
        format!(
            "摄像头 × {}（{} 个门店 × 每店 {} 个，每路按 8W 估算）",
            total_cameras, stores, cameras_per_store
        ),
        format!(
            "NVR（至少 {} 路接入，建议 64 路；支持总部上墙显示）",
            total_cameras
        ),
        "监控硬盘（按录像留存天数配置，装在 NVR 内）".to_string(),
        "解码器（总部上墙显示用）".to_string(),
        "上墙大屏 / 显示单元（总部监控中心）".to_string(),
        "网线 / 光纤 / 机柜等辅材".to_string(),
    ];
    let parse_notes = vec![
        format!(
            "识别为多门店组网：{} 个门店 × 每店 {} 个摄像头 = {} 路摄像头",
            stores, cameras_per_store, total_cameras
        ),
        format!(
            "异地组网未说明总部有公网 IP：按 SD-WAN 口径配支持 SD-WAN 的网关（门店 {} 台 + 总部 1 台）",
            stores
        ),
        format!(
            "每店摄像头按 8W/路估算：每店 {}W，店内 1 台 PoE 接入交换机按 ≥{} 个 PoE 口、≥{} 个电口、≥{}W PoE 功率选",
            per_store_poe_w,
            cameras_per_store,
            cameras_per_store + 1,
            per_store_poe_w
        ),
        "总部不加汇聚交换机：总部 1 台 SD-WAN 网关直接接 NVR / 解码器 / 办公网络；摄像头、NVR、硬盘、解码器、上墙大屏、线材机柜单列「另需采购」"
            .to_string(),
    ];
    let demand = json!({
        "title": text.trim(),
        "lines": lines,
        "context": {
            "need_sdwan": "true",
            "monitoring": "true",
            "multi_site_stores": stores.to_string(),
            "cameras_per_store": cameras_per_store.to_string(),
            "cameras_total": total_cameras.to_string()
        },
        "parse_notes": parse_notes,
        "out_of_scope": out_of_scope
    });
    let mut human = String::new();
    human.push_str(&format!(
        "【识别为多门店组网】{} 个门店 × 每店 {} 个摄像头 = {} 路摄像头\n",
        stores, cameras_per_store, total_cameras
    ));
    human.push_str(&format!("  · 门店出口网关（SD-WAN） × {}\n", stores));
    human.push_str(&format!("  · 门店 PoE 接入交换机（每店 {} 口） × {}\n", cameras_per_store + 1, stores));
    human.push_str("  · 总部出口网关（SD-WAN） × 1（不另加汇聚交换机）\n");
    human.push_str(&format!(
        "  · 另需采购（库里没有）：摄像头 × {}、NVR（≥{} 路）、监控硬盘、解码器、上墙大屏、网线 / 光纤 / 机柜等辅材\n",
        total_cameras, total_cameras
    ));
    Some(MultiSiteCctv {
        stores,
        cameras_per_store,
        total_cameras,
        demand,
        human,
    })
}

pub struct CrossSiteCctv {
    pub cameras: u32,
    pub demand: Value,
    pub human: String,
}

/// D-876 扩展：单分支（跨城 / 异地组网）摄像头回传的确定性建单入口。
/// 模型只给候选总路数与宽带速率；是否采信由 semantic.rs 的原句核对决定。
/// 行结构固定：分支出口网关 1 台 + 分支 PoE 接入交换机 1 台 + 总部/接收端出口网关 1 台（不另加汇聚交换机）。
pub fn cross_site_cctv_demand_with_counts(
    text: &str,
    cameras: u32,
    wan_mbps: Option<u32>,
    cameras_fuzzy: bool,
) -> Option<CrossSiteCctv> {
    if crate::semantic::looks_like_local_only_cctv(text) || cameras == 0 {
        return None;
    }
    let poe_w = cameras.checked_mul(8)?;
    let camera_desc = if cameras_fuzzy {
        format!("{} 路以上（原话「{}多个」，按 {} 路下限核对）", cameras, cameras, cameras)
    } else {
        format!("{} 路", cameras)
    };
    let sw_label = if cameras_fuzzy {
        format!("分支 PoE 接入交换机（按 {} 路下限配，按 8W/路 ≥{}W）", cameras, poe_w)
    } else {
        format!(
            "分支 PoE 接入交换机（{} 路摄像头，按 8W/路 × {} = {}W 配）",
            cameras, cameras, poe_w
        )
    };
    let mut branch_hard = vec![
        json!({"slot": "sdwan", "at_least": 1}),
        json!({"slot": "sdwan_camera_endpoints", "at_least": cameras}),
    ];
    let wan_note = match wan_mbps {
        Some(rate) => {
            let (slot, desc) = if rate <= 1_000 {
                ("copper_ports", "至少 1 个千兆电口")
            } else if rate <= 2_500 {
                ("copper_2_5g_ports", "至少 1 个 2.5G 电口")
            } else if rate <= 10_000 {
                ("fiber_10g_ports", "至少 1 个万兆光口")
            } else {
                ("fiber_40g_ports", "至少 1 个 40G 光口")
            };
            branch_hard.push(json!({"slot": slot, "at_least": 1}));
            format!(
                "原话写明摄像头侧宽带 {rate} Mbps：分支出口网关要求{desc}（按每条速率单独选端口，不按合计带宽升级）；深圳 / 接收端宽带原话未写，不设端口门槛"
            )
        }
        None => "原话没写宽带速率：分支出口网关不额外卡 WAN 端口档位".to_string(),
    };
    let lines = vec![
        json!({
            "label": "分支出口网关（SD-WAN，摄像头所在点 1 台）",
            "class": "gateway",
            "qty": 1,
            "hard": branch_hard
        }),
        json!({
            "label": sw_label,
            "class": "switch",
            "qty": 1,
            "hard": [
                {"slot": "copper_ports", "at_least": cameras + 1},
                {"slot": "poe", "at_least": cameras},
                {"slot": "poe_budget_w", "at_least": poe_w}
            ]
        }),
        json!({
            "label": "总部 / 接收端出口网关（SD-WAN，接 NVR / 解码器 / 办公，不另加汇聚交换机）",
            "class": "gateway",
            "qty": 1,
            "hard": [
                {"slot": "sdwan", "at_least": 1},
                {"slot": "sdwan_branches", "at_least": 1},
                {"slot": "sdwan_camera_endpoints", "at_least": cameras}
            ]
        }),
    ];
    let out_of_scope = vec![
        format!("摄像头 × {}（每路按 8W 估算 PoE 功率）", camera_desc),
        format!("NVR（至少 {} 路接入，建议 64 路；如需接收端上墙显示请一并确认）", cameras),
        "监控硬盘（按录像留存天数配置，装在 NVR 内）".to_string(),
        "解码器（如需在接收端上墙显示）".to_string(),
        "上墙大屏 / 显示单元（如需在接收端上墙显示）".to_string(),
        "网线 / 光纤 / 机柜等辅材".to_string(),
    ];
    let mut parse_notes = vec![
        format!("识别为单分支异地组网摄像头回传：摄像头 {}", camera_desc),
        wan_note,
        format!(
            "未说明总部 / 接收端有公网 IP：按 SD-WAN 口径，分支与接收端各 1 台支持 SD-WAN 的网关（分支需支持 ≥{} 路摄像头接入，接收端需支持 ≥1 个分支、≥{} 路摄像头）",
            cameras, cameras
        ),
        format!(
            "摄像头按 8W/路估算：合计 {}W；分支 1 台 PoE 接入交换机按 ≥{} 个 PoE 口、≥{} 个电口、≥{}W PoE 功率选",
            poe_w,
            cameras,
            cameras + 1,
            poe_w
        ),
        "总部 / 接收端不加汇聚交换机：接收端 1 台 SD-WAN 网关直接接 NVR / 解码器 / 办公网络；摄像头、NVR、硬盘、解码器、上墙大屏、线材机柜单列「另需采购」"
            .to_string(),
    ];
    if cameras_fuzzy {
        parse_notes.push(format!(
            "原话是模糊量（「{}多个」）：按 {} 路下限核对与配单；实际准确路数超过所配交换机可用端口时，需要按准确数量重算或加台",
            cameras, cameras
        ));
    }
    let mut ctx = serde_json::Map::new();
    ctx.insert("need_sdwan".into(), json!("true"));
    ctx.insert("monitoring".into(), json!("true"));
    ctx.insert("cross_site_cctv".into(), json!("true"));
    ctx.insert("cameras_total".into(), json!(cameras.to_string()));
    if let Some(rate) = wan_mbps {
        ctx.insert("source_wan_mbps".into(), json!(rate.to_string()));
    }
    let demand = json!({
        "title": text.trim(),
        "lines": lines,
        "context": ctx,
        "parse_notes": parse_notes,
        "out_of_scope": out_of_scope
    });
    let mut human = String::new();
    human.push_str(&format!(
        "【识别为单分支异地组网摄像头回传】摄像头 {}\n",
        camera_desc
    ));
    human.push_str("  · 分支出口网关（SD-WAN） × 1\n");
    if let Some(rate) = wan_mbps {
        human.push_str(&format!("  · 分支宽带 {} Mbps，按对应的 1 个 WAN 口卡分支网关\n", rate));
    }
    human.push_str(&format!(
        "  · 分支 PoE 接入交换机（≥{} 个 PoE 口 / ≥{} 个电口 / ≥{}W） × 1\n",
        cameras,
        cameras + 1,
        poe_w
    ));
    human.push_str("  · 总部 / 接收端出口网关（SD-WAN） × 1（不另加汇聚交换机）\n");
    human.push_str(&format!(
        "  · 另需采购（库里没有）：摄像头 × {}、NVR（≥{} 路）、监控硬盘、解码器 / 上墙大屏（如需上墙）、网线 / 光纤 / 机柜等辅材\n",
        camera_desc, cameras
    ));
    Some(CrossSiteCctv {
        cameras,
        demand,
        human,
    })
}

#[cfg(test)]
mod rate_word_probes {
    use super::*;

    /// round 187 对抗探针抓到的两条：速率词与介质词之间有空格、以及小数速率被当成口数。
    #[test]
    fn spaced_rate_word_and_decimal_rate_are_handled() {
        assert_eq!(bare_fiber_count("4 个 2.5GE 光口"), Some((0, 4)), "2.5GE 是速率，口数 4");
        // round 356（review 355 P3-1）：2.5G 的判定面**不动**（仍按千兆顶，等用户拍板），
        // 但必须能单独记出这个数，好让结果页明示「速率不足」。
        assert_eq!(two_point_five_fiber_count("4 个 2.5GE 光口"), 4);
        assert_eq!(copper_count_with_rate("24 个 2.5G 电口"), Some(24), "2.5G 是速率，口数 24");
        assert_eq!(copper_count_with_rate("24个GE电口"), Some(24));
    }

    #[test]
    fn room_space_multiplier_handles_buildings_floors_rooms() {
        let (total, desc) = room_space_multiplier("3栋公寓楼，每栋7层，每层6个房间无线网络覆盖").expect("应相乘");
        assert_eq!(total, 126);
        assert!(desc.contains("126"));
        let d = digest("3栋公寓楼，每栋7层，每层6个房间无线网络覆盖");
        assert_eq!(d.rooms, Some(126), "不能只抓每层 6 间");
        assert_eq!(d.aps, Some(126), "每间 1 台 AP 应为 126 台");
        let (total_cn, _) = room_space_multiplier("三栋公寓楼，每栋7层，每层6个房间无线网络覆盖").expect("中文栋数也应相乘");
        assert_eq!(total_cn, 126);
        assert_eq!(room_space_multiplier("每层6个房间无线覆盖"), None, "没写层数不擅自放大");
        // 省略「每栋」：3 栋 + 7 层 + 每层 6 间仍应乘出 126，不能只算 7×6=42。
        let (omitted, _) = room_space_multiplier("3栋公寓楼，7层，每层6个房间无线覆盖")
            .expect("省略每栋也应相乘");
        assert_eq!(omitted, 126);
        let (one_sentence, _) = room_space_multiplier("3栋7层每层6个房间无线覆盖")
            .expect("一句话写法也应相乘");
        assert_eq!(one_sentence, 126);
        let (total_floors, _) = room_space_multiplier("3栋公寓楼共7层，每层6个房间无线覆盖")
            .expect("共7层按总层数");
        assert_eq!(total_floors, 42, "写了「共7层」不能再乘栋数");
        let d_omitted = digest("3栋公寓楼，7层，每层6个房间无线覆盖");
        assert_eq!(d_omitted.rooms, Some(126));
        assert_eq!(d_omitted.aps, Some(126));
        assert!(d_omitted.ap_is_panel);
    }

    #[test]
    fn wireless_plan_phrase_is_not_ap_quantity() {
        // 「做一个无线覆盖方案」的「一个无线」不是 1 台 AP，必须走房间数推导 126 台面板 AP。
        let d = digest("3栋公寓楼，每栋7层，每层6个房间做一个无线覆盖方案");
        assert_eq!(d.rooms, Some(126));
        assert_eq!(d.aps, Some(126));
        assert!(d.ap_is_panel);
        // 明确写了 AP 台数仍按原话，不受排除短语影响。
        let d2 = digest("办公楼需要2台无线AP，做一个无线覆盖方案");
        assert_eq!(d2.aps, Some(2));
        assert!(!d2.ap_is_panel);
    }
    #[test]
    fn compact_fiber_copper_pair_expands_to_kou_ports() {
        assert_eq!(
            rewrite_plus_port_spec("24光24电核心交换机1台"),
            "24光口24电口核心交换机1台"
        );
        assert_eq!(
            rewrite_plus_port_spec("24光+24电核心交换机1台"),
            "24光口+24电口核心交换机1台"
        );
        assert_eq!(
            rewrite_plus_port_spec("24电24光核心交换机1台"),
            "24电口24光口核心交换机1台"
        );
        // 已经是标准写法不重复补，非端口词不误补
        assert_eq!(rewrite_plus_port_spec("24光口24电口核心交换机"), "24光口24电口核心交换机");
        assert_eq!(rewrite_plus_port_spec("24光模块交换机"), "24光模块交换机");
        assert_eq!(rewrite_plus_port_spec("24电源交换机"), "24电源交换机");
    }

}




