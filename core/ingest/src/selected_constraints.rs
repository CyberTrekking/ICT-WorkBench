//! 用户 2026-12-23 在「官网参数归类与引擎约束盘点」中选定的官网参数约束（D-900）。
//! 自动生成自 `config/selected-param-constraints.json`，请改配置后重生成，不要手改本文件。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy { Hard, Soft }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind { Bool, Count, DistanceM, PowerW, SpeedMbps, SpeedGbps }

#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub slot: &'static str,
    pub label: &'static str,
    pub policy: Policy,
    pub kind: ValueKind,
    pub aliases: &'static [&'static str],
}

pub const ENTRIES: &[Entry] = &[
    Entry { slot: "cap_p0977", label: "IPTV", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["iptv"] },
    Entry { slot: "cap_p0982", label: "电视投屏", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["电视投屏"] },
    Entry { slot: "cap_p1041", label: "IPsec VPN", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["ipsecvpn"] },
    Entry { slot: "cap_p1043", label: "SSL VPN", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["sslvpn"] },
    Entry { slot: "cap_p1312", label: "无公网IP组网（IPv4/IPv6）", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["无公网ip组网（ipv4/ipv6）"] },
    Entry { slot: "cap_p1324", label: "最大用户数量", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["最大用户数量"] },
    Entry { slot: "cap_p1387", label: "防泄漏", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["防泄漏"] },
    Entry { slot: "cap_p1396", label: "防翻墙", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["防翻墙"] },
    Entry { slot: "cap_p1471", label: "无公网IP组网", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["无公网ip组网"] },
    Entry { slot: "cap_p1473", label: "智能流控", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["智能流控"] },
    Entry { slot: "cap_p1514", label: "行为管理", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["行为管理"] },
    Entry { slot: "cap_p2757", label: "推荐桥接距离", policy: Policy::Hard, kind: ValueKind::DistanceM, aliases: &["推荐桥接距离"] },
    Entry { slot: "cap_p2760", label: "最大一对多桥接数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["最大一对多桥接数量"] },
    Entry { slot: "cap_p2808", label: "802.1X接入认证", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["802.1x接入认证"] },
    Entry { slot: "cap_p2876", label: "ARP容量", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["arp容量"] },
    Entry { slot: "cap_p2974", label: "ARP表容量", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["arp表容量"] },
    Entry { slot: "cap_p3062", label: "带宽叠加", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["带宽叠加"] },
    Entry { slot: "cap_p3516", label: "IPv6透传", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["ipv6透传"] },
    Entry { slot: "cap_p3520", label: "最大支持的AP数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["最大支持的ap数量"] },
    Entry { slot: "cap_p3523", label: "100G SFP光口", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["100gsfp光口"] },
    Entry { slot: "cap_p3524", label: "25G SFP光口", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["25gsfp光口"] },
    Entry { slot: "cap_p3544", label: "三层接口数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["三层接口数量"] },
    Entry { slot: "cap_p3551", label: "千兆PoE电口（受电）", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["千兆poe电口（受电）", "千兆poe电口"] },
    Entry { slot: "cap_p3553", label: "默认WAN口数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["默认wan口数量"] },
    Entry { slot: "cap_p3557", label: "2.5G PoE电口（受电）", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["2.5gpoe电口（受电）", "2.5gpoe电口"] },
    Entry { slot: "cap_p3563", label: "分光口数", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["分光口数"] },
    Entry { slot: "cap_p3576", label: "IPv4 PPPoE", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["ipv4pppoe"] },
    Entry { slot: "cap_p3577", label: "IPv6 PPPoE", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["ipv6pppoe"] },
    Entry { slot: "cap_p3581", label: "支持基于IPv4和IPv6链路探测", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持基于ipv4和ipv6链路探测"] },
    Entry { slot: "cap_p3587", label: "4G", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["4g"] },
    Entry { slot: "cap_p3600", label: "交换口数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["交换口数量"] },
    Entry { slot: "cap_p3601", label: "交换模式", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["交换模式"] },
    Entry { slot: "cap_p3603", label: "双线IPTV方案", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["双线iptv方案"] },
    Entry { slot: "cap_p3605", label: "固定LAN口数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["固定lan口数量"] },
    Entry { slot: "cap_p3606", label: "固定WAN口数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["固定wan口数量"] },
    Entry { slot: "cap_p3607", label: "支持LAN口聚合（旁路模式）", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持lan口聚合（旁路模式）"] },
    Entry { slot: "cap_p3608", label: "支持LAN口聚合（路由模式）", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持lan口聚合（路由模式）"] },
    Entry { slot: "cap_p3609", label: "支持LAN口聚合（透明模式）", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持lan口聚合（透明模式）"] },
    Entry { slot: "cap_p3610", label: "支持WAN口聚合（旁路模式）", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持wan口聚合（旁路模式）"] },
    Entry { slot: "cap_p3611", label: "支持WAN口聚合（路由模式）", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持wan口聚合（路由模式）"] },
    Entry { slot: "cap_p3612", label: "支持WAN口聚合（透明模式）", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持wan口聚合（透明模式）"] },
    Entry { slot: "cap_p3613", label: "支持蜂窝网络接口", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持蜂窝网络接口"] },
    Entry { slot: "cap_p3614", label: "支持配置双工、速率", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持配置双工、速率"] },
    Entry { slot: "cap_p3615", label: "整机IPv4地址容量 （总接口数量+整机Secondary IP数量）", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["整机ipv4地址容量（总接口数量+整机secondaryip数量）", "整机ipv4地址容量"] },
    Entry { slot: "cap_p3616", label: "整机IPv6地址容量 （总接口数量×2）", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["整机ipv6地址容量（总接口数量×2）", "整机ipv6地址容量"] },
    Entry { slot: "cap_p3619", label: "本地回环口数量", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["本地回环口数量"] },
    Entry { slot: "cap_p3620", label: "本地环回口", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["本地环回口"] },
    Entry { slot: "cap_p3621", label: "桥接口", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["桥接口"] },
    Entry { slot: "cap_p3622", label: "桥接口数量", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["桥接口数量"] },
    Entry { slot: "cap_p3628", label: "硬盘扩展模块", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["硬盘扩展模块"] },
    Entry { slot: "cap_p3630", label: "聚合口", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["聚合口"] },
    Entry { slot: "cap_p3631", label: "聚合口数量", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["聚合口数量"] },
    Entry { slot: "cap_p3636", label: "链路探测", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["链路探测"] },
    Entry { slot: "cap_p3641", label: "最大LAN口数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["最大lan口数量"] },
    Entry { slot: "cap_p3642", label: "LAN/WAN切换口数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["lan/wan切换口数量"] },
    Entry { slot: "cap_p3643", label: "LAN/WAN切换", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["lan/wan切换"] },
    Entry { slot: "cap_p3644", label: "PPPoE IPv6独立账号密码", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["pppoeipv6独立账号密码"] },
    Entry { slot: "cap_p3655", label: "2.5G SFP分光口", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["2.5gsfp分光口"] },
    Entry { slot: "cap_p3656", label: "2.5G SC光口类型", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["2.5gsc光口类型"] },
    Entry { slot: "cap_p3658", label: "SC光口发送功率", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["sc光口发送功率"] },
    Entry { slot: "cap_p3659", label: "SC光口接收功率", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["sc光口接收功率"] },
    Entry { slot: "cap_p3660", label: "分光口切换为全光口模式", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["分光口切换为全光口模式"] },
    Entry { slot: "cap_p3661", label: "千兆SC光口类型", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["千兆sc光口类型"] },
    Entry { slot: "cap_p3662", label: "默认LAN/WAN切换口数量", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["默认lan/wan切换口数量"] },
    Entry { slot: "cap_p3666", label: "风扇模块", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["风扇模块"] },
    Entry { slot: "cap_p3674", label: "支持100G接口", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持100g接口"] },
    Entry { slot: "cap_p3675", label: "支持100G降频40G使用", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持100g降频40g使用"] },
    Entry { slot: "cap_p3677", label: "支持25G接口", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["支持25g接口"] },
    Entry { slot: "cap_p3678", label: "支持25G接口兼容10G", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["支持25g接口兼容10g"] },
    Entry { slot: "cap_p3679", label: "支持40G口", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["支持40g口"] },
    Entry { slot: "cap_p3680", label: "支持40G接口拆分1分4口", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持40g接口拆分1分4口"] },
    Entry { slot: "cap_p3683", label: "最大VLAN数量", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["最大vlan数量"] },
    Entry { slot: "cap_p3684", label: "端口流控", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["端口流控"] },
    Entry { slot: "cap_p3699", label: "链路聚合", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["链路聚合"] },
    Entry { slot: "cap_p3740", label: "VLAN", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["vlan"] },
    Entry { slot: "cap_p3743", label: "PPPoE服务器", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["pppoe服务器"] },
    Entry { slot: "cap_p3748", label: "RLPP(环路保护协议)", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["rlpp(环路保护协议)"] },
    Entry { slot: "cap_p3754", label: "PPPoE", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["pppoe"] },
    Entry { slot: "cap_p3755", label: "单个物理接口的最大PPPoE拨号路数", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["单个物理接口的最大pppoe拨号路数"] },
    Entry { slot: "cap_p3756", label: "整机最大PPPoE拨入会话数 （PPPoE服务器与VPDN共用PPP规格）", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["整机最大pppoe拨入会话数（pppoe服务器与vpdn共用ppp规格）", "整机最大pppoe拨入会话数"] },
    Entry { slot: "cap_p3757", label: "整机最大PPPoE拨号路数", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["整机最大pppoe拨号路数"] },
    Entry { slot: "cap_p3759", label: "配置VLAN标签", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["配置vlan标签"] },
    Entry { slot: "cap_p3771", label: "自动聚合", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["自动聚合"] },
    Entry { slot: "cap_p3772", label: "链路检测", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["链路检测"] },
    Entry { slot: "cap_p3775", label: "端口模式（半/全双工切换）", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["端口模式（半/全双工切换）", "端口模式"] },
    Entry { slot: "cap_p3816", label: "万兆SFP+口，支持千兆光模块【包括千兆SFP和SFP-GT】", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["万兆sfp+口，支持千兆光模块【包括千兆sfp和sfp-gt】"] },
    Entry { slot: "cap_p3868", label: "万兆SFP", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["万兆sfp"] },
    Entry { slot: "cap_p3872", label: "千兆SFP", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["千兆sfp"] },
    Entry { slot: "cap_p3882", label: "2.5G光口", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["2.5g光口"] },
    Entry { slot: "cap_p3910", label: "100G光口", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["100g光口"] },
    Entry { slot: "cap_p3911", label: "25G光口", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["25g光口"] },
    Entry { slot: "cap_p3912", label: "40G光口", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["40g光口"] },
    Entry { slot: "cap_p3920", label: "PoF供电接口数", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["pof供电接口数"] },
    Entry { slot: "cap_p3924", label: "单口最大PoF输出功率", policy: Policy::Hard, kind: ValueKind::PowerW, aliases: &["单口最大pof输出功率"] },
    Entry { slot: "cap_p3983", label: "工作环境湿度", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["工作环境湿度"] },
    Entry { slot: "cap_p3989", label: "安装方式", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["安装方式"] },
    Entry { slot: "cap_p3996", label: "防雷", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["防雷"] },
    Entry { slot: "cap_p4000", label: "VCS(虚拟化)", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["vcs(虚拟化)"] },
    Entry { slot: "cap_p4003", label: "电源冗余", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["电源冗余"] },
    Entry { slot: "cap_p4006", label: "路由模式", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["路由模式"] },
    Entry { slot: "cap_p4048", label: "DHCP Server热备", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["dhcpserver热备"] },
    Entry { slot: "cap_p4049", label: "DHCP snooping热备", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["dhcpsnooping热备"] },
    Entry { slot: "cap_p4050", label: "LACP热备", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["lacp热备"] },
    Entry { slot: "cap_p4051", label: "LLDP热备", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["lldp热备"] },
    Entry { slot: "cap_p4052", label: "ND热备", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["nd热备"] },
    Entry { slot: "cap_p4053", label: "RLDP热备", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["rldp热备"] },
    Entry { slot: "cap_p4054", label: "STP热备", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["stp热备"] },
    Entry { slot: "cap_p4095", label: "温度", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["温度"] },
    Entry { slot: "cap_p4096", label: "湿度", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["湿度"] },
    Entry { slot: "cap_p4101", label: "堆叠", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["堆叠"] },
    Entry { slot: "cap_p4123", label: "支持10G PON光模块", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["支持10gpon光模块"] },
    Entry { slot: "cap_p4124", label: "支持1G PON光模块", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["支持1gpon光模块"] },
    Entry { slot: "cap_p4125", label: "支持2.5G PON光模块", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["支持2.5gpon光模块"] },
    Entry { slot: "cap_p4188", label: "支持1G速率", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持1g速率"] },
    Entry { slot: "cap_p4189", label: "支持2.5G速率", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持2.5g速率"] },
    Entry { slot: "cap_p4194", label: "支持配置1G速率", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持配置1g速率"] },
    Entry { slot: "cap_p4195", label: "支持配置2.5G速率", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["支持配置2.5g速率"] },
    Entry { slot: "cap_p4222", label: "推荐摄像头带机数", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["推荐摄像头带机数"] },
    Entry { slot: "cap_p4224", label: "支持终端数量", policy: Policy::Soft, kind: ValueKind::Count, aliases: &["支持终端数量"] },
    Entry { slot: "cap_p4239", label: "最大整机带终端数", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["最大整机带终端数"] },
    Entry { slot: "cap_p4242", label: "受电方式", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["受电方式"] },
    Entry { slot: "cap_p4243", label: "是否支持PoE", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["是否支持poe"] },
    Entry { slot: "cap_p4250", label: "推荐交换容量", policy: Policy::Soft, kind: ValueKind::SpeedGbps, aliases: &["推荐交换容量"] },
    Entry { slot: "cap_p4253", label: "电源防雷", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["电源防雷"] },
    Entry { slot: "cap_p4254", label: "端口防雷", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["端口防雷"] },
    Entry { slot: "cap_p4266", label: "内网并发用户数", policy: Policy::Hard, kind: ValueKind::Count, aliases: &["内网并发用户数"] },
    Entry { slot: "cap_p4267", label: "推荐接入带宽", policy: Policy::Hard, kind: ValueKind::SpeedMbps, aliases: &["推荐接入带宽"] },
    Entry { slot: "cap_p4276", label: "无线速率", policy: Policy::Soft, kind: ValueKind::SpeedMbps, aliases: &["无线速率"] },
    Entry { slot: "cap_p4278", label: "有线最大带宽", policy: Policy::Soft, kind: ValueKind::SpeedMbps, aliases: &["有线最大带宽"] },
    Entry { slot: "cap_p4279", label: "硬盘插槽", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["硬盘插槽"] },
    Entry { slot: "cap_p4282", label: "受电类型", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["受电类型"] },
    Entry { slot: "cap_p4285", label: "PoE供电标准", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["poe供电标准"] },
    Entry { slot: "cap_p4289", label: "本地供电", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["本地供电"] },
    Entry { slot: "cap_p4291", label: "电源", policy: Policy::Hard, kind: ValueKind::Bool, aliases: &["电源"] },
    Entry { slot: "cap_p4294", label: "永久PoE", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["永久poe"] },
    Entry { slot: "cap_p4295", label: "最大输入电压", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["最大输入电压"] },
    Entry { slot: "cap_p4296", label: "最大输入电流", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["最大输入电流"] },
    Entry { slot: "cap_p4297", label: "对外供电", policy: Policy::Soft, kind: ValueKind::Bool, aliases: &["对外供电"] },
];

pub fn find(slot: &str) -> Option<&'static Entry> { ENTRIES.iter().find(|e| e.slot == slot) }
pub fn is_selected(slot: &str) -> bool { find(slot).is_some() }
pub fn is_hard(slot: &str) -> bool { matches!(find(slot), Some(e) if e.policy == Policy::Hard) }
pub fn is_soft(slot: &str) -> bool { matches!(find(slot), Some(e) if e.policy == Policy::Soft) }
pub fn label(slot: &str) -> Option<&'static str> { find(slot).map(|e| e.label) }

/// 参数名去掉空白并转小写后只做**整格精确匹配**。
/// D-900 修正（R-30 复核 P0-1）：包含式匹配会让「电源功率」误命中「电源」、
/// 「最大整机带终端数」抢走既有 `client_capacity`；新参数只在既有别名表未命中时兜底，
/// 且只认完整参数名 / 完整别名，不再做包含式猜测。
pub fn slot_for_param_name(name: &str) -> Option<&'static str> {
    let n = name.chars().filter(|c| !c.is_whitespace()).flat_map(|c| c.to_lowercase()).collect::<String>();
    ENTRIES.iter().find(|e| e.aliases.iter().any(|a| *a == n)).map(|e| e.slot)
}

fn first_number(s: &str) -> Option<f64> {
    let bytes: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() || (bytes[i] == '-' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit()) {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == '.') { i += 1; }
            let raw: String = bytes[start..i].iter().collect();
            if let Ok(v) = raw.parse::<f64>() { return Some(v); }
        } else { i += 1; }
    }
    None
}

fn number_before_unit(s: &str, unit: &str) -> Option<f64> {
    let lower = s.to_lowercase();
    let pos = lower.find(unit)?;
    let chars: Vec<char> = lower[..pos].chars().collect();
    let mut i = chars.len();
    while i > 0 && chars[i - 1].is_whitespace() { i -= 1; }
    let end = i;
    while i > 0 && (chars[i - 1].is_ascii_digit() || chars[i - 1] == '.') { i -= 1; }
    if i == end { return None; }
    let raw: String = chars[i..end].iter().collect();
    raw.parse::<f64>().ok()
}

/// `N x 介质` 多段枚举求和：`1 x 千兆电口，4 x 2.5G电口` → 5。
fn sum_x_counts(s: &str) -> Option<f64> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    let mut sum = 0.0;
    let mut found = 0usize;
    while i < cs.len() {
        if cs[i].is_ascii_digit() {
            let start = i;
            i += 1;
            while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '.') { i += 1; }
            let raw: String = cs[start..i].iter().collect();
            let Ok(n) = raw.parse::<f64>() else { continue; };
            let mut j = i;
            while j < cs.len() && cs[j].is_whitespace() { j += 1; }
            if j < cs.len() && matches!(cs[j], 'x' | 'X' | '×' | '*') {
                sum += n;
                found += 1;
                i = j + 1;
                continue;
            }
        } else {
            i += 1;
        }
    }
    (found > 0).then_some(sum)
}

/// 严格布尔：只认明确的「支持 / 不支持 / 是 / 否 / 有 / 无 / 兼容」。
/// 硬约束不接受自由文本的「有值即 1」（R-11：派生存在性不能当 E1 参与硬淘汰）；
/// 软约束仍允许把有值视为「具备 / 参考」，但明确「无 / 非 / 无风扇」记 0。
fn parse_bool(s: &str, allow_existence: bool) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("na") || t.eq_ignore_ascii_case("n/a") { return None; }
    if t.contains("不支持") || t.contains("不兼容") || t == "否" || t == "无"
        || (t.starts_with('无') && !t.starts_with("无线")) || t.starts_with('非') {
        return Some(0.0);
    }
    if t.contains("支持") || t == "是" || t == "有" || t.contains("兼容") {
        return Some(1.0);
    }
    if allow_existence { Some(1.0) } else { None }
}

pub fn parse_value(slot: &str, raw: &str) -> Option<String> {
    let e = find(slot)?;
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("na") || t.eq_ignore_ascii_case("n/a") { return None; }
    let v = match e.kind {
        ValueKind::Bool => parse_bool(t, e.policy == Policy::Soft)?,
        ValueKind::Count => {
            if t.contains("不支持") || t == "否" || t == "无" { 0.0 }
            else if t == "支持" { 1.0 }
            else if let Some(sum) = sum_x_counts(t) { sum }
            else {
                let mut n = first_number(t)?;
                let lower = t.to_lowercase();
                if lower.contains('k') && !lower.contains("km") { n *= 1000.0; }
                n
            }
        }
        ValueKind::DistanceM => {
            if let Some(n) = number_before_unit(t, "km").or_else(|| number_before_unit(t, "公里")) {
                n * 1000.0
            } else {
                first_number(t)?
            }
        }
        ValueKind::PowerW => first_number(t)?,
        ValueKind::SpeedMbps => {
            if let Some(n) = number_before_unit(t, "mbps") {
                n
            } else if let Some(n) = number_before_unit(t, "gbps") {
                n * 1000.0
            } else {
                first_number(t)?
            }
        }
        ValueKind::SpeedGbps => {
            if let Some(n) = number_before_unit(t, "tbps") {
                n * 1000.0
            } else if let Some(n) = number_before_unit(t, "gbps") {
                n
            } else if let Some(n) = number_before_unit(t, "mbps") {
                n / 1000.0
            } else {
                first_number(t)?
            }
        }
    };
    Some(format!("{}", v))
}
