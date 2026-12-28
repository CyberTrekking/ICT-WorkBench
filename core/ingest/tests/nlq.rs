//! 一段中文 → 需求（D-447）。
//!
//! 钉的是「有依据才说」这条：能推的要标 derived，推不出的要进 unsure，
//! 定不出层要直接 Err，而不是配一个客户没要的方案。

use ictwb_ingest::nlq::{
    ap_word, bom_layers, digest, explain_after_refusal, explain_for_demand, stated_ap_load,
    stated_terminal_load, to_demand,
};

/// 与 `parse_demand_text` 同一条路：先按层清单，不成再走场景解析。
/// round 453 起用例统一走这里——只测 `to_demand` 会绕开清单那条路（451 的教训）。
fn demand_of(t: &str) -> serde_json::Value {
    demand_of_err(t).expect("要能成需求")
}

/// 同一条路，但把 `to_demand` 的拒答原话交回来（round 457：拒答文案也要有守卫）。
fn demand_of_err(t: &str) -> Result<serde_json::Value, String> {
    match bom_layers(t) {
        Some((lines, notes)) => Ok(serde_json::json!({"lines": lines, "parse_notes": notes})),
        None => to_demand(&digest(t), t),
    }
}

#[test]
fn hotel_rooms_derives_one_ap_per_room() {
    let n = digest("酒店130间客房，要无线覆盖");
    assert_eq!(n.scene.as_deref(), Some("hotel"));
    assert_eq!(n.rooms, Some(130));
    assert_eq!(n.aps, Some(130));
    let derived = n.hits.iter().find(|h| h.slot == "aps").expect("要有 aps");
    assert_eq!(derived.how, "derived", "每间一台是推的，必须标出来");
}

#[test]
fn explicit_ap_count_wins_over_derivation() {
    let n = digest("学校有200个房间，需要40台AP");
    assert_eq!(n.aps, Some(40), "原话给的台数不能被房间数覆盖");
    let ap_hit = n.hits.iter().find(|h| h.slot == "aps").unwrap();
    assert_eq!(ap_hit.how, "stated");
}

#[test]
fn switch_ports_include_ap_uplinks() {
    let n = digest("办公室60个网口，要无线覆盖，配20台AP");
    let d = to_demand(&n, "t").expect("应能出方案");
    let total = d["lines"][0]["expect"][0]["demand"].as_f64().unwrap();
    assert_eq!(total, 80.0, "60 个信息点 + 20 台 AP 上联 = 80");
}

#[test]
fn nothing_actionable_returns_error_not_empty_plan() {
    let n = digest("客户说要弄一下网络，越快越好");
    assert!(to_demand(&n, "t").is_err(), "定不出层就必须让人来问，不能硬配");
    assert!(!n.unsure.is_empty());
}

#[test]
fn wireless_without_scale_is_flagged_not_guessed() {
    let n = digest("厂区要装无线");
    assert!(n.aps.is_none(), "没说规模就不许编一个台数");
    assert!(n.unsure.iter().any(|u| u.contains("台数")), "要说清楚缺什么");
}

#[test]
fn outdoor_words_switch_to_outdoor_expectation() {
    let n = digest("园区要无线，室外停车场也要覆盖，20台AP");
    assert!(n.outdoor);
    let d = to_demand(&n, "t").unwrap();
    let ap_line = d["lines"].as_array().unwrap().iter().find(|l| l["class"] == "ap").unwrap();
    assert_eq!(ap_line["expect"][0]["slot"], "form");
}

#[test]
fn fast_words_become_a_soft_rate_expectation() {
    // "要快"以前完全不进判定：wifi_rate_mbps 有 48 个型号有值，却没有任何需求约束
    // 会用到它，AP 层只能比价格，经济档与均衡档必然同单。
    let n = digest("酒店80间客房，要无线覆盖，视频会议要流畅");
    let d = to_demand(&n, "t").unwrap();
    let ap = d["lines"].as_array().unwrap().iter().find(|l| l["class"] == "ap").unwrap();
    let slots: Vec<&str> = ap["expect"].as_array().unwrap().iter()
        .filter_map(|e| e["slot"].as_str()).collect();
    assert!(slots.contains(&"wifi_rate_mbps"), "说了要快就该参与打分：{slots:?}");
    // 软期望，不进 hard：不能因为型号没标速率就淘汰
    assert!(ap["hard"].as_array().unwrap().iter().all(|h| h["slot"] != "wifi_rate_mbps"));
}

#[test]
fn no_fast_talk_no_rate_guess() {
    let n = digest("酒店80间客房，要无线覆盖");
    let d = to_demand(&n, "t").unwrap();
    let ap = d["lines"].as_array().unwrap().iter().find(|l| l["class"] == "ap").unwrap();
    assert!(ap["expect"].as_array().unwrap().iter().all(|e| e["slot"] != "wifi_rate_mbps"),
        "客户没说快，不许自己加：{:?}", ap["expect"]);
}

#[test]
fn bom_list_is_read_layer_by_layer() {
    let text = "机房改造：48口+4光口 9台；24口+2光口 11台；16口+2光口 8台；48口+4万兆 3台；24口+4万兆 4台";
    let (lines, _notes) = bom_layers(text).expect("这是按层清单");
    assert_eq!(lines.len(), 5);
    let qty: Vec<u64> = lines.iter().map(|l| l["qty"].as_u64().unwrap()).collect();
    assert_eq!(qty, vec![9, 11, 8, 3, 4]);
    let first = &lines[0]["hard"];
    let pairs: Vec<(String, u64)> = first
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["slot"].as_str().unwrap().to_string(), h["at_least"].as_u64().unwrap()))
        .collect();
    assert!(pairs.contains(&("copper_ports".to_string(), 48)), "{pairs:?}");
    assert!(pairs.contains(&("fiber_ports".to_string(), 4)), "{pairs:?}");
}

#[test]
fn a_plain_sentence_is_not_treated_as_bom() {
    // 一句话需求里也有「口」和「台」，但没有分行分层，不能抢场景解析的活
    let text = "酒店130间客房要无线覆盖，另外60个网口给摄像头";
    assert!(bom_layers(text).is_none(), "一句话需求不该被当成清单");
}

#[test]
fn layer3_words_become_a_hard_rule() {
    // D-477：需求写了「三层」，就必须真筛，不能只写一行提示。
    let text = "机房改造：二层网管交换机 48口+4光口 9台；三层交换机 24口+4万兆 4台";
    let (lines, notes) = bom_layers(text).expect("这是按层清单");
    let l3 = &lines[1];
    let has = l3["hard"].as_array().unwrap().iter().any(|h| {
        h["slot"] == "layer3" && h["present"] == true
    });
    assert!(has, "三层层没有落下 layer3 硬约束：{:?}", l3["hard"]);
    // 二层那层不许被误判成三层
    assert!(lines[0]["hard"].as_array().unwrap().iter().all(|h| h["slot"] != "layer3"),
        "二层网管被当成三层了：{:?}", lines[0]["hard"]);
    // 已经能判的项不该再出现在「没有判定槽位」的提示里
    // 注意：层的名字里就有「三层」，所以只查那句「没有判定槽位」的措辞有没有点到三层路由
    assert!(notes.iter().all(|n| !n.contains("三层路由")), "三层仍被当没槽位：{notes:?}");
}

#[test]
fn non_poe_is_not_poe() {
    // D-490：真实清单写「24口网络交换机 24口(非POE)」，看漏一个"非"就会把非 PoE 机当 PoE 机
    let n = digest("机房 24口网络交换机 24口 非POE 1台");
    assert!(!n.poe, "「非POE」被当成要 PoE 了");
    assert!(n.no_poe, "「非POE」没有记成声明");
}

#[test]
fn camera_load_uses_camera_count_not_port_count() {
    // D-490：原来用 ports（端口数）当摄像头台数，「60 个网口」会算成 60 台摄像头
    let t = "办公楼 24口交换机 2台，监控 60 个网口，摄像机 8 台";
    let n = digest(t);
    assert_eq!(n.cameras, Some(8), "摄像头台数应取「摄像机 8 台」");
    let d = to_demand(&n, "t").unwrap();
    let load = d["poe_load_w"].as_f64().expect("有摄像头就该有负载估计");
    assert!((load - 64.0).abs() < 0.1, "应按 8 台×8W=64，实际 {load}");
}

#[test]
fn sfp_count_read_after_keyword() {
    // D-493：案例 3 写「GE/10GE自适应以太网SFP+端口≥4」——数量在 SFP **后面**。
    // 只认前面时这 4 个万兆口整句丢掉，最后选了个没有光口的 520 元交换机。
    let t = "24口接入交换机；10/100/1000M以太网RJ45端口≥24；GE/10GE自适应以太网SFP+端口≥4；满配光模块等全套；16台";
    let n = digest(t);
    assert_eq!(n.ten_gig, Some(4), "SFP+端口≥4 没抽到（ten_gig={:?}）", n.ten_gig);
    assert!(n.modules_full, "「满配光模块等全套」没记下来");
    let d = to_demand(&n, "t").unwrap();
    let hard = d["lines"][0]["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|h| h["slot"] == "fiber_10g_ports" && h["at_least"] == 4),
        "万兆光口没进硬约束：{hard:?}"
    );
    assert_eq!(d["context"]["modules"], "full");
}

#[test]
fn sfp_count_does_not_eat_rate_numbers() {
    // 「4 个 1G/10G SFP」是 4 个千兆光口，不是 10 个、也不是万兆
    let (gig, ten) = {
        let n = digest("机房 24电口 4个1G SFP光口 2台");
        (n.fiber_min, n.ten_gig)
    };
    assert_eq!(gig, Some(4), "光口数抽错：{:?}", gig);
    assert!(ten.is_none(), "把 1G 的速率当成了万兆口：{:?}", ten);
}

#[test]
fn no_full_modules_flag_when_not_said() {
    // 没写「满配光模块」就不许自己配模块（案例 8 人工只配了 5 个，按每口配会多算十几万）
    let n = digest("机房 24口交换机 2台");
    assert!(!n.modules_full);
}

// ---------- D-521：千兆光 / 万兆光 / 介质写在「口」后面 ----------

#[test]
fn gigabit_and_ten_gig_fiber_are_split_not_summed() {
    // 「24个千兆光口 4个万兆光口」曾被读成 28 个万兆 → 装配 2 块万兆板，多花 7.2 万
    let (lines, _) = bom_layers("框式核心 24个千兆光口 4个万兆光口 2台；").expect("要成层");
    let l = &lines[0];
    let hard: Vec<(String, f64)> = l["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect();
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 24.0),
        "24 个千兆光口必须进 fiber_ports：{hard:?}"
    );
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 4.0),
        "只有 4 个万兆口进 fiber_10g_ports：{hard:?}"
    );
    assert!(
        !hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n > 4.0),
        "不能把千兆光并进万兆：{hard:?}"
    );
}

#[test]
fn copper_after_fiber_is_not_read_as_fiber() {
    // 「4个万兆SFP+光口 8个电口」：8 曾被前窗「SFP+光口」带成万兆，电口整层丢失
    let (lines, _) = bom_layers("接入交换机 4个万兆SFP+光口 8个电口 1台；").expect("要成层");
    let hard: Vec<(String, f64)> = lines[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect();
    assert!(
        hard.iter().any(|(s, n)| s == "copper_ports" && *n == 8.0),
        "8 个电口要进 copper_ports：{hard:?}"
    );
    // D-528 改了口径：fiber_ports 只表示**千兆**光口（库里也只数千兆 SFP），
    // 万兆口单独进 fiber_10g_ports。所以「4 个万兆SFP+光口」不该再写进 fiber_ports，
    // 否则等于凭空多要求 4 个千兆口——案例3 的「24 千兆 + 4 万兆」会被读成 28 个千兆。
    assert!(
        !hard.iter().any(|(s, _)| s == "fiber_ports"),
        "万兆口不能再算进千兆光口数：{hard:?}"
    );
    assert!(
        hard.iter().filter(|(s, n)| s == "fiber_10g_ports" && *n == 4.0).count() == 1,
        "4 个万兆口只写一次 fiber_10g_ports，不许重复：{hard:?}"
    );
}

#[test]
fn all_optical_keyword_after_kou_is_fiber() {
    // 「48口全光」的介质词写在「口」后面，只看前面会当铜口
    let (lines, _) = bom_layers("交换机 48口全光 1台；").expect("要成层");
    let hard: Vec<(String, f64)> = lines[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect();
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 48.0),
        "48 口全光要进 fiber_ports：{hard:?}"
    );
}

/// D-523（round 181 P1）：只写电口的「机框式」必须仍是框式层。
/// 修之前这句话解析出的是普通 switch、只要铜口 24，配单给出 520 元的桌面非管理机，
/// 结果页一个字不提框式——静默产出误导性交付。
#[test]
fn chassis_keyword_with_only_copper_ports_stays_chassis() {
    let (lines, _notes) = bom_layers("机框式24口核心交换机 1台").expect("应能按层解析");
    assert_eq!(lines.len(), 1, "一层就是一层，别拆");
    assert_eq!(lines[0]["class"], "chassis", "写了机框式就必须是 chassis 层");
    let hard = lines[0]["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|r| r["slot"] == "copper_ports" && r["at_least"] == 24),
        "24 个电口要作为硬约束带下去，实际 {hard:?}"
    );
}

/// D-524（round 182 P1）：招标清单的标准版式是「标题行 + 明细行」。
/// 原来标题行没台数被跳过、明细行没框式字样，整层降成普通 switch（配 1.1 万的 1U 机、零提示）。
#[test]
fn chassis_title_line_scopes_next_detail_line() {
    let text = "框式核心交换机：\n48个千兆电口，4个万兆光口，1台";
    let (lines, notes) = bom_layers(text).expect("应能按层解析");
    assert_eq!(lines.len(), 1, "一层就是一层，标题行不能自己再成一层");
    assert_eq!(lines[0]["class"], "chassis", "标题行写了框式，明细行必须按框式装配");
    assert_eq!(lines[0]["label"], "框式核心交换机", "层名取标题行，不取明细行的端口串");
    let hard = lines[0]["hard"].as_array().unwrap();
    // D-577（round 351，用户拍板「只认千兆电口那一列」）：写「千兆电口」改落千兆槽。
    assert!(
        hard.iter().any(|r| r["slot"] == "copper_gige_ports" && r["at_least"] == 48),
        "{hard:?}"
    );
    assert!(hard.iter().any(|r| r["slot"] == "fiber_10g_ports" && r["at_least"] == 4), "{hard:?}");
    assert!(!notes.is_empty(), "按框式处理要留提示");

    // 反例：标题行自己带台数 → 不继承给下一行，避免把两条独立需求并成一条。
    let two = "框式核心交换机 1台；\n48口接入交换机 2台；";
    let (lines2, _) = bom_layers(two).expect("应能按层解析");
    assert_eq!(lines2.len(), 2, "两条各有台数的需求不能被继承合并");

    // 反例：否定写法不能触发继承。
    let neg = "非框式核心交换机：\n24个千兆电口 1台";
    let (lines3, _) = bom_layers(neg).expect("应能按层解析");
    assert_ne!(lines3[0]["class"], "chassis", "「非框式」不能当框式");

    // round 183 P1：原来只认「非框式 / 非机框 / 不用框式」三个定串，
    // 「不是框式交换机：」会被判成 chassis，否定句还被原样印成层名。
    for neg in [
        "不是框式交换机：\n48个电口 1台",
        "本项目不采用框式：\n24个千兆电口 2台",
        "无需机框，按盒式买：\n24口接入 1台",
    ] {
        let (ls, _) = bom_layers(neg).expect("应能按层解析");
        assert_ne!(ls[0]["class"], "chassis", "否定写法不能当框式：{neg}");
        assert!(
            !ls[0]["label"].as_str().unwrap_or("").starts_with("不是"),
            "否定句不能被原样印成层名：{neg}"
        );
    }
}

#[test]
fn gig_and_ten_gig_fiber_split_not_summed() {
    // 案例3 的写法：「24 个千兆光口 + 4 个万兆光口」。D-521 只修了框式那一侧，
    // 普通交换机仍把两者累加成 28 个千兆光口，等于凭空多要 4 个千兆口。
    let (lines, _) = bom_layers("接入交换机 24个千兆光口 4个万兆光口 1台；").expect("要成层");
    let hard: Vec<(String, f64)> = lines[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect();
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 24.0),
        "千兆光只算 24 个：{hard:?}"
    );
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 4.0),
        "万兆单独 4 个：{hard:?}"
    );
    assert!(
        !hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 28.0),
        "不许把万兆并进千兆凑 28：{hard:?}"
    );
}

#[test]
fn speed_prefix_before_media_is_read_as_ports() {
    // D-531：案例 11 的写法「下行24个GE电口+上行4个2.5GE光口」。
    // 旧逻辑只认「个」后紧跟 1/2/4/8/S/万/千/电/光，遇到 G 判「不是端口」，
    // 24 被丢、4 因窗口回退算成电口，整层需求变成 4 个电口。
    let (lines, notes) = bom_layers("交换机 下行24个GE电口+上行4个2.5GE光口 5台；").expect("要成层");
    let hard = hard_pairs(&lines[0]);
    // D-577：GE = 千兆，落千兆列；总电口列会把百兆口算进来（D-514 的洞）
    assert!(
        hard.iter().any(|(s, n)| s == "copper_gige_ports" && *n == 24.0),
        "24 个 GE 电口应落千兆槽：{hard:?}"
    );
    // round 356（review 355 P3-1）：判定面不动（2.5G 仍按千兆顶，等用户拍板），
    // 但结果页必须明示「速率不足」，不能再静默当成千兆满足。
    assert!(hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 4.0), "4 个光口：{hard:?}");
    assert!(
        notes.iter().any(|n| n.contains("2.5G")),
        "2.5G 光口配不出必须在提示里明说：{notes:?}"
    );
    assert!(!hard.iter().any(|(_, n)| *n == 29.0 || *n == 24.0 && false), "2.5 里的 2 不许变成端口：{hard:?}");
}

#[test]
fn rate_list_is_not_counted_as_ports() {
    // 「10/100/1000BASE-T」是速率列表，拆成数字会凭空多出 10+100+1000 个电口；
    // 「1G/10G BASE-X SFP+」同理会多出 1+10 个光口。案例 3 就是这种写法。
    let (lines, _) = bom_layers("交换机 24个10/100/1000BASE-T电口 4个1G/10G BASE-X SFP+端口 1台；")
        .expect("要成层");
    let hard = hard_pairs(&lines[0]);
    // D-577：「10/100/1000BASE-T」= 千兆，落千兆列（`copper_ports` 会把百兆口也算进来）
    assert!(
        hard.iter().any(|(s, n)| s == "copper_gige_ports" && *n == 24.0),
        "电口只算 24 且是千兆：{hard:?}"
    );
    assert!(
        !hard.iter().any(|(_, n)| *n > 30.0),
        "速率列表不许变端口：{hard:?}"
    );
}

#[test]
fn media_word_after_rate_belongs_to_nearest_number() {
    // 「…BASE-T电口 4个SFP+光口」：24 的介质是紧邻的电口，不许把后面的光口算到它头上。
    let (lines, _) = bom_layers("交换机 24个10/100/1000BASE-T电口 4个SFP+光口 1台；").expect("要成层");
    let hard = hard_pairs(&lines[0]);
    assert!(
        hard.iter().any(|(s, n)| s == "copper_gige_ports" && *n == 24.0),
        "24 个千兆电口：{hard:?}"
    );
    // round 360：`SFP+` 按定义是万兆口，落 `fiber_10g_ports`（digest 路径一直如此）；
    // 清单层原来同时还记一份 `fiber_ports=4`，是同一个口记了两遍。
    assert!(hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 4.0), "4 个万兆光口：{hard:?}");
    assert!(!hard.iter().any(|(s, _)| s == "fiber_ports"), "SFP+ 不许再记一份千兆光：{hard:?}");
    assert!(!hard.iter().any(|(_, n)| *n == 28.0), "不许凑 28：{hard:?}");
}

fn hard_pairs(line: &serde_json::Value) -> Vec<(String, f64)> {
    line["hard"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn ten_g_prefix_counts_as_ten_gig_once() {
    // 「4 个 1G/10G BASE-X SFP+」/「4 个 10GE 光口」是**同一个万兆口**，
    // 既不能算成 4 个千兆光口（多要一份、逼出贵机型），也不能滑回电口。
    for text in [
        "交换机 24个10/100/1000BASE-T电口 4个1G/10G BASE-X SFP+端口 1台；",
        "交换机 8个GE电口 4个10GE光口 1台；",
    ] {
        let (lines, _) = bom_layers(text).expect("要成层");
        let hard = hard_pairs(&lines[0]);
        assert!(
            hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 4.0),
            "万兆 4 个：{text} → {hard:?}"
        );
        assert!(
            !hard.iter().any(|(s, _)| s == "fiber_ports"),
            "不许再记一份千兆光：{text} → {hard:?}"
        );
        assert!(
            !hard.iter().any(|(s, n)| s == "copper_ports" && *n > 30.0),
            "速率串不许变电口：{text} → {hard:?}"
        );
    }
}

#[test]
fn total_then_breakdown_fiber_is_not_double_counted() {
    // round 185 P2：「48 个光口，其中 4 个万兆」是合计 + 分项。
    // 分项已经在合计里，旧逻辑把两段都累加，千兆变成 48（应 44），多要 4 个千兆口。
    for text in [
        "交换机 48个光口，其中4个万兆 2台；",
        "交换机 48个光口 其中 4 个万兆光口 2台；",
        "交换机 48个光口，其中4个万兆光口 1台；",
    ] {
        let (lines, _) = bom_layers(text).expect("要成层");
        let hard = hard_pairs(&lines[0]);
        assert!(
            hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 44.0),
            "千兆应是 48−4=44：{text} → {hard:?}"
        );
        assert!(
            hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 4.0),
            "万兆 4 个：{text} → {hard:?}"
        );
    }
}

#[test]
fn digest_path_reads_bare_fiber_total() {
    // round 186 P2：digest 这条路径（整段描述、不带「N 台」）从来不解析通用光口总数，
    // 「48 个光口，其中 4 个万兆」只剩 4 个万兆，48 个千兆整段消失。
    let cases = [
        ("48个光口", 48.0, 0.0),
        ("48个光口，其中4个万兆", 44.0, 4.0),
        ("一台接入交换机，48个光口，其中4个万兆", 44.0, 4.0),
        ("48个光口，其中4个万兆光口", 44.0, 4.0),
        ("24个千兆光口 4个万兆光口", 24.0, 4.0),
        ("下行24个GE电口+上行4个2.5GE光口", 4.0, 0.0),
    ];
    for (text, gig, ten) in cases {
        let n = digest(text);
        let d = to_demand(&n, "t").unwrap_or_else(|e| panic!("{text} 应当成层：{e}"));
        let hard = hard_pairs(&d["lines"][0]);
        let got_gig = hard.iter().find(|(s, _)| s == "fiber_ports").map(|(_, v)| *v).unwrap_or(0.0);
        let got_ten = hard.iter().find(|(s, _)| s == "fiber_10g_ports").map(|(_, v)| *v).unwrap_or(0.0);
        assert_eq!((got_gig, got_ten), (gig, ten), "{text} 的千兆/万兆光口账不对：{hard:?}");
    }
}

#[test]
fn digest_path_reads_copper_with_rate_word() {
    // 同族缺口：「24 个 GE 电口」被速率词隔开，grab_num 抓不到，整层连电口都没有。
    // D-577（round 351，用户拍板「只认千兆电口那一列」）：
    // 写了「GE / 千兆」的电口改落 `copper_gige_ports`——`copper_ports` 是千兆+百兆的合计，
    // 速率被抹平，16 个百兆口 + 1 个千兆口也能过 24 口千兆需求。
    // round 352（review 351 P2-1）：五种最常见的千兆写法必须都落 `copper_gige_ports`。
    // 原来的判据只看「数字与电口之间」「紧贴数字前面」两个位置，`1000BASE-T`/`1000M`
    // 里的 `1000` 会被当成口数吃掉，`24口千兆`（数字在前、速率在后）整句读不出层。
    for text in [
        "24个GE电口",
        "24个千兆电口",
        "下行24个GE电口+上行4个2.5GE光口",
        "24个1000BASE-T电口",
        "24个1000M电口",
        "24个1000Mbps电口",
        "24口千兆",
        "24个千兆口",
        "24个千兆电口（RJ45）",
    ] {
        let n = digest(text);
        let d = to_demand(&n, "t").expect("应当成层");
        let hard = hard_pairs(&d["lines"][0]);
        assert!(
            hard.iter().any(|(s, v)| s == "copper_gige_ports" && *v == 24.0),
            "{text} 应读出 24 个千兆电口：{hard:?}"
        );
        assert!(
            !hard.iter().any(|(s, _)| s == "copper_ports"),
            "{text} 不该再落总电口槽（会把百兆口算成千兆）：{hard:?}"
        );
    }
}

#[test]
fn plain_copper_without_rate_word_stays_total_slot() {
    // D-577 反向守卫：只写「电口」、没写千兆时**不许**换槽。
    // 换槽等于凭空要求千兆，会把一批只说「电口」的真实单判死。
    for text in ["24个电口", "接入交换机 24 个电口"] {
        let n = digest(text);
        let d = to_demand(&n, "t").expect("应当成层");
        let hard = hard_pairs(&d["lines"][0]);
        assert!(
            hard.iter().any(|(s, v)| s == "copper_ports" && *v == 24.0),
            "{text} 没写速率词，应仍落总电口槽：{hard:?}"
        );
    }
}

#[test]
fn mixed_gige_and_plain_copper_keeps_both_constraints() {
    // round 354（review 353 P2-2）：混写不再「回落总电口就完事」。
    // D-577 原来只落 `copper_ports=28`，千兆那条硬约束被抹平——一台 28 口百兆机
    // 就能过「24 个千兆口」的需求。现在总口数与千兆口数两条并存。
    // `bom_layers` 要求 ≥2 层才认清单（单层会被当一句话需求交回场景解析）。
    let text = "接入交换机 24个千兆电口+4个电口 3台；核心交换机 48个千兆电口 1台";
    let (lines, _) = bom_layers(text).expect("应能按层解析");
    let hard = hard_pairs(&lines[0]);
    assert!(
        hard.iter().any(|(s, v)| s == "copper_ports" && *v == 28.0),
        "混写应落总电口 28：{hard:?}"
    );
    assert!(
        hard.iter().any(|(s, v)| s == "copper_gige_ports" && *v == 24.0),
        "混写也要保住千兆硬约束 24（否则百兆机能过）：{hard:?}"
    );
}

#[test]
fn digest_path_mixed_gige_and_plain_aligns_with_bom() {
    // round 352（review 351 P2-3）：同一句「24个千兆电口+4个电口」，
    // 清单路径与自然语言路径必须给同一个答案。
    // round 354：这个答案改成「总口数 28 + 千兆 24」两条并存（review 353 P2-2）。
    let text = "24个千兆电口+4个电口";
    let d = to_demand(&digest(text), "t").expect("应当成层");
    let line = &d["lines"][0];
    let hard = hard_pairs(line);
    assert!(
        hard.iter().any(|(s, v)| s == "copper_ports" && *v == 24.0),
        "2 台 × 24 口 ≥ 28 口，单台硬约束应为 24：{hard:?}"
    );
    assert!(
        hard.iter().any(|(s, v)| s == "copper_gige_ports" && *v == 12.0),
        "2 台 × 12 个千兆 ≥ 24 个千兆：{hard:?}"
    );
    let demand: Vec<f64> = line["expect"]
        .as_array()
        .map(|a| a.iter().filter_map(|r| { if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None } }).collect())
        .unwrap_or_default();
    assert_eq!(demand, vec![28.0], "总电口需求应为 28（24 千兆 + 4 普通）");
}

#[test]
fn coded_fiber_ports_are_read_on_digest_path() {
    // round 355（review 354 P2-1）：`24个GE-SX光口` 这种「数字 + 接口代号 + 光口」的写法，
    // 自然语言路径整段读不出来，`24个GE-SX光口 4个千兆电口` 只剩 4 个电口，
    // 实跑配了一台 5 口机顶「24 光 + 4 铜」。这里要求两条路径都给 24 光 + 4 铜。
    for text in ["24个GE-SX光口 4个千兆电口 1台", "24个1000BASE-LX光口 4个千兆电口 1台"] {
        let d = to_demand(&digest(text), "t").expect("应当成层");
        let hard = hard_pairs(&d["lines"][0]);
        assert!(hard.iter().any(|(s, v)| s == "fiber_ports" && *v == 24.0),
                "{text} 应落 24 个光口：{hard:?}");
        assert!(hard.iter().any(|(s, v)| s == "copper_gige_ports" && *v == 4.0),
                "{text} 应落 4 个千兆电口：{hard:?}");
    }
    // 反向：高速率代号不是千兆光口
    let d = to_demand(&digest("24个千兆光口 4个25G光口 1台"), "t").expect("应当成层");
    let hard = hard_pairs(&d["lines"][0]);
    assert!(hard.iter().any(|(s, v)| s == "fiber_ports" && *v == 24.0),
            "25G 不能并进千兆光口：{hard:?}");
}

#[test]
fn double_breakdown_uses_outer_total() {
    // round 355（review 354 P2-2）：`48口，24个千兆24个百兆` 原来加成 72、可选 0。
    // 分项（千兆 + 百兆）是外层总数的一部分，不是另外再加。
    for text in [
        "48口，24个千兆24个百兆",
        "48口，其中24个千兆24个百兆",
        "48个电口，其中24个千兆，其余百兆",
        "24个千兆+24个百兆",
        "24个千兆口，24个百兆口",
    ] {
        let d = to_demand(&digest(text), "t").expect("应当成层");
        let total: Vec<f64> = d["lines"][0]["expect"].as_array().map(|a| a.iter().filter_map(|r| {
            if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
        }).collect()).unwrap_or_default();
        assert_eq!(total, vec![48.0], "{text} 合计应为 48");
        let qty = d["lines"][0]["qty"].as_f64().unwrap_or(1.0);
        let gige: f64 = hard_pairs(&d["lines"][0]).iter()
            .filter(|(s, _)| s == "copper_gige_ports").map(|(_, v)| *v).sum();
        assert!(gige * qty >= 24.0, "{text} 千兆合计应 ≥24：{:?}", hard_pairs(&d["lines"][0]));
    }
}

#[test]
fn comma_separated_copper_clauses_are_added() {
    // round 355：`24个GE口，4个电口` 只认了 24，那 4 个普通电口整段丢掉（review 354 判词里
    // 说的是「+」写法，这轮把逗号/空格写法一起收）。判据改成看「千兆那段自己带不带端口词」，
    // 不带才当「合计 + 分项」。
    for text in ["24个GE口，4个电口", "24个GE口 4个电口", "24个千兆口，4个电口"] {
        let d = to_demand(&digest(text), "t").expect("应当成层");
        let line = &d["lines"][0];
        let total: Vec<f64> = line["expect"].as_array().map(|a| a.iter().filter_map(|r| {
            if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
        }).collect()).unwrap_or_default();
        assert_eq!(total, vec![28.0], "{text} 应合计 28 口");
        let qty = line["qty"].as_f64().unwrap_or(1.0);
        let gige: f64 = hard_pairs(line).iter().filter(|(s, _)| s == "copper_gige_ports").map(|(_, v)| *v).sum();
        assert!(gige * qty >= 24.0, "{text} 千兆合计应 ≥24：{:?}", hard_pairs(line));
    }
}

#[test]
fn two_clauses_with_same_count_are_both_counted() {
    // round 355：`sum_ports` 原来按「数值相同」去重，`千兆电口24个，百兆电口24个` 只剩 24。
    // 去重的前提（同一段被读两遍）在 `ports_in` 里已经不成立，改成直接相加。
    for text in ["千兆电口24个，百兆电口24个", "24个千兆电口、24个百兆电口"] {
        let d = to_demand(&digest(text), "t").expect("应当成层");
        let line = &d["lines"][0];
        let total: Vec<f64> = line["expect"].as_array().map(|a| a.iter().filter_map(|r| {
            if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
        }).collect()).unwrap_or_default();
        assert_eq!(total, vec![48.0], "{text} 两段各 24，应合计 48");
    }
}

#[test]
fn copula_gige_clause_is_read() {
    // round 355：`48个电口，24个是千兆`——「是 / 为」把速率词和数量隔开，
    // 原来整句只读出 48 口、千兆 0，等于把「其中 24 个千兆」这条要求吞了。
    for text in ["48个电口，24个是千兆", "一共48个电口，24个是千兆", "48个电口，24个为千兆"] {
        let d = to_demand(&digest(text), "t").expect("应当成层");
        let line = &d["lines"][0];
        let total: Vec<f64> = line["expect"].as_array().map(|a| a.iter().filter_map(|r| {
            if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
        }).collect()).unwrap_or_default();
        assert_eq!(total, vec![48.0], "{text} 合计应为 48");
        let qty = line["qty"].as_f64().unwrap_or(1.0);
        let gige: f64 = hard_pairs(line).iter().filter(|(s, _)| s == "copper_gige_ports").map(|(_, v)| *v).sum();
        assert!(gige * qty >= 24.0, "{text} 千兆合计应 ≥24：{:?}", hard_pairs(line));
    }
}

#[test]
fn subset_writes_keep_total_and_gige_on_both_paths() {
    // round 354（review 353 P2-1）：子集写法（括号 / 冒号 / 数量在口后）原来被加成 48+24=72，
    // 常见客户写法直接配不出。九句都要求：总电口 48、千兆 24，两条约束并存，
    // 而且清单路径与自然语言路径给同一个答案。
    let cases = [
        "48个电口（24个千兆）",
        "48个电口：24个千兆",
        "48个电口(24个千兆)",
        "48个电口中24个千兆",
        "48口，千兆口24个",
        "电口48个，其中千兆口24个",
        "48个电口，千兆24个",
    ];
    for text in cases {
        let d = to_demand(&digest(text), "t").expect("自然语言路径应当成层");
        let line = &d["lines"][0];
        let total: Vec<f64> = line["expect"].as_array().map(|a| a.iter().filter_map(|r| {
            if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
        }).collect()).unwrap_or_default();
        assert_eq!(total, vec![48.0], "{text} 合计应为 48，不许加成 72");
        let hard = hard_pairs(line);
        let qty = line["qty"].as_f64().unwrap_or(1.0);
        let gige: f64 = hard.iter().filter(|(s, _)| s == "copper_gige_ports").map(|(_, v)| *v).sum();
        assert!(gige * qty >= 24.0, "{text} 千兆合计应为 24（每台 {gige} × {qty} 台）：{hard:?}");

        // 清单路径要 ≥2 层才认，所以补一层核心交换机，只看第一层
        let bom_text = format!("接入交换机 {text} 2台；核心交换机 48个千兆电口 1台");
        let (blines, _) = bom_layers(&bom_text).expect("清单路径应能按层解析");
        let bhard = hard_pairs(&blines[0]);
        let btotal: f64 = bhard.iter().filter(|(s, _)| s == "copper_ports").map(|(_, v)| *v).sum();
        let bgige: f64 = bhard.iter().filter(|(s, _)| s == "copper_gige_ports").map(|(_, v)| *v).sum();
        assert_eq!(btotal, 48.0, "{text} 清单路径合计应为 48：{bhard:?}");
        assert_eq!(bgige, 24.0, "{text} 清单路径千兆应为 24：{bhard:?}");
    }
}

#[test]
fn gige_suffix_like_sx_and_lx_reads_as_fiber() {
    // round 354（review 352 P2-1，逾期两轮）：`-SX` / `-LX` 这类接口后缀没被跳过，
    // 24 个光口被读成 24 个千兆电口，交出去一台没有光口的机器。
    for text in ["24个GE-SX光口 1台", "24个1000BASE-LX光口 1台"] {
        // 只有光口的整句在 digest 路径不成层（没有端口/无线），走清单路径
        let (lines, _) = bom_layers(text).expect("应能按层解析");
        let line = &lines[0];
        assert!(
            hard_pairs(line).iter().any(|(s, v)| s == "fiber_ports" && *v == 24.0),
            "{text} 应落 24 个光口：{:?}", hard_pairs(line)
        );
        assert!(
            !hard_pairs(line).iter().any(|(s, _)| s == "copper_gige_ports"),
            "{text} 不许按铜口算：{:?}", hard_pairs(line)
        );
    }
    // 反向守卫：真电口后缀仍按铜口
    for text in ["24个1000BASE-T电口", "24个GE口"] {
        let d = to_demand(&digest(text), "t").expect("应当成层");
        let hard = hard_pairs(&d["lines"][0]);
        assert!(
            hard.iter().any(|(s, _)| s == "copper_gige_ports"),
            "{text} 应仍按千兆电口：{hard:?}"
        );
    }
}

#[test]
fn digest_path_total_with_gige_breakdown_is_not_summed() {
    // 反向守卫：「48个电口，其中24个千兆」是「合计 + 分项」，不是 48+24=72。
    let d = to_demand(&digest("48个电口，其中24个千兆"), "t").expect("应当成层");
    let line = &d["lines"][0];
    let total: Vec<f64> = line["expect"].as_array().map(|a| a.iter().filter_map(|r| {
        if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
    }).collect()).unwrap_or_default();
    assert_eq!(total, vec![48.0], "合计写法不应被加成 72");
}

#[test]
fn bare_gige_port_without_dian_kou_counts_as_port() {
    // round 353：「24个GE口+4个电口」——`GE` 后面只有裸「口」，旧逻辑不认这个端口，
    // 整句只剩那个 4，需求从 28 口缩成 4 口（能把 4 口机放进 24 口的单）。
    let d = to_demand(&digest("24个GE口+4个电口"), "t").expect("应当成层");
    let line = &d["lines"][0];
    let total: Vec<f64> = line["expect"].as_array().map(|a| a.iter().filter_map(|r| {
        if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
    }).collect()).unwrap_or_default();
    assert_eq!(total, vec![28.0], "24 个 GE 口 + 4 个普通电口 = 28 口");
    assert!(
        hard_pairs(line).iter().any(|(s, _)| s == "copper_gige_ports"),
        "混写的千兆硬约束不能丢：{:?}", hard_pairs(line)
    );
}

#[test]
fn hundred_mb_ports_count_as_copper_and_keep_gige_constraint() {
    // round 353：「24口千兆+4口百兆」——百兆口也是电口，必须计入合计；
    // round 354：整段不都是千兆时，千兆那条硬约束仍然要在（否则百兆机混得过）。
    for text in ["24口千兆+4口百兆", "24个千兆电口，另有4个百兆电口"] {
        let d = to_demand(&digest(text), "t").expect("应当成层");
        let line = &d["lines"][0];
        let total: Vec<f64> = line["expect"].as_array().map(|a| a.iter().filter_map(|r| {
            if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
        }).collect()).unwrap_or_default();
        assert_eq!(total, vec![28.0], "{text} 合计应为 28 口");
        assert!(
            hard_pairs(line).iter().any(|(s, _)| s == "copper_gige_ports"),
            "{text} 千兆硬约束不能丢：{:?}", hard_pairs(line)
        );
    }
}

#[test]
fn rate_word_before_kou_and_number_after_is_read() {
    // round 353：「千兆口 4 个，普通口 20 个」——数量和「口」顺序反过来。
    // 旧逻辑一条通道都不出端口，整句连层都没有。
    let d = to_demand(&digest("千兆口4个，普通口20个"), "t").expect("应当成层");
    let line = &d["lines"][0];
    let total: Vec<f64> = line["expect"].as_array().map(|a| a.iter().filter_map(|r| {
        if r["slot"] == "copper_ports" { r["demand"].as_f64() } else { None }
    }).collect()).unwrap_or_default();
    assert_eq!(total, vec![24.0], "4 + 20 = 24 口");
}

#[test]
fn chinese_numerals_become_digits_before_parsing() {
    // round 187 对抗探针：「四十八个光口」整句识别不出（中文数字没换算）。
    let out = to_demand(&digest("四十八个光口"), "t").expect("应能出方案骨架");
    let pairs = hard_pairs(&out["lines"][0]);
    assert!(
        pairs.iter().any(|(s, v)| s == "fiber_ports" && *v == 48.0),
        "四十八应换算成 48，实际 {pairs:?}"
    );
}

#[test]
fn single_unit_does_not_get_capped_at_24_ports() {
    // round 187：「一台 48 口交换机」被配成 2 台 24 口 / 或 1 台但只要求 24 口。
    let out = to_demand(&digest("一台48口交换机"), "t").expect("应能出方案骨架");
    let line = &out["lines"][0];
    assert_eq!(line["qty"].as_u64(), Some(1), "写明了『一台』就是 1 台");
    let pairs = hard_pairs(line);
    assert!(
        pairs.iter().any(|(s, v)| s == "copper_ports" && *v == 48.0),
        "单台至少要 48 口，实际 {pairs:?}"
    );
}

#[test]
fn adaptive_copper_with_rate_list_is_read() {
    // round 187：「24 个 10/100/1000M 自适应电口」卡在「自适应」上，整句识别不出。
    let out = to_demand(&digest("24个10/100/1000M自适应电口"), "t").expect("应能出方案骨架");
    let pairs = hard_pairs(&out["lines"][0]);
    // D-577：速率列表 10/100/1000 即千兆，落千兆列
    assert!(
        pairs.iter().any(|(s, v)| s == "copper_gige_ports" && *v == 24.0),
        "应读出 24 个千兆电口，实际 {pairs:?}"
    );
}

#[test]
fn high_speed_fiber_is_not_counted_as_gigabit() {
    // D-539：库里没有 25G/40G/100G 槽位。原来这类口被归成「千兆光口」，
    // 「4 个 25G 光口」等于「4 个千兆光口已满足」——结果页显示已配齐，实际配的是千兆。
    // 现在既不进千兆、也不进万兆，必须只剩一条明示缺口。
    // 只写高速口、没有任何有槽位的端口 → 直接拒绝，且错误信息要说到速率上
    for text in ["4个25G光口", "2个40G光口", "8个100G光口", "4个25GE光口"] {
        let n = digest(text);
        let err = to_demand(&n, "t").expect_err(&format!("{text}：只写高速口不该凑出方案"));
        assert!(
            err.contains("没有能配") || err.contains("可用万兆替代"),
            "{text} 的拒绝理由要说到点子上（不能只说「没说端口」）：{err}"
        );
        assert!(!n.high_speed.is_empty(), "{text} 要记账");
    }
    // 混写有槽位的口：成层，高速那部分既不进千兆也不进万兆，且必须明示。
    // (文本, 期望的千兆光口, 期望的万兆光口) —— 有槽位的那部分照常记，不能被高速口吃掉
    for (text, want_gig, want_ten) in [
        ("24个GE电口，4个25G光口", 0.0, 0.0),
        ("2个40G光口 24个千兆光口", 24.0, 0.0),
        ("4个25G光口，2个40G光口，24个GE电口", 0.0, 0.0),
    ] {
        let n = digest(text);
        let d = to_demand(&n, "t").expect("有正常端口应当成层");
        let hard = hard_pairs(&d["lines"][0]);
        let gig = hard.iter().find(|(s, _)| s == "fiber_ports").map(|(_, v)| *v).unwrap_or(0.0);
        let ten = hard.iter().find(|(s, _)| s == "fiber_10g_ports").map(|(_, v)| *v).unwrap_or(0.0);
        assert_eq!((gig, ten), (want_gig, want_ten), "{text} 的千兆/万兆账不对：{hard:?}");
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        // round 435：「没有能配」是假话（库里确实有 40G 机型），改成说清「解析层没槽位」。
        // 保证不变：必须出声，且必须说清这不是漏读。
        assert!(
            notes.iter().any(|s| s.contains("光口")
                && s.contains("没有这一档速率的判定槽位")),
            "{text} 必须明示这一档没槽位，不能静默：{notes:?}"
        );
    }
}

#[test]
fn high_speed_fiber_does_not_eat_neighbouring_gigabit() {
    // 混写时只吃掉自己的那份：「24 个千兆光口 + 4 个 25G 光口」= 千兆 24、高速 4 另记
    let n = digest("24个千兆光口，4个25G光口");
    let d = to_demand(&n, "t").expect("应当成层");
    let hard = hard_pairs(&d["lines"][0]);
    let gig = hard.iter().find(|(s, _)| s == "fiber_ports").map(|(_, v)| *v).unwrap_or(0.0);
    assert_eq!(gig, 24.0, "千兆那 24 个不能被高速口挤掉：{hard:?}");
    assert!(n.high_speed.iter().any(|(r, c)| r == "25G" && *c == 4), "{:?}", n.high_speed);
}

// ---- round 356（review 355 的三条 P3）----

#[test]
fn ten_gig_fiber_written_as_code_lands_on_ten_gig_slot() {
    // P3-355-2：`10GE 光口` / `10G 光口` / `10G SFP+` 与 `万兆光口` 是同一件事，
    // 原来前三种整句报「既没说端口」，而 `fiber_10g_ports` 槽明明在。
    for (text, want) in [
        ("24个10GE光口 1台", 24.0),
        ("24个10G光口 1台", 24.0),
        ("24个10G SFP+ 1台", 24.0),
        ("万兆光口24个 1台", 24.0),
    ] {
        let n = digest(text);
        let d = to_demand(&n, "t").unwrap_or_else(|e| panic!("{text} 应当成层：{e}"));
        let hard = hard_pairs(&d["lines"][0]);
        let ten = hard.iter().find(|(s, _)| s == "fiber_10g_ports").map(|(_, v)| *v).unwrap_or(0.0);
        assert_eq!(ten, want, "{text} 的万兆口数不对：{hard:?}");
        assert!(
            !hard.iter().any(|(s, _)| s == "fiber_ports"),
            "{text} 的万兆口不许再记一遍千兆：{hard:?}"
        );
    }
}

#[test]
fn two_point_five_giga_fiber_is_flagged_as_rate_gap() {
    // P3-355-1：`24 个 2.5G 光口` 原来静默落 `fiber_ports=24`，客户以为 2.5G 上联被满足。
    // round 356 的动作是**只加明示、不改判定**（判定面要不要改，等用户拍板）：
    // 仍按千兆顶，但结果页必须说清「千兆口跑不到 2.5G」。
    for text in ["24个2.5G光口 1台", "24个2.5GE光口 1台", "24个2.5G光口，24个千兆电口 1台"] {
        let n = digest(text);
        assert_eq!(n.two_five_fiber, 24, "{text} 要能单独数出 2.5G 光口");
        assert!(
            n.unsure.iter().any(|s| s.contains("2.5G") && s.contains("速率不足")),
            "{text}：2.5G 必须在 unsure 里说清速率不足：{:?}",
            n.unsure
        );
        let d = to_demand(&n, "t").expect("有千兆顶，应当成层");
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        assert!(
            notes.iter().any(|s| s.contains("2.5G") && s.contains("速率不足")),
            "{text}：结果页必须明示速率不足：{notes:?}"
        );
    }
}

#[test]
fn digest_sums_two_parallel_totals() {
    // P3-355-3：digest 侧两个**总数**并列（「24 个电口 + 48 个电口」）只留了最后一个，
    // 逐段合计 72 被丢，于是「每台 ≤24 口」的拆分也按 48 走（应 3 台）。清单路径本来就对。
    for (text, want_total, want_qty) in [
        ("办公室 24个电口+48个电口", 72.0, 3.0),
        ("办公室 48个电口+48个电口", 96.0, 4.0),
    ] {
        let n = digest(text);
        let d = to_demand(&n, "t").unwrap_or_else(|e| panic!("{text} 应当成层：{e}"));
        let line = &d["lines"][0];
        let hard = hard_pairs(line);
        let total = hard
            .iter()
            .chain(
                line["expect"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| {
                        (
                            e["slot"].as_str().unwrap().to_string(),
                            e["demand"].as_f64().unwrap_or(0.0),
                        )
                    })
                    .collect::<Vec<_>>()
                    .iter(),
            )
            .filter(|(s, _)| s == "copper_ports")
            .map(|(_, v)| *v)
            .fold(0.0f64, f64::max);
        assert_eq!(total, want_total, "{text} 的总电口不对：{line}");
        assert_eq!(line["qty"].as_f64().unwrap_or(0.0), want_qty, "{text} 的台数不对：{line}");
    }
}

// ---- round 357（review 356 的两条 P2 + 两条 P3）----

#[test]
fn ten_gig_layer_in_bill_of_materials_is_not_dropped_or_doubled() {
    // P2-356-1：`24个10GE光口` 在清单路径里既不算电口也不算千兆光口，整层被当成
    // 「没写端口」丢进 out_of_scope（另需采购），接入层一台不配；数量后置写法又双算成千兆 + 万兆。
    let (lines, _) = bom_layers("接入交换机 24个10GE光口 2台；核心交换机 48个千兆电口 1台")
        .expect("这是按层清单");
    let first = &lines[0];
    let hard = hard_pairs(first);
    assert_ne!(first["class"].as_str().unwrap_or(""), "out_of_scope", "整层不许被当库外物料：{first}");
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 24.0),
        "24 个万兆口要落在万兆槽：{hard:?}"
    );

    // bom 只认 ≥2 层（单层会交回自由文本解析），所以带一条核心层把清单凑成两层
    for text in [
        "接入交换机 10GE光口24个 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 10G SFP+ 24个 2台；核心交换机 48个千兆电口 1台",
    ] {
        let (lines, _) = bom_layers(text).unwrap_or_else(|| panic!("{text} 要能按层解析"));
        let hard = hard_pairs(&lines[0]);
        assert!(
            hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 24.0),
            "{text}：万兆要落万兆槽：{hard:?}"
        );
        assert!(
            !hard.iter().any(|(s, _)| s == "fiber_ports"),
            "{text}：万兆口不许再算一遍千兆（双算）：{hard:?}"
        );
    }
}

#[test]
fn two_point_five_written_as_sfp_or_module_is_flagged() {
    // P2-356-2：D-580 的口径是「2.5G 按千兆顶 + 明示」，但 `2.5G SFP` / `2.5G 光模块`
    // 这几种写法原来既不明示、还落到铜口槽（24 个 2.5G 上联被配成 24 口铜口机）。
    for text in [
        "接入交换机 24个2.5G SFP 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 2.5G SFP 24个 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 24个2.5G光模块 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 24个2.5G SFP口 2台；核心交换机 48个千兆电口 1台",
    ] {
        let (lines, notes) = bom_layers(text).unwrap_or_else(|| panic!("{text} 要能按层解析"));
        let hard = hard_pairs(&lines[0]);
        assert!(
            hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 24.0),
            "{text}：2.5G 按千兆顶，要落 fiber_ports：{hard:?}"
        );
        assert!(
            !hard.iter().any(|(s, _)| s == "copper_ports"),
            "{text}：2.5G 是光口，不许落铜口槽：{hard:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains("2.5G") && n.contains("速率不足")),
            "{text}：必须明示速率不足：{notes:?}"
        );
    }
}

#[test]
fn two_point_five_with_trailing_count_is_not_an_error() {
    // P3-356-4：「2.5G 光口 24 个」数量后置，digest 侧原来整句 ERR「既没说端口」，
    // 清单路径同写法却是对的——两条路又分叉。
    for text in ["2.5G光口24个", "2.5G SFP 24个", "24个2.5G光模块"] {
        let n = digest(text);
        let d = to_demand(&n, "t").unwrap_or_else(|e| panic!("{text} 应当成层：{e}"));
        let hard = hard_pairs(&d["lines"][0]);
        assert!(
            hard.iter().any(|(s, v)| s == "fiber_ports" && *v == 24.0),
            "{text}：要按千兆顶落 24 个光口：{hard:?}"
        );
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        assert!(
            notes.iter().any(|s| s.contains("2.5G") && s.contains("速率不足")),
            "{text}：必须明示速率不足：{notes:?}"
        );
    }
}

#[test]
fn ten_gig_copper_base_t_is_counted_as_copper() {
    // round 359（D-584 的写法覆盖）：`10GBASE-T` 是电口的标准写法（BASE-T = 双绞线），
    // 招标清单常这么写。改前 `24 个 10GBASE-T电口` / 裸 `24 个 10GBASE-T` 都会
    // 额外要 24 个万兆**光**口，整层被判成缺万兆。
    for text in [
        "接入交换机 24个10GBASE-T电口 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 24个10G BASE-T电口 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 24个10GBASE-T 2台；核心交换机 48个千兆电口 1台",
    ] {
        let (lines, _) = bom_layers(text).unwrap_or_else(|| panic!("{text} 要能按层解析"));
        let hard = hard_pairs(&lines[0]);
        assert!(
            hard.iter().any(|(s, n)| s == "copper_ports" && *n == 24.0),
            "{text}：10GBASE-T 是电口，要落 copper_ports：{hard:?}"
        );
        assert!(
            !hard.iter().any(|(s, _)| s == "fiber_10g_ports"),
            "{text}：电口不许再要万兆光口：{hard:?}"
        );
    }
}

#[test]
fn ten_gig_fiber_base_sr_stays_ten_gig_fiber() {
    // 反向守卫：`10GBASE-SR` / `10GBASE-LR` 是光纤接口，必须仍是万兆光口；
    // 同一句里「4 个 10GBASE-T 电口 + 4 个 10GBASE-SR 光口」要分得开。
    let (lines, _) = bom_layers("接入交换机 4个10GBASE-T 4个10GBASE-SR光口 2台；核心交换机 48个千兆电口 1台")
        .expect("要能按层解析");
    let hard = hard_pairs(&lines[0]);
    assert!(
        hard.iter().any(|(s, n)| s == "copper_ports" && *n == 4.0),
        "10GBASE-T 要落 4 个电口：{hard:?}"
    );
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 4.0),
        "10GBASE-SR 要落 4 个万兆光口：{hard:?}"
    );
}

#[test]
fn base_t_token_does_not_hit_inside_longer_token() {
    // round 360（P2-359-1）：替换表里 `5GBASE-T` 是无边界子串，`25GBASE-T` 会被命中成
    // 「2电口」，凭空多 2 个口。解除判据（审查给）：4 / 8 / 24 三点只落 `copper_ports=N`。
    for (text, want) in [
        ("4 个 25GBASE-T电口 1台", 4.0),
        ("8 个 25GBASE-TX电口 1台", 8.0),
        ("24 个 25GBASE-T电口 1台", 24.0),
        ("4 个 25G BASE-T电口 1台", 4.0),
        ("24 个 5GBASE-T电口 1台", 24.0),
    ] {
        let n = digest(text);
        let d = to_demand(&n, "t").unwrap_or_else(|e| panic!("{text} 要能成层：{e}"));
        let hard = hard_pairs(&d["lines"][0]);
        assert!(
            hard.iter().any(|(s, v)| s == "copper_ports" && *v == want),
            "{text}：电口数要是 {want}（不能被 5GBASE-T 子串替换加成 +2）：{hard:?}"
        );
        assert!(
            hard.iter().all(|(s, v)| s == "copper_ports" || *v <= 0.0),
            "{text}：不许冒出别的端口槽：{hard:?}"
        );
    }
}

#[test]
fn sfp_plus_is_ten_gig_only_not_double_counted() {
    // round 360（P3-357）：清单层 `24 个 SFP+` 是万兆口，`sum_ports` 记进 fi、`sfp_ports`
    // 又给一份万兆，于是同时冒出 fiber_ports=24 + fiber_10g_ports=24（digest 只给万兆）。
    for text in [
        "接入交换机 24个SFP+ 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 4个SFP+ 2台；核心交换机 48个千兆电口 1台",
    ] {
        let (lines, _) = bom_layers(text).unwrap_or_else(|| panic!("{text} 要能按层解析"));
        let hard = hard_pairs(&lines[0]);
        assert!(
            !hard.iter().any(|(s, _)| s == "fiber_ports"),
            "{text}：SFP+ 是万兆，不该再记一份千兆光口：{hard:?}"
        );
        assert!(
            hard.iter().any(|(s, _)| s == "fiber_10g_ports"),
            "{text}：SFP+ 要给万兆光口：{hard:?}"
        );
    }
    // round 361（P2-360-1）：SFP+ 与别的万兆写法同时出现时，四种写法是**同一批口**，
    // 必须取最大值。原来 `.or()` 链先到先用，`24个SFP+ 4个10GE光口` 只剩 4 个万兆，
    // 客户写的 24 个万兆整批消失、配到一台 24 电口机。
    for text in [
        "接入交换机 24个SFP+ 4个10GE光口 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 24个SFP+ 4个万兆光口 2台；核心交换机 48个千兆电口 1台",
    ] {
        let (lines, _) = bom_layers(text).unwrap_or_else(|| panic!("{text} 要能按层解析"));
        let hard = hard_pairs(&lines[0]);
        assert!(
            hard.iter().any(|(s, v)| s == "fiber_10g_ports" && *v >= 24.0),
            "{text}：万兆口径要 ≥24（不许被前缀那 4 口盖掉）：{hard:?}"
        );
        assert!(
            !hard.iter().any(|(s, _)| s == "copper_ports"),
            "{text}：这层没有电口需求：{hard:?}"
        );
        // P3-361-1（round 363）：万兆口不许再记一份千兆光。`4个万兆光口` 不管读成「同一批」
        // 还是「另外 4 口上联」，都只能算万兆——落到 fiber_ports 就是虚账。
        assert!(
            !hard.iter().any(|(s, _)| s == "fiber_ports"),
            "{text}：万兆口不许记成千兆光：{hard:?}"
        );
    }
    // 「SFP+ 与千兆光口并存」：4 千兆 + 24 万兆，两边各记各的
    let (lines, _) = bom_layers("接入交换机 24个SFP+ 4个千兆光口 2台；核心交换机 48个千兆电口 1台")
        .expect("要能按层解析");
    let hard = hard_pairs(&lines[0]);
    assert!(
        hard.iter().any(|(s, v)| s == "fiber_ports" && *v == 4.0)
            && hard.iter().any(|(s, v)| s == "fiber_10g_ports" && *v == 24.0),
        "24 万兆 + 4 千兆要各记各的：{hard:?}"
    );

    // 反向：千兆 SFP 与「千兆光口 + 万兆光口」的既有账不许被这次扣减带偏
    let (lines, _) = bom_layers("接入交换机 24个千兆光口 4个万兆光口 2台；核心交换机 48个千兆电口 1台")
        .expect("要能按层解析");
    let hard = hard_pairs(&lines[0]);
    assert!(
        hard.iter().any(|(s, v)| s == "fiber_ports" && *v == 24.0)
            && hard.iter().any(|(s, v)| s == "fiber_10g_ports" && *v == 4.0),
        "24 千兆光 + 4 万兆光要各记各的：{hard:?}"
    );
}

#[test]
fn ten_gig_ports_never_fall_into_gigabit_fiber_slot() {
    // P3-361-1（round 363）：`24个万兆光口 4个SFP+` 原来只按后置读法取到 4，
    // 24 个万兆口剩在 fiber_ports 当千兆光，装配时整批下成千兆光板。
    // 判据：fiber_10g ≥ 24，且不许出现 fiber_ports；顺序无关。
    for text in [
        "接入交换机 24个万兆光口 4个SFP+ 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 24个万兆光口 4个10G SFP+ 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 24个SFP+ 4个万兆光口 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 4个SFP+ 24个万兆光口 2台；核心交换机 48个千兆电口 1台",
        "接入交换机 24个万兆光口 2台；核心交换机 48个千兆电口 1台",
    ] {
        let (lines, _) = bom_layers(text).unwrap_or_else(|| panic!("{text} 要能按层解析"));
        let hard = hard_pairs(&lines[0]);
        assert!(
            hard.iter().any(|(s, v)| s == "fiber_10g_ports" && *v >= 24.0),
            "{text}：万兆口要 ≥24：{hard:?}"
        );
        assert!(
            !hard.iter().any(|(s, _)| s == "fiber_ports"),
            "{text}：万兆口不许记成千兆光：{hard:?}"
        );
    }
}

#[test]
fn base_t_with_fiber_word_is_flagged_as_contradiction() {
    // round 360（P3-359-2）：`10GBASE-T 光口` / `10GBASE-T SR` 自相矛盾——照电口记账是对的，
    // 但必须出声，不能静默按电口交付。
    for text in ["24个10GBASE-T光口 1台", "24个10GBASE-T SR 1台"] {
        let n = digest(text);
        let d = to_demand(&n, "t").unwrap_or_else(|e| panic!("{text} 要能成层：{e}"));
        let hard = hard_pairs(&d["lines"][0]);
        assert!(
            hard.iter().any(|(s, v)| s == "copper_ports" && *v == 24.0),
            "{text}：BASE-T 仍按电口记：{hard:?}"
        );
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        assert!(
            notes.iter().any(|s| s.contains("自相矛盾")),
            "{text}：必须提示 BASE-T 与光口互斥：{notes:?}"
        );
    }
    // 正例：`10GBASE-SR` 不是矛盾写法，不许误报
    let n = digest("24个10GBASE-SR光口 1台");
    let d = to_demand(&n, "t").expect("应当成层");
    let notes: Vec<String> = d["parse_notes"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    assert!(
        !notes.iter().any(|s| s.contains("自相矛盾")),
        "10GBASE-SR 是正经光口写法，不许报矛盾：{notes:?}"
    );
}

#[test]
fn ten_ge_is_a_rate_not_the_word_gigabit() {
    // round 362（review 360 顺带扫到的既有问题）：`10GE` 里的 `GE` 是万兆速率代号的一部分，
    // 不是「千兆」二字。改前 `24个10GE电口` 落 `copper_gige_ports`（千兆列，D-584 该落电口合计），
    // `24个10GE口` 更被双记成「千兆 24 + 万兆 24」。
    let (lines, _) = bom_layers("接入交换机 24个10GE电口 2台；核心交换机 48个千兆电口 1台")
        .expect("要能按层解析");
    let hard = hard_pairs(&lines[0]);
    assert!(
        hard.iter().any(|(s, v)| s == "copper_ports" && *v == 24.0),
        "10GE电口要按普通电口记（D-584）：{hard:?}"
    );
    assert!(
        !hard.iter().any(|(s, _)| s == "copper_gige_ports" || s == "fiber_10g_ports"),
        "10GE 不是千兆、也没说要光口：{hard:?}"
    );

    // 只写「口」不写介质：与 `10G口` 同一口径（按万兆光口），不许再叠一份千兆
    let (lines, _) = bom_layers("接入交换机 24个10GE口 2台；核心交换机 48个千兆电口 1台")
        .expect("要能按层解析");
    let hard = hard_pairs(&lines[0]);
    assert!(
        hard.iter().any(|(s, v)| s == "fiber_10g_ports" && *v == 24.0)
            && !hard.iter().any(|(s, _)| s == "copper_gige_ports"),
        "24个10GE口 不许双记千兆 + 万兆：{hard:?}"
    );

    // 反向：`24GE` / `24 个 GE 口` 仍是千兆电口（不能被速率守卫误伤）
    for text in ["24个GE口 1台", "24 个 1000BASE-T电口 1台"] {
        let n = digest(text);
        let d = to_demand(&n, "t").unwrap_or_else(|e| panic!("{text} 要能成层：{e}"));
        let hard = hard_pairs(&d["lines"][0]);
        assert!(
            hard.iter().any(|(s, v)| s == "copper_gige_ports" && *v == 24.0),
            "{text}：仍是千兆电口：{hard:?}"
        );
    }
}

#[test]
fn space_before_port_unit_is_still_ports() {
    // 守卫放宽后不许误伤口数：`48 个` / `48 口` 仍是 48 个光口
    for text in ["2.5G SFP 48 个 2台", "2.5G SFP 48 口 2台"] {
        let n = digest(text);
        let d = to_demand(&n, "t").unwrap_or_else(|e| panic!("{text} 要能成层：{e}"));
        let hard = hard_pairs(&d["lines"][0]);
        assert!(
            hard.iter().any(|(s, v)| s == "fiber_ports" && *v == 48.0),
            "{text}：48 个是口数，要落 fiber_ports=48：{hard:?}"
        );
    }
}

#[test]
fn base_t_contradiction_note_reaches_the_bom_path() {
    // round 361（P2-360-2）：交付用的是清单路径产的 JSON，提示只写在 digest 侧等于没人看见。
    let (lines, notes) = bom_layers(
        "接入交换机 24个10GBASE-T光口 2台；核心交换机 48个千兆电口 1台",
    )
    .expect("要能按层解析");
    let hard = hard_pairs(&lines[0]);
    assert!(
        hard.iter().any(|(s, v)| s == "copper_ports" && *v == 24.0),
        "BASE-T 仍按电口记：{hard:?}"
    );
    assert!(
        notes.iter().any(|s| s.contains("自相矛盾")),
        "清单路径也必须出声：{notes:?}"
    );
    // 文案不许带换行 / 大段空格（打屏会锯）
    let note = notes.iter().find(|s| s.contains("自相矛盾")).unwrap();
    assert!(
        !note.contains('\n') && !note.contains("  "),
        "提示文案不许有换行或连续空格：{note:?}"
    );
}

#[test]
fn tail_count_in_units_not_ports_is_refused() {
    // round 360（P2-357-1）：`2.5G SFP 48台` 里的 48 是台数，不是口数。
    // 改前读成 48 个光口；现在只该报「没认出可配单的信息」，不许编口数。
    // round 361（P2-360-3）：`48 台`（有空格）、`48 pcs`（英文量词）同样是台数。
    // 原守卫只看紧邻那一个字符，空格一挡就全放过去了。
    // `48 个` 才是口数——这一条防「把守卫写宽了把口数也挡掉」。
    for text in [
        "2.5G SFP 48台",
        "2.5G光口 48台",
        "10G SFP+ 48台",
        "2.5G SFP 48 台",
        "2.5G SFP 48 pcs",
        "2.5G SFP 48pcs",
        "10G SFP+ 48 PCS",
    ] {
        let n = digest(text);
        match to_demand(&n, "t") {
            Err(_) => {}
            Ok(d) => {
                let hard = hard_pairs(&d["lines"][0]);
                assert!(
                    hard.iter().all(|(_, v)| *v == 0.0),
                    "{text}：48 是台数，不许变成端口数：{hard:?}"
                );
            }
        }
    }
}

#[test]
fn high_speed_copper_is_named_not_silently_downgraded() {
    // D-586（2026-12-12 用户拍板「按建议」）：25G / 40G 电口按普通电口记账（D-584，不漏单），
    // 但库里没有这两个速率的电口槽位，结果页必须写「速率不足、下单前人工核」。
    for (text, rate) in [
        ("接入交换机 24个25G电口 2台；核心交换机 48个千兆电口 1台", "25G"),
        ("接入交换机 24个25GBASE-T电口 2台；核心交换机 48个千兆电口 1台", "25G"),
        ("接入交换机 8个40G电口 2台；核心交换机 48个千兆电口 1台", "40G"),
    ] {
        let (lines, notes) = bom_layers(text).unwrap_or_else(|| panic!("{text} 要能按层解析"));
        let hard = hard_pairs(&lines[0]);
        assert!(
            hard.iter().any(|(s, _)| s == "copper_ports"),
            "{text}：按普通电口记账：{hard:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains(rate) && n.contains("电口") && n.contains("速率不足")),
            "{text}：必须明示 {rate} 电口速率不足：{notes:?}"
        );
        // digest 路径同样要出声，别只修在看不清的那条路上
        let d = to_demand(&digest(text), "t").expect("应当成层");
        let dnotes = d["parse_notes"].as_array().cloned().unwrap_or_default();
        assert!(
            dnotes.iter().any(|n| n.as_str().unwrap_or("").contains(rate)),
            "{text}：digest 路径也要明示：{dnotes:?}"
        );
    }
    // 光口侧不许被记成电口账
    let (_, notes) = bom_layers("接入交换机 4个25G光口 2台；核心交换机 48个千兆电口 1台")
        .expect("要能按层解析");
    assert!(
        !notes.iter().any(|n| n.contains("25G 电口")),
        "25G 光口不能记成电口：{notes:?}"
    );
}

// ---------- round 365：P2-363-1 双扣回归 + 数量写在速率后面 ----------

fn hard_of(text: &str) -> Vec<(String, f64)> {
    let (lines, _) = bom_layers(text).expect("要成层");
    lines[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect()
}

#[test]
fn gigabit_fiber_is_not_subtracted_twice_by_sfp_family() {
    // P2-363-1：`sum_ten_ports` 与 `sfp_ten` 是同一批口的两种读法，相加会把 4 口万兆扣两遍
    for text in [
        "接入交换机 24个千兆光口 4个10GE光口 1台；",
        "接入交换机 24个千兆光口 4个10G SFP+ 1台；",
    ] {
        let hard = hard_of(text);
        assert!(
            hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 24.0),
            "{text} 千兆光口必须还是 24：{hard:?}"
        );
        assert!(
            hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 4.0),
            "{text} 万兆口是 4：{hard:?}"
        );
    }
    let hard = hard_of("接入交换机 48个光口 4个10G SFP+ 1台；");
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 44.0),
        "48 个光口含 4 个万兆 SFP+ → 千兆光 44：{hard:?}"
    );
}

#[test]
fn ten_gig_word_keeps_its_own_count_when_followed_by_sfp_field() {
    // 24 个万兆光口 + 4 个 SFP+（SFP+ 未标速率）：那个 4 属于 SFP 字段，不能被万兆词抢走
    let hard = hard_of("接入交换机 24个万兆光口 4个SFP+ 1台；");
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 24.0),
        "万兆口是 24 不是 4：{hard:?}"
    );
    assert!(
        !hard.iter().any(|(s, _)| s == "fiber_ports"),
        "万兆口不应留在千兆光里：{hard:?}"
    );
}

#[test]
fn high_speed_copper_with_quantity_after_rate_is_named() {
    // 缺口：清单常把数量写在速率后（25G电口×4），原来两条路径都零提示
    for text in [
        "接入交换机 25G电口×4 2台；核心交换机 48个千兆电口 1台；",
        "接入交换机 25G 电口 4 个 2台；核心交换机 48个千兆电口 1台；",
    ] {
        let (lines, notes) = bom_layers(text).expect("要成层");
        assert!(
            lines.iter().any(|l| l["hard"]
                .as_array()
                .unwrap()
                .iter()
                .any(|h| h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(4.0))),
            "{text} 4 口 25G 电口要落 copper_ports：{lines:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains("25G 电口") && n.contains("速率不足")),
            "{text} 必须明示速率不足：{notes:?}"
        );
    }
    // 自然语言路径同样要出声
    let d = to_demand(&digest("要 4 个 25G 电口"), "t").expect("应当成层");
    let dnotes = d["parse_notes"].as_array().cloned().unwrap_or_default();
    assert!(
        dnotes.iter().any(|x| x.as_str().unwrap_or("").contains("25G 电口")),
        "自然语言路径也要提示：{dnotes:?}"
    );
    // 反向：光口不被记成电口账
    let (_, notes) = bom_layers("接入交换机 4个25G光口 2台；核心交换机 48个千兆电口 1台；")
        .expect("要成层");
    assert!(
        !notes.iter().any(|n| n.contains("25G 电口")),
        "4个25G光口 不该出电口提示：{notes:?}"
    );
}

// ---------- round 366：P2-365-1 三写合计 / P3-365-1 前向抢数 ----------

#[test]
fn generic_fiber_total_wins_over_subitem_labels() {
    // 48 个光口 + 4 个千兆分项 + 4 个万兆分项：千兆只是分项标签，不能把 44 整批吞掉
    let hard = hard_of("接入交换机 48个光口 4个千兆光口 4个万兆光口 16台；核心交换机 48个千兆电口 1台；");
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_ports" && *n >= 44.0),
        "千兆光口至少 44：{hard:?}"
    );
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 4.0),
        "万兆 4 口：{hard:?}"
    );
    // 同句框式
    let hard = hard_of("框式核心 48个光口 4个千兆光口 4个万兆光口 2台；");
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_ports" && *n >= 44.0),
        "框式也要 ≥44 千兆光：{hard:?}"
    );
}

#[test]
fn high_speed_copper_does_not_steal_next_field_count() {
    for text in [
        "接入交换机 25G电口 4个SFP+ 2台；核心交换机 48个千兆电口 1台；",
        "接入交换机 25G电口 其中4个万兆 2台；核心交换机 48个千兆电口 1台；",
    ] {
        let (lines, notes) = bom_layers(text).expect("要成层");
        assert!(
            !lines.iter().any(|l| l["hard"].as_array().unwrap().iter().any(|h| {
                h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(4.0)
            })),
            "{text} 那个 4 属于后面的 SFP/万兆字段，不许记成 4 个 25G 电口：{lines:?}"
        );
        // 不该说「写了 N 个 25G 电口」；口数未知时允许且应当说「没写口数」
        assert!(
            !notes.iter().any(|n| n.contains("个 25G 电口")),
            "{text} 不该按 4 口记账：{notes:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains("没写口数")),
            "{text} 口数读不出来要明说：{notes:?}"
        );
    }
    // 正向仍要成立
    let (lines, notes) = bom_layers("接入交换机 25G电口×4 2台；核心交换机 48个千兆电口 1台；")
        .expect("要成层");
    assert!(lines.iter().any(|l| l["hard"].as_array().unwrap().iter().any(|h| {
        h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(4.0)
    })));
    assert!(notes.iter().any(|n| n.contains("25G 电口")));
}

// ---------- round 367：P2-366-1 口数未知误报 / SFP28 代次 ----------

#[test]
fn unnumbered_high_speed_copper_needs_adjacent_copper_word() {
    // 客户只写了 25G 光口：不许冒出「写了 25G 电口但没写口数」
    for text in [
        "接入交换机 24个千兆电口 4个25G光口 2台；核心交换机 48个千兆电口 1台；",
        "接入交换机 24个电口 4个40GBASE-SR光口 2台；核心交换机 48个千兆电口 1台；",
    ] {
        let (_, notes) = bom_layers(text).expect("要成层");
        assert!(
            !notes.iter().any(|n| n.contains("25G 电口") || n.contains("40G 电口")),
            "{text} 没写高速电口，不许报「没写口数」：{notes:?}"
        );
    }
    // 真写了「25G电口」但读不出口数：仍要出声
    for text in [
        "接入交换机 25G电口 4个SFP+ 2台；核心交换机 48个千兆电口 1台；",
        "接入交换机 25G电口 2台；核心交换机 48个千兆电口 1台；",
    ] {
        let (_, notes) = bom_layers(text).expect("要成层");
        assert!(
            notes.iter().any(|n| n.contains("没写口数")),
            "{text} 写了 25G 电口却读不出口数，必须明说：{notes:?}"
        );
    }
    // 能读出口数的不许再出「没写口数」
    let (_, notes) = bom_layers("接入交换机 24个25G电口 2台；核心交换机 48个千兆电口 1台；")
        .expect("要成层");
    assert!(!notes.iter().any(|n| n.contains("没写口数")), "{notes:?}");
}

#[test]
fn sfp28_generation_is_not_a_port_count() {
    let hard = hard_of("接入交换机 25G SFP28光口 4个 2台；核心交换机 48个千兆电口 1台；");
    assert!(
        !hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 28.0),
        "SFP28 的 28 不是 28 个光口：{hard:?}"
    );
}

#[test]
fn high_speed_copper_accepts_x_and_parenthesised_counts() {
    for text in [
        "接入交换机 25G电口 x4 2台；核心交换机 48个千兆电口 1台；",
        "接入交换机 25G电口（4个） 2台；核心交换机 48个千兆电口 1台；",
    ] {
        let (lines, notes) = bom_layers(text).expect("要成层");
        assert!(
            lines.iter().any(|l| l["hard"].as_array().unwrap().iter().any(|h| {
                h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(4.0)
            })),
            "{text} 应记 4 个 25G 电口：{lines:?}"
        );
        assert!(notes.iter().any(|n| n.contains("速率不足")), "{text} {notes:?}");
    }
}

// ---------- round 368：P2-367-1 配件行不许被当成整机 ----------

#[test]
fn accessory_rows_are_not_promoted_to_switches() {
    for text in [
        "接入交换机 40G 电口模块 4个 2台；核心交换机 48个千兆电口 1台；",
        "接入交换机 25G电口模块 4个 2台；核心交换机 48个千兆电口 1台；",
        "接入交换机 25G电口线缆 2条；核心交换机 48个千兆电口 1台；",
    ] {
        let (lines, notes) = bom_layers(text).expect("要成层");
        assert!(
            lines.iter().any(|l| l["class"] == "out_of_scope"),
            "{text} 配件行必须是库外/配件占位：{lines:?}"
        );
        assert!(
            !lines.iter().any(|l| l["class"] == "switch" && l["hard"].as_array().unwrap().is_empty()),
            "{text} 不许把配件行配成没有端口约束的整机：{lines:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains("按配件处理")),
            "{text} 要说清是配件：{notes:?}"
        );
    }
}

#[test]
fn unknown_port_count_layer_is_not_silently_satisfied() {
    // 只有「25G电口 2台」、没写口数：不能静默配一台最便宜的 5 口机冒充满足
    let (lines, notes) = bom_layers("接入交换机 25G电口 2台；核心交换机 48个千兆电口 1台；")
        .expect("要成层");
    assert!(
        !lines.iter().any(|l| l["class"] == "switch" && l["hard"].as_array().unwrap().is_empty()),
        "口数未知的层不许进自动选型：{lines:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("没写口数")),
        "必须明说口数未知：{notes:?}"
    );
}

#[test]
fn out_of_scope_high_speed_fiber_says_so() {
    // 25G 光口整层进「另需采购」时也要说明是没配，不能一个字不提
    for text in [
        "接入交换机 4个25G光口 2台；核心交换机 48个千兆电口 1台；",
        "接入交换机 4个25G SFP28光口 2台；核心交换机 48个千兆电口 1台；",
    ] {
        let (_, notes) = bom_layers(text).expect("要成层");
        assert!(
            notes.iter().any(|n| n.contains("25G 光口")),
            "{text} 要说清 25G 光口没配：{notes:?}"
        );
    }
}

#[test]
fn ultra_high_speed_bare_port_is_fiber_not_gigabit() {
    // round 392：`400GE口` / `50GE口` 只写「口」、不写「光口」。50G 以上没有商用铜介质，
    // 原来被端口合计读成「千兆电口」——客户要 400G 上联，给一台千兆接入机。
    let text = "核心交换机 4个400GE口 24个50GE口 2台；接入交换机 48个千兆电口 1台；";
    let (json, notes) = bom_layers(text).expect("要成层");
    for want in ["400G 光口", "50G 光口"] {
        assert!(
            notes.iter().any(|n| n.contains(want)),
            "要明说 {want} 没配：{notes:?}"
        );
    }
    let s = serde_json::to_string(&json).expect("序列化");
    assert!(!s.contains("\"at_least\":28"), "28 个千兆光口是假约束：{s}");
    assert!(!s.contains("\"demand\":28"), "28 个端口合计是假账：{s}");
    // ≥50G 的层不算可配单，进「另需采购 / 超出库能力」
    assert!(s.contains("out_of_scope"), "400G/50G 层要进 out_of_scope：{s}");
}

#[test]
fn bare_ge_port_still_counts_as_gigabit() {
    // `24 个 GE 口` = 24 个千兆口，不能被 ≥50G 的掩码顺手吃掉
    let (json, _) = bom_layers("接入交换机 24个GE口 1台；").expect("要成层");
    let s = serde_json::to_string(&json).expect("序列化");
    assert!(s.contains("copper_gige_ports"), "24 个 GE 口 应落千兆电口：{s}");
    assert!(s.contains("\"at_least\":24") || s.contains("\"demand\":24"), "{s}");
}

#[test]
fn bare_ge_without_counter_word_reads_port_count() {
    // round 393：`24GE口`（没有「个」）长期读不出——数字紧贴千兆词时被当成速率前缀跳过，
    // 整段连层都出不来。数字就是口数，也仍是千兆电口。
    // 每台的口数取「千兆合计 ÷ 台数」：`48GE口 2台` = 每台 24 个千兆口、合计 48。
    for (text, want_total, want_per) in [
        ("接入交换机 24GE口 1台；", 24u32, 24u32),
        ("接入交换机 48GE口 2台；", 48, 24),
    ] {
        let n = digest(text);
        let v = to_demand(&n, text.trim()).expect("要能出需求");
        let s = serde_json::to_string(&v).expect("序列化");
        assert!(s.contains("copper_gige_ports"), "{text} 应落千兆电口：{s}");
        assert!(
            s.contains(&format!("\"demand\":{want_total}")),
            "{text} 合计应读到 {want_total} 个千兆口：{s}"
        );
        assert!(
            s.contains(&format!("\"at_least\":{want_per}")),
            "{text} 每台应读到 {want_per} 个千兆口：{s}"
        );
    }
}

#[test]
fn ultra_rate_before_port_word_is_not_port_count() {
    // 反向边界：`400GE口 4个` 里的 400 是速率，不许当口数（≥50G 走缺口提示）
    let n = digest("核心交换机 400GE口 4个 2台；");
    let why = ictwb_ingest::nlq::explain(&n);
    assert!(why.contains("400G 光口"), "要明说 400G 没配：{why}");
}

#[test]
fn bare_g_port_without_e_means_gigabit() {
    // round 394：`24G口`（无 E、无「个」）与 `24GE口` 是同一件事，一直整段读不出。
    let n = digest("接入交换机 24G口 1台；");
    let v = to_demand(&n, "接入交换机 24G口 1台；").expect("要能出需求");
    let s = serde_json::to_string(&v).expect("序列化");
    assert!(s.contains("copper_gige_ports"), "24G口 应落千兆电口：{s}");
    assert!(s.contains("\"demand\":24"), "{s}");
}

#[test]
fn rate_g_port_is_not_port_count() {
    // 反面：`10G口` / `400G口` 里的 10 / 400 是速率，不许被当口数记成千兆
    for text in ["核心交换机 10G口 1台；", "核心交换机 400G口 1台；"] {
        let n = digest(text);
        let why = ictwb_ingest::nlq::explain(&n);
        assert!(
            !why.contains("ports = 10") && !why.contains("ports = 400"),
            "{text} 的速率不许当口数：{why}"
        );
    }
}

#[test]
fn explicit_unit_count_means_ports_per_unit() {
    // round 395：客户写明台数、口数不超过单台典型口数（24）时，口数是「每台口数」。
    // 「12G口 2台」= 每台 12、合计 24。原来读成合计 12、每台又抬到 12，三个数互相矛盾。
    for (text, want_total, want_per) in [
        ("接入交换机 12G口 2台；", 24u32, 12u32),
        ("接入交换机 24GE口 2台；", 48, 24),
    ] {
        let n = digest(text);
        let v = to_demand(&n, text.trim()).expect("要能出需求");
        let s = serde_json::to_string(&v).expect("序列化");
        assert!(s.contains(&format!("\"demand\":{want_total}")), "{text} 合计应 {want_total}：{s}");
        assert!(s.contains(&format!("\"at_least\":{want_per}")), "{text} 每台应 {want_per}：{s}");
        assert!(s.contains("\"qty\":2"), "{s}");
    }
}

#[test]
fn derived_unit_count_still_floors_each_unit() {
    // 反面：没写台数时仍按「每台至少 min(总口数,24)」推——96 个点不许推成 4 台 8 口
    let n = digest("接入交换机 96 个电口");
    let v = to_demand(&n, "接入交换机 96 个电口").expect("要能出需求");
    let s = serde_json::to_string(&v).expect("序列化");
    assert!(s.contains("\"qty\":4"), "96 口应推 4 台：{s}");
    assert!(s.contains("\"at_least\":24"), "每台至少 24 口：{s}");
}

#[test]
fn expect_models_list_parsing_and_missing() {
    // round 399：应抓名单的两条纯逻辑（原来写在 bin 里，没有单测）
    let want = ictwb_ingest::parse_expect_models(
        "# 客户点名要的\nMODEL_0273\n  MODEL-0283  # 行尾注释\n\nMODEL_0273\n",
    );
    assert_eq!(want, vec!["MODEL-0273".to_string(), "MODEL-0283".to_string()], "注释/空行/重复都要按规矩清掉");

    let mut got = std::collections::BTreeSet::new();
    got.insert("MODEL-0273".to_string());
    let missing = ictwb_ingest::missing_expect_models(&want, &got);
    assert_eq!(missing, vec!["MODEL-0283".to_string()], "只报没到的，且保持名单顺序");

    // round 418（P3-398-1）：名单手抄，`_` / `/` / `-`、大小写、首尾空白都不能算「没到」——
    // 一个字面差就把整批判成没抓全、`not_found` 通路永久关死。
    let want2 = ictwb_ingest::parse_expect_models("XX_MODEL_0119\n xx/MODEL-0124 ");
    let mut got2 = std::collections::BTreeSet::new();
    got2.insert("XX-MODEL-0119".to_string());
    got2.insert("XX/MODEL-0124".to_string());
    assert!(
        ictwb_ingest::missing_expect_models(&want2, &got2).is_empty(),
        "归一后应全部命中"
    );

    // 归一撞名（`A_B` 与 `A-B` 两个不同型号都折成 `A-B`）不许认：认了就是让一个冒充另一个，
    // 名单漏报、批次误判全量（round 418 判词 nit）。撞名一律按缺席。
    let want3 = ictwb_ingest::parse_expect_models("A_B");
    let mut got3 = std::collections::BTreeSet::new();
    got3.insert("A-B".to_string());
    got3.insert("A_B".to_string());
    assert_eq!(
        ictwb_ingest::missing_expect_models(&want3, &got3),
        vec!["A_B".to_string()],
        "撞名时必须报缺席，不能靠猜"
    );
}

#[test]
fn two_point_five_gig_ports_are_not_silently_dropped() {
    // round 416：`4个2.5G电口 24个千兆电口` 那 4 口只进「电口合计 28」，速率被吞了，
    // 一台 28 口全千兆机照样过。槽位是 rule_only、不能私自卡死，至少要出声。
    let layers = bom_layers("接入交换机 4个2.5G电口 24个千兆电口 1台").expect("清单路径");
    let notes = &layers.1;
    assert!(
        notes.iter().any(|n| n.contains("2.5G") && n.contains("速率没卡")),
        "{}",
        notes.join(" / ")
    );
    // 反例：没写 2.5G 的单子不许冒这条提示
    let plain = bom_layers("接入交换机 24个千兆电口 1台").expect("清单路径");
    assert!(!plain.1.iter().any(|n| n.contains("2.5G")), "{}", plain.1.join(" / "));

    // 单行路径同样要出声
    let d = to_demand(&digest("48个电口 4个2.5G电口 1台"), "48个电口 4个2.5G电口 1台")
        .expect("配得出来");
    let ns = d["parse_notes"].as_array().cloned().unwrap_or_default();
    assert!(
        ns.iter().any(|v| v.as_str().unwrap_or("").contains("2.5G")),
        "{}",
        d["parse_notes"]
    );
}

#[test]
fn standby_layers_do_not_double_capacity() {
    // round 414：`48个千兆电口 2台（主备）` 原来给「合计 96 口」，读起来像要 96 口容量。
    // 主备的意思是「一台倒了另一台顶」，容量按 48 算；口径句必须说清，且要标出主备。
    // 清单路径（真实需求走这条）先判：口径改成主备、并且带 redundancy 标记
    let layers = bom_layers("核心交换机 48个千兆电口 2台（主备）").expect("清单路径");
    let one = layers.0.first().unwrap();
    let lb = one["port_basis"].as_str().expect("多台要有口径");
    assert_eq!(one["redundancy"], "active_standby", "{}", one);
    assert!(lb.contains("主备"), "{}", lb);
    assert!(lb.contains("不乘台数"), "必须说清容量不翻倍：{}", lb);
    assert!(!lb.contains("合计 96 口"), "主备不许再写合计翻倍：{}", lb);

    // 单行路径：`to_demand` 拿不到整段原文，只能从 title 判主备——同样要说出「不乘台数」
    let d = to_demand(
        &digest("48个电口 2台（主备）"),
        "48个电口 2台（主备）",
    )
    .expect("配得出来");
    let line = &d["lines"][0];
    let basis = line["port_basis"].as_str().expect("多台要有口径");
    assert!(basis.contains("主备"), "{}", basis);
    assert!(basis.contains("不乘台数"), "{}", basis);
    // round 415：单行路径也带 redundancy 标记，两条路同字段
    assert_eq!(line["redundancy"], "active_standby", "单行路径同样要标主备");

    // 反例：没写主备的两台，口径句保持原样、不许乱标主备。
    let d2 = to_demand(&digest("48个电口 3台"), "测试单").expect("配得出来");
    let l2 = d2["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["label"] == "有线接入")
        .expect("有线接入层");
    assert!(l2["redundancy"].is_null(), "没写主备就不是主备");
    assert!(l2["port_basis"].as_str().unwrap().contains("合计 48 口"));

}

#[test]
fn multi_unit_port_basis_is_spelled_out() {
    // round 402（P3-395-1）：多台时必须把「合计 / 每台」写出来，客户才能一眼否掉。
    let n = digest("48个电口 3台");
    let d = to_demand(&n, "测试单").expect("配得出来");
    let line = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["label"] == "有线接入")
        .expect("有线接入层");
    let basis = line["port_basis"].as_str().expect("多台要有口径说明");
    assert!(basis.contains("合计 48 口"), "{}", basis);
    assert!(basis.contains("每台 16 口"), "{}", basis);

    let n1 = digest("24个电口 1台");
    let d1 = to_demand(&n1, "测试单").expect("配得出来");
    let l1 = d1["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["label"] == "有线接入")
        .expect("有线接入层");
    assert!(l1["port_basis"].is_null(), "单台没有口径歧义，不乱加话");
}

#[test]
fn layered_list_spells_out_per_unit_basis_too() {
    // round 402：真实需求走清单解析这条路（`48个电口 3台`），口径说明也要在。
    let (lines, _notes) = bom_layers("48个电口 3台").expect("按清单识别");
    let line = &lines[0];
    let basis = line["port_basis"].as_str().expect("多台要有口径说明");
    assert!(basis.contains("每台 ≥48 口"), "{}", basis);
    assert!(basis.contains("合计 144 口"), "{}", basis);

    let (single, _) = bom_layers("48个电口 1台").expect("按清单识别");
    assert!(single[0]["port_basis"].is_null(), "单台不该多话");
}

#[test]
fn bare_25_40_100g_ports_are_read_not_silent() {
    // round 403（P3-392-1）：25/40/100G 裸口原来整段静默，现在必须"认出来并说配不出"。
    for rate in ["25G", "40G", "100G"] {
        let text = format!("交换机 24个{rate}口 1台");
        let n = digest(&text);
        let err = to_demand(&n, &text).expect_err("库里没有该速率，必须拒");
        assert!(err.contains("光口"), "{rate}: {err}");
        assert!(err.contains("没有这一档速率的判定槽位"), "{rate} 要说清是没槽位不是漏读: {err}");
    }
    // `24 个 GE 口` 仍走电口账，不被这条截走
    let n = digest("交换机 24个GE口 1台");
    let v = to_demand(&n, "t").expect("GE 口能配");
    assert_eq!(v["lines"][0]["hard"][0]["slot"], "copper_gige_ports");
}

#[test]
fn layered_bare_40g_ports_get_a_note_instead_of_vanishing() {
    let (lines, notes) = bom_layers("接入交换机 48个千兆电口 1台；核心 24个40G口 2台").expect("清单");
    assert!(lines.iter().any(|l| l["class"] == "out_of_scope"), "40G 层要单列出来");
    assert!(notes.iter().any(|n| n.contains("40G 光口")), "必须有提示：{notes:?}");
}

#[test]
fn generic_fiber_total_plus_gig_subset_is_not_double_counted() {
    // round 404：`48个光口 4个千兆光口` = 合计 48（4 个是千兆），不是 52。
    let n = digest("交换机 48个光口 4个千兆光口 1台");
    let v = to_demand(&n, "t").expect("配得出来");
    let hard = v["lines"][0]["hard"].as_array().unwrap();
    let fib = hard
        .iter()
        .find(|h| h["slot"] == "fiber_ports")
        .and_then(|h| h["at_least"].as_u64())
        .expect("要有光口硬约束");
    assert_eq!(fib, 48, "合计+分项不许加成 52");

    // 反例：两个**独立**字段（千兆 24 + 万兆 4）仍要相加
    let n2 = digest("交换机 24个千兆光口 4个10GE光口 1台");
    let v2 = to_demand(&n2, "t").expect("配得出来");
    let hard2 = v2["lines"][0]["hard"].as_array().unwrap();
    let fib2 = hard2
        .iter()
        .find(|h| h["slot"] == "fiber_ports")
        .and_then(|h| h["at_least"].as_u64())
        .expect("要有光口硬约束");
    assert_eq!(fib2, 24, "独立字段不许被合计规则压掉");
}

#[test]
fn ten_gig_copper_subset_does_not_inflate_copper_total() {
    // round 405：「48 个电口，其中 24 个万兆电口」= 合计 48，不是 72。
    let n = digest("交换机 48个电口 其中24个万兆电口 1台");
    let v = to_demand(&n, "t").expect("配得出来");
    let hard = v["lines"][0]["hard"].as_array().unwrap();
    let cu = hard
        .iter()
        .find(|h| h["slot"] == "copper_ports")
        .and_then(|h| h["at_least"].as_u64())
        .expect("要总电口硬约束");
    assert_eq!(cu, 48, "分项不许把合计抬到 72");
}

#[test]
fn unknown_huge_rate_is_not_taken_as_port_count() {
    // round 406：`125G电口` 不是 125 个口，也不该当成合法速率；要说出来。
    let n = digest("交换机 125G电口 1台");
    assert_eq!(n.ports, None, "125 不许当口数");
    assert!(n.unsure.iter().any(|u| u.contains("125G")), "{:?}", n.unsure);

    // 反例：合法速率与 2 位口数都不受影响
    assert_eq!(digest("交换机 100G口 2台").ports, None);
    assert_eq!(digest("交换机 24个GE口 1台").gige_copper.or(digest("x").ports), Some(24));
    assert_eq!(digest("交换机 24个电口 1台").ports, Some(24));
}

#[test]
fn duplicated_sfp_plus_fragment_is_not_a_gig_fiber_demand() {
    // round 407：`24个SFP+ 4个SFP+` 只该出「万兆 24」，不该多一条「千兆光口 ≥4」。
    for (text, ten, gig) in [
        ("交换机 24个SFP+ 4个SFP+ 1台", 24u64, 0u64),
        ("交换机 8个SFP+ 4个SFP+ 1台", 8, 0),
    ] {
        let n = digest(text);
        let v = to_demand(&n, "t").expect("配得出来");
        let hard = v["lines"][0]["hard"].as_array().unwrap();
        let t = hard
            .iter()
            .find(|h| h["slot"] == "fiber_10g_ports")
            .and_then(|h| h["at_least"].as_u64())
            .expect("要万兆硬约束");
        let g = hard
            .iter()
            .find(|h| h["slot"] == "fiber_ports")
            .and_then(|h| h["at_least"].as_u64())
            .unwrap_or(0);
        assert_eq!((t, g), (ten, gig), "{text}");
    }

    // 反例：带「千兆」标签的仍是独立字段
    let n = digest("交换机 24个千兆光口 4个10GE光口 1台");
    let v = to_demand(&n, "t").expect("配得出来");
    let hard = v["lines"][0]["hard"].as_array().unwrap();
    let g = hard
        .iter()
        .find(|h| h["slot"] == "fiber_ports")
        .and_then(|h| h["at_least"].as_u64())
        .unwrap_or(0);
    assert_eq!(g, 24, "带千兆标签的独立字段不许被抹");
}

#[test]
fn long_layer_label_is_clipped_with_ellipsis() {
    // round 408：标签被截断时必须带「…」，否则客户分不清是原文短还是读丢了。
    let long = "二层接入层交换机 48个千兆电口 4个万兆光口 1台";
    let (lines, _) = bom_layers(long).expect("清单");
    let label = lines[0]["label"].as_str().unwrap();
    assert!(label.ends_with('…'), "被截断的标签要带省略号：{label}");
    assert!(label.chars().count() <= 24, "{}", label.chars().count());

    let short = "接入交换机 48个千兆电口 1台";
    let (l2, _) = bom_layers(short).expect("清单");
    let label2 = l2[0]["label"].as_str().unwrap();
    assert!(!label2.ends_with('…'), "没超长就不许加省略号：{label2}");
}

#[test]
fn beyond_capacity_layers_are_classified_apart() {
    // round 410：25G/40G 这类层不是「另买一台」，要单列超库能力（判据是纯函数，单测钉住）。
    assert!(ictwb_ingest::nlq::layer_beyond_capacity("核心 24个40G口 2台"));
    assert!(ictwb_ingest::nlq::layer_beyond_capacity("汇聚 4个100G口 1台"));
    assert!(!ictwb_ingest::nlq::layer_beyond_capacity("网线 50 箱"));
    assert!(!ictwb_ingest::nlq::layer_beyond_capacity("接入交换机 48个千兆电口 1台"));
    assert!(!ictwb_ingest::nlq::layer_beyond_capacity("光模块 48个"));
}

// round 429：写了「主备」只写 1 台，原来静默按 1 台出——主备至少要两台，这条要求被吞了。
#[test]
fn 主备只写一台要出声且不擅自加倍() {
    let (layers, notes) = bom_layers("核心交换机 48口 1台 主备").expect("清单路径");
    assert_eq!(layers[0]["qty"].as_u64(), Some(1), "不许擅自加倍：{}", layers[0]);
    assert!(
        notes.iter().any(|n| n.contains("主备") && n.contains("1 台")),
        "主备 1 台必须出声：{notes:?}"
    );
    // 正常两台主备不该报这条
    let (_, ok) = bom_layers("接入交换机 24口 2台 主备").expect("清单路径");
    assert!(
        ok.iter().all(|n| !n.contains("只写了 1 台")),
        "两台主备不该出声：{ok:?}"
    );
}

// round 430：「24G口 4个 + 48 个千兆」原来静默合成 72 口/台，等于同一批口算两遍。
// 不改客户数字（24G 不是库里速率档，猜不得），但必须把「读成了多少」说出来并请他改写。
#[test]
fn 速率前置写法要出声且不改口数() {
    let (layers, notes) = bom_layers("接入交换机 24G口 4个 + 48 个千兆 2台").expect("清单路径");
    assert!(
        notes.iter().any(|n| n.contains("24G口 4个") && n.contains("速率槽位")),
        "「24G口 4个」必须出声：{notes:?}"
    );
    // 正常写法不许被这条误伤
    let (_, ok) = bom_layers("接入交换机 48个千兆口 2台").expect("清单路径");
    assert!(ok.iter().all(|n| !n.contains("速率槽位")), "正常写法不该出声：{ok:?}");
    // 数字照旧不动：这条是「出声」，不是替他改需求
    assert_eq!(layers[0]["qty"].as_u64(), Some(2));
}

// round 431：「2.5 台」原来只读到小数点后的 5，台数变 5 台；应向上取整 3 台并出声。
#[test]
fn 小数台数向上取整并出声() {
    let (layers, notes) = bom_layers("接入交换机 24口 4个SFP 2.5 台").expect("清单路径");
    assert_eq!(layers[0]["qty"].as_u64(), Some(3), "2.5 台应取整成 3：{}", layers[0]);
    assert!(
        notes.iter().any(|n| n.contains("2.5 台") && n.contains("向上取整")),
        "取整必须出声：{notes:?}"
    );
    // 整数台数不许被这条误伤
    let (l2, n2) = bom_layers("接入交换机 24口 4个SFP 2台").expect("清单路径");
    assert_eq!(l2[0]["qty"].as_u64(), Some(2));
    assert!(n2.iter().all(|n| !n.contains("向上取整")), "{n2:?}");
}

// round 437（P3-435-1）：40G 有真槽位 `fiber_40g_ports`，写了 2 个 40G 光口就必须**建约束**，
// 不能再像 435 那样只出声——那样会出一份 0 个 40G 口的方案、合计照报还不标「不含 40G」。
#[test]
fn 四十G光口要建约束而不是只出声() {
    let hard = hard_of("接入交换机 48个千兆电口 2个40G光口 1台；");
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_40g_ports" && *n == 2.0),
        "40G 口数必须建约束：{hard:?}"
    );
    let (_, notes) = bom_layers("接入交换机 48个千兆电口 2个40G光口 1台；").expect("清单路径");
    assert!(
        notes.iter().any(|n| n.contains("2 个 40G 光口") && n.contains("已按 40G 口数建约束")),
        "必须说清已经建了约束：{notes:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("合计成本不含 40G 光模块价")),
        "合计不含 40G 模块价必须明说：{notes:?}"
    );
    // 25G 仍无槽位：不许被这条顺手「建约束」成假约束
    let hard25 = hard_of("接入交换机 48个千兆电口 2个25G光口 1台；");
    assert!(
        !hard25.iter().any(|(s, _)| s == "fiber_40g_ports"),
        "25G 不许记成 40G 槽位：{hard25:?}"
    );
}

// round 438（P2-437-1）：客户写下「40G 可用万兆替代」就必须照办——1 个 40G 口折 4 个万兆口，
// 不再硬卡 `fiber_40g_ports` 把整单判死，也不许把这句读成「要万兆上联」。
// round 624（T28 遗留 P3）：只写 40G 光口、没写电口的交换机行，原来因为
// `cu/fi` 都是 0 整段掉 out_of_scope——`交换机2台主备，4个40G光口` 连 2 台主备行都没落。
// 40G 有真槽位 `fiber_40g_ports`，要落 switch 行、建约束，主备语义保留。
#[test]
fn 只写40G光口的交换机行不再掉另需采购() {
    let (lines, notes) = bom_layers("交换机2台主备，4个40G光口").expect("清单路径");
    assert_eq!(lines.len(), 1, "要落一行交换机：{lines:?}");
    assert_eq!(lines[0]["class"], "switch", "品类是交换机：{lines:?}");
    assert_eq!(lines[0]["qty"], 2, "台数是 2：{lines:?}");
    assert_eq!(lines[0]["redundancy"], "active_standby", "主备要保留：{lines:?}");
    let hard: Vec<(String, f64)> = lines[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect();
    assert_eq!(hard, vec![("fiber_40g_ports".to_string(), 4.0)], "40G 口数要建约束：{hard:?}");
    assert!(
        notes.iter().any(|n| n.contains("合计成本不含 40G 光模块价")),
        "合计不含 40G 模块价必须明说：{notes:?}"
    );
    let (lines2, _) = bom_layers("交换机2台，4个40G光口").expect("清单路径");
    assert_eq!(lines2.len(), 1, "要落一行交换机：{lines2:?}");
    assert_eq!(lines2[0]["class"], "switch");
    assert_eq!(lines2[0]["qty"], 2);
    assert!(lines2[0]["redundancy"].is_null(), "未写主备不标冗余：{lines2:?}");
    // 反例：没有设备词、也不带台数的裸高速口段仍走原出口，不许一律吞成交换机行
    let (lines3, notes3) = bom_layers("接入交换机 48个千兆电口 1台；核心 24个40G口 2台").expect("清单");
    assert!(lines3.iter().any(|l| l["class"] == "out_of_scope"), "核心裸 40G 段仍单列：{lines3:?}");
    assert!(notes3.iter().any(|n| n.contains("40G 光口")), "提示仍在：{notes3:?}");

    // round 624 返工（T28 r30 回归 A/B）：
    //   A. 配件词（模块等）不能被放行成整机交换机行（R-06）；
    //   B. 防火墙吞吐、网关出口口径、机框/OLT 专用出口不许被绕过。
    for text in ["交换机2台，4个40G光口模块", "交换机2台，4个40G光口模块，2个40G光模块"] {
        let (ls, ns) = bom_layers(text).expect("配件句要有配件出口");
        assert!(
            !ls.iter().any(|l| l["class"] == "switch" || l["hard"].to_string().contains("fiber_40g_ports")),
            "{text} 不该落成交换机行：{ls:?}"
        );
        let joined = ns.join(" | ");
        assert!(joined.contains("配件"), "{text} 要点名配件：{joined}");
    }
    let (fw_lines, fw_notes) = bom_layers("防火墙2台，4个40G光口，吞吐量4Gbps").expect("防火墙行");
    assert_eq!(fw_lines[0]["class"], "firewall");
    assert_eq!(fw_lines[0]["expect"][0]["slot"], "fw_throughput_gbps");
    assert_eq!(fw_lines[0]["expect"][0]["demand"], 4.0);
    assert!(fw_notes.iter().any(|n| n.contains("下单前必须按该型号彩页人工核对")), "{fw_notes:?}");
    let (_, fw_notes2) = bom_layers("防火墙2台，4个40G光口").expect("防火墙行");
    assert!(fw_notes2.iter().any(|n| n.contains("防火墙没写吞吐量")), "{fw_notes2:?}");
    for text in ["路由器2台，4个40G光口", "网关2台，4个40G光口"] {
        let (ls, ns) = bom_layers(text).expect("网关行");
        assert_eq!(ls[0]["class"], "gateway", "{text}: {ls:?}");
        assert!(ns.iter().any(|n| n.contains("按出口网关这一类配")), "{text}: {ns:?}");
    }
    for text in ["机框2台，4个40G光口", "OLT 2台，4个40G光口"] {
        if let Some((ls, _)) = bom_layers(text) {
            assert!(
                ls.iter().all(|l| l["class"] == "out_of_scope"),
                "{text} 应走超库/另需出口，不许落成可配单行：{ls:?}"
            );
        }
    }
}

// round 625（T28 r31 既有 P3）：`双电源` / `40G光纤口` 是合法整机措辞，
// 不能被旧配件词表的「电源」「光纤」误挡进配件出口；真配件仍拦。
#[test]
fn 双电源与40G光纤口不被配件词表误挡() {
    let (ls, ns) = bom_layers("交换机2台，4个40G光口，双电源").expect("交换机行");
    assert_eq!(ls[0]["class"], "switch");
    assert_eq!(ls[0]["qty"], 2);
    let hard: Vec<(String, f64)> = ls[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect();
    assert_eq!(hard, vec![("fiber_40g_ports".to_string(), 4.0)]);
    assert!(ns.iter().any(|n| n.contains("双电源冗余")), "双电源要出声：{ns:?}");
    let (ls2, _) = bom_layers("交换机2台，4个40G光纤口").expect("交换机行");
    assert_eq!(ls2[0]["class"], "switch");
    let hard2: Vec<(String, f64)> = ls2[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect();
    assert_eq!(hard2, vec![("fiber_40g_ports".to_string(), 4.0)], "40G光纤口按 40G 光口建约束");
    // 真配件与防火墙等专用分支仍按原出口，不许借这轮放行
    for text in ["交换机2台，4个40G光口模块", "交换机2台，4个40G光纤模块", "交换机2台，4个40G光纤跳线"] {
        if let Some((ls, ns)) = bom_layers(text) {
            assert!(
                !ls.iter().any(|l| l["class"] == "switch" && l["hard"].to_string().contains("fiber_40g_ports")),
                "{text} 仍是配件，不许落交换机行：{ls:?}"
            );
            let _ = ns;
        }
    }
    let (fw, fw_ns) = bom_layers("防火墙2台，4个40G光口，吞吐量4Gbps").expect("防火墙");
    assert_eq!(fw[0]["class"], "firewall");
    assert_eq!(fw[0]["expect"][0]["slot"], "fw_throughput_gbps");
    assert!(fw_ns.iter().any(|n| n.contains("人工核对")));

    // round 626（T28 r32 P3）：后置口数字与 `光纤接口/光纤端口` 两种同义写法也要落 40G 槽位。
    for text in [
        "交换机2台，40G光纤口 4个",
        "交换机2台，4个40G光纤接口",
        "交换机2台，4个40G光纤端口",
    ] {
        let (ls3, _) = bom_layers(text).expect("交换机行");
        assert_eq!(ls3[0]["class"], "switch", "{text}: {ls3:?}");
        let h: Vec<(String, f64)> = ls3[0]["hard"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
            .collect();
        assert_eq!(h, vec![("fiber_40g_ports".to_string(), 4.0)], "{text}: {h:?}");
    }
}

#[test]
fn 四十G明说可万兆替代就折成万兆口() {
    let text = "接入交换机 48个千兆电口 2个40G光口（40G可用万兆替代） 1台；";
    let hard = hard_of(text);
    assert!(
        !hard.iter().any(|(s, _)| s == "fiber_40g_ports"),
        "明说可替代时不该再卡 40G 槽位：{hard:?}"
    );
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_10g_ports" && *n == 8.0),
        "2 个 40G 口要折成 8 个万兆口：{hard:?}"
    );
    let (_, notes) = bom_layers(text).expect("清单路径");
    assert!(
        notes.iter().any(|n| n.contains("折成 8 个万兆口") && n.contains("速率下降")),
        "折算与降速必须说清：{notes:?}"
    );
    // 没写「可用万兆替代」的仍然硬卡 40G（不许一放宽就全松）
    let strict = hard_of("接入交换机 48个千兆电口 2个40G光口 1台；");
    assert!(strict.iter().any(|(s, n)| s == "fiber_40g_ports" && *n == 2.0), "{strict:?}");
}

// round 439（P3-438-2）：万兆已经当端口需求进 hard 之后，不许再冒出一句「万兆上联没有判定槽位」——
// 同一页一边「已按万兆 SFP+ 数筛」一边「没槽位」，客户不知道信哪句。
#[test]
fn 万兆已进端口账就不再提万兆上联没槽位() {
    let (_, notes) = bom_layers("接入交换机 48个千兆电口 8个万兆光口 1台；").expect("清单路径");
    assert!(
        notes.iter().any(|n| n.contains("已按官网「万兆SFP+光口」数筛")),
        "端口账那句要在：{notes:?}"
    );
    assert!(
        !notes.iter().any(|n| n.contains("万兆上联")),
        "万兆已进端口账，不该再说上联没槽位：{notes:?}"
    );
    // 反过来：只写「上联要万兆」但没写口数的，仍然要提示没槽位（不许一改就全静音）
    let (_, ok) = bom_layers("接入交换机 24个千兆电口 上联要万兆 1台；").expect("清单路径");
    assert!(
        ok.iter().any(|n| n.contains("万兆上联")),
        "没给口数的万兆上联仍要提示：{ok:?}"
    );
}

// ---------- round 450：带端口的 AP 层不许落成交换机 ----------

#[test]
fn ap_with_ports_stays_ap_not_switch() {
    // 448 的最强反对：「AP 要 4 个千兆光口 1 台」判成 switch，447 写 0 的改善在这句话上等于零。
    // 根因是 AP 分支只写在「本段没写端口」那条路上，写了光口就走不到。
    let (lines, _) = bom_layers("AP 要 4 个千兆光口 1 台").expect("要成层");
    assert_eq!(lines[0]["class"], "ap", "点名 AP 的层必须是 ap：{lines:?}");
    let hard: Vec<(String, f64)> = lines[0]["hard"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| Some((r["slot"].as_str()?.to_string(), r["at_least"].as_f64()?)))
        .collect();
    assert!(
        hard.iter().any(|(s, n)| s == "fiber_ports" && *n == 4.0),
        "4 个千兆光口要进 fiber_ports，不能因为换了类就丢：{hard:?}"
    );
}

#[test]
fn controller_with_ports_is_not_ap() {
    // D-495 的教训：一段里有「AP」二字就把控制器当 30 台 AP 配出去。判类放宽到「带端口的层」时
    // 必须把这条挡住，否则这个放宽会重开旧洞。
    let (lines, _) = bom_layers("无线控制器 4个千兆光口 1台").expect("要成层");
    assert_ne!(lines[0]["class"], "ap", "控制器不是 AP：{lines:?}");
}

// ---------- round 451：to_demand 这条路上的 AP 判类 ----------

#[test]
fn ap_port_only_text_is_ap_layer_not_switch() {
    // 「办公区无线覆盖，AP 要 4 个千兆光口」走 to_demand（没有「N 台」）：
    // 原来只会生成 switch 层，「AP 要几个光口」被当成一台交换机，450 接通的判类在这条路上等于没接。
    let t = "办公区无线覆盖，AP 要 4 个千兆光口";
    let d = to_demand(&digest(t), t).expect("要能成需求");
    let lines = d["lines"].as_array().expect("要有层");
    assert!(
        lines.iter().any(|l| l["class"] == "ap"),
        "点名 AP 且没写交换机，必须是 ap 层：{d}"
    );
    let ap = lines.iter().find(|l| l["class"] == "ap").unwrap();
    let hard = ap["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|r| r["slot"] == "fiber_ports" && r["at_least"] == 4.0),
        "4 个千兆光口要落在 AP 这层的 hard 里：{ap}"
    );
}

#[test]
fn ap_word_is_one_implementation() {
    // round 455：判据原来有两份（nlq 的 looks_like_ap 内联一份、ask.rs 一份）。
    // 现在 `ap_word` 是唯一一份，`looks_like_ap` 与 ask 的「要供电的设备」都调它。
    for (s, want) in [
        ("AP 要 4 个千兆光口", true),
        ("吸顶ap 3 台", true),
        ("支持 CAPWAP 集中管理", false),
        ("接入层 MAP 交换机", false),
        ("capwap", false),
    ] {
        assert_eq!(ap_word(s), want, "ap_word(「{s}」) 判错了");
    }
}

#[test]
fn comma_joined_ports_and_ap_split_into_two_layers() {
    // D-588（round 453，review 451 未做项）：分段符只有 `；;\n。`，
    // 「机房 4 个光口，30 台 AP」被当成一段，整段判成 AP、4 个光口落到 AP 头上
    // （等于 30 台 AP 每台要 4 个光口）。现在在「左边提到口 + 右边 N 台设备」这个边界上拆开。
    let t = "机房 4 个光口，30 台 AP";
    // 走命令行同一条路（`parse_demand_text` 是先 `bom_layers`、不成再 `to_demand`）；
    // 只测 `to_demand` 会绕开清单那条路，那是 451 犯过的错。
    let d = demand_of(t);
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines.len(), 2, "一句里两种设备必须拆成两层：{d}");
    let sw = lines.iter().find(|l| l["class"] == "switch").expect("机房要 4 个光口 → 交换机层");
    assert_eq!(sw["qty"], 1.0, "没写台数按 1 台占位");
    assert!(
        sw["hard"].as_array().unwrap().iter().any(|r| r["slot"] == "fiber_ports"),
        "4 个光口要落在交换机这层：{sw}"
    );
    let ap = lines.iter().find(|l| l["class"] == "ap").expect("30 台 AP → AP 层");
    assert_eq!(ap["qty"], 30.0);
    assert!(ap["hard"].as_array().unwrap().is_empty(), "光口不是 AP 的：{ap}");
}

#[test]
fn comma_before_tail_qty_is_not_split() {
    // 反例：单位跟在规格后面的正常写法，「交换机 24 个电口，2 台」不能拆成两层。
    let t = "交换机 24 个电口，2 台";
    let d = demand_of(t);
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines.len(), 1, "同一台设备的规格与台数不许拆开：{d}");
    assert_eq!(lines[0]["qty"], 2.0, "台数要跟着那一层走：{d}");
    assert!(
        lines[0]["hard"].as_array().unwrap().iter().any(|r| r["slot"] == "copper_ports"),
        "24 个电口要留在同一层：{d}"
    );
}

#[test]
fn ports_then_switches_are_one_layer_not_two() {
    // round 456（review 453 P2-453-1，两轮未动的最高优先项）：
    // 453 按「右段以 N 台+设备开头」就拆，把 `机房 24 个电口，2 台交换机` 拆成
    // 「24 口 1 台」+「另需采购 2 台交换机 ×2」——客户要 2 台，拿到 1 台，还得自己去买 2 台。
    // 判据改成：右段是「端口天然主人」（交换机/网桥/OLT/机框）且左段没写设备名 → 不拆，台数并回端口层。
    for (t, qty) in [
        ("机房 24 个电口，2 台交换机", 2.0),
        ("机房 24 个电口，1 台交换机", 1.0),
        ("机房 24 个电口，2 台 POE 交换机", 2.0),
        ("机房 24 个电口，2 台核心交换机", 2.0),
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines.len(), 1, "同一台交换机的口数与台数不许拆开：{t} → {d}");
        assert_eq!(lines[0]["qty"], qty, "台数要落在这一层：{t} → {d}");
        assert_eq!(lines[0]["class"], "switch", "别判成别的品类：{t} → {d}");
        assert!(
            d.get("out_of_scope").is_none(),
            "不许再冒出「另需采购 N 台交换机」：{t} → {d}"
        );
    }
}

#[test]
fn ap_and_switch_in_one_sentence_keeps_both() {
    // round 456（review 454 P2-454-1，审查方点的「最强反对」）：
    // 454 把「段里有交换机就不算 AP」执行到底，于是 `30 台 AP 和 2 台交换机`
    // 整句配不出来——客户明明写了 30 台 AP。现在先按设备词切开再判类。
    for t in ["30 台 AP 和 2 台交换机", "30 台 AP 加 2 台交换机", "30 台 AP、2 台交换机"] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        let ap = lines
            .iter()
            .find(|l| l["class"] == "ap")
            .unwrap_or_else(|| panic!("30 台 AP 那半要出来：{t} → {d}"));
        assert_eq!(ap["qty"], 30.0, "AP 台数不许丢：{t} → {d}");
        // round 457（review 456 P2-456-1）：没写端口的那半**不许**掉进「另需采购（库里没有）」——
        // 库里明明有交换机，客户会被劝去别家买。改走追问：notes 里点名这半句缺端口数。
        assert!(
            d.get("out_of_scope").is_none(),
            "库里明明有交换机，不许说成「另需采购」：{t} → {d}"
        );
        let notes = d["parse_notes"].to_string();
        assert!(
            notes.contains("没写端口数"),
            "缺端口的那半要明说要补端口：{t} → {d}"
        );
    }
    // 交换机带口数的写法：两层，AP 那半仍是 30 台，交换机 2 台 8 口。
    let t = "30 台 AP，2 台 8 口交换机";
    let d = demand_of(t);
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines.len(), 2, "两样设备要出两层：{d}");
    assert!(
        lines.iter().any(|l| l["class"] == "ap" && l["qty"] == 30.0),
        "30 台 AP 不许被整段判成交换机：{d}"
    );
    let sw = lines.iter().find(|l| l["class"] == "switch").expect("交换机那层");
    assert_eq!(sw["qty"], 2.0, "交换机台数是 2 台：{d}");
}

/// round 457（review 455 Q1）：判「是不是 AP」只许走 `nlq::ap_word` / `ap_like`，
/// **不许在别处再写一次 `contains("AP")`**。
///
/// 理由是可机检的历史：450 用裸 `contains("AP")` 判类，`CAPWAP` / `MAP` 全被当成 AP，
/// 一台带 CAPWAP 的 8 口交换机被判成 AP 层、按 AP 口径 0 台可选、客户拿到「配不出来」；
/// 452/454 两轮才把三处判类收干净。收干净不等于不会复发——455 的判词实测过：
/// 把 `ap_word` 换回裸 `contains("AP")`，只有一个用例红，探针会跟着变。
/// 这条用例把「词表只写一份」变成仓库级断言：谁再抄一份，最后一个参数都不用传就红。
///
/// 白名单按「文件 + 函数」而非行号：只放行 `nlq.rs` 里 `fn ap_word` 内部那一次。
#[test]
fn contains_ap_is_centralized() {
    use std::path::PathBuf;
    // core/ingest/tests/nlq.rs → CARGO_MANIFEST_DIR = core/ingest → 上两级 = 仓库根
    let root: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("仓库根")
        .to_path_buf();
    let mut offenders: Vec<String> = Vec::new();
    let mut checked = 0usize;
    let mut stack = vec![root.join("core")];
    let mut files: Vec<PathBuf> = Vec::new();
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                // 只扫 src/：tests/ 里出现这个字符串是注释或断言文本，不算实现
                if p.file_name().is_some_and(|n| n == "target") {
                    continue;
                }
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") && p.to_string_lossy().contains("/src/") {
                files.push(p);
            }
        }
    }
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        checked += 1;
        let mut in_ap_word = false;
        let mut depth: i32 = 0;
        let mut ap_word_depth: i32 = -1;
        let mut inside_ap_word = false;
        for (i, line) in text.lines().enumerate() {
            let t = line.trim_start();
            if t.starts_with("fn ap_word") {
                in_ap_word = true;
                ap_word_depth = depth;
            }
            if in_ap_word && t.starts_with('}') && depth == ap_word_depth + 1 {
                in_ap_word = false;
            }
            inside_ap_word = in_ap_word;
            if !t.starts_with("//") && line.contains("contains(\"AP\")") && !inside_ap_word {
                offenders.push(format!("{}:{}: {}", f.display(), i + 1, t));
            }
            depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
            if in_ap_word && depth <= ap_word_depth {
                in_ap_word = false;
            }
        }
    }
    assert!(checked > 10, "一个源文件都没扫到，路径算错了：只扫到 {checked} 个");
    assert!(
        offenders.is_empty(),
        "判类词表又抄了一份——只许在 nlq.rs 的 fn ap_word 里出现一次 `contains(\"AP\")`：\n{}",
        offenders.join("\n")
    );
}

#[test]
fn refusal_says_counts_ports_not_wireless() {
    // round 457（review 456 P3-456-3）：这条新拒答句是客户唯一读到的东西，却没有任何守卫
    // （`prompt-lines.txt` 跑的是 `plan_network`，看不到解析阶段的拒答——所以守在这里）。
    let t = "接入层交换机 支持 CAPWAP 管理，共 5 台";
    let d = demand_of_err(t).expect_err("这句应当拒答（没写端口数）");
    assert!(d.contains("你写了 5 台交换机"), "要点名客户写过的设备和台数：{d}");
    assert!(d.contains("没写要几个口"), "要说清缺什么：{d}");
    assert!(!d.contains("也没说无线"), "不许再说「既没说端口，也没说无线」：{d}");

    // round 460：中文数字台数也要认（原来这里自己抄了一份只认阿拉伯数字的扫描）。
    let two = demand_of_err("交换机 两台").expect_err("这句也该拒答");
    assert!(two.contains("你写了 2 台交换机"), "「两台」要读成 2 台：{two}");
    // 一个数字都没写时不许硬说「这台」（量词错，且客户可能写了好几台）
    let bare = demand_of_err("交换机").expect_err("这句也该拒答");
    assert!(!bare.contains("这台"), "没写台数就别替他说「这台」：{bare}");
    assert!(bare.contains("你写了交换机"), "{bare}");

    // round 462（review 461 P2-461-1）：台数必须来自**这台设备自己那一段**。
    // 原来拿全句台数配「句里有交换机」：`30 台无线AP楼，2 台交换机` 被回成「你写了 30 台交换机」，
    // 台数是 AP 的、设备名是交换机的，一句话两处都说错。
    // round 516：这句不再拒答了——服务器不是端口提供方，交换机该落一行（待定、不计价），
    // 服务器进「另需采购」。拒答口径改由**台数落点**守住：交换机必须是 2 台，绝不能是 30 台。
    let d = demand_of("30 台服务器，2 台交换机");
    let lines = d["lines"].as_array().unwrap();
    let sw = lines.iter().find(|l| l["class"] == "switch").expect("交换机要落行");
    assert_eq!(sw["qty"], 2, "台数要取交换机自己那一段，不是服务器的 30：{sw:?}");
    // 测试走 `bom_layers` 这条路，库外物料是 class=out_of_scope 的占位层（由 bin 抽成「另需采购」）
    assert!(
        lines.iter().any(|l| {
            l["class"] == "out_of_scope"
                && l["label"].as_str().unwrap_or("").contains("服务器")
        }),
        "服务器要进另需采购占位层：{lines:?}"
    );
    // 真·无端口无台数的那句仍拒答，且不许把量词说错
    let still = demand_of_err("交换机").expect_err("没台数没口数该拒答");
    assert!(still.contains("你写了交换机"), "{still}");
}

#[test]
fn chinese_numerals_reach_qty() {
    // round 460：客户口语写「两台」，原来 qty 抽不到 → 整行按 1 台算，等于台数被吞。
    for (t, want) in [
        ("24 口交换机 两台", 2.0),
        ("24 口交换机两台", 2.0),
        ("24 口交换机 十二台", 12.0),
        ("24 口交换机 二十台", 20.0),
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines[0]["qty"], want, "中文数字台数没进 qty：{t} → {d}");
    }
    // 中文数字也要能当切分点：`30 台 AP 和 两台交换机`
    let d = demand_of("30 台 AP 和 两台交换机");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "AP 层出来、交换机缺端口走追问：{d}");
    assert_eq!(lines[0]["qty"], 30.0, "{d}");

    // round 462（review 460 P2-460-2）：`千 / 万` 原来不认——`24 口交换机 一万台` 抽不到台数，
    // 整行按 **1 台** 出，少 9999 台还不吭声。这类静默错数比拒答危险。
    for (t, want) in [
        ("24 口交换机 一万台", 10000.0),
        ("24 口交换机 三千五百台", 3500.0),
        ("24 口交换机 一千台", 1000.0),
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines[0]["qty"], want, "万/千台数没进 qty：{t} → {d}");
    }

    // round 464（review 462 P2-462-1）：阿拉伯数字 + 千/万 必须**相乘**。
    // 原来 `20 万台` 只读到「万」=10000，前面的 20 被丢掉：20000 台的单子读成 10000 台
    // （24 口机差 349 万 vs 698 万），而且一声不响。判据就是乘法本身。
    for (t, want) in [
        ("24 口交换机 20 万台", 200000.0),
        ("24 口交换机 2 万台", 20000.0),
        ("24 口交换机 1.5 万台", 15000.0),
        ("24 口交换机 2 千台", 2000.0),
        ("24 口交换机 二十万台", 200000.0),
        // 中文数字与「万」之间隔了空格时，回扫会断成「二十」+「万」→ 只读到 10000。
        // 跨空格拼回去整段读：这是同一句话，不许因为一个空格少一个数量级。
        ("24 口交换机 二十 万台", 200000.0),
        ("24 口交换机 二十四 万台", 240000.0),
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines[0]["qty"], want, "阿拉伯+千/万 没相乘：{t} → {d}");
    }

    // round 464（review 462 P3-462-3）：读不出来的写法必须拒答，**不许回落 1 台**。
    // 判词 §6 的口径：出现文法外字符（廿/俩/壹佰/〇/半）就是「读不出」，要说出读不出来。
    for t in [
        "24 口交换机 廿台",
        "24 口交换机 俩台",
        "24 口交换机 壹佰台",
        "24 口交换机 二〇台",
        "24 口交换机 半台",
    ] {
        let err = demand_of_err(t).expect_err(&format!("读不出的台数必须拒答，不能当 1 台：{t}"));
        assert!(err.contains("台数写法认不出来"), "拒答要说清是台数读不出：{t} → {err}");
    }
    // 别打偏：`AP 几个口` 问的是端口数，不是台数读不出——这句不许被台数拒答顶掉
    let e = demand_of_err("AP 几个口").expect_err("这句本来也配不出来");
    assert!(!e.contains("台数写法认不出来"), "端口提问不该被台数拒答顶掉：{e}");
}

#[test]
fn site_ports_after_device_are_a_second_layer() {
    // round 458（D-590 解除）：`30 台 AP，机房 4 个光口` 原来并成一层，4 个口被按 30 台摊成
    // 「每台 ≥4 口、合计 120 口」——客户要的其实是机房那一台交换机有 4 个光口。
    let d = demand_of("30 台 AP，机房 4 个光口");
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines.len(), 2, "两样东西要出两层：{d}");
    let ap = lines.iter().find(|l| l["class"] == "ap").expect("AP 层");
    assert_eq!(ap["qty"], 30.0, "AP 台数：{d}");
    assert!(
        ap["hard"].as_array().map(|h| h.is_empty()).unwrap_or(true),
        "4 个光口不许摊到 AP 头上：{d}"
    );
    let sw = lines.iter().find(|l| l["class"] == "switch").expect("机房那台");
    assert_eq!(sw["qty"], 1.0, "没写台数按 1 台占位：{d}");
    assert!(
        sw["hard"].as_array().unwrap().iter().any(|r| r["slot"] == "fiber_ports"),
        "4 个光口落在机房那台上：{d}"
    );
}

#[test]
fn per_ap_ports_are_not_split() {
    // 反例（D-590 的判据里写明的不许拆）：
    // ① `30 台 AP，4 个千兆光口` 没有场所词 → 是「每台 4 个口」；
    // ② 带「每台」的更明确 → 也不许拆。
    for t in ["30 台 AP，4 个千兆光口", "30 台 AP，机房 4 个光口 每台"] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines.len(), 1, "每台几口是一层：{t} → {d}");
        assert_eq!(lines[0]["class"], "ap", "仍是 AP 层：{t} → {d}");
        assert!(
            lines[0]["hard"].as_array().unwrap().iter().any(|r| r["slot"] == "fiber_ports"),
            "每台 ≥4 口要留在 AP 层：{t} → {d}"
        );
    }
}

#[test]
fn speed_word_after_qty_keeps_the_split() {
    // round 458：`30 台 AP 和 2 台 25G 交换机` 原来在「台」后读到 `25G` 就放弃拆段，
    // 整句并回一段、判不出 AP、直接配不出来。现在台数与设备名之间允许速率词。
    let d = demand_of("30 台 AP 和 2 台 25G 交换机");
    let lines = d["lines"].as_array().expect("要有层");
    let ap = lines.iter().find(|l| l["class"] == "ap").expect("AP 那半要出来");
    assert_eq!(ap["qty"], 30.0, "AP 台数不许丢：{d}");
    assert!(d.get("out_of_scope").is_none(), "库里有的品类不许说成另需采购：{d}");
}

#[test]
fn district_ap_word_is_not_a_device_name() {
    // round 457（review 456 P3-456-1）：「AP 区」是区域名，不是无线接入点。
    // 456 与 455 都把它判成 ap ×1 + 另需采购 2 台交换机，plan 一条都配不出来。
    let t = "AP 区 24 个电口，2 台交换机";
    let d = demand_of(t);
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines.len(), 1, "一句就是一层的账：{d}");
    assert_eq!(lines[0]["class"], "switch", "「AP 区」里的 AP 不是设备：{d}");
    assert_eq!(lines[0]["qty"], 2.0, "台数落在这一层：{d}");
    assert!(d.get("out_of_scope").is_none(), "不许冒出另需采购：{d}");
}

#[test]
fn modifiers_before_device_name_keep_both_halves() {
    // round 459（review 457 P2-457-2）：`N 台` 与设备名之间的修饰语（万兆/PoE/核心/三层…）不许把整句并回去。
    // 457 实测：这四句整句 REFUSE，连 30 台 AP 一起丢。
    for t in [
        "30 台 AP 和 2 台万兆交换机",
        "30 台 AP 和 2 台 PoE 交换机",
        "30 台 AP 和 2 台核心交换机",
        "30 台 AP 和 2 台三层交换机",
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        let ap = lines.iter().find(|l| l["class"] == "ap").expect("AP 那半要出来");
        assert_eq!(ap["qty"], 30.0, "30 台 AP 不许丢：{t} → {d}");
        if t.contains("PoE") {
            // D-869：明确写了 PoE 的交换机按同单 AP 台数自动定端口（30÷2=15），不再挂待定。
            assert_eq!(lines.len(), 2, "PoE 交换机要保留并进入选型：{t} → {d}");
            let sw = lines.iter().find(|l| l["class"] == "switch").expect("PoE 交换机行");
            assert!(sw["pricing"].is_null(), "不再排除计价：{t} → {d}");
            assert!(sw["pending_spec"].is_null(), "不再待定：{t} → {d}");
            let hard = sw["hard"].as_array().expect("硬约束");
            assert!(hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"] == 15), "{t} → {d}");
            assert!(hard.iter().any(|h| h["slot"] == "poe" && h["at_least"] == 15), "{t} → {d}");
        } else {
            assert_eq!(lines.len(), 1, "只出 AP 层（交换机缺端口不算层）：{t} → {d}");
        }
    }
    // 带端口的修饰语句仍要出两层
    let d = demand_of("30 台 AP 和 2 台 24 口万兆交换机");
    assert_eq!(d["lines"].as_array().unwrap().len(), 2, "两层：{d}");
}

#[test]
fn olt_or_chassis_half_is_asked_not_dropped() {
    // round 459：OLT / 机框 库里都有（OLT 100+ 型号），拆出来的后半缺端口只能追问，不能说「库里没有」。
    for t in ["30 台 AP 和 2 台 OLT", "30 台 AP 和 2 台机框"] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 1, "只出 AP 层：{t} → {d}");
        assert_eq!(lines[0]["qty"], 30.0, "{t} → {d}");
        let oos = d["out_of_scope"].as_array().cloned().unwrap_or_default();
        assert!(oos.is_empty(), "不许落进「另需采购」：{t} → {d}");
        let notes = d["parse_notes"].to_string();
        assert!(notes.contains("没写端口数"), "要点名追问端口：{t} → {d}");
    }
}

#[test]
fn ap_place_words_are_not_device_names() {
    // round 459（review 457 P3-457-1）：判「AP 后面跟的是不是区域词」，不再枚举字面。
    for t in ["AP 区 24 个电口，2 台交换机", "AP 厅 24 个电口，2 台交换机", "AP 楼 24 个电口，2 台交换机"] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 1, "地名不算设备：{t} → {d}");
        assert_eq!(lines[0]["class"], "switch", "品类：{t} → {d}");
        assert_eq!(lines[0]["qty"], 2.0, "台数：{t} → {d}");
    }
    // 反例：AP 后面不是区域词就不是地名——但 round 463 起，这里**不再**记成「一台 AP 要 24 个电口」
    // （一台 AP 只有 1～2 个网口，24 口是接它的交换机的），改记到交换机那半并出声。
    // 判「是不是地名」与「口算谁的」是两件事：地名句不出那条提示，见 `ap_with_copper_ports_only_is_the_switch_that_feeds_it`。
    let d = demand_of("AP 24 个电口，2 台交换机");
    assert_eq!(d["lines"][0]["class"], "switch", "24 口归交换机：{d}");
    assert!(
        d["parse_notes"].to_string().contains("已按「接 AP 的交换机」算"),
        "真 AP（非地名）要出这条提示：{d}"
    );

    // round 461（review 459 P2-459-1）：`N 台 AP 楼` 的 AP 仍是设备——抹掉它以后不能把整句判死。
    for t in ["30 台 AP 楼，2 台交换机", "30 台 AP 园区，2 台交换机"] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("这句必须还能配：{t}");
        assert_eq!(lines.len(), 1, "只出 AP 层（交换机缺端口走追问）：{t} → {d}");
        assert_eq!(lines[0]["class"], "ap", "{t} → {d}");
        assert_eq!(lines[0]["qty"], 30.0, "30 台不许丢：{t} → {d}");
        let notes = d["parse_notes"].to_string();
        assert!(notes.contains("没写端口数"), "后半要点名追问：{t} → {d}");
    }

    // round 462（review 461 P2-461-1）：台和 AP 之间夹修饰语（`无线 AP`）也是同一件事。
    // 原来判不出设备名 → 不拆段 → 整句丢弃，拒答还写成「你写了 30 台交换机」。
    for t in ["30 台无线AP楼，2 台交换机", "30 台无线 AP 楼，2 台交换机"] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("这句必须还能配：{t}");
        assert_eq!(lines.len(), 1, "只出 AP 层（交换机缺端口走追问）：{t} → {d}");
        assert_eq!(lines[0]["class"], "ap", "{t} → {d}");
        assert_eq!(lines[0]["qty"], 30.0, "30 台 AP 不许丢：{t} → {d}");
        assert!(
            d["parse_notes"].to_string().contains("没写端口数"),
            "交换机那半仍要追问：{t} → {d}"
        );
    }
}

#[test]
fn ap_with_copper_ports_only_is_the_switch_that_feeds_it() {
    // round 463（review 457 Q1 指的方向）：`AP 24 个电口，2 台交换机` 原来把 24 口记成「1 台 AP 要 24 口」，
    // 库里 0 台 AP 能过这条硬约束 → 整单配不出来（端到端实测「可选 0」）。
    // 现实里一台 AP 只有 1～2 个网口，24 个电口是**接它的那台交换机**的。
    let d = demand_of("AP 24 个电口，2 台交换机");
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines.len(), 1, "并成一层，不许凭空多一层 AP：{d}");
    assert_eq!(lines[0]["class"], "switch", "{d}");
    assert_eq!(lines[0]["qty"], 2.0, "台数取交换机那半：{d}");
    assert_eq!(lines[0]["hard"][0]["at_least"], 24.0, "24 口要落在这层：{d}");
    assert!(
        d["parse_notes"].to_string().contains("已按「接 AP 的交换机」算"),
        "换了账必须说出来：{d}"
    );

    // 光口仍是 AP 上联（`AP 要 4 个千兆光口` → AP 层 4 个光口）——老行为不许被顺手改掉
    let f = demand_of("AP 要 4 个千兆光口");
    assert_eq!(f["lines"][0]["class"], "ap", "{f}");
    assert_eq!(f["lines"][0]["hard"][0]["at_least"], 4.0, "{f}");

    // 地名写法（`AP 区 / AP 楼`）不该多出一条「按交换机算」的提示
    for t in [
        "AP 区 24 个电口，2 台交换机",
        "AP 楼 24 个电口，2 台交换机",
    ] {
        let d = demand_of(t);
        assert_eq!(d["lines"][0]["class"], "switch", "{t} → {d}");
        assert!(
            !d["parse_notes"].to_string().contains("已按「接 AP 的交换机」算"),
            "地名不该出这条提示：{t} → {d}"
        );
    }

    // round 464（review 462 P2-462-2）：上一轮把「台 + 修饰语 + AP」放宽成设备名后，
    // `2 台双频 AP 楼 24 个电口，2 台交换机` 从 461 的 switch×2/698 退成 ap×2/无金额——
    // 地名里的 AP 被当设备，24 口记到 AP 头上，客户明写的 2 台交换机也丢了。
    // 判据：三种修饰语都必须回到「一层 switch、24 口、2 台」。
    for t in [
        "2 台双频 AP 楼 24 个电口，2 台交换机",
        "2 台无线 AP 楼 24 个电口，2 台交换机",
        "2 台千兆 AP 楼 24 个电口，2 台交换机",
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines.len(), 1, "地名里的 AP 不许单独成层：{t} → {d}");
        assert_eq!(lines[0]["class"], "switch", "{t} → {d}");
        assert_eq!(lines[0]["qty"], 2.0, "台数取交换机那半：{t} → {d}");
        assert_eq!(lines[0]["hard"][0]["at_least"], 24.0, "24 口要落在这层：{t} → {d}");
        assert!(
            d["parse_notes"].to_string().contains("已按「接 AP 的交换机」算"),
            "换了账必须说出来：{t} → {d}"
        );
    }

    // 小写 `ap 楼` 是同一句话（大小写不该改变账）：电口同样归交换机，并出声
    let small = demand_of("2 台双频 ap 楼 24 个电口，2 台交换机");
    assert_eq!(small["lines"][0]["class"], "switch", "{small}");
    assert_eq!(small["lines"][0]["qty"], 2.0, "{small}");
    assert!(
        small["parse_notes"].to_string().contains("已按「接 AP 的交换机」算"),
        "小写 ap 也要说明换账：{small}"
    );

    // 没有电口时不许多嘴：`30 台 AP 楼，2 台交换机` 仍是 AP 层（461 的老口径）
    let d = demand_of("30 台 AP 楼，2 台交换机");
    assert_eq!(d["lines"][0]["class"], "ap", "{d}");
    assert_eq!(d["lines"][0]["qty"], 30.0, "{d}");
}

#[test]
fn gong_and_bare_qty_tail_are_not_silent() {
    // round 464（review 462 P3-462-1）：「共」只是语气词，不许把拆分打掉。
    // 原来 `30 台 AP，共 2 台交换机` 整句拒答（只提交换机，AP 那半无声消失）；
    // 去掉「共」就正常——同一句话，不能因为多一个「共」结果不同。
    for t in [
        "30 台 AP，共 2 台交换机",
        "30 台 AP，合计 2 台交换机",
        "30 台 AP，一共 2 台交换机",
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines.len(), 1, "AP 层要出来、交换机缺端口走追问：{t} → {d}");
        assert_eq!(lines[0]["class"], "ap", "{t} → {d}");
        assert_eq!(lines[0]["qty"], 30.0, "{t} → {d}");
        assert!(
            d["parse_notes"].to_string().contains("2 台交换机"),
            "被放到一边的那半必须点名：{t} → {d}"
        );
    }

    // round 464（review 462 P3-462-2）：句尾只有台数、没写设备，不能静默丢。
    for t in ["30 台 AP，共 5 台", "30 台 AP，2 台交换机，共 5 台"] {
        let d = demand_of(t);
        assert!(
            d["parse_notes"].to_string().contains("只写了台数"),
            "句尾台数丢了要出声：{t} → {d}"
        );
    }
}

#[test]
fn port_owners_include_firewall_and_router() {
    // round 457（review 456 P3-456-2）：防火墙/路由器也有端口，不能把口记到「交换机 ×1」头上。
    for (t, want) in [("机房 4 个光口，2 台防火墙", "firewall"), ("机房 4 个光口，2 台路由器", "gateway")] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines.len(), 1, "口与台数是同一台设备的：{t} → {d}");
        assert_eq!(lines[0]["class"], want, "品类：{t} → {d}");
        assert_eq!(lines[0]["qty"], 2.0, "台数：{t} → {d}");
        assert!(
            lines[0]["hard"].as_array().unwrap().iter().any(|r| r["slot"] == "fiber_ports"),
            "4 个光口要落在这一层：{t} → {d}"
        );
    }
}

#[test]
fn ap_like_and_looks_like_ap_are_two_steps() {
    // round 456（review 455 P3-455-2）：`ap_like` 只判「是不是在说 AP 这个东西」，
    // `looks_like_ap` 再叠「段里有交换机不算」——两层分开，`ask.rs` 也能用同一份。
    assert!(ictwb_ingest::nlq::ap_like("无线接入点 30 台"));
    assert!(ictwb_ingest::nlq::ap_like("吸顶 AP 30 台"));
    assert!(!ictwb_ingest::nlq::ap_like("无线控制器 1 台"), "控制器不是 AP");
    // round 457（review 456 P3-456-4）：上一版这条用的是「无线控制器」——本来就没有 AP 字母，
    // 删掉排除词也照样 false，用例名叫 ap_like 却没测到排除词。补两条**带 AP 字母**的。
    assert!(!ictwb_ingest::nlq::ap_like("AP 控制器 1 台"), "带 AP 字母的控制器仍不是 AP");
    assert!(!ictwb_ingest::nlq::ap_like("无线控制器 AP 授权 3 个"), "授权行不是 AP");
    assert!(!ictwb_ingest::nlq::ap_like("CAPWAP 管理 5 台"), "CAPWAP 里的 AP 不算");
    assert!(ictwb_ingest::nlq::ap_like("30 台 AP 和 2 台交换机"), "混写时 ap_like 仍为真，由 looks_like_ap 收口");
}

#[test]
fn capwap_and_map_words_are_not_ap() {
    // round 452（review 450 P2-450-1）：450 用 `contains("AP")` 判 AP，
    // 「CAPWAP」「MAP」里都含 AP——客户问一台带 CAPWAP 的 8 口接入交换机，却被判成 AP 层，
    // 按 AP 口径可选 0 台（配不出来）；按 switch 口径可选 81 台。
    // 现在判据要求 AP 两侧不能是 ASCII 字母，两条都要回 switch。
    // round 454（review 452 P2-452-2）：上一版这两句走的是 `to_demand`，而真实入口里
    // 它们先被 `bom_layers` 接走——把 `looks_like_ap` 的字母边界删掉，用例照样全绿。
    // 现在断言 `bom_layers` 这条路，并且换成**不带电口/网口字样**的句子：
    // 带「电口」时 `to_demand` 那条排除会兜住，测不出边界。
    for t in [
        "支持 CAPWAP 集中管理的接入层 8 口 1 台",
        "接入层 MAP 交换机 24个千兆电口 1台",
    ] {
        let (lines, _) = bom_layers(t).expect("这两句都是按层清单");
        assert!(
            !lines.iter().any(|l| l["class"] == "ap"),
            "「{t}」里的 AP 是 CAPWAP/MAP 的一部分，不是无线接入点：{lines:?}"
        );
        let d = demand_of(t);
        assert!(
            !d["lines"].as_array().unwrap().iter().any(|l| l["class"] == "ap"),
            "真实入口（先 bom_layers 再 to_demand）也不许判成 AP：{d}"
        );
    }
}

#[test]
fn capwap_managed_core_switch_is_not_quoted_as_ap() {
    // round 454（review 452 P2-452-1）：`bom_layers` 里「本段没写端口」那一支还是裸 `contains("AP")`，
    // 「机房核心交换机 支持 CAPWAP 管理 2 台」判成 ap ×2——方案真的给出两台 AP 的报价（错品类、带价）。
    // 现在三处判类同一条尺子：这一段即便定不出端口，也绝不按 AP 层报价。
    for t in [
        "机房核心交换机 支持 CAPWAP 管理 2 台",
        "接入层交换机 支持 CAPWAP 管理，共 5 台",
    ] {
        // 两句都没写端口：可以「配不出来并问客户」（这是诚实的），
        // 但绝不许按 AP 层给一个错品类的报价。
        if let Some((lines, _)) = bom_layers(t) {
            assert!(
                !lines.iter().any(|l| l["class"] == "ap"),
                "CAPWAP 交换机不许按 AP 层出：{lines:?}"
            );
        } else if let Ok(d) = to_demand(&digest(t), t) {
            let has_ap = d["lines"]
                .as_array()
                .map(|ls| ls.iter().any(|l| l["class"] == "ap"))
                .unwrap_or(false);
            assert!(!has_ap, "CAPWAP 交换机不许按 AP 层出：{d}");
        }
    }
}

#[test]
fn map_gateway_is_gateway_not_ap() {
    // 「MAP 网关 3 台」：MAP 里的 AP 不是无线接入点，这台是网关。
    let d = demand_of("MAP 网关 3 台");
    let lines = d["lines"].as_array().expect("要有层");
    assert!(
        lines.iter().any(|l| l["class"] == "gateway"),
        "MAP 网关要按网关出：{d}"
    );
    assert!(!lines.iter().any(|l| l["class"] == "ap"), "不许出 AP 层：{d}");
}

#[test]
fn controller_and_license_do_not_make_ap_layer() {
    // round 452（review 451 P2-451-2）：`to_demand` 这条路上没继承控制器的排除——
    // 同一句「无线控制器，AP 要 4 个千兆光口」，写「1 台」走 bom_layers 判 switch（可选 29），
    // 不写台数走 to_demand 判 ap（可选 0）。同一句话两个答案，取决于客户写没写台数。
    for t in [
        "无线控制器，AP 要 4 个千兆光口",
        "AP 要 4 个千兆光口，带 License",
        "AP 要 4 个千兆光口，管理平台统一管",
    ] {
        let d = to_demand(&digest(t), t).expect("要能成需求");
        let lines = d["lines"].as_array().expect("要有层");
        assert!(
            !lines.iter().any(|l| l["class"] == "ap"),
            "「{t}」是在说控制器/授权/管理平台，不是 AP 本体：{d}"
        );
    }
}

#[test]
fn ap_port_only_line_says_qty_is_placeholder() {
    // round 452（review 451 P3-451-2）：「AP 要 4 个千兆光口」没写台数，我按 1 台占位；
    // 结果页那句「本方案 1 台 AP，不到 100 台，所以不配控制器」把编出来的 1 台当成了事实。
    // 台数仍按 1 台出（这种写法太常见，拒出方案更糟），但必须在 parse_notes 里说清这是占位。
    let t = "办公区无线覆盖，AP 要 4 个千兆光口";
    let d = to_demand(&digest(t), t).expect("要能成需求");
    let notes = d["parse_notes"].as_array().expect("要有 parse_notes");
    assert!(
        notes.iter().any(|n| n.as_str().unwrap_or("").contains("没写几台")),
        "占位台数必须写明，否则客户会以为 1 台是他自己说的：{d}"
    );
}

#[test]
fn switch_word_keeps_port_line_as_switch() {
    // 反例：同一段里写了「交换机」，那几个光口是交换机的，不能算到 AP 头上。
    let t = "AP 要 4 个千兆光口，交换机 24 个电口 2 台";
    let d = to_demand(&digest(t), t).expect("要能成需求");
    let lines = d["lines"].as_array().expect("要有层");
    assert!(
        lines.iter().all(|l| l["class"] != "ap"),
        "写了交换机就不该判成 ap 层：{d}"
    );
}

#[test]
fn fuzzy_and_unreadable_qty_are_refused_not_guessed() {
    // round 465（review 464 P2-464-1 / P3-464 ①②）：这几句原来都静默出数：
    // `几十台`→10 台 3490、`上百台`→100 台 34900、`廿套`→1 台 349、`20 万个`→1 台 349。
    // 给不出确定台数就拒答——静默编一个数写进方案，比拒答坏得多。
    for t in [
        "24 口交换机 几十台",
        "24 口交换机 上百台",
        "24 口交换机 廿套",
        "24 口交换机 20 万个",
    ] {
        let e = to_demand(&digest(t), t).expect_err(&format!("「{t}」必须拒答"));
        assert!(
            e.contains("认不出来") || e.contains("没写清"),
            "拒答要说清是台数写法认不出来 / 没说清单位：{e}"
        );
    }
    // 不误伤：中文数字照读 / 端口读法照读 / 地名里的「壹号」「廿号」「半岛」照常
    for (t, cls, q) in [
        ("24 口交换机 二十台", "switch", 20.0),
        ("24 口交换机 20 万个电口", "switch", 8334.0),
        ("壹号厂房 24 口交换机 2 台", "switch", 2.0),
        ("廿号机房 24 口交换机 2 台", "switch", 2.0),
        ("半岛机房 24 口交换机 2 台", "switch", 2.0),
        ("2 台上联交换机 24 个电口", "switch", 2.0),
    ] {
        let d = demand_of(t);
        assert_eq!(d["lines"][0]["class"], cls, "「{t}」判类不能被误伤：{d}");
        assert_eq!(d["lines"][0]["qty"], q, "「{t}」台数不能被误伤：{d}");
    }
}

#[test]
fn single_ap_copper_line_says_switch_is_a_placeholder() {
    // round 465（review 464 P2-463-1）：`AP 楼 24 个电口` 单段句走的是 to_demand 这条路，
    // 463 的换账 note 只挂在 bom_layers（要有右半「2 台交换机」），于是凭空出一台交换机、零提示。
    for t in ["AP 楼 24 个电口", "AP 24 个电口", "AP 区 24 个电口"] {
        let d = demand_of(t);
        assert_eq!(d["lines"][0]["class"], "switch", "「{t}」归交换机：{d}");
        assert_eq!(d["lines"][0]["qty"], 1.0, "「{t}」按 1 台占位：{d}");
        let notes = d["parse_notes"].to_string();
        assert!(
            notes.contains("没写几台、也没写是哪台交换机"),
            "「{t}」凭空出交换机必须说出来：{d}"
        );
    }
    // 反例：没点 AP 的「机房 24 个电口」是客户要的交换机，不该套这条占位提示
    let d = demand_of("机房 24 个电口");
    assert_eq!(d["lines"][0]["class"], "switch", "{d}");
    assert!(
        !d["parse_notes"].to_string().contains("接 AP 用"),
        "非 AP 句不许套占位提示：{d}"
    );
}

#[test]
fn ap_port_question_is_answered_in_kind() {
    // round 465（review 464 P3-464 ③，旧账）：「AP 几个口」被回「既没说端口，也没说无线」——自相矛盾。
    for t in ["AP 几个口", "AP 要几个电口"] {
        let e = to_demand(&digest(t), t).expect_err(&format!("「{t}」要追问"));
        assert!(
            e.contains("要 AP / 无线"),
            "「{t}」问的是端口，要先认下 AP 那半个：{e}"
        );
        assert!(
            !e.contains("既没说端口，也没说无线"),
            "「{t}」不许回自相矛盾的旧文案：{e}"
        );
    }
}

#[test]
fn fuzzy_lai_family_is_refused_and_prefix_words_are_not() {
    // round 466（review 465 P2-465-1 / P2-465-2）：判据从「枚举字表」改成「数词段」。
    // 「来」不在旧字表里 → `十来台` 静默按 1 台（349 元，`百来台` 低估 100 倍）；
    // 「余」「上」在旧字表里、又紧挨数字 → `剩余 2 台` / `上 2 台` 反被误拒。
    for t in [
        "24 口交换机 十来台",
        "24 口交换机 二十来台",
        "24 口交换机 百来台",
        "24 口交换机 几十来台",
        "24 口交换机 十来套",
        "交换机 24 个电口 十余台",
    ] {
        let e = to_demand(&digest(t), t).expect_err(&format!("「{t}」给不出确定台数，必须拒答"));
        assert!(e.contains("认不出来"), "「{t}」要说清是台数写法认不出来：{e}");
    }
    // 词头的「余 / 上 / 次」不是模糊量词——数字在它后面，必须照读
    for t in [
        "剩余 2 台交换机 24 个电口",
        "机房 24 个电口，剩余 2 台交换机",
        "多余 2 台 24 口交换机",
        "上 2 台 24 口交换机",
        "还有 2 台 24 口交换机",
        "上次 2 台 24 口交换机",
    ] {
        let d = demand_of(t);
        assert_eq!(d["lines"][0]["class"], "switch", "「{t}」判类：{d}");
        assert_eq!(d["lines"][0]["qty"], 2.0, "「{t}」2 台必须读出来，不许误拒：{d}");
    }
    // 量级前的「上」仍算模糊；约数「左右」不算
    for t in ["24 口交换机 上百台", "24 口交换机 上千台"] {
        assert!(to_demand(&digest(t), t).is_err(), "「{t}」仍要拒答");
    }
    let d = demand_of("24 口交换机 十台左右");
    assert_eq!(d["lines"][0]["qty"], 10.0, "约数不是怪字：{d}");
}

#[test]
fn refusal_quotes_the_customers_own_words() {
    // round 466（review 465 P3-465-3）：旧实现回扫时「三」「二」不在允许字里，token 从中间截断——
    // `三十几台` 报「十几台」、`二〇台` 报「〇台」，客户照着这句话改都不知道改哪儿。
    for (t, want) in [
        ("三十几台", "三十几台"),
        ("二十多台", "二十多台"),
        ("二〇台", "二〇台"),
    ] {
        let e = to_demand(&digest(t), t).expect_err(&format!("「{t}」要拒答"));
        assert!(e.contains(want), "「{t}」的拒答必须原样引到「{want}」：{e}");
    }
}

#[test]
fn ambiguous_wan_ge_is_refused_even_when_a_qty_is_readable() {
    // round 466（review 465 Q1）：`20 万个` 的守卫原来挂在「全句没有台数」之下，
    // 于是 `2 台 24 口交换机，20 万个` 里那个量被静默丢掉（698 的单子少一句）。
    for t in ["2 台 24 口交换机，20 万个", "交换机 24 口 2 台；20 万个"] {
        let e = to_demand(&digest(t), t).expect_err(&format!("「{t}」要问清 20 万个是什么"));
        assert!(e.contains("没写清"), "「{t}」要问清单位：{e}");
    }
    // 端口 / 点位写法照读
    let d = demand_of("20 万个电口");
    assert_eq!(d["lines"][0]["class"], "switch", "{d}");
    let d = demand_of("30 台 AP，20 万个点");
    assert_eq!(d["lines"][0]["class"], "ap", "{d}");
    assert_eq!(d["lines"][0]["qty"], 30.0, "点位不是台数：{d}");
}

#[test]
fn ap_area_ports_two_segment_line_says_ports_moved_to_switch() {
    // round 466（review 465 P3-465-4）：地名式两段句（`AP 楼 24 个电口，2 台交换机`）
    // 原来 n0——24 口被记到同句交换机上、口径换过一遍，却一个字不解释。
    for t in ["AP 楼 24 个电口，2 台交换机", "AP 区 24 个电口，2 台交换机"] {
        let d = demand_of(t);
        assert_eq!(d["lines"][0]["class"], "switch", "「{t}」：{d}");
        assert_eq!(d["lines"][0]["qty"], 2.0, "「{t}」：{d}");
        let notes = d["parse_notes"].to_string();
        assert!(
            notes.contains("是地点 + 口数"),
            "「{t}」换账必须说出来：{d}"
        );
        assert!(
            !notes.contains("接 AP 的交换机」算"),
            "「{t}」地名句不许套「接 AP 的交换机」措辞（那不是 AP 的口数）：{d}"
        );
    }
}

#[test]
fn spaces_do_not_flip_the_fuzzy_judgment() {
    // round 467（review 466 P2-466-1）：数词段回扫把空格当允许字（`20 万 台` 能读对），
    // 可模糊字的锚点判定却看紧邻原字符 → 模糊字旁敲个空格就翻成「不是模糊量词」，
    // `上 百台` 由 465 的拒答变成 466 的 100 台 / 34900。中文单从 OCR / Word 粘过来常带空格。
    for t in [
        "24 口交换机 上 百台",
        "24 口交换机 上 千台",
        "24 口交换机 上 万台",
        "24 口交换机 几 十台",
        "24 口交换机 几 十 台",
        "24 口交换机 十 来台",
        "24 口交换机 二十 来台",
        "24 口交换机 百 来台",
        "24 口交换机 几十 台",
        "24 口交换机 百米台",
        // 「空格」不止半角那一种：全角空格与制表符同样会把锚点判定打回原形（自测撞出来的）。
        "24 口交换机 上\u{3000}百台",
        "24 口交换机 上\t百台",
        "24 口交换机 几\u{3000}十台",
    ] {
        let e = to_demand(&digest(t), t)
            .expect_err(&format!("「{t}」给不出确定台数，必须拒答（空格不许让判定翻转）"));
        assert!(e.contains("认不出来"), "「{t}」拒答要说明是台数写法认不出来：{e}");
    }
    // 词头 / 修饰语不能被当成模糊量词（这几句 466 已经是 698，466→467 不许掉回去）
    for t in [
        "上 2 台交换机 24 个电口",
        "24 口交换机 上 2 台交换机 24 个电口",
        "上下 2 台 24 口交换机",
        "上午 2 台 24 口交换机",
        "剩余 2 台交换机 24 个电口",
    ] {
        let d = demand_of(t);
        assert_eq!(d["lines"][0]["qty"], 2.0, "「{t}」2 台必须读出来：{d}");
    }
    // 混写千/万跨空格照读（464 立的那条不能被这轮压回去）
    for (t, q) in [
        ("24 口交换机 二十 万 台", 200000.0),
        ("24 口交换机 1.5万 台", 15000.0),
        ("24 口交换机 100 万台", 1000000.0),
    ] {
        let d = demand_of(t);
        assert_eq!(d["lines"][0]["qty"], q, "「{t}」必须照读 {q}：{d}");
    }
    let d = demand_of("24 口交换机 十台左右");
    assert_eq!(d["lines"][0]["qty"], 10.0, "约数不是怪字：{d}");
}

#[test]
fn place_note_uses_the_place_word_said_in_the_sentence() {
    // round 467（review 466 P3-466-4）：地名式两段句的提示原来一律写「这层楼」，`AP 区` 不是楼。
    for (t, want) in [
        ("AP 楼 24 个电口，2 台交换机", "这层楼"),
        ("AP 区 24 个电口，2 台交换机", "这个区域"),
        ("AP 厅 24 个电口，2 台交换机", "这个厅"),
        ("AP 栋 24 个电口，2 台交换机", "这栋楼"),
    ] {
        let d = demand_of(t);
        assert_eq!(d["lines"][0]["qty"], 2.0, "「{t}」：{d}");
        assert!(
            d["parse_notes"].to_string().contains(want),
            "「{t}」的提示要按原话里的地点词写成「{want}」：{d}"
        );
    }
}

#[test]
fn unknown_char_after_number_is_refused_even_with_spaces() {
    // review 467 P3-467-2：`百米 台` 这类「未知字与量词之间夹空白」整族漏网——
    // 兜底那一步回看在 `i-1` 上，空白把它顶偏了，于是静默按 1 台（349）。
    // 同一句不敲空格是拒的（`百米台`），敲了就过——和本轮主活（空格翻转判定）是同一个病。
    for t in [
        "24 口交换机 百米 台",
        "24 口交换机 百 米 台",
        "24 口交换机 十 米 台",
        "24 口交换机 20 个 台",
    ] {
        let e = to_demand(&digest(t), t)
            .expect_err(&format!("「{t}」给不出确定台数，空格不许让它回落 1 台"));
        assert!(e.contains("认不出来"), "「{t}」要点明台数写法认不出来：{e}");
    }
    // review 467 P3-467-3：引文从「最后一个数字字符」起引，`100 米台` 会报成「0 米台」。
    let e = to_demand(&digest("24 口交换机 100 米台"), "24 口交换机 100 米台")
        .expect_err("多位数 + 未知字 + 量词必须拒答");
    assert!(
        e.contains("「100 米台」"),
        "引文要从数字段头起引，客户能照抄回原话：{e}"
    );
    // 反例：产品名词与「数字 + 量词」的正常写法不许被这轮收窄误伤。
    for t in [
        "接入交换机 24个2.5G光模块 2台；核心交换机 48个千兆电口 1台",
        "24 个千兆光口 2 台交换机",
        "三号楼 2 台 24 口交换机",
    ] {
        let d = demand_of(t);
        assert!(
            !d["lines"].as_array().map(|a| a.is_empty()).unwrap_or(true),
            "「{t}」是正常写法，不许判读不出：{d}"
        );
    }
}

/// round 491（review 489 P3-489-1 / P3-489-2 / 老账「层名清单只出一行」）：
/// 一句里两样东西被并成一段的三种写法，逐条钉住。
#[test]
fn extra_prefix_and_layer_clause_split_into_two_layers() {
    // ① `另有 20 台 AP`：前缀词没进词表 → 右段不以数字开头 → 整段并回交换机，AP 一个字不剩。
    let d = demand_of("需要 20 台 24 口交换机，另有 20 台 AP");
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines.len(), 2, "另有 20 台 AP 必须自己成一层：{d}");
    let ap = lines
        .iter()
        .find(|l| l["class"] == "ap")
        .unwrap_or_else(|| panic!("AP 那半要出来：{d}"));
    assert_eq!(ap["qty"], 20.0, "AP 台数不许丢：{d}");
    let sw = lines
        .iter()
        .find(|l| l["class"] == "switch")
        .expect("交换机那半");
    assert_eq!(sw["qty"], 20.0);
    assert!(
        sw["hard"].as_array().unwrap().iter().any(|r| r["slot"] == "copper_ports"
            && r["at_least"] == 24.0),
        "24 口只属于交换机，不许把 AP 也按 24 口算：{d}"
    );
    assert!(
        ap["hard"].as_array().unwrap().is_empty(),
        "AP 头上不许挂端口：{d}"
    );

    // ② `另加 5 台 48 口交换机`：多字连词被当「加」切断，右段只剩一个「另」→ 24 与 48 相加成 72。
    for t in [
        "要 100 台 24 口交换机，另加 5 台 48 口交换机",
        "要 100 台 24 口交换机，另需 5 台 48 口交换机",
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines.len(), 2, "两批不同口数的交换机要出两层：{t} → {d}");
        let ports: Vec<f64> = lines
            .iter()
            .filter_map(|l| {
                l["hard"]
                    .as_array()?
                    .iter()
                    .find(|r| r["slot"] == "copper_ports")
                    .map(|r| r["at_least"].as_f64().unwrap())
            })
            .collect();
        assert_eq!(ports, vec![24.0, 48.0], "口数不许相加：{t} → {d}");
    }

    // ③ 端口写在台数前面的按层清单：`接入层需要 24 口 2 台，汇聚层需要 48 口 1 台`
    let d = demand_of("接入层需要 24 口 2 台，汇聚层需要 48 口 1 台");
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines.len(), 2, "两层各自的台数与口数要分开：{d}");
    assert_eq!(lines[0]["qty"], 2.0, "接入层 2 台：{d}");
    assert_eq!(lines[1]["qty"], 1.0, "汇聚层 1 台：{d}");
    assert!(
        lines[1]["label"].as_str().unwrap_or("").contains("汇聚"),
        "第二层要带上层名，客户认得出哪一行是哪层：{d}"
    );

    // 反例：同一台设备的规格 + 台数不许被这轮拆开。
    for t in ["交换机 24 个电口，2 台", "机房 24 个电口，2 台交换机"] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines.len(), 1, "规格与台数是同一层：{t} → {d}");
    }
}

/// round 491（review 489 P3-489-2）：连写区间与「百来」。
/// 原来 `三五个` 读 5 台、`七八个` 读 8 台（只认末位），静默取大数零提示；
/// `百来个 8 口交换机` 更是台数整个丢掉、按 1 台出。
#[test]
fn consecutive_digit_ranges_take_lower_bound_with_note() {
    for (t, want, lo, hi) in [
        ("三五个 24 口交换机", 3.0, "3", "5"),
        ("四五个 8 口交换机", 4.0, "4", "5"),
        ("七八个 24 口交换机", 7.0, "7", "8"),
        ("五六台 48 口交换机", 5.0, "5", "6"),
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines[0]["qty"], want, "要取下限：{t} → {d}");
        let notes = d["parse_notes"].to_string();
        assert!(
            notes.contains(lo) && notes.contains(hi),
            "区间说法要出声，把两头都写出来：{t} → {d}"
        );
    }
    // `百来个` 是区间词，按 100 台下限算，且必须出声。
    let d = demand_of("百来个 8 口交换机");
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines[0]["qty"], 100.0, "百来按下限 100 台：{d}");
    assert!(
        d["parse_notes"].to_string().contains("区间"),
        "区间词要出声：{d}"
    );
    // 反例：单个确定数字不许被区间逻辑吃掉。
    let d = demand_of("三个 24 口交换机");
    let lines = d["lines"].as_array().expect("要有层");
    assert_eq!(lines[0]["qty"], 3.0, "确定值照旧：{d}");
}

#[test]
fn hundred_prefix_fuzzy_qty_takes_lower_bound_with_note() {
    // round 497（T28 round 494 P2-491-2 / P3-491-3）：`一百来 / 一百多 / 几百` 这一族原来被
    // 「前面紧贴数字的区间词跳过」的守卫挡掉——`一百来个` 读成 1 台且静默，`一百来台` 直接 ERR。
    for (t, lo, hi) in [
        ("一百来个 8 口交换机", "100", "199"),
        ("一百多个 8 口交换机", "100", "199"),
        ("几百个 24 口交换机", "100", "999"),
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        assert_eq!(lines[0]["qty"], 100.0, "按下限 100 台：{t} → {d}");
        let notes = d["parse_notes"].to_string();
        assert!(
            notes.contains(lo) && notes.contains(hi),
            "区间说法要出声并写明上下限：{t} → {d}"
        );
    }
    // 反例：`一百二十个` 是准数，不许被前缀规则吃掉。
    let d = demand_of("一百二十个 8 口交换机");
    assert_eq!(d["lines"][0]["qty"], 120.0, "一百二十个 = 120 台：{d}");
}

#[test]
fn any_hundred_or_thousand_fuzzy_takes_lower_bound() {
    // round 498（T28 round 496 P2-497-1）：不能只盖「一百/几百」，`两百来个` 原来读出 1 台且静默。
    for (t, lo, hi) in [
        ("两百来个 8 口交换机", "200", "299"),
        ("三百多个 8 口交换机", "300", "399"),
        ("五百多个 8 口交换机", "500", "599"),
        ("一千来个 8 口交换机", "1000", "1999"),
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().expect("要有层");
        let want: f64 = lo.parse().unwrap();
        assert_eq!(lines[0]["qty"], want, "按下限：{t} → {d}");
        let notes = d["parse_notes"].to_string();
        assert!(
            notes.contains(lo) && notes.contains(hi),
            "区间说法要出声写明上下限：{t} → {d}"
        );
    }
}


#[test]
fn zaiyao_device_without_ports_stays_as_line_not_out_of_scope() {
    // round 508 / P2-506-1：库里有这类设备、只是没写端口数，不能归成「另需采购（库里没有）」
    let d = demand_of("要 2 台交换机 再要 1 台网关");
    let lines = d["lines"].as_array().unwrap();
    let sw: Vec<_> = lines.iter().filter(|l| l["class"] == "switch").collect();
    assert_eq!(sw.len(), 1, "交换机应成一行：{lines:?}");
    assert_eq!(sw[0]["qty"], 2);
    assert_eq!(sw[0]["pending_spec"], true);
    assert_eq!(sw[0]["pricing"], "excluded", "契约字段 pricing 必须写\"excluded\"");
    let gw: Vec<_> = lines.iter().filter(|l| l["class"] == "gateway").collect();
    assert_eq!(gw.len(), 1);
    assert_eq!(gw[0]["qty"], 1);
    assert!(
        !lines.iter().any(|l| l["class"] == "out_of_scope" && l["label"].as_str().unwrap_or("").contains("交换机")),
        "交换机不得再进 out_of_scope：{lines:?}"
    );
    let notes = d["parse_notes"].to_string();
    assert!(notes.contains("端口数"), "须给出「没写端口数」提示：{notes}");
}

#[test]
fn zaiyao_switch_with_ports_is_not_split_into_two_lines() {
    // 同一出口的回归护栏：写了端口数的正常行不得被窄口子截走
    let d = demand_of("要 2 台 24 口交换机 再要 1 台网关");
    let lines = d["lines"].as_array().unwrap();
    let sw: Vec<_> = lines.iter().filter(|l| l["class"] == "switch").collect();
    assert_eq!(sw.len(), 1, "24 口交换机应仍是一行：{lines:?}");
    assert_eq!(sw[0]["qty"], 2);
    assert!(sw[0].get("pending_spec").is_none(), "有端口数不该标 pending_spec");
}

#[test]
fn server_stays_out_of_scope_with_visible_reason() {
    // round 507 / P3-507-1：501 的 note 块已移除，改由 out_of_scope 承载（方案页可见）
    let d = demand_of("2 台 24 口交换机，服务器 1 台");
    let lines = d["lines"].as_array().unwrap();
    let oos: Vec<_> = lines.iter().filter(|l| l["class"] == "out_of_scope").collect();
    assert_eq!(oos.len(), 1, "服务器须落 out_of_scope：{lines:?}");
    assert!(oos[0]["label"].as_str().unwrap().contains("服务器"));
}

#[test]
fn semicolon_port_tail_attaches_to_previous_switch() {
    // round 510 / P2-506-2：`要 2 台交换机；再要 24 个电口` 旧版把 2 台折成 1 台、24 口静默消失。
    let d = demand_of("要 2 台交换机；再要 24 个电口");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "只该有一行交换机：{lines:?}");
    assert_eq!(lines[0]["class"], "switch");
    assert_eq!(lines[0]["qty"], 2);
    assert!(lines[0].get("pending_spec").is_none(), "补到端口数后不该再是待定");
    let hard = lines[0]["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(24.0)),
        "24 口必须挂到这一行：{hard:?}"
    );
    assert!(
        d["parse_notes"].to_string().contains("纯端口要求"),
        "挂账要有说法：{}",
        d["parse_notes"]
    );
}

#[test]
fn two_devices_in_one_phrase_each_keep_their_own_line() {
    // round 512 / P2-504-1：`2 台交换机 1 台网关` 旧版整段按「网关优先」判类、台数取第一个数，
    // 只出一行「网关 2 台」，交换机整台消失且零提示。
    let d = demand_of("2 台交换机 1 台网关");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "两样设备各一行：{lines:?}");
    assert_eq!(lines[0]["class"], "switch");
    assert_eq!(lines[0]["qty"], 2);
    assert_eq!(lines[0]["pricing"], "excluded", "缺端口数的交换机只能进待定清单");
    assert_eq!(lines[1]["class"], "gateway");
    assert_eq!(lines[1]["qty"], 1);
    assert!(
        d.get("out_of_scope").is_none(),
        "库里有的设备不许进「另需采购」：{:?}",
        d.get("out_of_scope")
    );
}

#[test]
fn ap_port_context_is_not_split_from_its_switch() {
    // 回归护栏：`AP 24 个电口，2 台交换机` 里 24 口是给交换机口的，不能被「两样设备」拆走。
    let d = demand_of("AP 24 个电口，2 台交换机");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "只该有交换机一行：{lines:?}");
    assert_eq!(lines[0]["qty"], 2);
    let hard = lines[0]["hard"].as_array().unwrap();
    assert!(hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(24.0)));
}

// round 513（T28 P2-510-2 / P2-506-3 / P3-510-1）：
// 纯端口段挂不挂，看「本单有几台候选」，不看语序、也不看「上一行是谁」。
#[test]
fn port_tail_attaches_to_the_only_candidate_gateway() {
    let d = demand_of("要 1 台网关；再要 24 个电口");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "网关只有一台，不该出现第二行：{lines:?}");
    assert_eq!(lines[0]["class"], "gateway");
    let hard = lines[0]["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(24.0)),
        "唯一候选是网关，24 口要挂上去：{hard:?}"
    );
    let notes = d["parse_notes"].as_array().unwrap();
    assert!(
        notes.iter().any(|n| n.as_str().unwrap_or("").contains("已算到")),
        "挂回要出声：{notes:?}"
    );
    assert!(
        !notes.iter().any(|n| n.as_str().unwrap_or("").contains("未定价")),
        "挂回之后那条「未定价」必须撤掉，不能同一行两个说法：{notes:?}"
    );
}

#[test]
fn port_tail_with_two_candidates_is_not_left_to_guessing() {
    let d = demand_of("要 2 台交换机 再要 1 台网关 再要 24 个电口");
    let lines = d["lines"].as_array().unwrap();
    let with_ports: Vec<_> = lines
        .iter()
        .filter(|l| l["hard"].as_array().map(|h| !h.is_empty()).unwrap_or(false))
        .collect();
    assert!(
        with_ports.is_empty(),
        "交换机、网关都合法，24 口不能偷偷挂给任一台：{lines:?}"
    );
    let notes = d["parse_notes"].as_array().unwrap();
    assert!(
        notes.iter().any(|n| {
            let s = n.as_str().unwrap_or("");
            s.contains("没说这 24 口给哪台") || s.contains("请写明是给谁的")
        }),
        "两可时必须出声问：{notes:?}"
    );
}

// round 514（T28 P2-504-1 残余）：逗号连写的两台有线设备，各成一行；
// 但 `30 台 AP，2 台交换机` 这种「一台喂另一台」的不能跟着放宽。
#[test]
fn comma_two_wired_hosts_each_keep_a_line() {
    let d = demand_of("2 台交换机，1 台网关");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "两台设备都要有行：{lines:?}");
    let sw = lines.iter().find(|l| l["class"] == "switch").expect("交换机要落行");
    assert_eq!(sw["qty"], 2);
    assert_eq!(sw["pricing"], "excluded", "缺端口数按待定、不进价：{sw:?}");
    assert!(
        lines.iter().any(|l| l["class"] == "gateway"),
        "网关也保留：{lines:?}"
    );
}

#[test]
fn comma_ap_with_switch_still_only_asks() {
    let d = demand_of("30 台 AP，2 台交换机");
    let lines = d["lines"].as_array().unwrap();
    assert!(
        !lines.iter().any(|l| l["class"] == "switch"),
        "AP 语境下交换机只追问不出行（老口径）：{lines:?}"
    );
}

// round 515（T28 P2-502-2）：区间说法的值按 ≥下限 起算是早就有的事，
// 但「这是区间、请确认」那句原来只打在解析窗口，需求 JSON 里一条都没有，交付页看不见。
#[test]
fn fuzzy_qty_range_note_reaches_parse_notes() {
    let d = demand_of("三十多个信息点，要 24 口交换机");
    let notes = d["parse_notes"].as_array().expect("parse_notes 必须无条件存在");
    assert!(
        notes.iter().any(|n| {
            let s = n.as_str().unwrap_or("");
            s.contains("三十多") && s.contains("区间") && s.contains("30")
        }),
        "区间提示要带下去，且写明按下限：{notes:?}"
    );
}

#[test]
fn exact_qty_has_parse_notes_field_even_when_empty_of_range_words() {
    let d = demand_of("要 1 台网关");
    assert!(
        d.get("parse_notes").is_some(),
        "没有区间说法也要写这个字段（空数组），分得清「本来没提示」与「提示丢了」：{d:?}"
    );
}

// round 518（T28 P1-516-1）：写了高速率的设备段**不许**被逗号拆段那条「只出声不落行」的口子吞掉。
// 允许它进 beyond_capacity（超库能力，结果页会明说「本单没有配」），但不许既不出行、也不出声。
#[test]
fn rate_coded_segment_is_never_silently_dropped() {
    for t in ["2 台 100G 交换机，1 台网关", "2 台 25G 交换机，1 台网关"] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().cloned().unwrap_or_default();
        let notes = d["parse_notes"].as_array().cloned().unwrap_or_default();
        // 走 `bom_layers` 这条测试路径时，超库能力的项是 class=out_of_scope 的占位层
        // （bin 再把它分到 beyond_capacity）；两条都算「说出去了」。
        let in_lines = lines.iter().any(|l| {
            l["class"] == "switch"
                || (l["class"] == "out_of_scope"
                    && l["label"].as_str().unwrap_or("").contains("交换机"))
        });
        let said = notes.iter().any(|n| {
            let s = n.as_str().unwrap_or("");
            s.contains("交换机") && (s.contains("暂未计入") || s.contains("另需采购") || s.contains("超出"))
        }) || d
            .get("beyond_capacity")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().any(|x| x.as_str().unwrap_or("").contains("交换机")))
            .unwrap_or(false);
        assert!(
            in_lines || said,
            "{t}：交换机既没落行、也没出声——整段被吞了：{d:?}"
        );
    }
}

// round 519（T28 P2-516-2）：「写了高速率的段」不许被待定行吃掉。
// `2 台 100G 交换机；再要 24 个电口` 原来落成「交换机 2 台（端口待定）」+ 24 口，
// 100G 一个字不提，方案页给出千兆机的价。
#[test]
fn rate_segment_is_not_swallowed_by_pending_row() {
    for t in [
        "2 台 100G 交换机；再要 24 个电口",
        "2 台 25G 交换机；24 个电口",
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().cloned().unwrap_or_default();
        let placeholder = lines.iter().any(|l| {
            l["class"] == "out_of_scope" && l["label"].as_str().unwrap_or("").contains("G")
        });
        assert!(placeholder, "{t}：高速率段没进「超出产品库能力」占位层：{d:?}");
        assert!(
            !lines.iter().any(|l| l["class"] == "switch"),
            "{t}：高速率段不许落成可定价的交换机行（等于用千兆机顶）：{d:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.get("pending_spec").and_then(|v| v.as_bool()) == Some(true)),
            "{t}：高速率段也不许落成待定行（会把超库出口整段吞掉）：{d:?}"
        );
    }
}

// round 519：本单一台带端口的设备都没有时，纯端口段要出声——不许静默、也不许凭空造一台设备。
#[test]
fn orphan_port_tail_without_any_host_is_said_out() {
    let d = demand_of("2 台 25G 交换机；24 个电口");
    let notes = d["parse_notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().any(|n| n.as_str().unwrap_or("").contains("没说给哪台设备")),
        "24 口没有可挂的设备，必须说出来：{d:?}"
    );
    let lines = d["lines"].as_array().cloned().unwrap_or_default();
    assert!(
        !lines.iter().any(|l| l["class"] == "switch"),
        "不许把纯端口段凭空配成一台交换机：{d:?}"
    );
}

#[test]
fn comma_port_tail_is_not_pinned_on_one_of_two_candidates() {
    // round 522 / T28 P2-513-1 残余：`2 台交换机，1 台网关，24 个电口` 旧版把 24 口直接贴给网关，
    // 网关没有 24 电口的机器 → 三档全「不可交付」，还一句原因都不说。
    let d = demand_of("2 台交换机，1 台网关，24 个电口");
    let lines = d["lines"].as_array().unwrap();
    for l in lines {
        let hard = l["hard"].as_array().cloned().unwrap_or_default();
        assert!(
            !hard.iter().any(|h| h["slot"] == "copper_ports"),
            "本单有 2 台候选，24 口不许替客户挑一台贴上去：{l}"
        );
    }
    let notes = d["parse_notes"].to_string();
    assert!(notes.contains("没说这 24 口给哪台"), "要出声问归属：{notes}");
}

#[test]
fn comma_port_tail_split_does_not_eat_the_tally() {
    // round 523（自审回退）：522 把「设备 + 逗号 + 纯端口尾巴」一刀切拆开，`2 台交换机，24 个电口`
    // 这种右边不是设备的句子也被拆，台数那半送进「没写端口数」的出口，**2 台变 1 台**（客户要 2 台）。
    // 拆只对「确实被逗号拆成两段」的句子（comma_split）生效，这句整段按「2 台、每台 24 口」读。
    let d = demand_of("2 台交换机，24 个电口");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["qty"].as_f64(), Some(2.0), "2 台不许被拆掉：{lines:?}");
    let hard = lines[0]["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(24.0)),
        "{hard:?}"
    );
}

// ── round 529（D-666）：端口归属先按「库里接不接得了」筛 ─────────────────────
#[test]
fn capacity_table_tells_whether_a_class_can_host_the_ports() {
    let p = std::env::temp_dir().join("cap_529.tsv");
    std::fs::write(&p, "class\tslot\tmax\ngateway\tcopper_ports\t10\nswitch\tcopper_ports\t48\n").unwrap();
    let cap = ictwb_ingest::nlq::PortCapacity::load(&p).expect("这份表要能读");
    assert!(!cap.can_host("gateway", "copper_ports", 24.0), "网关最大 10 口，接不了 24");
    assert!(cap.can_host("gateway", "copper_ports", 8.0), "8 口接得了");
    assert!(cap.can_host("switch", "copper_ports", 24.0));
    assert!(cap.can_host("olt", "copper_ports", 24.0), "表里查不到 = 未知 = 不剔人");
    // round 542（T28 P3-529-2）：`can_host` 只回答「够不够」，不回答「知不知道」——
    // 没登记时它返回 true，判断「能不能当接得了」必须先用 `has`。
    assert!(cap.can_host("switch", "fiber_ports", 24.0), "没登记：can_host 只能说「不知道」，不能说接不了");
    assert!(!cap.has("switch", "fiber_ports"), "没登记就是没登记");
    assert!(cap.has("gateway", "copper_ports"));
    assert_eq!(cap.ceiling("gateway", "copper_ports"), Some(10.0));
    std::fs::remove_file(&p).ok();
}

// round 542（T28 P3-529-2）：缺键 = 不知道，不是「能接」。
// 网关 23 款里 fiber_ports 一条都没登记，`1 台网关；再要 24 个光口` 原来照样贴上去出价。
#[test]
fn unregistered_slot_is_never_treated_as_hostable() {
    let p = std::env::temp_dir().join("cap_542.tsv");
    std::fs::write(&p, "class\tslot\tmax\ngateway\tcopper_ports\t10\nswitch\tcopper_ports\t48\n").unwrap();
    let cap = ictwb_ingest::nlq::PortCapacity::load(&p).expect("这份表要能读");
    let (lines, notes) =
        ictwb_ingest::nlq::bom_layers_with_capacity("要 1 台网关；再要 24 个光口", &cap).expect("要成层");
    let gw = lines
        .iter()
        .find(|l| l.get("class").and_then(|v| v.as_str()) == Some("gateway"))
        .expect("网关这层要在");
    let attached = gw
        .get("hard")
        .and_then(|h| h.as_array())
        .map(|a| a.iter().any(|h| h.get("slot").and_then(|v| v.as_str()) == Some("fiber_ports")))
        .unwrap_or(false);
    assert!(!attached, "光口数没登记就不许当接得了贴上去：{gw}");
    assert!(
        notes.iter().any(|n| n.contains("光口") && n.contains("没登记") && n.contains("没验过") == false),
        "要出声说清是哪一类没登记：{notes:?}"
    );
    std::fs::remove_file(&p).ok();
}

#[test]
fn port_tail_skips_the_class_that_physically_cannot_take_it() {
    let p = std::env::temp_dir().join("cap_529b.tsv");
    std::fs::write(&p, "class\tslot\tmax\ngateway\tcopper_ports\t10\nswitch\tcopper_ports\t48\n").unwrap();
    let cap = ictwb_ingest::nlq::PortCapacity::load(&p).expect("这份表要能读");

    // 只有网关 + 24 口：网关接不了，就不许贴给网关，也不许静默丢，要出声说清
    let (lines, notes) =
        ictwb_ingest::nlq::bom_layers_with_capacity("要 1 台网关；再要 24 个电口", &cap).expect("要成层");
    let gw = lines
        .iter()
        .find(|l| l.get("class").and_then(|v| v.as_str()) == Some("gateway"))
        .expect("网关这层要在");
    let gw_ports = gw
        .get("hard")
        .and_then(|h| h.as_array())
        .map(|a| a.iter().any(|h| h.get("slot").and_then(|v| v.as_str()) == Some("copper_ports")))
        .unwrap_or(false);
    assert!(!gw_ports, "不许把 24 口贴到接不了的网关上：{gw}");
    assert!(notes.iter().any(|n| n.contains("接不了") && n.contains("10")), "要说出上限：{notes:?}");

    // 交换机 + 网关 + 24 口：网关先被剔掉，只剩交换机 → 直接挂，不再问客户
    let (lines, notes) = ictwb_ingest::nlq::bom_layers_with_capacity(
        "2 台交换机，1 台网关，24 个电口",
        &cap,
    )
    .expect("要成层");
    let sw = lines
        .iter()
        .find(|l| l.get("class").and_then(|v| v.as_str()) == Some("switch"))
        .expect("交换机这层要在");
    let hard = sw.get("hard").and_then(|h| h.as_array()).cloned().unwrap_or_default();
    assert!(
        hard.iter().any(|h| h.get("slot").and_then(|v| v.as_str()) == Some("copper_ports")),
        "唯一接得了的那台要拿到 24 口：{sw}"
    );
    assert!(
        !notes.iter().any(|n| n.contains("没说这") && n.contains("给哪台")),
        "剔掉接不了的后只剩一台，不该再问客户：{notes:?}"
    );
    std::fs::remove_file(&p).ok();
}

// ── round 530（T28 第 3 步）：口数一个没加进去，就不许说「已算到这台设备上」 ────
#[test]
fn a_repeated_port_tail_is_called_duplicate_not_counted() {
    // 带能力表才走「只剩一台」那条路：网关接不了 24 口，被剔掉（round 529）
    let p = std::env::temp_dir().join("cap_530.tsv");
    std::fs::write(&p, "class\tslot\tmax\ngateway\tcopper_ports\t10\nswitch\tcopper_ports\t48\n").unwrap();
    let cap = ictwb_ingest::nlq::PortCapacity::load(&p).expect("这份表要能读");
    let (lines, notes) =
        ictwb_ingest::nlq::bom_layers_with_capacity("2 台 24 口交换机，1 台网关，24 个电口", &cap)
            .expect("要成层");
    let d = serde_json::json!({"lines": lines, "parse_notes": notes});
    std::fs::remove_file(&p).ok();
    let sw = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["class"] == "switch")
        .expect("交换机这层要在");
    let hard = sw["hard"].as_array().cloned().unwrap_or_default();
    let cu: Vec<f64> = hard
        .iter()
        .filter(|h| h["slot"] == "copper_ports")
        .map(|h| h["at_least"].as_f64().unwrap_or(0.0))
        .collect();
    assert_eq!(cu, vec![24.0], "同一槽位同值只该有一条 24 口：{sw}");
    let notes = d["parse_notes"].as_array().cloned().unwrap_or_default();
    let txt: Vec<String> = notes.iter().map(|n| n.as_str().unwrap_or("").to_string()).collect();
    assert!(
        txt.iter().any(|n| n.contains("同一个要求") && n.contains("48")),
        "要说清是重复、且再加会变 48：{txt:?}"
    );
    assert!(
        !txt.iter().any(|n| n.contains("已算到本单唯一的这台设备上")),
        "一个字没加进去就不许说已算到：{txt:?}"
    );
}

// round 546：`4个千兆光接口` 这种写法整条丢掉，4 个千兆光口静默消失（文本路径）。
// 根因：`bare_fiber_count` 只认「光口」两个字；「光接口」第三个字是「接」就 continue，
// 于是 fi 只剩万兆 6、ten_hint 也是 6，`gig_fi = 4 ≤ 6` 又被「SFP+ 残片」守卫抹成 0。
#[test]
fn fiber_interface_wording_counts_as_gigabit_fiber_ports() {
    let t = "1 台防火墙，16个千兆电接口，4个千兆光接口，6个万兆光接口，4个Combo电接口";
    let d = to_demand(&digest(t), t).expect("应能出方案");
    let hard = d["lines"][0]["hard"].as_array().expect("hard 要是数组");
    let get = |slot: &str| {
        hard.iter()
            .find(|h| h.get("slot").and_then(|v| v.as_str()) == Some(slot))
            .and_then(|h| h.get("at_least").and_then(|v| v.as_u64()))
            .unwrap_or(0)
    };
    assert_eq!(get("fiber_ports"), 4, "4 个千兆光接口要记成千兆光口：{hard:?}");
    assert_eq!(get("fiber_10g_ports"), 6, "万兆光接口仍是万兆：{hard:?}");
    assert_eq!(get("copper_gige_ports"), 16, "16 个千兆电接口不能被记成光口：{hard:?}");
}

// round 569：客户直接写了 PoE 功率，不能只记「带 PoE」。
#[test]
fn explicit_poe_watts_become_hard_constraints() {
    let d = demand_of("接入交换机10台，24个电口，单口30W，整机PoE预算400W");
    let lines = d["lines"].as_array().unwrap();
    let hard = lines[0]["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|h| h["slot"] == "poe_port_w" && h["at_least"].as_f64() == Some(30.0)),
        "单口 30W 要成硬约束：{hard:?}"
    );
    assert!(
        hard.iter().any(|h| h["slot"] == "poe_budget_w" && h["at_least"].as_f64() == Some(400.0)),
        "整机预算 400W 要成硬约束：{hard:?}"
    );
    // 反例 1：只说「PoE 交换机」不给数字，就不该凭空造功率约束
    let d = demand_of("24口PoE交换机4台");
    let hard = d["lines"][0]["hard"].as_array().unwrap().clone();
    assert!(
        !hard.iter().any(|h| h["slot"] == "poe_port_w" || h["slot"] == "poe_budget_w"),
        "没写数字不许造约束：{hard:?}"
    );
    // 反例 2：`每台功耗45W` 是整机功耗，不是单口供电能力
    let d = demand_of("接入交换机2台，24个电口，每台功耗45W");
    let hard = d["lines"][0]["hard"].as_array().unwrap().clone();
    assert!(
        !hard.iter().any(|h| h["slot"] == "poe_port_w"),
        "整机功耗不是单口能力：{hard:?}"
    );
}

// round 581：「共 3 层，每层 2 台」原来只读成 2 台——三层楼配两台交换机，欠配一半以上。
#[test]
fn floor_count_multiplies_the_per_floor_qty() {
    let (lines, notes) = bom_layers("共3层，每层24口交换机2台").expect("要成层");
    assert_eq!(lines[0]["qty"].as_u64(), Some(6), "3 层 × 2 台：{lines:?}");
    assert!(
        notes.iter().any(|n| n.contains("3 层 × 每层 2 台 = 6 台")),
        "要写明这是按乘法读的：{notes:?}"
    );
    // 区间写法 + 中文数字
    let (l, _) = bom_layers("1-3层每层2台24口交换机").expect("要成层");
    assert_eq!(l[0]["qty"].as_u64(), Some(6), "{l:?}");
    let (l, _) = bom_layers("3层楼，每层一台24口交换机").expect("要成层");
    assert_eq!(l[0]["qty"].as_u64(), Some(3), "{l:?}");
    // 反例：没有层数就照原样（不许凭空乘）
    let (l, _) = bom_layers("每层24口交换机2台").expect("要成层");
    assert_eq!(l[0]["qty"].as_u64(), Some(2), "{l:?}");
}

// round 580：分项里出现「百兆电口」，库里没有百兆槽位，原来整句拆行直接放弃，
// `交换机2台，其中1台12个百兆电口，1台24个千兆电口` 于是并成「2 台 24 千兆」，12 口那台消失。
#[test]
fn hundred_megabit_subset_does_not_void_the_whole_split() {
    let (lines, notes) = bom_layers("交换机2台，其中1台12个百兆电口，1台24个千兆电口")
        .expect("要成层");
    assert_eq!(lines.len(), 2, "两个分项都要在：{lines:?}");
    assert_eq!(lines[0]["qty"].as_u64(), Some(1));
    assert_eq!(
        lines[0]["hard"][0]["slot"].as_str(),
        Some("copper_ports"),
        "百兆先按电口口数落 copper_ports：{lines:?}"
    );
    assert_eq!(lines[0]["hard"][0]["at_least"].as_u64(), Some(12));
    assert_eq!(lines[1]["hard"][0]["slot"].as_str(), Some("copper_gige_ports"));
    assert!(
        notes.iter().any(|n| n.contains("百兆") && n.contains("人工确认")),
        "速率没卡要出声，别让客户以为按百兆配了：{notes:?}"
    );
}

// round 579：`20台摄像头，每台8W，24口PoE交换机2台` 以前把摄像头台数 20 当成交换机台数
// （出「20 台 × 每台 24 口 = 480 口」）；客户写明的 8 W/台 也没进 PoE 预算。
#[test]
fn terminal_load_is_kept_apart_from_switch_qty() {
    let (lines, notes) = bom_layers("20台摄像头，每台8W，24口PoE交换机2台").expect("要成层");
    assert_eq!(lines.len(), 1, "只有一层交换机：{lines:?}");
    assert_eq!(
        lines[0]["qty"].as_u64(),
        Some(2),
        "台数取交换机自己的 2 台，不是摄像头的 20：{lines:?}"
    );
    assert_eq!(
        lines[0]["hard"][0]["at_least"].as_u64(),
        Some(24),
        "{lines:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("受电终端 20 台") && n.contains("160 W")),
        "客户写的功率要算出来并说出来：{notes:?}"
    );
    assert_eq!(stated_terminal_load("20台摄像头，每台8W，24口PoE交换机2台"), Some(160.0));
    // 只写终端、没写设备：拒答要把他写的数带上，而不是一句「没定出要配什么」
    let err = demand_of_err("20台摄像头，每台8W").expect_err("没有设备不能硬配");
    assert!(err.contains("160 W"), "拒答里要带上算出来的负载：{err}");
}

// round 578：没有「其中 / 含」这类标记词，`交换机5台，2台48口，3台24口`
// 以前把 48+24 相加成每台 72 口；只有部分分项时则整层按该口数配。
#[test]
fn bare_subset_ports_split_without_marker_words() {
    let (lines, _n) = bom_layers("交换机5台，2台48口，3台24口").expect("要成层");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["qty"].as_u64(), Some(2));
    assert_eq!(
        lines[0]["hard"][0]["at_least"].as_u64(),
        Some(48),
        "48 口那一档不许被 24 口盖掉：{lines:?}"
    );
    assert_eq!(lines[1]["qty"].as_u64(), Some(3));
    assert_eq!(
        lines[1]["hard"][0]["at_least"].as_u64(),
        Some(24),
        "24 口那一档不许被抬成 48：{lines:?}"
    );
    // 只写部分分项：其余台数留待定，不许整层按 48 口配
    let (lines, _n) = bom_layers("交换机5台，2台48口").expect("要成层");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["qty"].as_u64(), Some(2));
    assert_eq!(lines[1]["qty"].as_u64(), Some(3), "{lines:?}");
    assert_eq!(lines[1]["pending_spec"].as_bool(), Some(true), "{lines:?}");
    // 反例：分项没写口数（只是要求）不许拆
    assert!(
        bom_layers("交换机5台，2台需堆叠").is_none(),
        "「2台需堆叠」不是分项口数，不许当成拆行依据"
    );
}

// round 577：`24口和48口各若干` 这种并列的裸口数，以前累加成「每台 72 口」。
// 既不能加也不能挑一个，只能问客户拆开写；`24个电口和4个光口` 是两种介质，不算并列。
#[test]
fn stated_ap_watts_are_recorded_without_touching_the_budget() {
    // round 589（用户拍板「只出声、不改预算」）：`12 台 AP、每台 30 W` 要能读出来，
    // 交给配单页和机型参数比对；但**不进** `poe_load_w`——机型参数仍是预算口径。
    assert_eq!(
        stated_ap_load("24口PoE交换机2台，接12个AP，每台30W"),
        Some((12, 30.0)),
        "台数要取 AP 那台的 12，不是交换机的 2 台"
    );
    assert_eq!(stated_ap_load("12台AP，每台30W"), Some((12, 30.0)));
    assert_eq!(stated_ap_load("4个无线AP，单台15W"), Some((4, 15.0)));

    // 反例：摄像头不是 AP；只说 AP 台数没写每台功率也不成。
    assert_eq!(stated_ap_load("20台摄像头，每台8W"), None);
    assert_eq!(stated_ap_load("12台AP"), None);
    // 主路径里 poe_load_w 不许因为它被写进预算。
    let v = to_demand(&digest("24口PoE交换机2台，接12个AP，每台30W"), "24口PoE交换机2台，接12个AP，每台30W")
        .expect("要能成需求");
    assert_eq!(v.get("poe_load_w"), None, "机型参数口径不变：{v}");
}

#[test]
fn chinese_numeral_subsets_split_instead_of_adding_up() {
    // round 588：`交换机2台，一台24口一台48口` 的分项用中文数字写「一台」，
    // `port_pairs` 只认阿拉伯数字 → 一个分项都读不出，整句回主循环把 24+48 加成每台 72 口。
    fn priced(t: &str) -> Vec<(u64, u64)> {
        let d = demand_of(t);
        let mut got: Vec<(u64, u64)> = d["lines"]
            .as_array()
            .expect("要有 lines")
            .iter()
            .filter_map(|l| {
                let at = l.get("hard")?.get(0)?.get("at_least")?.as_u64()?;
                Some((l.get("qty")?.as_u64()?, at))
            })
            .collect();
        got.sort();
        got
    }

    assert_eq!(
        priced("交换机2台，一台24口一台48口"),
        vec![(1, 24), (1, 48)],
        "1 台 24 + 1 台 48，不许并成每台 72"
    );
    assert_eq!(
        priced("24口交换机2台，其中一台48口"),
        vec![(1, 24), (1, 48)],
        "头里的 24 口是其余那台"
    );
}

#[test]
fn attached_ap_clause_keeps_the_ap_and_drops_the_verb() {
    // round 587：`接 12 个 AP` 的「接」是口语动词，不剥掉时右段不以数字开头，
    // 整段并回交换机、12 个 AP 无声消失；剥了又不能把动词带进层名（原来叫「接12台AP」）。
    let d = demand_of("24口PoE交换机2台，接12个AP");
    let lines = d["lines"].as_array().expect("要有 lines");
    let ap = lines
        .iter()
        .find(|l| l["class"] == "ap")
        .unwrap_or_else(|| panic!("12 个 AP 不许丢：{d}"));
    assert_eq!(ap["qty"], serde_json::json!(12), "{d}");
    assert_eq!(ap["label"], serde_json::json!("12台AP"), "层名不带动词：{d}");

    let d = demand_of("24口交换机2台，带4个AP");
    let ap = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["class"] == "ap")
        .unwrap_or_else(|| panic!("4 个 AP 不许丢：{d}"));
    assert_eq!(ap["label"], serde_json::json!("4台AP"), "「带」也不进层名：{d}");

    // 反例：`接入交换机` 的「接」是名字的一部分，剥了就成了「入交换机」。
    let d = demand_of("接入交换机2台，24个电口");
    assert!(
        d["lines"][0]["label"].as_str().unwrap_or("").contains("接入"),
        "「接入」不许被剥成「入」：{d}"
    );
}

#[test]
fn ap_counted_with_ge_keeps_the_ap_layer() {
    // round 586：AP 常按「个」计（`4 个 AP`）。只认「N 台 + 设备」时右段判不成独立段，
    // 整句并回左段：`24口交换机2台，4个AP` 的 4 个 AP 一个字都不剩；
    // 反过来写（`接4个AP，24口交换机2台`）更糟——台数取 AP 的 4，设备按交换机算，4 台交换机。
    fn classes(t: &str) -> Vec<(String, u64)> {
        let d = demand_of(t);
        d["lines"]
            .as_array()
            .expect("要有 lines")
            .iter()
            .map(|l| {
                (
                    l["class"].as_str().unwrap_or("?").to_string(),
                    l["qty"].as_u64().unwrap_or(0),
                )
            })
            .collect()
    }

    let got = classes("24口交换机2台，4个AP");
    assert!(got.contains(&("switch".into(), 2)), "交换机 2 台：{got:?}");
    assert!(got.contains(&("ap".into(), 4)), "AP 4 台：{got:?}");

    let got = classes("接4个AP，24口交换机2台");
    assert!(got.contains(&("switch".into(), 2)), "交换机 2 台：{got:?}");
    assert!(got.contains(&("ap".into(), 4)), "AP 4 台：{got:?}");

    // 反例：`24 个电口` 不是台数，不许被拆成一段，也不许变成 AP。
    let got = classes("24个电口，2台交换机");
    assert_eq!(got, vec![("switch".to_string(), 2)], "端口不算台数：{got:?}");
}

#[test]
fn head_port_is_the_rest_spec_not_added_to_the_split_unit() {
    // round 585：`24口交换机2台，其中1台48口` 里的 24 口是**其余那台**的规格。
    // 以前它跟着 48 口那台一起进 clause，变成「48口24口交换机1台」，回头解析成 48+24=72 口。
    fn priced(t: &str) -> Vec<(u64, u64)> {
        let d = demand_of(t);
        let mut got: Vec<(u64, u64)> = d["lines"]
            .as_array()
            .expect("要有 lines")
            .iter()
            .filter_map(|l| {
                let at = l.get("hard")?.get(0)?.get("at_least")?.as_u64()?;
                Some((l.get("qty")?.as_u64()?, at))
            })
            .collect();
        got.sort();
        got
    }

    assert_eq!(
        priced("24口交换机2台，其中1台48口"),
        vec![(1, 24), (1, 48)],
        "1 台 48 + 1 台 24，不许并成 72 口"
    );
    assert_eq!(
        priced("24口交换机5台，其中2台48口"),
        vec![(2, 48), (3, 24)],
        "2 台 48 + 3 台 24"
    );
    // 「另一台」就是 1 台，别当成合计 2 台都给 48+24。
    assert_eq!(
        priced("24口交换机2台，另一台48口"),
        vec![(1, 24), (1, 48)],
        "另一台 = 1 台"
    );

    // 头里没写口数就还是占位（补一句口数才配），不许凭空给 24 口。
    let d = demand_of("交换机2台，其中1台48口");
    assert_eq!(d["lines"].as_array().unwrap().len(), 2, "{d}");
    let pending = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l.get("pending_spec") == Some(&serde_json::json!(true)))
        .count();
    assert_eq!(pending, 1, "其余 1 台应是待定占位：{d}");
}

#[test]
fn refusal_does_not_claim_nothing_was_recognised() {
    // round 584：`交换机6台` 只写台数没写端口——必须拒答，但拒答时清单不许先说
    // 「没有认出任何可配单的信息」，紧接着又说「你写了 6 台交换机」。
    let n = digest("交换机6台");
    let err = to_demand(&n, "交换机6台").expect_err("没写端口必须拒答");
    assert!(err.contains("6 台交换机"), "拒答要点明台数：{err}");
    let why = explain_after_refusal(&n, &err);
    assert!(
        !why.contains("没有认出任何可配单的信息"),
        "读到了台数就不许说没认出：{why}"
    );
    assert!(why.contains("认出了设备类型和台数"), "要承认读到什么：{why}");
    // 反例：真什么都没写时，那句话照旧要出现。
    let n2 = digest("帮我看看网络");
    let err2 = to_demand(&n2, "帮我看看网络").unwrap_err();
    let why2 = explain_after_refusal(&n2, &err2);
    assert!(why2.contains("没有认出任何可配单的信息"), "{why2}");
}

#[test]
fn alternative_port_counts_are_asked_not_averaged() {
    assert!(
        bom_layers("交换机5台，24口和48口各若干").is_none(),
        "并列口数不许当成层清单解析（否则要么 72、要么瞎挑一个）"
    );
    let d = demand_of("交换机5台，24个电口和4个光口");
    let hard = d["lines"][0]["hard"].as_array().unwrap();
    assert!(
        hard.iter()
            .any(|h| h["slot"] == "copper_ports" && h["at_least"].as_u64() == Some(24)),
        "电口 24 要留着：{hard:?}"
    );
    assert!(
        hard.iter()
            .any(|h| h["slot"] == "fiber_ports" && h["at_least"].as_u64() == Some(4)),
        "光口 4 要留着：{hard:?}"
    );
    // 「含 N 台」是分项的另一种写法，同样拆
    let (lines, _n) = bom_layers("交换机5台，含2台48口").expect("要成层");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["qty"].as_u64(), Some(2));
    assert_eq!(lines[1]["pending_spec"].as_bool(), Some(true), "{lines:?}");
}

// round 576：`24口交换机5台，其中1台做核心` 整层被叫「核心层 5 台」——客户读到 5 台核心。
// 只写其中几台做核心时改名 + 出声，不替客户拆层（拆错比不拆贵）。
#[test]
fn core_subset_is_not_labelled_as_a_whole_core_layer() {
    let (lines, notes) = bom_layers("24口交换机5台，其中1台做核心").expect("要成层");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["qty"].as_u64(), Some(5), "台数不许被那句改：{lines:?}");
    assert_eq!(
        lines[0]["label"], "核心+接入",
        "层名不许说 5 台都是核心：{lines:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("1 台做核心")),
        "要说明只有 1 台做核心：{notes:?}"
    );
    // 整层都是核心时照旧
    let (lines, _n) = bom_layers("核心交换机5台，24口").expect("要成层");
    assert_eq!(lines[0]["label"], "核心层", "{lines:?}");
}

// round 576：双电源 / BYPASS / 防雷 / IPv6 这些要求以前被整句吞掉，一个字提示都没有。
// 库里没有对应槽位，不能拿它筛，但必须让客户看到「这条我记下了、要人工核」。
#[test]
fn unsupported_feature_words_are_reported_not_swallowed() {
    for (text, kw) in [
        ("交换机5台，24个电口，需双电源", "双电源"),
        ("交换机5台，24个电口，支持BYPASS", "BYPASS"),
        ("交换机5台，24个电口，需防雷", "防雷"),
        ("交换机5台，24个电口，支持IPv6", "IPv6"),
    ] {
        let (_l, notes) = bom_layers(text).expect("要成层");
        assert!(
            notes.iter().any(|n| n.contains(kw)),
            "{text} 的要求被吞了：{notes:?}"
        );
    }
    // 反例：没写就不许冒提示
    let (_l, notes) = bom_layers("交换机5台，24个电口").expect("要成层");
    assert!(
        !notes.iter().any(|n| n.contains("双电源") || n.contains("BYPASS") || n.contains("IPv6")),
        "没写的要求不许冒出来：{notes:?}"
    );
}

// round 575：带速率的分项（`2台8个万兆光口`）以前并成一行「6 台都要 8 个万兆 + 24 个电口」，
// 4 台纯电口机被硬抬成万兆机。速率限定要各自落槽位。
#[test]
fn speed_qualified_subset_pairs_keep_their_own_slot() {
    let (lines, _n) = bom_layers("交换机6台，其中2台8个万兆光口，4台24个电口").expect("要成层");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["qty"].as_u64(), Some(2));
    assert_eq!(lines[0]["hard"][0]["slot"], "fiber_10g_ports");
    assert_eq!(lines[0]["hard"][0]["at_least"].as_u64(), Some(8));
    assert_eq!(lines[1]["qty"].as_u64(), Some(4));
    assert_eq!(lines[1]["hard"][0]["slot"], "copper_ports");
    // 千兆电口要单列，不许被并进「电口」合计（那样速率就抹平了）
    let (lines, _n) = bom_layers("交换机6台，其中2台48个千兆电口，4台24个电口").expect("要成层");
    assert_eq!(lines[0]["hard"][0]["slot"], "copper_gige_ports", "{lines:?}");
    assert_eq!(lines[1]["hard"][0]["slot"], "copper_ports", "{lines:?}");
}

// round 574：`交换机5台，其中2台48口` 以前出「5 台 ≥48 口」——3 台没写端口，
// 却被按 48 口一起配，报价偏高还看不出。现在只按写明的口数拆那 2 台，其余按台数占位、不计价。
#[test]
fn unspecified_rest_of_a_subset_split_is_held_as_pending() {
    let (lines, notes) = bom_layers("交换机5台，其中2台48口").expect("要成层");
    assert_eq!(lines.len(), 2, "已知分项 + 待定占位：{lines:?}");
    assert_eq!(lines[0]["qty"].as_u64(), Some(2));
    assert_eq!(
        lines[0]["hard"][0]["at_least"].as_u64(),
        Some(48),
        "{lines:?}"
    );
    assert_eq!(lines[1]["qty"].as_u64(), Some(3), "剩下 3 台：{lines:?}");
    assert_eq!(
        lines[1]["pending_spec"].as_bool(),
        Some(true),
        "端口没写的行要标待定：{lines:?}"
    );
    assert!(
        lines[1]["hard"].as_array().is_some_and(|a| a.is_empty()),
        "待定行不许凭空造端口约束：{lines:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("其余 3 台")),
        "要告诉客户还差 3 台的端口：{notes:?}"
    );
    // 「其余 N 台 P 口」同样拆：写明的按 P 口，剩下占位
    let (lines, _n) = bom_layers("交换机5台，其余3台24口").expect("要成层");
    assert_eq!(lines[0]["qty"].as_u64(), Some(3));
    assert_eq!(lines[1]["qty"].as_u64(), Some(2), "{lines:?}");
    assert_eq!(lines[1]["pending_spec"].as_bool(), Some(true), "{lines:?}");
    // 反例：分项台数超过总数时不许拆（数对不上就不猜）
    let (lines, _n) = bom_layers("交换机5台，其中3台48口，3台24口").expect("要成层");
    assert_eq!(lines.len(), 1, "对不上的数不许拆：{lines:?}");
}

// round 573：`48个电口接入交换机2台，24个电口接入交换机4台` 两段都读成 24 口——
// 多段清单里 to_demand 把「48个电口」当整单合计再除台数，同一句话单独读却是每台 48（欠配）。
#[test]
fn port_phrase_order_does_not_halve_the_requirement() {
    for text in [
        "48个电口接入交换机2台，24个电口接入交换机4台",
        "接入交换机48口2台，接入交换机24口4台",
    ] {
        let (lines, _n) = bom_layers(text).expect("要成层");
        assert_eq!(lines.len(), 2, "{text}：{lines:?}");
        let ports: Vec<u64> = lines
            .iter()
            .map(|l| l["hard"][0]["at_least"].as_u64().unwrap())
            .collect();
        assert_eq!(ports, vec![48, 24], "{text} 口数被除了一半：{lines:?}");
    }
    // 客户明说「合计」就不许改成每台读
    let (lines, _n) = bom_layers("接入交换机2台，合计48个电口").expect("要成层");
    assert_eq!(
        lines[0]["hard"][0]["at_least"].as_u64(),
        Some(24),
        "合计口径要保留：{lines:?}"
    );
}

// round 572：`交换机5台，其中2台48口，3台24口` 以前只出一行「5 台 ≥48 口」——
// 3 台 24 口被抬成 48 口（白花钱），24 口那档整段消失。分项台数正好等于总数就拆行。
#[test]
fn subset_port_split_makes_one_line_per_port_size() {
    let (lines, notes) = bom_layers("交换机5台，其中2台48口，3台24口").expect("要成层");
    assert_eq!(lines.len(), 2, "要拆成两行：{lines:?}");
    let cu = |v: &serde_json::Value| {
        v["hard"]
            .as_array()
            .and_then(|a| a.iter().find(|h| h["slot"] == "copper_ports"))
            .and_then(|h| h["at_least"].as_u64())
    };
    assert_eq!(lines[0]["qty"].as_u64(), Some(2));
    assert_eq!(cu(&lines[0]), Some(48));
    assert_eq!(lines[1]["qty"].as_u64(), Some(3));
    assert_eq!(cu(&lines[1]), Some(24), "3 台 24 口不许被抬成 48：{lines:?}");
    let sum: u64 = lines.iter().filter_map(|l| l["qty"].as_u64()).sum();
    assert_eq!(sum, 5, "拆完台数要还等于 5：{lines:?}");
    assert!(
        notes.iter().any(|n| n.contains("拆成 2 行")),
        "要说明为什么变成两行：{notes:?}"
    );
    // 光口同样拆，介质不许丢
    let (lines, _n) = bom_layers("交换机6台，其中2台48个光口，4台24个光口").expect("要成层");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines.iter().all(|l| l["hard"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["slot"] == "fiber_ports")),
        "两行都要按光口：{lines:?}"
    );
    // 分项只写了其中几台：已知的按口数拆，其余按台数占位（round 574 起，见
    // unspecified_rest_of_a_subset_split_is_held_as_pending）
    let (lines, _n) = bom_layers("交换机5台，其中2台48口").expect("要成层");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[1]["pending_spec"].as_bool(), Some(true), "{lines:?}");
    let (lines, _n) = bom_layers("24口交换机5台").expect("要成层");
    assert_eq!(lines.len(), 1, "没有分项就不许动：{lines:?}");
}

// round 595（D-729）：分项台数加起来超过总数，是客户自相矛盾的写法
// （`交换机3台，其中2台48口，3台24口`，2+3=5 > 3）。
// 以前 `subset_port_split` 直接 return None，整句回主循环读成「3 台 ≥48 口」：
// 24 口那档一个字不留、一句提示没有，还全按更贵的那档配。现在必须出声、且不改台数。
#[test]
fn subset_pairs_exceeding_total_is_surfaced_not_silently_repriced() {
    let (lines, notes) = bom_layers("交换机3台，其中2台48口，3台24口").expect("要成层");
    let sum: u64 = lines.iter().filter_map(|l| l["qty"].as_u64()).sum();
    assert_eq!(sum, 3, "台数按原句走，不许拆出 5 台：{lines:?}");
    assert!(
        notes.iter().any(|n| n.contains("加起来 5 台") && n.contains("3 台")),
        "必须说出「分项 5 台 > 总数 3 台」：{notes:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("请核对")),
        "要让人知道该核哪句，不能只说「对不上」：{notes:?}"
    );
    // 正好相等仍然拆（回归护栏：别把正常拆行一起弄丢）
    let (lines, notes) = bom_layers("交换机5台，其中2台48口，3台24口").expect("要成层");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        notes.iter().all(|n| !n.contains("加起来 5 台，比总数")),
        "对得上的不许冒矛盾提示：{notes:?}"
    );
}

// round 595（D-732）：子集路径里写「万兆电口」时，速率提示以前丢了——
// 单写 `8个万兆电口交换机2台` 会出声「没有判定槽位」，拆行路径却一声不响。
// 两条路径必须一样出声（D-584 / D-586），口数记账仍按普通电口（D-584）。
#[test]
fn subset_10g_electric_port_keeps_the_rate_warning() {
    let (lines, notes) = bom_layers("交换机6台，其中2台8个万兆电口，4台24个电口").expect("要成层");
    assert_eq!(lines.len(), 2, "仍按两种口数拆两行：{lines:?}");
    let cu = |v: &serde_json::Value| {
        v["hard"]
            .as_array()
            .and_then(|a| a.iter().find(|h| h["slot"] == "copper_ports"))
            .and_then(|h| h["at_least"].as_u64())
    };
    assert_eq!(cu(&lines[0]), Some(8), "万兆电口按普通电口记账：{lines:?}");
    assert_eq!(cu(&lines[1]), Some(24), "{lines:?}");
    assert!(
        notes.iter().any(|n| n.contains("万兆") && n.contains("速率没卡")),
        "万兆电口必须出声说「速率没卡」：{notes:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("2 台 8")),
        "提示要指名是哪个分项：{notes:?}"
    );
    // 对照：没有速率限定的普通电口不许冒这条提示
    let (_l, notes) = bom_layers("交换机6台，其中2台8个电口，4台24个电口").expect("要成层");
    assert!(
        notes.iter().all(|n| !n.contains("速率没卡")),
        "没写速率的许不许冒速率提示：{notes:?}"
    );
}

// round 596（T28 P1 r2）：一句里连写多种设备时，矛盾提示以前整条丢掉。
// `交换机3台，其中2台48口，3台24口，核心交换机1台，8个电口` —— 尾巴连着下一台设备，
// `port_pairs` 在整条尾巴上直接 None，拆行与矛盾提示一起消失。现在先把尾巴截到下一台设备之前。
#[test]
fn subset_contradiction_is_surfaced_in_a_multi_device_sentence() {
    let (lines, notes) =
        bom_layers("交换机3台，其中2台48口，3台24口，核心交换机1台，8个电口").expect("要成层");
    assert!(
        notes.iter().any(|n| n.contains("加起来 5 台") && n.contains("3 台")),
        "多设备句也要说出「分项 5 台 > 总数 3 台」：{notes:?}"
    );
    assert!(
        notes.iter().any(|n| n.contains("请核对")),
        "要让人知道该核哪句：{notes:?}"
    );
    // 另一台设备仍然要继续配（不许因为截尾巴把它吞掉）
    let sum: u64 = lines.iter().filter_map(|l| l["qty"].as_u64()).sum();
    assert_eq!(sum, 4, "3 台 + 核心 1 台都要在：{lines:?}");
}

// round 596（T28 P2 r2）：拆行路径下 2.5G / 25G / 40G / 100G 电口原来**整批没计入**：
// `8个2.5G电口` 里的「2.5G」让 `port_pairs` 中途返回 None，拆行不发生；
// 提示却照旧说「已按电口总数算进去了」——说的和做的不一致。
// 现在口数必须真的进账（拆成两行 8 / 24，或合并 32），提示只说实际发生的事。
#[test]
fn subset_rate_digit_ports_are_actually_counted() {
    let cu = |v: &serde_json::Value| {
        v["hard"]
            .as_array()
            .and_then(|a| a.iter().find(|h| h["slot"] == "copper_ports"))
            .and_then(|h| h["at_least"].as_u64())
    };
    // 2.5G：按普通电口记账（D-584），两档口数各留一行
    // 走 `demand_of`：与产品路径同一条（清单路径不成时由 `to_demand` 接走）
    let d = demand_of("交换机2台，其中1台8个2.5G电口，1台24个电口");
    let lines = d["lines"].as_array().unwrap();
    let notes: Vec<String> = d["parse_notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    let ports: Vec<u64> = lines.iter().filter_map(|v| cu(v)).collect();
    assert_eq!(ports, vec![8, 24], "2.5G 那 8 口不许消失：{lines:?}");
    let sum: u64 = lines.iter().filter_map(|l| l["qty"].as_u64()).sum();
    assert_eq!(sum, 2, "台数仍为 2：{lines:?}");
    assert!(
        notes.iter().any(|n| n.contains("2.5G") && n.contains("速率没卡")),
        "2.5G 必须出声说速率没卡：{notes:?}"
    );
    // 25G / 40G / 100G：同样要真进账，并且出声
    for (text, want) in [
        ("交换机2台，其中1台8个25G电口，1台24个电口", 8u64),
        ("交换机2台，其中1台8个40G电口，1台24个电口", 8),
        ("交换机2台，其中1台4个100G电口，1台24个电口", 4),
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().unwrap();
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let ports: Vec<u64> = lines.iter().filter_map(|v| cu(v)).collect();
        assert!(
            ports.contains(&want),
            "{text} 的 {want} 口必须真的进账（现在 {ports:?}）：{lines:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains("速率没卡")),
            "{text} 必须出声说速率没卡：{notes:?}"
        );
    }
    // 反例：普通电口不许冒速率提示
    let d = demand_of("交换机2台，其中1台8个电口，1台24个电口");
    let notes = d["parse_notes"].as_array().unwrap();
    assert!(
        notes.iter().all(|n| !n.as_str().unwrap_or("").contains("速率没卡")),
        "没写速率不许冒速率提示：{notes:?}"
    );
}

// round 597（T28 P1 r3）：拆行路径把 `2.5G光口` 说成「2.5G 电口」——记账落的是 fiber_ports，
// 提示却说「按普通电口口数记账」，还把父提交就有的「速率不足」警示吞掉了。
// 光口 / 电口必须各说各的，且光口那句要带「速率不足」。
#[test]
fn subset_2_5g_fiber_is_not_reported_as_copper() {
    let d = demand_of("交换机2台，其中1台8个2.5G光口，1台24个电口");
    let lines = d["lines"].as_array().unwrap();
    let fiber: Vec<u64> = lines
        .iter()
        .filter_map(|l| {
            l["hard"]
                .as_array()?
                .iter()
                .find(|h| h["slot"] == "fiber_ports")
                .and_then(|h| h["at_least"].as_u64())
        })
        .collect();
    assert_eq!(fiber, vec![8], "2.5G 光口要落 fiber_ports 8：{lines:?}");
    let notes: Vec<String> = d["parse_notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    assert!(
        notes.iter().any(|n| n.contains("2.5G 光口") && n.contains("速率不足")),
        "必须说清「2.5G 光口、按千兆顶、速率不足」：{notes:?}"
    );
    assert!(
        notes.iter().all(|n| !n.contains("2.5G 电口")),
        "光口不许被说成电口：{notes:?}"
    );
    // 电口那条保持不变
    let d = demand_of("交换机2台，其中1台8个2.5G电口，1台24个电口");
    let notes: Vec<String> = d["parse_notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    assert!(
        notes.iter().any(|n| n.contains("2.5G 电口") && n.contains("速率没卡")),
        "电口仍说「按普通电口记账、速率没卡」：{notes:?}"
    );
    // 防修反：`电口模块` / `2.5G 电 口` 也是电口，不能被那条介质判断顺手划走
    for text in ["交换机2台，8个2.5G电口模块", "交换机2台，8个2.5G 电 口"] {
        let d = demand_of(text);
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        // round 600：主路径与拆行路径的电口文案已统一成「速率没卡」（原来一处写「没有单独卡速率」）
        assert!(
            notes.iter().any(|n| n.contains("2.5G 电口") && n.contains("速率没卡")),
            "{text}：电口仍要说清「速率没卡」：{notes:?}"
        );
        assert!(
            notes.iter().all(|n| !n.contains("2.5G 光口")),
            "{text}：电口不许被说成光口：{notes:?}"
        );
    }
    // round 600（T28 R6-1）：速率与介质之间夹「多模 / 单模」——`2.5G多模光模块` 原来整句判成电口，
    // 槽位落 copper，选型直接跑偏一个介质。
    for text in [
        "交换机2台，8个2.5G多模光模块",
        "交换机2台，8个2.5G单模光模块",
        "交换机2台，8个2.5G多模光口",
        "交换机2台，8个2.5G单模光口",
    ] {
        let d = demand_of(text);
        let fiber: Vec<u64> = d["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|l| {
                l["hard"]
                    .as_array()?
                    .iter()
                    .find(|h| h["slot"] == "fiber_ports")
                    .and_then(|h| h["at_least"].as_u64())
            })
            .collect();
        assert_eq!(fiber, vec![8], "{text}：要落 fiber_ports 8：{d}");
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        assert!(
            notes.iter().any(|n| n.contains("2.5G 光口") && n.contains("速率不足")),
            "{text}：要说清「2.5G 光口、按千兆顶、速率不足」：{notes:?}"
        );
        assert!(
            notes.iter().all(|n| !n.contains("2.5G 电口")),
            "{text}：不许被说成电口：{notes:?}"
        );
    }

    // round 598（T28 R4-1）：主路径同一句里也冒出过「2.5G 电口」那条提示，与「2.5G 光口、按千兆顶」
    // 自相矛盾——`two_point_five_g_ports` 只往前取数字、不看后面跟的是「光」还是「电」。
    // 拆行路径上一轮已按介质分流，这里把主路径也钉住（含 SFP / 光模块几种写法）。
    // round 599（T28 R5-1）：介质离速率隔着修饰字也要认——`2.5G的光口` / `2.5G全光口` /
    // `2.5G SFP光口` 原来一律判成电口，`2.5G的光口` 连「速率不足」那条都整条消失。
    for text in [
        "交换机2台，8个2.5G光口",
        "交换机2台，8个2.5G 光口",
        "交换机2台，8个2.5G光模块",
        "交换机2台，8个2.5G的光口",
        "交换机2台，8个2.5G全光口",
        "交换机2台，8个2.5G SFP光口",
        "交换机2台，24个2.5GE光口",
    ] {
        let d = demand_of(text);
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        assert!(
            notes.iter().any(|n| n.contains("2.5G 光口") && n.contains("速率不足")),
            "{text}：光口要说清「按千兆光口顶、速率不足」：{notes:?}"
        );
        assert!(
            notes.iter().all(|n| !n.contains("2.5G 电口")),
            "{text}：主路径光口也不许被说成电口：{notes:?}"
        );
    }

    assert!(
        notes.iter().all(|n| !n.contains("速率不足")),
        "电口不许说成速率不足（它按电口记账，不是被顶）：{notes:?}"
    );
}

// round 597（T28 P3 r3）：同样一句改用 `；` / `。` 连写两种设备，D-729 的矛盾提示整条消失
// ——句子先被终止符切成两段，段内的提示在拼接时丢了，仍然按 3 台 ≥48 口静默配。
#[test]
fn subset_contradiction_survives_semicolon_and_period() {
    for t in [
        "交换机3台，其中2台48口，3台24口；核心交换机1台，8个电口",
        "交换机3台，其中2台48口，3台24口。核心交换机1台，8个电口",
    ] {
        let d = demand_of(t);
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        assert!(
            notes.iter().any(|n| n.contains("加起来 5 台") && n.contains("3 台")),
            "{t} 必须说出「分项 5 台 > 总数 3 台」：{notes:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains("请核对")),
            "{t} 要让人知道该核哪句：{notes:?}"
        );
        let sum: u64 = d["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|l| l["qty"].as_u64())
            .sum();
        assert_eq!(sum, 4, "{t} 台数仍是 3+核心 1：{:?}", d["lines"]);
    }
}

// round 571：客户写「其中 2 台需堆叠」，以前一个字都不提，出成 5 台独立设备，
// 现场堆不起来才发现。库里没有堆叠参数，不能硬筛，但必须出声。
#[test]
fn stack_requirement_is_not_silently_dropped() {
    let (lines, notes) = bom_layers("24口交换机5台，其中2台需堆叠").expect("要成层");
    assert_eq!(lines[0]["qty"].as_u64(), Some(5), "堆叠那句不许改台数：{lines:?}");
    assert!(
        notes.iter().any(|n| n.contains("堆叠") && n.contains("2 台")),
        "要说出「其中 2 台」，否则客户以为全组都能堆：{notes:?}"
    );
    let (_l, notes) = bom_layers("48口交换机2台，需堆叠组网").expect("要成层");
    assert!(
        notes.iter().any(|n| n.contains("堆叠组网") && n.contains("独立设备")),
        "没写几台就当整组要求堆叠：{notes:?}"
    );
    let (_l, notes) = bom_layers("24口交换机5台").expect("要成层");
    assert!(notes.iter().all(|n| !n.contains("堆叠")), "没提堆叠不许冒提示：{notes:?}");
}

// round 568：`AP 30台，接入交换机24口`——右段是另一样设备、只是没写台数，
// 原来整段并成一层：台数取第一个数、设备名取交换机 → 「交换机 30 台」，30 台 AP 反而没了。
#[test]
fn ap_qty_is_not_handed_to_a_switch_written_without_qty() {
    for t in [
        "AP 30台，接入交换机24口",
        "AP 30台，需PoE供电，接入交换机24口",
    ] {
        let d = demand_of(t);
        let lines = d["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 2, "{t}：该拆成 AP 与交换机两行：{lines:?}");
        let ap = lines.iter().find(|l| l["class"] == "ap").expect("AP 那行要在");
        assert_eq!(ap["qty"], 30, "{t}：30 台是 AP 的：{ap}");
        let sw = lines.iter().find(|l| l["class"] == "switch").expect("交换机那行要在");
        assert_eq!(sw["qty"], 1, "{t}：没写台数按 1 台占位：{sw}");
        let hard = sw["hard"].as_array().unwrap();
        assert!(
            hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(24.0)),
            "{t}：24 口要落在交换机那行：{sw}"
        );
        assert!(
            d["parse_notes"].to_string().contains("没写台数"),
            "{t}：1 台是占位，要说出来：{:?}",
            d["parse_notes"]
        );
    }
    // 反例：`AP 24 个电口，2 台交换机` 的 24 口本来就是给交换机口的，不许拆走
    let d = demand_of("AP 24 个电口，2 台交换机");
    assert_eq!(d["lines"].as_array().unwrap().len(), 1, "{d:?}");
}

// round 567：一段里并列写多组「口数 + 台数」，原来只认第一组、后面整批静默消失；
// `48口2台，24口3台` 更糟——两组口数加在一起成「每台 ≥72 口」。
#[test]
fn several_port_qty_pairs_in_one_segment_become_several_lines() {
    let d = demand_of("交换机：48口×2台，24口×3台");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "两组各一行：{lines:?}");
    let has = |slot: &str, n: f64| {
        lines.iter().any(|l| {
            l["hard"].as_array().map(|h| {
                h.iter().any(|x| x["slot"] == slot && x["at_least"].as_f64() == Some(n))
            }).unwrap_or(false)
        })
    };
    assert!(has("copper_ports", 48.0), "48 口 2 台要在：{lines:?}");
    assert!(has("copper_ports", 24.0), "24 口 3 台也要在：{lines:?}");
    assert_eq!(lines.iter().filter(|l| l["qty"] == 3).count(), 1, "3 台那行：{lines:?}");

    // 两组口数不许加在一起
    let d = demand_of("48口2台，24口3台");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "两组各一行：{lines:?}");
    assert!(
        !lines.iter().any(|l| l["hard"].as_array().map(|h| h.iter().any(|x| x["at_least"].as_f64() == Some(72.0))).unwrap_or(false)),
        "48+24 不许加成 72：{lines:?}"
    );

    // 反例：`（含4个光口）` 是同一台的附件，不带台数，不许被切开
    let d = demand_of("24口交换机10台（含4个光口）");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "仍该只有一行：{lines:?}");
    let hard = lines[0]["hard"].as_array().unwrap();
    assert!(hard.iter().any(|h| h["slot"] == "fiber_ports" && h["at_least"].as_f64() == Some(4.0)));
}

// round 566：同一台后面续写另一种介质（`核心交换机1台，8个电口，4个光口`），
// 原来 4 个光口判成「候选不唯一」进 unattached——光口需求归零、核心层按纯电口机配。
#[test]
fn trailing_other_media_tail_continues_the_same_device() {
    let t = "接入交换机40台，24个电口，核心交换机1台，8个电口，4个光口";
    let d = demand_of(t);
    let lines = d["lines"].as_array().unwrap();
    let core = lines.iter().find(|l| l["qty"] == 1).expect("核心那行要在");
    let hard = core["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(8.0)),
        "8 个电口在核心：{core}"
    );
    assert!(
        hard.iter().any(|h| h["slot"] == "fiber_ports" && h["at_least"].as_f64() == Some(4.0)),
        "4 个光口也要在核心（同一台续写另一种口）：{core}"
    );
    assert!(
        d.get("unattached_ports").is_none(),
        "不该再有未挂端口：{:?}",
        d.get("unattached_ports")
    );
    // 反例：这一种介质它自己已经写过时，仍按旧口径出声问，不许叠一遍
    let d = demand_of("2 台 48 口交换机，1 台 48 口防火墙，16 个电口");
    let marks = d["parse_notes"]
        .as_array()
        .map(|a| a.iter().filter(|n| n.as_str().unwrap_or("").starts_with("＠未挂：")).count())
        .unwrap_or(0);
    assert_eq!(marks, 1, "两台都能接 16 口，仍要出声问：{:?}", d["parse_notes"]);
}

// round 565（T28 P3-558-3 的兄弟问题）：`接入交换机40台，24个电口，核心交换机1台，8个电口`——
// 前两段已经落成「40 台·每台 24 口」，最后这 8 口却因「候选不唯一」进 unattached，
// 核心层退化成「端口待定、未定价」，客户看着像配出来了。
#[test]
fn trailing_port_tail_goes_to_the_adjacent_pending_device() {
    let d = demand_of("接入交换机40台，24个电口，核心交换机1台，8个电口");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "两张单子各一行：{lines:?}");
    let core = lines.iter().find(|l| l["qty"] == 1).expect("核心那行要在");
    let hard = core["hard"].as_array().unwrap();
    assert!(
        hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"].as_f64() == Some(8.0)),
        "紧挨着的 8 口要挂到核心：{core}"
    );
    assert!(core.get("pending_spec").is_none(), "补上端口后不该再是待定：{core}");
    assert_eq!(core.get("pricing"), None, "能定价了就不该再标未定价：{core}");
    assert!(
        d.get("unattached_ports").is_none(),
        "不该再有未挂端口：{:?}",
        d.get("unattached_ports")
    );
    let notes = d["parse_notes"].to_string();
    assert!(notes.contains("紧接在上一段那台设备后面"), "挂账要说得清是凭什么挂的：{notes}");
}

// round 548（T28 P3-542-1）：纯端口没挂到任何设备上时，除了提示，还要带出结构化字段，
// 方案页的缺口区才列得出来（`＠未挂：` 标记由 parse_demand_text 拆成 `unattached_ports`）。
#[test]
fn unattached_ports_are_marked_for_the_result_page() {
    let t = "2 台 48 口交换机，1 台 48 口防火墙，16 个电口";
    let (lines, notes) = bom_layers(t).expect("应能按层解析");
    // 16 口不是任何一行写过的值，两行都能接 → 不替客户挑
    let marked: Vec<&String> = notes.iter().filter(|n| n.starts_with("＠未挂：")).collect();
    assert_eq!(marked.len(), 1, "未挂端口要带标记：{notes:?}");
    assert!(marked[0].contains("电口 16"), "要点名口数与介质：{marked:?}");
    assert!(marked[0].contains("2 台候选"), "要说清本单有几台候选：{marked:?}");
    // 标记不能留在「给客户看的提示」里
    assert!(
        !notes.iter().any(|n| n.contains("＠未挂：") && !n.starts_with("＠未挂：")),
        "标记只许出现在句首"
    );
    // 端口既没贴到任何一行上（贴上去就会多出 16 口的硬约束）
    for l in &lines {
        let hard = l.get("hard").and_then(|h| h.as_array()).cloned().unwrap_or_default();
        assert!(
            !hard.iter().any(|x| x.get("at_least").and_then(|v| v.as_f64()) == Some(16.0)),
            "16 口没说是谁的，就不许贴到任何一行上：{l}"
        );
    }
}

// round 549（T28 P2-547-3）：每段都写了「N 台 + 端口 + 设备」、且各段只差地点与台数时，
// 原来整句被当成一层、台数只取第一段（`办公楼10台24口交换机，厂房10台24口交换机`
// → 1 层 10 台、零提示，客户要 20 方案给 10，价格链条还完全自洽）。
// 547 曾把「带口」的段整段排除在拆分之外来躲老用例；现在改用「同构骨架」判据。
#[test]
fn repeated_layers_with_ports_are_counted_once_per_segment() {
    let d = demand_of("办公楼10台24口交换机，厂房10台24口交换机");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines.len(), 2, "两段各算一层：{lines:?}");
    let labels: Vec<&str> = lines.iter().filter_map(|l| l["label"].as_str()).collect();
    assert_eq!(labels, vec!["办公楼交换机", "厂房交换机"], "层名要带地点、不许留「口」字");
    let total: f64 = lines.iter().filter_map(|l| l["qty"].as_f64()).sum();
    assert_eq!(total, 20.0, "客户要 20 台，不许只配 10 台");
}

// round 551（T28 P1-549-1）：口数与台数同时出现时，「N 口」按**每台**读，不看 24 那个门槛。
// 老口径下 `10台48口交换机` 被读成「合计 48 → 每台 5 口」：客户要 10 台 48 口，
// 方案给 10 台 5 口，静默、价格还自洽——这是最坏的一类错，看起来像个正常方案。
#[test]
fn a_port_count_attached_to_the_device_word_is_read_per_unit() {
    let d = demand_of("办公楼10台24口交换机，厂房10台48口交换机");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines.len(), 2, "两段各算一层：{lines:?}");
    let copper = |i: usize| -> f64 {
        lines[i]["hard"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|r| r["slot"] == "copper_ports")
                    .filter_map(|r| r["at_least"].as_f64())
                    .fold(0.0, f64::max)
            })
            .unwrap_or(0.0)
    };
    assert_eq!(copper(0), 24.0, "第一段：每台 24 口");
    assert_eq!(copper(1), 48.0, "第二段：每台 48 口，不是「合计 48 除以 10 台」");
    let qty: Vec<f64> = lines.iter().filter_map(|l| l["qty"].as_f64()).collect();
    assert_eq!(qty, vec![10.0, 10.0], "台数不许被口数带着走：{qty:?}");
}

// 反向：口数**不贴着设备名**时（`60 个网口 3 台交换机`），仍是整层合计，不许乘台数。
#[test]
fn a_bare_port_total_is_still_read_as_the_layer_total() {
    let d = demand_of("3 台接入交换机，合计 60 个电口");
    let lines = d["lines"].as_array().expect("要成层");
    let copper: f64 = lines[0]["hard"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|r| r["slot"] == "copper_ports")
                .filter_map(|r| r["at_least"].as_f64())
                .fold(0.0, f64::max)
        })
        .unwrap_or(0.0);
    assert!(copper <= 60.0, "整层合计不该乘台数：{copper}");
}

// round 551（T28 P2-549-2）：括号里的补充说明不影响「同一层写了两遍」这个事实。
// 一段带「（含光口）」、一段不带，原来骨架不同就不拆，第二段整段静默消失。
#[test]
fn a_parenthetical_remark_does_not_stop_the_segments_from_splitting() {
    let d = demand_of("办公楼10台24口交换机（含光口），厂房10台24口交换机");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines.len(), 2, "括号补充不该拦住拆分：{lines:?}");
    let total: f64 = lines.iter().filter_map(|l| l["qty"].as_f64()).sum();
    assert_eq!(total, 20.0, "客户要 20 台，不许只配 10 台");
}

// 反向：两段写法不同（端口规格不一样）就不拆——那是两行不同设备，交给原有分层逻辑。
// 拆了会把「48 个电口里的 24 个千兆」这种子集写法拆到两段里去，端口口径当场乱。
#[test]
fn segments_with_different_port_wording_are_not_split() {
    let d = demand_of("接入交换机 48个电口（24个千兆）2台；核心交换机 48个千兆电口 1台");
    let lines = d["lines"].as_array().expect("要成层");
    let labels: Vec<&str> = lines.iter().filter_map(|l| l["label"].as_str()).collect();
    assert_eq!(labels, vec!["有线接入", "核心层"], "不许拆成两段：{lines:?}");
    let copper: f64 = lines[0]["hard"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|r| r["slot"] == "copper_ports")
                .filter_map(|r| r["at_least"].as_f64())
                .sum()
        })
        .unwrap_or(0.0);
    assert_eq!(copper, 48.0, "接入层每台电口仍是 48：{lines:?}");
    let qty = lines[0]["qty"].as_f64().unwrap_or(0.0);
    assert_eq!(qty, 2.0, "台数不许被拆到别的层：{lines:?}");
}

// round 552（自查，T28 未覆）：「每台 …」续句不能把后面的设备吃掉。
// 456 的「端口主人」规则本意是 `机房 24 个电口，2 台交换机`（这批口归后面那台），
// 但 `40 台接入交换机，每台 24 个电口，1 台核心交换机 24 个电口` 里「每台 24 个电口」
// 是前一行的单机规格，不是「这批口归核心」。不区分就整句并成一层：
// 层名取「核心层」、台数取 40、口数 24+24=48——客户要 1 台核心，方案给 40 台核心。
#[test]
fn a_per_unit_clause_does_not_swallow_the_next_device() {
    let d = demand_of("40 台接入交换机，每台 24 个电口，1 台核心交换机 24 个电口");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines.len(), 2, "两台设备要成两层：{lines:?}");
    assert_eq!(lines[0]["label"], "有线接入");
    assert_eq!(lines[1]["label"], "核心层");
    let qty: Vec<f64> = lines.iter().filter_map(|l| l["qty"].as_f64()).collect();
    assert_eq!(qty, vec![40.0, 1.0], "台数不许串台：{qty:?}");
    assert!(
        lines[0]["port_basis"].as_str().unwrap_or("").contains("每台"),
        "第一层要按每台读：{:?}",
        lines[0]["port_basis"]
    );
}

// round 556（T28 P1-551-1）：同一句意思，分号写法早就对、逗号写法整层消失。
// `核心交换机1台，8个电口，接入交换机40台，24个电口` 原来并成一层「核心层 1 台、铜 32 口」，
// 40 台接入一个字都不剩——而且端口账自洽（8+24=32），看数字发现不了。
#[test]
fn a_comma_written_core_and_access_are_still_two_layers() {
    let d = demand_of("核心交换机1台，8个电口，接入交换机40台，24个电口");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines.len(), 2, "两层设备不许并成一层：{lines:?}");
    assert_eq!(lines[0]["qty"], 1.0);
    assert_eq!(lines[1]["qty"], 40.0, "40 台接入不许消失：{lines:?}");
    assert_eq!(
        lines[1]["hard"][0]["at_least"], 24.0,
        "那 24 口要落在 40 台那层、且按每台读：{lines:?}"
    );
}

// round 556（T28 P2-551-1）：写了「合计」的口数是整层合计。原来一模一样的句子只差这两个字，
// 10 台机按每台 60 口出（合计 600 口），比客户要的 60 口贵一个量级；而输出里那句
// 「若那是整单合计，请写「合计 60 口、10 台」」照写一遍，结果一字不差——提示在骗人。
#[test]
fn a_whole_total_port_count_is_split_across_the_units() {
    let d = demand_of("办公楼10台交换机，合计60个电口");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["qty"], 10.0);
    assert_eq!(
        lines[0]["hard"][0]["at_least"], 6.0,
        "合计 60 口 ÷ 10 台 = 每台 6 口：{lines:?}"
    );
    let basis = lines[0]["port_basis"].as_str().unwrap_or("");
    assert!(basis.contains("整单合计"), "口径句要说清按合计读：{basis}");
}

// 提示教客户写的那一句，必须真的生效（否则「照它改一句」等于白改）。
#[test]
fn the_whole_total_wording_the_note_suggests_actually_works() {
    let d = demand_of("合计 60 口、10 台");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines[0]["qty"], 10.0);
    assert_eq!(lines[0]["hard"][0]["at_least"], 6.0, "{lines:?}");
}

// 反向：没写「合计」的仍按每台读——`办公楼10台交换机，60个电口` 是每台 60 口。
// 这条守住「不写合计就别自作聪明」，也守住 395 那条老口径。
#[test]
fn a_bare_port_count_is_still_read_per_unit() {
    let d = demand_of("办公楼10台交换机，60个电口");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines[0]["qty"], 10.0);
    assert_eq!(lines[0]["hard"][0]["at_least"], 60.0, "{lines:?}");
}

// 反向：`共` 管的是台数（`共 2 台交换机，24 个电口`），不是「合计 2 个口」。
#[test]
fn a_total_word_on_the_unit_count_does_not_change_the_port_reading() {
    let d = demand_of("共 2 台交换机，24 个电口");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines[0]["qty"], 2.0);
    assert_eq!(lines[0]["hard"][0]["at_least"], 24.0, "{lines:?}");
}

// 反向：真正的「场所 + 纯端口」仍归后面那台设备（456 的老口径不许被本轮改坏）。
#[test]
fn site_ports_still_belong_to_the_device_after_the_comma() {
    let d = demand_of("机房 24 个电口，2 台交换机");
    let lines = d["lines"].as_array().expect("要成层");
    assert_eq!(lines.len(), 1, "这是「这批口由 2 台交换机接」：{lines:?}");
    assert_eq!(lines[0]["qty"], 2.0);
}

/// round 561（T28 P2-556-1）：`8个电口24个光口` 连写时必须读出 8 铜 / 24 光。
///
/// 24 前面紧挨着「口」，旧逻辑走「介质写在口的另一边」，往前抓到「电口」判成铜口，
/// 光口归零 → 配成纯电口机，静默欠配；而它自己后面明明写着「个光口」。
/// 加空格 / 加逗号的写法一直是对的，只有连写错——连写在工程量清单里更常见。
#[test]
fn glued_electrical_and_optical_ports_keep_their_own_media() {
    let glued = ictwb_ingest::nlq::ports_in_for_test("8个电口24个光口");
    assert_eq!(glued, vec![(8, false), (24, true)], "连写：{glued:?}");
    // 三条等价写法必须同结果
    for s in ["8个电口 24个光口", "8个电口，24个光口", "8电口24光口"] {
        assert_eq!(
            ictwb_ingest::nlq::ports_in_for_test(s),
            vec![(8, false), (24, true)],
            "{s}"
        );
    }
    // 反向：光口在前、电口在后，同样各归各的
    assert_eq!(
        ictwb_ingest::nlq::ports_in_for_test("4个光口8个电口"),
        vec![(4, true), (8, false)]
    );
    // 「24口全光」这种介质写在口之后的写法，仍然按后置介质读（不能被上面那条改坏）
    assert_eq!(
        ictwb_ingest::nlq::ports_in_for_test("48口全光"),
        vec![(48, true)]
    );
}

/// round 600（T28 R6-2）：`2.5G 光电复用口` 不是纯光口。
///
/// 复用口是**一批**物理口（同一时间只能当光口或电口用），D-577 / D-578 要求单列、按真实物理口合成。
/// 之前随 `kou_count` 被记成 `fiber_ports 4` 就出方案：客户会照「电 4 + 光 4」买成两台，
/// 一台只有电口的机型也会被判不满足。现在两个槽位各记一份，并专门出声说清「别当两批口买」。
#[test]
fn two_point_five_opto_electric_mux_is_surfaced() {
    let notes_of = |t: &str| -> Vec<String> {
        demand_of(t)["parse_notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    // 单句：两侧各记一份（fiber 4 + copper 4），且只出一条复用口提示、不叠「2.5G 光口」那条
    let d = demand_of("交换机2台，4个2.5G光电复用口");
    let slots: Vec<(String, u64)> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|l| {
            ["hard", "expect"]
                .iter()
                .flat_map(move |k| {
                    l[k].as_array().map(|a| a.to_vec()).unwrap_or_default()
                })
        })
        .filter_map(|h| {
            let slot = h["slot"].as_str()?.to_string();
            let n = h["at_least"].as_u64().or_else(|| h["demand"].as_u64())?;
            Some((slot, n))
        })
        .collect();
    assert!(
        slots.iter().any(|(s, n)| s == "fiber_ports" && *n == 4),
        "复用口要记进光口侧：{slots:?}"
    );
    // 复用口不单独建 copper 硬约束（同一批物理口，建两份等于让客户买两倍的机器）；
    // 它与普通电口一起进电口账，见下面的组合句核对。
    let notes = notes_of("交换机2台，4个2.5G光电复用口");
    assert!(
        notes.iter().any(|n| n.contains("光电复用") && n.contains("D-577")),
        "要出声说清这是复用口：{notes:?}"
    );
    assert!(
        notes.iter().all(|n| !n.contains("写了 4 个 2.5G 光口")),
        "不许再当成纯光口出一条错口径：{notes:?}"
    );
    // 组合句：复用口 + 普通电口各自记账，且不重复冒「2.5G 电口」
    let notes = notes_of("交换机2台，8个2.5G光电复用口，24个电口");
    assert!(
        notes.iter().any(|n| n.contains("光电复用")),
        "组合句也要说清复用口：{notes:?}"
    );
    let d = demand_of("交换机2台，8个2.5G光电复用口，24个电口");
    let copper: Vec<u64> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| {
            l["hard"]
                .as_array()?
                .iter()
                .find(|h| h["slot"] == "copper_ports")
                .and_then(|h| h["at_least"].as_u64())
        })
        .collect();
    // round 601（T28 R7-2）：复用口只记光口一份，不再往电口账上叠——原来这里断言 32
    // （8 复用 + 24 电），与单句的 `fiber 4` 是两套互相矛盾的账。
    assert_eq!(copper, vec![24], "复用口不重复进电口账：{d}");
    let fiber: Vec<u64> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| {
            l["hard"]
                .as_array()?
                .iter()
                .find(|h| h["slot"] == "fiber_ports")
                .and_then(|h| h["at_least"].as_u64())
        })
        .collect();
    assert_eq!(fiber, vec![8], "组合句里复用口 8 个要记进光口账：{d}");
    // 拆行路径（R7-1）：`其中1台…` 的复用口原来整段丢失，提示却谎称「已按口数计账」。
    let d = demand_of("交换机2台，其中1台4个2.5G光电复用口，1台24个电口");
    let lines = d["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "要按各自口数拆成两行：{d}");
    assert_eq!(lines[0]["qty"].as_u64(), Some(1), "{d}");
    assert!(
        lines[0]["hard"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["slot"] == "fiber_ports" && h["at_least"].as_u64() == Some(4)),
        "拆行里 4 个复用口要记进光口账：{d}"
    );
    assert!(
        lines[1]["hard"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["slot"] == "copper_ports" && h["at_least"].as_u64() == Some(24)),
        "拆行里 24 个电口照记：{d}"
    );
    // round 602（T28 R8-1）：纯复用口单句不许凭空塞 copper 需求，也不许把 port_basis 写成乱码。
    // `demand: 0` 在 scoring 里照样判 unmet、coverage 扣分，等于偷偷给纯光机型加了「必须有铜口」。
    let d = demand_of("交换机2台，4个2.5G光电复用口");
    let line = &d["lines"][0];
    assert!(
        !line["expect"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["slot"] == "copper_ports"),
        "没写电口就不该有 copper 需求项（0 也会被扣分）：{d}"
    );
    let basis = line["port_basis"].as_str().unwrap_or("");
    assert!(
        !basis.contains("合计 0 口"),
        "port_basis 不许出现「合计 0 口」：{basis}"
    );
    assert!(
        basis.contains("光口"),
        "纯光口句的 port_basis 要按光口说：{basis}"
    );
    // round 602（T28 R8-2）：拆行路径对复用口也要说「复用 / 别当成两批口」，不能只说成光口。
    let notes = notes_of("交换机2台，其中1台4个2.5G光电复用口，1台24个电口");
    assert!(
        notes.iter().any(|n| n.contains("复用") && n.contains("别当成两批口")),
        "拆行路径要带复用说明：{notes:?}"
    );
    // 不写「光电」的通称 `2.5G复用口` 也要认成复用口，不许挂「2.5G 电口只按总数算」的错提示。
    let notes = notes_of("交换机1台，4个2.5G复用口，24个电口");
    assert!(
        notes.iter().any(|n| n.contains("复用口")),
        "复用通称也要出声：{notes:?}"
    );
    assert!(
        notes.iter().all(|n| !n.contains("那 4 个 2.5G 电口")),
        "复用通称不许说成「2.5G 电口」：{notes:?}"
    );
    assert!(
        notes.iter().all(|n| !n.contains("那 8 个 2.5G 电口")),
        "复用口不许再说成「2.5G 电口」：{notes:?}"
    );
}

/// round 603（T28 R9-1）：`port_basis` 那句「每台 ≥N 口」只按一个数说的时候，
/// 同句的另一种光口（`4 个 2.5G 复用口 + 10 个万兆光口`）会整段消失，
/// 客户照这句话核对会被误导。逐档列出来才对。
#[test]
fn port_basis_lists_every_fiber_tier() {
    // 两种光口混写：两档都要出现，且不许只留其中一个数
    let d = demand_of("交换机2台，4个2.5G光电复用口，10个万兆光口");
    let basis = d["lines"][0]["port_basis"].as_str().unwrap_or("");
    assert!(
        basis.contains("4 个光口"),
        "2.5G 复用口那 4 个要出现：{basis}"
    );
    assert!(
        basis.contains("10 个万兆光口"),
        "万兆那 10 个也要出现，不能被 4 吃掉：{basis}"
    );
    assert!(
        !basis.contains("每台 ≥10 个光口"),
        "不许把两批口混成一个数：{basis}"
    );

    // 电口 + 光口：电口那句照旧，后面补一档光口
    let d = demand_of("交换机2台，24个电口，4个万兆光口");
    let basis = d["lines"][0]["port_basis"].as_str().unwrap_or("");
    assert!(basis.contains("合计 48 口"), "电口那句别丢：{basis}");
    assert!(
        basis.contains("另 ≥4 个万兆光口"),
        "光口那档要补在后面：{basis}"
    );

    // 防修反：只写一档光口时保持原说法（不要凭空多一段）
    let d = demand_of("交换机2台，4个2.5G光口");
    let basis = d["lines"][0]["port_basis"].as_str().unwrap_or("");
    assert!(
        !basis.contains("；另"),
        "单档光口不该多出「另」那半句：{basis}"
    );

    // round 604（T28 R10-1）：40G 的 at_least 是浮点（`cnt as f64`），只认 as_u64 会整档丢掉，
    // 「fiber* 全收」就成了空话。
    let d = demand_of("交换机2台，4个40G光口，10个万兆光口");
    let basis = d["lines"][0]["port_basis"].as_str().unwrap_or("");
    assert!(
        basis.contains("40G 光口"),
        "40G 那一档要出现（浮点也要取得到）：{basis}"
    );
    assert!(
        basis.contains("10 个万兆光口"),
        "万兆那档也在：{basis}"
    );

    // round 604（T28 R10-2）：主备语义不许被逐档列盖掉
    let d = demand_of("交换机2台主备，4个2.5G光口，10个万兆光口");
    let basis = d["lines"][0]["port_basis"].as_str().unwrap_or("");
    assert!(
        basis.contains("主备") || basis.contains("同时在用的只有"),
        "主备那句不能整段消失：{basis}"
    );
    assert!(
        basis.contains("万兆光口"),
        "两档光口都还在：{basis}"
    );
    assert_eq!(
        d["lines"][0]["redundancy"].as_str(),
        Some("active_standby"),
        "主备标记别丢：{d}"
    );
    // round 605（T28 R11-1）：上面那句原来还会说「同时在用的只有 4 个口（容量按 4 个口算）」，
    // 4 只是 2.5G 那一档，同句另一头写着「≥10 个万兆光口」——单台实际 ≥14 口，
    // 客户照这句会以为 4 口机型就够。多档时不点数字。
    assert!(basis.contains("不乘台数"), "主备口径要留住：{basis}");
    assert!(
        !basis.contains("容量按 4 个口算"),
        "多档时不许只拿一档的数字说容量：{basis}"
    );

    // 防修反：单档主备照旧说「同时在用的只有 N 口」，别被上面那个分支连坐。
    let d = demand_of("交换机2台主备，24个电口");
    let basis = d["lines"][0]["port_basis"].as_str().unwrap_or("");
    assert!(
        basis.contains("同时在用的只有 24 口"),
        "单档主备那句原来是对的，不许改坏：{basis}"
    );

    // round 606（T28 r12 挂账 1）：复用口把电口账跳成 0，主备分支（`total > 0`）不成立，
    // 「主备 / 不乘台数」整段掉进「按 2 台分」——`redundancy` 是 active_standby，文案里却没有主备。
    let d = demand_of("交换机2台主备，4个2.5G光电复用口");
    let basis = d["lines"][0]["port_basis"].as_str().unwrap_or("");
    assert!(basis.contains("主备"), "复用口主备句要带主备：{basis}");
    assert!(basis.contains("不乘台数"), "主备口径要留住：{basis}");
    assert!(
        !basis.contains("按 2 台分"),
        "既然写了主备，就不许再说「按 2 台分」：{basis}"
    );
    // 反例：同一句不写主备时，不许凭空多出「主备」。
    let d = demand_of("交换机2台，4个2.5G光电复用口");
    let basis = d["lines"][0]["port_basis"].as_str().unwrap_or("");
    assert!(
        !basis.contains("主备"),
        "没写主备就不许出现主备字样：{basis}"
    );
}

/// round 604（T28 r9 顺带）：`2.5G多模光纤` 原来同一批 8 口被记成 copper 8 + fiber 8 两套账，
/// 纯光机型和纯电机型各被一条硬约束淘汰。剥掉「多模 / 单模」后「光纤」也要认成光口。
#[test]
fn two_point_five_fiber_word_is_counted_once_as_fiber() {
    for text in ["交换机2台，8个2.5G多模光纤", "交换机2台，8个2.5G单模光纤"] {
        let d = demand_of(text);
        let slots: Vec<(String, f64)> = d["lines"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|l| {
                ["hard", "expect"]
                    .iter()
                    .flat_map(move |k| l[k].as_array().map(|a| a.to_vec()).unwrap_or_default())
            })
            .filter_map(|h| {
                let slot = h["slot"].as_str()?.to_string();
                let n = h["at_least"].as_f64().or_else(|| h["demand"].as_f64())?;
                Some((slot, n))
            })
            .collect();
        assert!(
            slots.iter().any(|(s, n)| s == "fiber_ports" && *n == 8.0),
            "{text}：8 个 2.5G 光口要记进 fiber：{slots:?}"
        );
        assert!(
            !slots.iter().any(|(s, _)| s == "copper_ports"),
            "{text}：同一批口不许再记一份电口：{slots:?}"
        );
    }
}

/// round 607（T28 r12 挂账 2）：`光纤跳线 / 配线架 / 收发器` 是耗材配件，不是端口需求。
/// 这三句原来都落成**硬约束** `fiber_ports N`——客户要 24 根线，引擎却卡「机器得有 24 个光口」，
/// 纯电口机型直接被淘汰；对客户来说，写「买 24 根跳线」反而被判成「要光口机型」。
#[test]
fn fiber_accessories_are_not_port_demands() {
    // ① 纯配件句：拒答，而且拒答必须点名是配件——不能再答「你没写要几个口」（客户写了 24）
    for (text, word) in [
        ("交换机2台，24个光纤跳线", "跳线"),
        ("交换机1台，8个光纤配线架", "配线架"),
        ("交换机2台，8个光纤收发器", "收发器"),
    ] {
        let e = demand_of_err(text).expect_err(&format!("{text} 不该配出方案"));
        assert!(e.contains(word), "{text} 的拒答要点名「{word}」：{e}");
        assert!(e.contains("配件"), "{text} 要说清是配件：{e}");
    }

    // ② 混合句：电口照记，配件不落任何 fiber 槽位，并在 parse_notes 里说明去向
    let d = demand_of("交换机2台，24个光纤跳线，24个电口");
    let slots: Vec<String> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|l| {
            ["hard", "expect"]
                .iter()
                .flat_map(move |k| l[k].as_array().map(|a| a.to_vec()).unwrap_or_default())
        })
        .filter_map(|h| h["slot"].as_str().map(|s| s.to_string()))
        .collect();
    assert!(
        slots.iter().any(|s| s == "copper_ports"),
        "电口那 24 个还得记：{slots:?}"
    );
    assert!(
        !slots.iter().any(|s| s.starts_with("fiber")),
        "跳线不该落成光口硬约束：{slots:?}"
    );
    let notes: Vec<String> = d["parse_notes"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    assert!(
        notes.iter().any(|n| n.contains("跳线") && n.contains("配件")),
        "不许静默：要说清跳线是配件：{notes:?}"
    );

    // ③ 防修反：`2.5G光纤`（介质，不是线材）仍要按光口算
    let d = demand_of("交换机2台，8个2.5G光纤");
    let slots: Vec<String> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|l| {
            ["hard", "expect"]
                .iter()
                .flat_map(move |k| l[k].as_array().map(|a| a.to_vec()).unwrap_or_default())
        })
        .filter_map(|h| h["slot"].as_str().map(|s| s.to_string()))
        .collect();
    assert!(
        slots.iter().any(|s| s == "fiber_ports"),
        "2.5G光纤还是光口需求，别被配件判定带跑：{slots:?}"
    );

    // ④ round 609（T28 R14-2）：配件词后面跟「接口 / 端口」说的是**口**，不是线材。
    // 上一轮把 `8个光纤跳线接口` 一起判成耗材、直接拒答，客户要 8 个光纤口被答成「这是耗材」。
    for text in ["交换机1台，8个光纤跳线接口", "交换机1台，8个光纤配线架端口"] {
        let d = demand_of(text);
        let slots: Vec<String> = d["lines"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|l| {
                ["hard", "expect"]
                    .iter()
                    .flat_map(move |k| l[k].as_array().map(|a| a.to_vec()).unwrap_or_default())
            })
            .filter_map(|h| h["slot"].as_str().map(|s| s.to_string()))
            .collect();
        assert!(
            slots.iter().any(|s| s == "fiber_ports"),
            "{text} 是端口需求，要落 fiber 槽：{slots:?}"
        );
        let notes: Vec<String> = d["parse_notes"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        assert!(
            !notes.iter().any(|n| n.contains("配件")),
            "{text} 不该被说成配件：{notes:?}"
        );
    }

    // ⑤ round 609（T28 R14-1）：拒答页不许一边说「什么都没认出」、一边说「你写的 XX 是配件」
    // （撞 D-741：同一页两段话不得自相矛盾）。
    let text = "交换机1台，24个光纤跳线";
    let e = demand_of_err(text).expect_err("纯配件句仍应拒答");
    let page = explain_after_refusal(&digest(text), &e);
    assert!(
        !page.contains("没有认出任何可配单的信息"),
        "两段话不许自相矛盾：{page}"
    );
    assert!(page.contains("配件"), "要说清是配件：{page}");

    // ⑥ round 610（T28 R16-1）：607 的跳过只认「N个光纤X」，配线架最常写的「N口光纤配线架」
    // 走的是数字后直接跟「口」那条分支——落成 24 个光口硬约束，同一页又说「已不计入」。
    for text in [
        "交换机1台，24口光纤配线架",
        "交换机1台，12口光纤配线箱",
        "交换机1台，8口光纤终端盒",
        // 同一件事的另外三种写法：空格 / 带「的」/ 数字写在配件词后面
        "交换机1台，24 口光纤配线架",
        "交换机1台，24口的光纤配线架",
        "交换机1台，光纤配线架24口",
    ] {
        let e = demand_of_err(text).expect_err(&format!("{text} 是纯配件句，不该出方案"));
        assert!(e.contains("配件"), "{text} 要说清是配件：{e}");
        let page = explain_after_refusal(&digest(text), &e);
        assert!(
            !page.contains("ports = "),
            "{text} 不许再把配线架的口数当端口读：{page}"
        );
    }

    // 「N口配件 + N个电口」：只记电口，不许出现 fiber 槽、也不许出现「已不计入」那句
    let d = demand_of("交换机1台，24口光纤配线架，24个电口");
    let slots: Vec<String> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|l| {
            ["hard", "expect"]
                .iter()
                .flat_map(move |k| l[k].as_array().map(|a| a.to_vec()).unwrap_or_default())
        })
        .filter_map(|h| h["slot"].as_str().map(|s| s.to_string()))
        .collect();
    assert_eq!(
        slots,
        vec!["copper_ports".to_string()],
        "只该剩电口那一条：{slots:?}"
    );
    let cu = d["lines"][0]["hard"][0]["at_least"].as_u64().unwrap_or(0);
    assert_eq!(cu, 24, "电口 24 不许被配线架的 24 叠加成 48：{cu}");

    // ⑦ round 612（T28 R17-1）：真实清单写的是「48口LC光纤配线架」「24口RJ45配线架」
    // 「24芯LC端口配线架」——量词与「光纤」之间夹型号码/芯数，原来一律判不中。
    for text in [
        "交换机1台，48口LC光纤配线架",
        "交换机1台，24口RJ45配线架",
        "交换机1台，12芯LC端口配线架",
        "交换机1台，二十四口光纤配线架", // R17-2：中文数字
    ] {
        let e = demand_of_err(text).expect_err(&format!("{text} 不该配出方案"));
        assert!(e.contains("配件"), "{text} 要说清是配件：{e}");
    }
    let d = demand_of("交换机1台，24口LC光纤配线架，24个电口");
    let slots: Vec<String> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|l| {
            ["hard", "expect"]
                .iter()
                .flat_map(move |k| l[k].as_array().map(|a| a.to_vec()).unwrap_or_default())
        })
        .filter_map(|h| h["slot"].as_str().map(|s| s.to_string()))
        .collect();
    assert_eq!(
        slots,
        vec!["copper_ports".to_string()],
        "带型号码的配线架也只该剩电口：{slots:?}"
    );
    // ⑧ round 614（T28 R19-1）：拒答要照抄客户原话——不许拼成「光纤光纤配线架」，
    // 也不许把 `24口RJ45配线架` 改写成「光纤配线架」。
    let e = demand_of_err("交换机1台，48口LC光纤配线架").expect_err("纯配件句应拒答");
    assert!(!e.contains("光纤光纤"), "文案不许拼串：{e}");
    assert!(
        e.contains("48口LC光纤配线架"),
        "要引用客户原话那一整段：{e}"
    );
    let e = demand_of_err("交换机1台，24口RJ45配线架").expect_err("纯配件句应拒答");
    assert!(
        e.contains("RJ45配线架"),
        "客户写的是 RJ45，不许改写成光纤配线架：{e}"
    );
    // ⑧-2 round 629：已经写了设备与台数时，缺的是端口数，不许再叫客户补「N 台交换机」
    let e = demand_of_err("交换机2台，24个理线架").expect_err("缺端口+配件仍拒答");
    assert!(
        e.contains("你写了 2 台交换机") && e.contains("没写要几个口"),
        "要先说清写了几台交换机、缺的是端口数：{e}"
    );
    assert!(
        !e.contains("要配主机请补一句") && !e.contains("要配交换机请补一句"),
        "已经写了交换机台数，不许再让补台数：{e}"
    );
    assert!(e.contains("24个理线架") && e.contains("理线架"), "配件原话与名称要保留：{e}");
    // ⑧-2b round 633（T28 r39 观察项）：AP/路由器 + 光纤插座口，层名不许残留孤字「口」
    for (text, class) in [("AP 2台，4个光纤插座口", "ap"), ("路由器2台，2个光纤插座口", "gateway")] {
        let d = demand_of(text);
        let l = d["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .find(|l| l["class"] == class)
            .unwrap_or_else(|| panic!("{text} 要有 {class} 层：{d}"));
        assert!(
            !l["label"].as_str().unwrap_or("").contains('口'),
            "{text} 层名不许残留孤字「口」：{d}"
        );
        assert!(
            d["lines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["class"] == "out_of_scope"
                    && x["label"].as_str().is_some_and(|s| s.contains("光纤插座"))
                    && x["qty"] == if text.contains("4个") { 4 } else { 2 }),
            "{text} 插座要进另需采购且台数不变：{d}"
        );
    }
    // round 636（T28 r40 观察项）：`光纤插座口模块` 的「模块」也要吃掉，层名不许残留「模块」；
    // 无线 2台 + 这种配件句同样成 AP 层 + 配件另需采购。
    for (text, class, tail) in [
        ("AP 2台，4个光纤插座口模块", "ap", "AP 2台"),
        ("路由器2台，2个光纤插座口模块", "gateway", "路由器2台"),
        ("无线 2台，4个光纤插座口模块", "ap", "无线 2台"),
    ] {
        let d = demand_of(text);
        let l = d["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .find(|l| l["class"] == class)
            .unwrap_or_else(|| panic!("{text} 要有 {class} 层：{d}"));
        assert_eq!(l["label"], tail, "{text} 层名不许残留「模块」：{d}");
        assert!(
            d["lines"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x["class"] == "out_of_scope"
                    && x["label"].as_str().is_some_and(|s| s.contains("光纤插座"))
                    && x["qty"] == if text.contains("4个") { 4 } else { 2 }),
            "{text} 光纤插座要进另需采购：{d}"
        );
    }
    // ⑧-3 round 630（T28 r36 观察项）：写了 OLT / AP 时不许回「要配 N 台交换机」
    let e = demand_of_err("OLT 2台，24个理线架").expect_err("OLT+配件仍拒答");
    assert!(
        e.contains("要配 OLT 请补一句") && !e.contains("N 台交换机"),
        "OLT 拒答要指路 OLT，不许说配交换机：{e}"
    );
    let e = demand_of_err("olt 2台，24个理线架").expect_err("小写 olt+配件仍拒答");
    assert!(
        e.contains("要配 OLT 请补一句") && !e.contains("N 台交换机"),
        "小写 olt 也要指路 OLT：{e}"
    );
    // round 632（T28 r37 观察项②）：`AP 2台，24个理线架` 现在应出 AP 层 + 理线架另需采购，不再误拒
    let d = demand_of("AP 2台，24个理线架");
    let lines = d["lines"].as_array().expect("lines");
    let ap = lines.iter().find(|l| l["class"] == "ap").expect("要有 AP 层");
    assert_eq!(ap["qty"], 2, "AP 台数要保住：{d}");
    assert!(
        lines
            .iter()
            .any(|l| l["class"] == "out_of_scope"
                && l["label"].as_str().is_some_and(|s| s.contains("理线架"))
                && l["qty"] == 24),
        "理线架要进另需采购且带 24：{d}"
    );
    assert!(
        !lines.iter().any(|l| l["class"] == "switch"),
        "不许出现交换机层：{d}"
    );
    // round 634（T28 r40 后续观察）：台数写在裸「无线」后面（`无线 2台`）也要按 2 台成 AP 层，
    // 与 `2台无线` / `AP 2台` 同一口径；配「24个理线架」时配件照常进另需采购。
    let d = demand_of("无线 2台，24个理线架");
    let lines = d["lines"].as_array().expect("lines");
    let ap = lines.iter().find(|l| l["class"] == "ap").expect("无线 2台 要出 AP 层");
    assert_eq!(ap["qty"], 2, "无线 2台 的台数要保住：{d}");
    assert!(
        lines
            .iter()
            .any(|l| l["class"] == "out_of_scope"
                && l["label"].as_str().is_some_and(|s| s.contains("理线架"))
                && l["qty"] == 24),
        "理线架要进另需采购且带 24：{d}"
    );
    let notes = d["parse_notes"].as_array().cloned().unwrap_or_default();
    assert!(
        !notes.iter().any(|x| x.as_str().is_some_and(|s| s.contains("台数定不下来"))),
        "已写台数不许再说台数定不下来：{d}"
    );
    // 控制器 / 网桥不套用这条：无线控制器仍拒答，无线网桥仍是网桥
    let e = demand_of_err("无线控制器 2台").expect_err("无线控制器不按 AP 成层");
    assert!(e.contains("配不出来") || e.contains("没写几台"), "控制器仍拒答：{e}");
    let d = demand_of("无线网桥 2台");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        lines.iter().any(|l| l["class"] == "bridge" && l["qty"] == 2),
        "无线网桥仍是网桥：{d}"
    );
    // round 634 返工（T28 r41 BLOCK）：混写其它设备的句子不许被裸「无线」吞成 AP——
    // 路由器 / 网关 / 防火墙各自成原品类，交换机继续拒答缺端口，OLT 继续拒答。
    for (text, class) in [
        ("路由器2台，无线 2台", "gateway"),
        ("网关2台，无线 2台", "gateway"),
        ("防火墙2台，无线 2台", "firewall"),
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == class && l["qty"] == 2) &&
                !lines.iter().any(|l| l["class"] == "ap"),
            "{text} 要保留 {class} 且不出 AP：{d}"
        );
    }
    // 防火墙吞吐量必须继续提示人工核对（D-503），不许被无线吞掉
    let d = demand_of("防火墙2台，4个40G光口，吞吐量4Gbps，无线 2台");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        lines.iter().any(|l| l["class"] == "firewall" && l["qty"] == 2),
        "防火墙层要保住：{d}"
    );
    let notes = d["parse_notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().any(|x| x.as_str().is_some_and(|s| s.contains("人工核对"))),
        "防火墙吞吐人工核对提示不许丢：{d}"
    );
    // 交换机 / OLT 混写无线仍按原口径拒答，不许静默吞掉前者
    let e = demand_of_err("交换机2台，无线 2台").expect_err("交换机缺端口仍拒答");
    assert!(e.contains("交换机") && e.contains("端口"), "交换机拒答要保留：{e}");
    for text in [
        "OLT 2台，无线 2台",
        "olt 2台，无线 2台",
        "Olt 2台，无线 2台",
        "无线 2台，olt 2台",
        "onu 2台，无线 2台",
        "无线 2台，onu 2台",
    ] {
        let e = demand_of_err(text).expect_err("OLT/ONU 混写无线仍拒答");
        assert!(!e.contains("交换机"), "{text} 不许回成交换机：{e}");
    }
    // round 635（T28 r43 观察项）：旧路径 n.pon 原来裸 contains("ONU"/"OLT") 会把 BOLTON / BONUS
    // 误判出「GPON/EPON 光单元（ONU/OLT）」另需采购；改字母边界后这些英文词不再出光单元 oos。
    for text in ["BOLTON 2台，无线 2台", "BONUS 2台，无线 2台", "oltap 2台，无线 2台"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "ap" && l["qty"] == 2),
            "{text} 仍要出 ap qty=2：{d}"
        );
        let top_oos = d["out_of_scope"].as_array().cloned().unwrap_or_default();
        assert!(
            !top_oos.iter().any(|x| x.as_str().is_some_and(|s| s.contains("光单元")))
                && !lines.iter().any(|l| l["class"] == "out_of_scope"
                    && l["label"].as_str().is_some_and(|s| s.contains("光单元"))),
            "{text} 不许凭空出光单元 oos：{d}"
        );
    }
    // 正向：小写 olt / onu 带端口仍是 pon 并出光单元 oos；bolt 这类子串词仍是 switch
    for text in ["olt 2台，24个电口", "Olt 2台，24个电口", "onu 2台，24个电口"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "pon" && l["qty"] == 2),
            "{text} 要识别成 pon：{d}"
        );
        let top_oos = d["out_of_scope"].as_array().cloned().unwrap_or_default();
        assert!(
            top_oos.iter().any(|x| x.as_str().is_some_and(|s| s.contains("光单元")))
                || lines.iter().any(|l| l["class"] == "out_of_scope"
                    && l["label"].as_str().is_some_and(|s| s.contains("光单元"))),
            "{text} 要出光单元 oos：{d}"
        );
    }
    let d = demand_of("bolt 2台，24个电口");
    let lines = d["lines"].as_array().expect("lines");
    let top_oos = d["out_of_scope"].as_array().cloned().unwrap_or_default();
    assert!(
        lines.iter().any(|l| l["class"] == "switch")
            && !lines.iter().any(|l| l["class"] == "pon" || l["class"] == "out_of_scope")
            && !top_oos.iter().any(|x| x.as_str().is_some_and(|s| s.contains("光单元"))),
        "bolt 子串不误判成 pon：{d}"
    );
    // round 637（T28 r44 观察项）：GPON / EPON 子串误命中收紧——agpon / bgpon 不再判 pon，
    // 真实制式 gpon / GPON / epon / xgpon / 10GEPON 仍判 pon 并出光单元 oos。
    for text in ["agpon 2台，24个电口", "bgpon 2台，24个电口", "cEPON 2台，24个电口"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        let top_oos = d["out_of_scope"].as_array().cloned().unwrap_or_default();
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "pon")
                && !top_oos.iter().any(|x| x.as_str().is_some_and(|s| s.contains("光单元"))),
            "{text} 不许误判成 pon：{d}"
        );
    }
    for text in ["gpon 2台，24个电口", "GPON 2台，24个电口", "epon 2台，24个电口", "xgpon 2台，24个电口", "10GEPON 2台，24个电口", "ngpon 2台，24个电口", "NGPON 2台，24个电口", "10GPON 2台，24个电口", "25GPON 2台，24个电口", "2.5GPON 2台，24个电口", "100GPON 2台，24个电口"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        let top_oos = d["out_of_scope"].as_array().cloned().unwrap_or_default();
        assert!(
            lines.iter().any(|l| l["class"] == "pon" && l["qty"] == 2)
                && top_oos.iter().any(|x| x.as_str().is_some_and(|s| s.contains("光单元"))),
            "{text} 要判 pon 并出光单元 oos：{d}"
        );
    }
    // round 638（T28 r47 观察项）：连字符 / 空格拆开的 PON 制式写法也识别；裸 PON 不动（仍 switch）
    for text in ["XG-PON 2台，24个电口", "XGS-PON 2台，24个电口", "NG-PON2 2台，24个电口", "10G-PON 2台，24个电口", "10G PON 2台，24个电口", "2.5G PON 2台，24个电口"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        let top_oos = d["out_of_scope"].as_array().cloned().unwrap_or_default();
        assert!(
            lines.iter().any(|l| l["class"] == "pon" && l["qty"] == 2)
                && top_oos.iter().any(|x| x.as_str().is_some_and(|s| s.contains("光单元"))),
            "{text} 要判 pon 并出光单元 oos：{d}"
        );
    }
    // round 639（T28 r48 观察项）：全角空格 / 制表符分隔也认（换行在切段阶段就当分行，不在此列）；
    // `NG-PON2X` 数字后缀后接字母不算
    for text in ["10G　PON 2台，24个电口", "10G\tPON 2台，24个电口"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "pon" && l["qty"] == 2),
            "{text} 要判 pon：{d}"
        );
    }
    let d = demand_of("NG-PON2X 2台，24个电口");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        lines.iter().any(|l| l["class"] == "switch") && !lines.iter().any(|l| l["class"] == "pon"),
        "NG-PON2X 不许判 pon：{d}"
    );
    for text in ["PON 2台，24个电口", "aPON 2台，24个电口", "XPON 2台，24个电口"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch" && !lines.iter().any(|l| l["class"] == "pon")),
            "{text} 不许判 pon：{d}"
        );
    }
    // round 640（D-486）：没写台数的路由器 / 防火墙 + 端口句，品类不许被并成 switch
    for (text, class) in [
        ("路由器 4个电口", "gateway"),
        ("路由器，4个电口", "gateway"),
        ("网关 4个电口", "gateway"),
        ("路由器，2个光纤模块化接口", "gateway"),
        ("2个光纤模块化接口，路由器", "gateway"),
        ("防火墙 4个电口", "firewall"),
        ("防火墙，4个电口", "firewall"),
        ("防火墙 2台，4个光纤插座口", "firewall"),
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == class)
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 要判 {class}、不许并成 switch：{d}"
        );
    }
    for (text, class) in [("路由器2台，4个电口", "gateway"), ("防火墙2台，4个电口", "firewall")] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == class && l["qty"] == 2),
            "{text} 带台数口径保持 {class}：{d}"
        );
    }
    // round 640 返工（T28 r50 BLOCK）：否定 / 另购 / 方位旁述里的防火墙/路由器/网关不算主设备
    for text in [
        "交换机 4个电口，不需要防火墙",
        "24口交换机，4个电口，不含防火墙",
        "交换机 4个电口，防火墙另购",
        "交换机 4个电口，不配路由器",
        "交换机 4个电口，网关不用",
        "1000M交换机 4个电口，防火墙后面接",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "gateway" || l["class"] == "firewall"),
            "{text} 否定/旁述不许改品类：{d}"
        );
    }
    let d = demand_of("路由器 4个电口，不需要防火墙");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        lines.iter().any(|l| l["class"] == "gateway" && l["qty"] == 1)
            && !lines.iter().any(|l| l["class"] == "firewall"),
        "路由器 4个电口，不需要防火墙 要判 gateway 不是 firewall：{d}"
    );
    // round 640 返工 2（T28 r51 BLOCK）：补齐否定词表，且否定修饰属性时不跳过主设备
    for text in [
        "交换机 4个电口，不想要防火墙",
        "交换机 4个电口，不要防火墙",
        "交换机 4个电口，排除防火墙",
        "交换机 4个电口，去掉防火墙",
        "交换机 4个电口，禁止配防火墙",
        "交换机 4个电口，没有防火墙",
        "交换机 4个电口，别配防火墙",
        "交换机 4个电口，不采用防火墙",
        "交换机 4个电口，无须防火墙",
        "交换机 4个电口，不需防火墙",
        "交换机 4个电口，不包含防火墙",
        "交换机 4个电口，免防火墙",
        "交换机 4个电口，不要路由器",
        "交换机 4个电口，排除网关",
        "交换机 4个电口，去掉路由器",
        "交换机 4个电口，防火墙不要",
        "交换机 4个电口，不要配防火墙",
        "交换机 4个电口，不安装防火墙",
        "交换机 4个电口，无防火墙",
        "交换机 4个电口，未配防火墙",
        "交换机 4个电口，防火墙旁路",
        "交换机 4个电口，防火墙旁挂",
        "交换机 4个电口，防火墙吞吐量4Gbps",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "gateway" || l["class"] == "firewall"),
            "{text} 否定/旁述不许改品类：{d}"
        );
    }
    for text in [
        "不能配防火墙 4个电口",
        "不得配防火墙 4个电口",
        "禁止使用防火墙 4个电口",
        "不要用防火墙 4个电口",
        "不需配防火墙 4个电口",
        "不需要任何防火墙 4个电口",
        "不需要一台防火墙 4个电口",
        "不要额外的防火墙 4个电口",
        "不想要所有防火墙 4个电口",
        "排除所有防火墙 4个电口",
        "拒绝加装防火墙 4个电口",
        "剔除防火墙 4个电口",
        "省掉防火墙 4个电口",
        "防火墙禁止 4个电口",
        "防火墙排除 4个电口",
        "防火墙去掉 4个电口",
        "防火墙无需 4个电口",
        "交换机 4个电口 防火墙吞吐量4Gbps",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "gateway" || l["class"] == "firewall"),
            "{text} 首句否定/旁述不许改品类：{d}"
        );
    }
    for text in [
        "不再需要防火墙 4个电口",
        "不再采购防火墙 4个电口",
        "不再使用防火墙 4个电口",
        "不使用防火墙 4个电口",
        "不启用防火墙 4个电口",
        "不允许配防火墙 4个电口",
        "不可以配防火墙 4个电口",
        "不需要新增防火墙 4个电口",
        "不需要采购新防火墙 4个电口",
        "不需要采购新的防火墙 4个电口",
        "不需要额外增加防火墙 4个电口",
        "防火墙不再需要 4个电口",
        "防火墙不部署 4个电口",
        "防火墙暂不采购 4个电口",
        "防火墙不采购 4个电口",
        "防火墙用不上 4个电口",
        "防火墙没必要 4个电口",
        "防火墙不想要 4个电口",
        "防火墙拒绝 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "gateway" || l["class"] == "firewall"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }
    for text in [
        "严禁防火墙 4个电口",
        "严禁使用防火墙 4个电口",
        "严禁配防火墙 4个电口",
        "严禁采购防火墙 4个电口",
        "不许配防火墙 4个电口",
        "不许使用防火墙 4个电口",
        "不愿配防火墙 4个电口",
        "放弃防火墙 4个电口",
        "无法配防火墙 4个电口",
        "无法安装防火墙 4个电口",
        "不需要在机房配防火墙 4个电口",
        "不需要放在机房里的防火墙 4个电口",
        "免配防火墙 4个电口",
        "免用防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "gateway" || l["class"] == "firewall"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }
    for text in [
        "不需要单独配防火墙 4个电口",
        "不需要单独采购防火墙 4个电口",
        "不需要另行配防火墙 4个电口",
        "不需要另行采购防火墙 4个电口",
        "不需要在机柜配防火墙 4个电口",
        "不需要放在机柜里的防火墙 4个电口",
        "不需要部署在机柜的防火墙 4个电口",
        "不需要在服务器区配防火墙 4个电口",
        "不需要在弱电间配防火墙 4个电口",
        "不需要把防火墙放在机房 4个电口",
        "不需要将防火墙放在机房 4个电口",
        "不需要旁挂防火墙 4个电口",
        "不需要旁路防火墙 4个电口",
        "不需要串联防火墙 4个电口",
        "不需要引入防火墙 4个电口",
        "不需要接入防火墙 4个电口",
        "严禁使用PoE的防火墙 4个电口",
        "严禁部署PoE防火墙 4个电口",
        "无法安装PoE防火墙 4个电口",
        "无法安装4个电口的防火墙 4个电口",
        "无法安装万兆防火墙 4个电口",
        "无法支持防火墙 4个电口",
        "防火墙无法部署 4个电口",
        "防火墙无法使用 4个电口",
        "防火墙无法采购 4个电口",
        "防火墙不能部署 4个电口",
        "防火墙严禁 4个电口",
        "防火墙不许 4个电口",
        "防火墙放弃 4个电口",
        "防火墙不提供 4个电口",
        "防火墙不支持 4个电口",
        "防火墙不予 4个电口",
        "防火墙不必 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "gateway" || l["class"] == "firewall"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }
    for text in [
        "不需要PoE的防火墙 4个电口",
        "不需要带PoE的防火墙 4个电口",
        "不需要任何带PoE的防火墙 4个电口",
        "不要带PoE的防火墙 4个电口",
        "不需要PoE防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall"),
            "{text} 只否定属性仍是防火墙：{d}"
        );
    }
    for text in [
        "防火墙免维护 4个电口",
        "防火墙免费版 4个电口",
        "防火墙免认证 4个电口",
        "防火墙免授权 4个电口",
        "防火墙免维护，4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall"),
            "{text} 免维护/免费不是否定：{d}"
        );
    }
    for text in [
        "路由器 4个电口 防火墙吞吐量4Gbps",
        "网关 4个电口 防火墙性能4Gbps",
        "路由器 4个电口 防火墙性能4Gbps",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "gateway")
                && !lines.iter().any(|l| l["class"] == "firewall"),
            "{text} 路由器/网关的防火墙吞吐旁述不算防火墙主设备：{d}"
        );
    }
    for text in [
        "防火墙 性能4Gbps 4个电口",
        "防火墙 性能4Gbps，4个电口",
        "防火墙性能4Gbps 4个电口",
        "防火墙 规格1U 4个电口",
        "防火墙 参数：4个电口",
        "防火墙 吞吐量4Gbps 4个电口",
        "防火墙 功能 4个电口",
        "防火墙 授权 4个电口",
        "企业级别防火墙 4个电口",
        "千兆级别防火墙 4个电口",
        "特别防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall"),
            "{text} 真防火墙句不许降成交换机：{d}"
        );
    }
    for text in ["行业级别网关 4个电口", "企业级别路由器 4个电口"] {
        let d = demand_of(text);
        assert!(
            d["lines"].as_array().is_some_and(|ls| ls.iter().any(|l| l["class"] == "gateway")),
            "{text} 级别不是否定：{d}"
        );
    }
    for text in ["交换机 4个电口 防火墙吞吐量4Gbps", "交换机 4个电口，防火墙 规格1U 4个电口"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "firewall"),
            "{text} 旁述不算主设备：{d}"
        );
    }
    for text in [
        "交换机 4个电口，防火墙 4个GE电口",
        "4个电口，防火墙 4个GE电口",
        "交换机 4个电口，防火墙 4个SFP光口",
        "4个电口，防火墙 4个10G光口",
        "4个电口，防火墙 4个40G光口",
        "交换机 4个电口，防火墙 PoE",
        "（防火墙 4个电口 含4个光口）",
        "（不含光模块的防火墙 4个电口）",
        "防火墙前面板4个电口",
        "防火墙前面板带console 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall"),
            "{text} 带英文规格/括号的主设备仍是防火墙：{d}"
        );
    }
    for text in [
        "不含光模块的防火墙 4个电口",
        "不含PoE的防火墙 4个电口",
        "不配光模块的防火墙 4个电口",
        "防火墙 4个电口（不含光模块）",
        "防火墙 4个电口：不含光模块",
        "防火墙 4个电口（不含光模块，4电口）",
        "防火墙 4个电口（前面板带console）",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall"),
            "{text} 主设备仍是防火墙：{d}"
        );
    }
    let d = demand_of("不含光模块的路由器 4个电口");
    assert!(
        d["lines"].as_array().is_some_and(|ls| ls.iter().any(|l| l["class"] == "gateway")),
        "不含光模块的路由器 要判 gateway：{d}"
    );
    let d = demand_of("不含光模块的防火墙 4个电口，交换机2台");
    assert!(
        d["lines"].as_array().is_some_and(|ls| ls.first().is_some_and(|l| l["class"] == "firewall")),
        "不含光模块的防火墙占位句要判 firewall：{d}"
    );
    // 逗号拆段占位句也要按主导品类标类
    for (text, class) in [
        ("路由器 4个电口，交换机2台", "gateway"),
        ("防火墙 4个电口，交换机2台", "firewall"),
        ("路由器 4个电口，防火墙2台", "gateway"),
        ("网关 4个电口，路由器2台", "gateway"),
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        let first = &lines[0];
        assert!(
            first["class"] == class && first["qty"] == 1,
            "{text} 第一段占位要判 {class}：{d}"
        );
    }
    // 交换机 / AP 句不受影响
    for (text, class) in [("24口交换机", "switch"), ("交换机 4个电口", "switch")] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == class)
                && !lines.iter().any(|l| l["class"] == "gateway" || l["class"] == "firewall"),
            "{text} 仍是 switch：{d}"
        );
    }
    // 带端口规格的无线句不被当成无端口 AP：40G 光口提示保留
    let d = demand_of("无线 2台，4个40G光口");
    let notes = d["parse_notes"].as_array().cloned().unwrap_or_default();
    assert!(
        notes.iter().any(|x| x.as_str().is_some_and(|s| s.contains("40G"))),
        "40G 光口提示要保留：{d}"
    );
    assert!(
        !d["lines"].as_array().is_some_and(|ls| ls.iter().any(|l| l["class"] == "ap")),
        "带 40G 光口的无线句不许静默成 AP：{d}"
    );
    // `2台无线` / `一台无线` 仍走原 to_demand 口径：label 无线覆盖、保留场所提示
    for text in ["2台无线", "一台无线"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "ap" && l["label"] == "无线覆盖"),
            "{text} 保持原 label：{d}"
        );
        let notes = d["parse_notes"].as_array().cloned().unwrap_or_default();
        assert!(
            notes.iter().any(|x| x.as_str().is_some_and(|s| s.contains("没说是什么场所"))),
            "{text} 保留场所提示：{d}"
        );
    }
    // 无台数 AP 与配件同句：按单台 AP 成层（与 round 617 设备半截无台数补 1 台同口径），配件另采
    let d = demand_of("AP，24个理线架");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        lines.iter().any(|l| l["class"] == "ap" && l["qty"] == 1),
        "无台数 AP 按 1 台成层：{d}"
    );
    assert!(
        lines.iter().any(|l| l["class"] == "out_of_scope" && l["label"].as_str().is_some_and(|s| s.contains("理线架"))),
        "配件仍进另需采购：{d}"
    );
    // 没写设备台数时，纯配件拒答保持原文案
    let e = demand_of_err("交换机，24个理线架").expect_err("没台数也拒答");
    assert!(
        e.contains("要配主机请补一句") || e.contains("你写了 台交换机") || e.contains("1 台交换机"),
        "空台数分支要合理：{e}"
    );

    // ⑨ round 615（T28 r19 §6）：配料段不许整段消失——台数要进「另需采购」（D-390）。
    // 「另需采购」在 bin 里由 class=out_of_scope 的层抽出来，测试直接看层。
    let d = demand_of("48口LC光纤配线架2架；24口RJ45配线架10架；24口接入层交换机5台");
    let oos: Vec<(String, u64)> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["class"].as_str() == Some("out_of_scope"))
        .map(|l| {
            (
                l["label"].as_str().unwrap_or("").to_string(),
                l["qty"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    assert_eq!(oos.len(), 2, "两条配线架都要进另需采购：{oos:?}");
    assert!(
        oos.iter().any(|(n, q)| n.contains("配线架") && *q == 2),
        "第一条要带 2 架：{oos:?}"
    );
    assert!(
        oos.iter().any(|(n, q)| n.contains("配线架") && *q == 10),
        "第二条要带 10 架：{oos:?}"
    );

    // ⑩ 设备与配件写在同一个逗号段：不能把交换机报成「另需采购」（round 616）。
    //   切走配件后，前面那半截还得按设备走；`24口交换机，光纤配线架2架` 的介质也不许被带成光口。
    let d = demand_of("交换机1台，48口LC光纤配线架2架；24口接入层交换机5台");
    let oos: Vec<String> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["class"].as_str() == Some("out_of_scope"))
        .map(|l| l["label"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        oos.iter().any(|x| x.contains("配线架")),
        "配件要进另需采购：{oos:?}"
    );
    assert!(
        !oos.iter().any(|x| x.contains("交换机")),
        "交换机不许被当配件：{oos:?}"
    );
    let five = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["qty"].as_u64() == Some(5))
        .expect("5 台那层要在");
    assert_eq!(
        five["hard"][0]["slot"].as_str(),
        Some("copper_ports"),
        "5 台那层是电口：{five:?}"
    );

    let d = demand_of("交换机1台，24口交换机，光纤配线架2架");
    let hard: Vec<String> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|l| {
            l["hard"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|h| h["slot"].as_str().map(|s| s.to_string()))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(hard.iter().any(|s| s == "copper_ports"), "要电口 24：{hard:?}");
    assert!(!hard.iter().any(|s| s == "fiber_ports"), "不许变光口：{hard:?}");
    // 同句里 24 个电口照记，不被配件那条改动带跑
    let d = demand_of("24口LC光纤配线架，24个电口");
    assert_eq!(
        d["lines"][0]["hard"][0]["at_least"].as_u64().unwrap_or(0),
        24,
        "电口 24 不许丢：{d}"
    );

    // 防修反：真写了 48 口的交换机照记 48，别被配件判定带跑
    let d = demand_of("交换机1台，48口交换机");
    assert_eq!(
        d["lines"][0]["hard"][0]["at_least"].as_u64().unwrap_or(0),
        48,
        "48 口交换机要照记：{d}"
    );

    // 防修反：「N口配件 + 端口词」仍是端口需求，别被这一轮一起判成耗材
    for (text, want) in [
        ("交换机1台，24个光纤跳线接口", 24u64),
        ("交换机1台，8个光纤配线架端口", 8),
    ] {
        let d = demand_of(text);
        let got = d["lines"][0]["hard"][0]["at_least"].as_u64().unwrap_or(0);
        assert_eq!(got, want, "{text} 要的还是光纤口：{d}");
    }

    // ⑪ round 617（T28 R21-1 / R21-3）：台数只认紧挨量词前那串数字（型号码的 45 不许拼进台数）；
    //    设备那半截没写台数时配件台数不许丢，交换机台数按 1 台（不拿配件的 2 架顶替）。
    let oos_pairs = |text: &str| -> Vec<(String, u64)> {
        let d = demand_of(text);
        d["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["class"].as_str() == Some("out_of_scope"))
            .map(|l| {
                (
                    l["label"].as_str().unwrap_or("").to_string(),
                    l["qty"].as_u64().unwrap_or(0),
                )
            })
            .collect()
    };
    for (text, want_name, want_qty) in [
        ("交换机1台，24个电口，24口RJ45配线架10架", "RJ45配线架", 10u64),
        ("交换机1台，24个电口，48口LC光纤配线架2架", "LC光纤配线架", 2),
        ("交换机1台，24个电口，24芯LC端口配线架5架", "24芯LC端口配线架", 5),
    ] {
        let got = oos_pairs(text);
        assert_eq!(
            got,
            vec![(want_name.to_string(), want_qty)],
            "{text} 的配件台数/名字：{got:?}"
        );
    }
    let got = oos_pairs("24芯LC端口配线架5架；24口接入层交换机5台");
    assert!(
        got.iter().any(|(n, q)| n == "24芯LC端口配线架" && *q == 5),
        "独立配件段也要在：{got:?}"
    );

    // R21-3：设备没写台数时，配件台数还在，交换机按 1 台；48 口 POE 不被读成 2 台。
    for text in ["24口交换机，光纤配线架2架", "24口交换机和光纤配线架2架"] {
        let d = demand_of(text);
        let sw = d["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["class"].as_str() == Some("switch"))
            .unwrap_or_else(|| panic!("{text} 要出交换机层：{d}"));
        assert_eq!(sw["qty"].as_u64(), Some(1), "{text} 交换机按 1 台：{d}");
        assert_eq!(
            oos_pairs(text),
            vec![("光纤配线架".to_string(), 2)],
            "{text} 的配件 2 架不许丢"
        );
    }
    let d = demand_of("48口POE交换机，光纤配线架2架");
    let sw = &d["lines"][0];
    assert_eq!(sw["qty"].as_u64(), Some(1), "不许把配件的 2 架读成设备台数：{d}");
    let h = sw["hard"].as_array().unwrap();
    assert!(
        h.iter().any(|x| x["slot"] == "copper_ports" && x["at_least"] == 48),
        "48 口照记：{d}"
    );
    assert_eq!(oos_pairs("48口POE交换机，光纤配线架2架"), vec![("光纤配线架".to_string(), 2)]);

    // ⑫ round 618（T28 R22-1）：一段里写多个配件时要按出现顺序全都摘走，
    //    不能因为词表顺序漏掉先写的那个，更不能把设备电口翻成光口。
    let hard_slots = |text: &str| -> (Vec<(String, u64)>, Vec<(String, u64)>) {
        let d = demand_of(text);
        let sw = d["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["class"].as_str() == Some("switch"))
            .unwrap_or_else(|| panic!("{text} 要出交换机层：{d}"));
        let hs = sw["hard"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|h| {
                Some((
                    h["slot"].as_str()?.to_string(),
                    h["at_least"].as_u64().unwrap_or(0),
                ))
            })
            .collect::<Vec<_>>();
        (hs, oos_pairs(text))
    };
    for (text, want_port, want_oos) in [
        (
            "24口交换机，光纤配线架2架，光纤跳线20根",
            24u64,
            vec![("光纤配线架", 2u64), ("光纤跳线", 20)],
        ),
        (
            "24口交换机，光纤配线架2架，光纤配线箱3个",
            24,
            vec![("光纤配线架", 2), ("光纤配线箱", 3)],
        ),
        (
            "24口交换机，24口RJ45配线架10架，光纤配线架2架",
            24,
            vec![("RJ45配线架", 10), ("光纤配线架", 2)],
        ),
        (
            "8口交换机，光纤终端盒6个，光纤跳线20根",
            8,
            vec![("光纤终端盒", 6), ("光纤跳线", 20)],
        ),
        (
            "48口POE交换机，光纤跳线20根，光纤配线架2架",
            48,
            vec![("光纤跳线", 20), ("光纤配线架", 2)],
        ),
    ] {
        let (hs, oos) = hard_slots(text);
        assert!(
            !hs.iter().any(|(s, _)| s == "fiber_ports"),
            "{text} 的电口不许被翻成光口：{hs:?}"
        );
        assert!(
            hs.iter().any(|(s, n)| s == "copper_ports" && *n == want_port),
            "{text} 要 copper {want_port}：{hs:?}"
        );
        let want: Vec<(String, u64)> = want_oos.iter().map(|(n, q)| (n.to_string(), *q)).collect();
        assert_eq!(oos, want, "{text} 的配件按出现顺序全收：{oos:?}");
    }
    let d = demand_of("48口POE交换机，光纤跳线20根，光纤配线架2架");
    assert!(
        d["lines"][0]["hard"].as_array().unwrap().iter().any(|h| h["slot"] == "poe"),
        "48口POE 仍带 poe：{d}"
    );

    // ⑬ round 619（T28 r23 P3 两个边角）：
    //   ① 两个配件用「和 / 及 / 与」串起来——之前台数串位（配线架吃了 20 架）、跳线整条丢；
    //   ② 台数写在配件名前面（`2架光纤配线架`）——之前名字变成「架光纤配线架」、台数按 1。
    for (text, want_oos) in [
        (
            "24口交换机，光纤配线架2架，光纤跳线20根",
            vec![("光纤配线架", 2u64), ("光纤跳线", 20)],
        ),
        (
            "24口交换机和光纤配线架2架和光纤跳线20根",
            vec![("光纤配线架", 2), ("光纤跳线", 20)],
        ),
        (
            "24口交换机及光纤配线架2架及光纤跳线20根",
            vec![("光纤配线架", 2), ("光纤跳线", 20)],
        ),
        (
            "24口交换机与光纤配线架2架与光纤跳线20根",
            vec![("光纤配线架", 2), ("光纤跳线", 20)],
        ),
        (
            "24口交换机，2架光纤配线架，20根光纤跳线",
            vec![("光纤配线架", 2), ("光纤跳线", 20)],
        ),
        (
            "24口交换机，2架光纤配线架",
            vec![("光纤配线架", 2)],
        ),
    ] {
        let (hs, oos) = hard_slots(text);
        assert!(
            !hs.iter().any(|(s, _)| s == "fiber_ports"),
            "{text} 的电口不许被翻成光口：{hs:?}"
        );
        assert!(
            hs.iter().any(|(s, n)| s == "copper_ports" && *n == 24),
            "{text} 要 copper 24：{hs:?}"
        );
        let want: Vec<(String, u64)> = want_oos.iter().map(|(n, q)| (n.to_string(), *q)).collect();
        assert_eq!(oos, want, "{text} 的配件名与台数要对：{oos:?}");
    }

    // ⑭ round 620（T28 r24 P3 两条父提交已有边角 + 理线架）：
    //   ① 前置台数量词为「个」：`2个光纤终端盒` / `3个光纤配线箱` 之前读成 ×1；
    //   ② 量词和名字之间、数字和量词之间有空格：`2架 光纤配线架` / `2 架光纤配线架` 之前读成「架光纤配线架 × 1」；
    //   ③ `理线架` 之前不在配件词表，`24口理线架2个` 整段被吞、不进另需采购。
    for (text, want_oos) in [
        (
            "24口交换机，2个光纤终端盒，3个光纤配线箱",
            vec![("光纤终端盒", 2u64), ("光纤配线箱", 3)],
        ),
        ("24口交换机，2架 光纤配线架", vec![("光纤配线架", 2)]),
        ("24口交换机，2 架光纤配线架", vec![("光纤配线架", 2)]),
        ("24口交换机，2 架 光纤配线架", vec![("光纤配线架", 2)]),
        ("24口交换机，24口理线架2个", vec![("理线架", 2)]),
        ("24口交换机，2个理线架", vec![("理线架", 2)]),
    ] {
        let (hs, oos) = hard_slots(text);
        assert!(
            !hs.iter().any(|(s, _)| s.starts_with("fiber")),
            "{text} 的配件不许落成光口：{hs:?}"
        );
        assert!(
            hs.iter().any(|(s, n)| s == "copper_ports" && *n == 24),
            "{text} 要 copper 24：{hs:?}"
        );
        let want: Vec<(String, u64)> = want_oos.iter().map(|(n, q)| (n.to_string(), *q)).collect();
        assert_eq!(oos, want, "{text} 的配件名与台数要对：{oos:?}");
    }

    // ⑮ round 621（T28 r25 P3）：带设备前缀的接口句丢光口——
    //   `24口交换机，2个光纤口 / 2个光纤接口 / 2个光纤跳线接口 / 2个光纤配线架端口`
    //   之前只出 copper 24，`光纤…` 没被 digest 侧 bare_fiber_count 认成光口；
    //   纯配件句（`2个光纤跳线` / `2个光纤配线架`）仍不得当光口。
    for text in [
        "24口交换机，2个光纤口",
        "24口交换机，2个光纤接口",
        "24口交换机，2个光纤跳线接口",
        "24口交换机，2个光纤配线架端口",
    ] {
        let (hs, oos) = hard_slots(text);
        assert!(
            hs.iter().any(|(s, n)| s == "copper_ports" && *n == 24),
            "{text} 要 copper 24：{hs:?}"
        );
        assert!(
            hs.iter().any(|(s, n)| s == "fiber_ports" && *n == 2),
            "{text} 要 fiber 2：{hs:?}"
        );
        assert!(oos.is_empty(), "{text} 的接口不是配件：{oos:?}");
    }
    for (text, want_oos) in [
        ("24口交换机，2个光纤跳线", vec![("光纤跳线", 2u64)]),
        ("24口交换机，2个光纤配线架", vec![("光纤配线架", 2)]),
    ] {
        let (hs, oos) = hard_slots(text);
        assert!(
            !hs.iter().any(|(s, _)| s.starts_with("fiber")),
            "{text} 的配件不许落成光口：{hs:?}"
        );
        let want: Vec<(String, u64)> = want_oos.iter().map(|(n, q)| (n.to_string(), *q)).collect();
        assert_eq!(oos, want, "{text} 的配件名与台数要对：{oos:?}");
    }

    // ⑯ round 622（T28 r26 观察项）：`光纤宽带 / 光纤到户 / 光纤接入 / 光纤信号 / 裸光纤 / 裸光纤`
    //   是业务描述、不是端口需求，不再因为「非配件词」就一律落成光口；`光纤口 / 光纤接口` 仍算端口。
    for text in [
        "24口交换机，2个光纤宽带",
        "24口交换机，2个光纤到户",
        "24口交换机，2个光纤接入",
        "24口交换机，2个光纤入户",
        "24口交换机，2个光纤信号",
    ] {
        let (hs, _) = hard_slots(text);
        assert!(
            hs.iter().any(|(s, n)| s == "copper_ports" && *n == 24),
            "{text} 仍要 copper 24：{hs:?}"
        );
        assert!(
            !hs.iter().any(|(s, _)| s.starts_with("fiber")),
            "{text} 不是光口需求，不许落 fiber：{hs:?}"
        );
    }

    // ⑰ round 622 返工（T28 r27 R27-1）：`光纤模块` 是插在光口上的，按既有口径仍算光口需求；
    //   收紧业务描述词时不许误伤它，`2.5G多模光纤模块` 不许记成 copper + fiber 两套账。
    for (text, want_fiber) in [
        ("交换机1台，8个光纤模块", 8u64),
        ("24口交换机，2个光纤模块", 2),
        ("24口交换机，2个光纤模块接口", 2),
        ("24口交换机，2个GE光纤模块", 2),
    ] {
        let (hs, _) = hard_slots(text);
        assert!(
            hs.iter().any(|(s, n)| s == "fiber_ports" && *n == want_fiber),
            "{text} 要 fiber {want_fiber}：{hs:?}"
        );
    }
    {
        let (hs, _) = hard_slots("交换机2台，8个2.5G多模光纤模块");
        assert!(
            hs.iter().any(|(s, n)| s == "fiber_ports" && *n == 8),
            "2.5G多模光纤模块要 fiber 8：{hs:?}"
        );
        assert!(
            !hs.iter().any(|(s, _)| s == "copper_ports"),
            "2.5G多模光纤模块不许再记一份电口：{hs:?}"
        );
    }

    // ⑱ round 623（T28 遗留 P3 两条）：
    //   ① `光纤插座口` 是墙面信息插座，不是机器的光口——不落 fiber、按配件进另需采购；
    //   ② 纯配件句拒答点名配件，不再回通用句「没能从这段话里定出要配什么」。
    for text in ["24口交换机，2个光纤插座口", "24口交换机，2个光纤插座"] {
        let (hs, oos) = hard_slots(text);
        assert!(
            hs.iter().any(|(s, n)| s == "copper_ports" && *n == 24),
            "{text} 要 copper 24：{hs:?}"
        );
        assert!(
            !hs.iter().any(|(s, _)| s.starts_with("fiber")),
            "{text} 的插座不是光口：{hs:?}"
        );
        let want = vec![("光纤插座".to_string(), 2u64)];
        assert_eq!(oos, want, "{text} 的插座要进另需采购：{oos:?}");
        // round 628（T28 r34 观察项）：oos 旁的耗材提示引用也要还原完整原话
        let (_, notes) = bom_layers(text).expect("清单路径");
        let expect_quote = if text.ends_with("插座口") { "「2个光纤插座口」" } else { "「2个光纤插座」" };
        assert!(
            notes.iter().any(|n| n.contains(expect_quote)),
            "{text} 的耗材提示要引用完整原话：{notes:?}"
        );
    }
    for (text, word) in [
        ("8个光纤插座口", "插座"),
        ("24口理线架", "理线架"),
        ("2架光纤配线架，20根光纤跳线", "配线架"),
    ] {
        let e = demand_of_err(text).expect_err(&format!("{text} 不该配出方案"));
        assert!(e.contains(word), "{text} 的拒答要点名「{word}」：{e}");
        assert!(e.contains("配件"), "{text} 要说清是配件：{e}");
        assert!(
            !e.contains("没能从这段话里定出要配什么"),
            "{text} 不许再回通用拒答句：{e}"
        );
        // round 627（T28 r29 观察项）：引用片段要还原客户原话，`8个光纤插座口` 不许少尾字「口」
        if text == "8个光纤插座口" {
            assert!(e.contains("「8个光纤插座口」"), "{text} 的引用片段要完整：{e}");
        }
    }

    // ⑲ round 640 返工 7（T28 r56 BLOCK 三项）：
    //   ① 后置「不支持/不提供/不能/无法/不可」带能力后缀（PoE/万兆/光口/NAT/不可少）只否定属性；
    //   ② `不需要单独的/独立的/机房内的…防火墙` 是存在否定；禁止类触发词（严禁/排除/放弃）不按属性放过；
    //   ③ `不需要支持PoE的/做NAT的/挂墙安装的/配置的防火墙` 以「的」结尾的属性描述优先于动作词。
    for text in [
        "防火墙不支持PoE 4个电口",
        "防火墙不支持万兆 4个电口",
        "防火墙不支持三层 4个电口",
        "防火墙不提供PoE 4个电口",
        "防火墙不提供光口 4个电口",
        "防火墙不提供电口 4个电口",
        "防火墙不能做NAT 4个电口",
        "防火墙不能支持IPv6 4个电口",
        "防火墙无法做NAT 4个电口",
        "防火墙不可少 4个电口",
        "不需要支持PoE的防火墙 4个电口",
        "不需要支持双机的防火墙 4个电口",
        "不需要做NAT的防火墙 4个电口",
        "不需要挂墙安装的防火墙 4个电口",
        "不需要上架安装的防火墙 4个电口",
        "不需要选配光模块的防火墙 4个电口",
        "不需要配置的防火墙 4个电口",
        "不需要额外配置的防火墙 4个电口",
        "不需要PoE的防火墙 4个电口",
        "不含光模块的防火墙 4个电口",
        "不配光模块的防火墙 4个电口",
        "不需要任何带PoE的防火墙 4个电口",
        "不需要PoE防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }
    for text in [
        "不要单独配防火墙 4个电口",
        "不需要单独的防火墙 4个电口",
        "不需要独立的防火墙 4个电口",
        "不需要专门的防火墙 4个电口",
        "不需要在机柜里的防火墙 4个电口",
        "不需要机房内的防火墙 4个电口",
        "不需要机柜内的防火墙 4个电口",
        "严禁PoE的防火墙 4个电口",
        "严禁PoE防火墙 4个电口",
        "严禁万兆防火墙 4个电口",
        "禁止万兆防火墙 4个电口",
        "不许PoE防火墙 4个电口",
        "排除PoE防火墙 4个电口",
        "放弃PoE防火墙 4个电口",
        "严禁带PoE的防火墙 4个电口",
        "严禁光模块的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "firewall" || l["class"] == "gateway"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }

    // ⑳ round 640 返工 8（T28 r57 BLOCK 三项）：
    //   ① 属性短语（支持PoE的/挂墙安装的/配置的）与存在性动作（采购PoE的/安装PoE的）分开；
    //   ② 能力后缀补数字开头接口与双电源/双主控；
    //   ③ PROHIBIT 补采购/部署/使用/安装等存在性触发词。
    for text in [
        "不需要支持PoE的防火墙 4个电口",
        "不需要支持双机的防火墙 4个电口",
        "不需要做NAT的防火墙 4个电口",
        "不需要挂墙安装的防火墙 4个电口",
        "不需要上架安装的防火墙 4个电口",
        "不需要选配光模块的防火墙 4个电口",
        "不需要配置的防火墙 4个电口",
        "不需要额外配置的防火墙 4个电口",
        "不需要安装的防火墙 4个电口",
        "不需要支持的防火墙 4个电口",
        "不需要做网关的防火墙 4个电口",
        "不需要4个电口的防火墙",
        "不要万兆防火墙 4个电口",
        "不需要PoE的防火墙 4个电口",
        "不含光模块的防火墙 4个电口",
        "不配光模块的防火墙 4个电口",
        "防火墙不支持4个光口 4个电口",
        "防火墙不提供4个光口 4个电口",
        "防火墙不支持2个万兆口 4个电口",
        "防火墙不支持4个千兆光口 4个电口",
        "防火墙不提供4个PoE口 4个电口",
        "防火墙不支持双电源 4个电口",
        "防火墙不支持双主控 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }
    for text in [
        "不需要采购PoE的防火墙 4个电口",
        "不需要采购万兆的防火墙 4个电口",
        "不需要购买PoE的防火墙 4个电口",
        "不需要安装PoE的防火墙 4个电口",
        "不需要安装万兆的防火墙 4个电口",
        "不需要部署PoE的防火墙 4个电口",
        "不需要部署万兆的防火墙 4个电口",
        "不需要使用PoE的防火墙 4个电口",
        "不需要使用万兆的防火墙 4个电口",
        "不需要配PoE的防火墙 4个电口",
        "不需要接PoE的防火墙 4个电口",
        "不需要挂PoE的防火墙 4个电口",
        "不可以配PoE的防火墙 4个电口",
        "不可以配万兆的防火墙 4个电口",
        "不采购PoE的防火墙 4个电口",
        "不采购万兆防火墙 4个电口",
        "不采购PoE防火墙 4个电口",
        "不采购带PoE的防火墙 4个电口",
        "不采购光口防火墙 4个电口",
        "不部署PoE的防火墙 4个电口",
        "不部署万兆防火墙 4个电口",
        "不部署PoE防火墙 4个电口",
        "不选用PoE的防火墙 4个电口",
        "不使用PoE的防火墙 4个电口",
        "不采用PoE的防火墙 4个电口",
        "不买PoE的防火墙 4个电口",
        "不选PoE的防火墙 4个电口",
        "不装PoE的防火墙 4个电口",
        "不安装PoE的防火墙 4个电口",
        "不新增PoE的防火墙 4个电口",
        "不再采购PoE的防火墙 4个电口",
        "不再使用PoE的防火墙 4个电口",
        "不安装万兆防火墙 4个电口",
        "不需要在机房里的防火墙 4个电口",
        "不需要提供防火墙 4个电口",
        "不需要使用防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "firewall" || l["class"] == "gateway"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }

    // ㉑ round 640 返工 9（T28 r58 BLOCK 两项）：
    //   ① 动作型禁止遇光模块/模块属性尾按属性否定（`不采购光模块的防火墙` 仍是防火墙）；
    //      并合并 `不选`+`配` 为 `不选配`，防止短前缀抢先命中；
    //   ② 数字能力后缀补 电口 / 10G（无空格 `不支持4个电口` 是能力句；带空格 `不支持 4个电口` 仍是整机否定）。
    for text in [
        "不选配光模块的防火墙 4个电口",
        "不选配PoE的防火墙 4个电口",
        "不装光模块的防火墙 4个电口",
        "不安装光模块的防火墙 4个电口",
        "不使用光模块的防火墙 4个电口",
        "不采用光模块的防火墙 4个电口",
        "不选用光模块的防火墙 4个电口",
        "不选光模块的防火墙 4个电口",
        "不采购光模块的防火墙 4个电口",
        "不部署光模块的防火墙 4个电口",
        "不新增光模块的防火墙 4个电口",
        "不再采购光模块的防火墙 4个电口",
        "防火墙不支持4个电口 4个电口",
        "防火墙不支持4个电口",
        "防火墙不支持8个电口",
        "防火墙不提供4个电口",
        "防火墙不提供8个电口",
        "防火墙不支持4个10G口 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }
    for text in [
        "防火墙不支持 4个电口",
        "防火墙不提供 4个电口",
        "不采购PoE的防火墙 4个电口",
        "不采购光口防火墙 4个电口",
        "不部署PoE防火墙 4个电口",
        "严禁光模块的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "firewall" || l["class"] == "gateway"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }

    // ㉒ round 640 返工 10（T28 r59 BLOCK 两项 + 残余能力缺口）：
    //   ① `不选配` 按宾语区分：直跟设备/带修饰设备是存在否定，`不选配光模块/PoE的防火墙` 是属性否定；
    //   ② `module_attr` 只认严格「光模块的」组件属性尾，`模块化/双模块/业务模块/模块的` 不算；
    //   ③ 数字接口能力走 `口` 统一识别（2.5G/5G/100M/网口/RJ45）。
    for text in [
        "不选配光模块的防火墙 4个电口",
        "不选配PoE的防火墙 4个电口",
        "不采购光模块的防火墙 4个电口",
        "防火墙不支持4个2.5G口 4个电口",
        "防火墙不支持4个5G口 4个电口",
        "防火墙不支持4个100M口 4个电口",
        "防火墙不支持4个网口 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }
    for text in [
        "不选配防火墙 4个电口",
        "不选配路由器 4个电口",
        "不选配网关 4个电口",
        "不选配带PoE的防火墙 4个电口",
        "不选配PoE防火墙 4个电口",
        "不选配防火墙、路由器 4个电口",
        "本项目不选配防火墙 4个电口",
        "交换机 4个电口，不选配防火墙",
        "不选配防火墙，交换机 4个电口",
        "不采购模块化防火墙 4个电口",
        "不部署模块化防火墙 4个电口",
        "不选模块化防火墙 4个电口",
        "不使用模块化防火墙 4个电口",
        "不安装模块化防火墙 4个电口",
        "不采购光模块化防火墙 4个电口",
        "不采购双模块的防火墙 4个电口",
        "不采购业务模块的防火墙 4个电口",
        "不采购模块的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "firewall" || l["class"] == "gateway"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }

    // ㉓ round 640 返工 11（T28 r60 BLOCK 两项）：
    //   ① `不选配` 的组件属性规范化：去空白、大小写无关、支持 和/、/与 并列；
    //   ② `不再` 后动作词统一跳过再判「光模块的」组件属性，同义动作不再分叉。
    for text in [
        "不选配光模块和PoE的防火墙 4个电口",
        "不选配光模块、PoE的防火墙 4个电口",
        "不选配PoE和光模块的防火墙 4个电口",
        "不选配光模块与PoE的防火墙 4个电口",
        "不选配PoE 的防火墙 4个电口",
        "不选配光模块 的防火墙 4个电口",
        "不选配POE的防火墙 4个电口",
        "不选配poE的防火墙 4个电口",
        "不选配pOE的防火墙 4个电口",
        "不再购买光模块的防火墙 4个电口",
        "不再选购光模块的防火墙 4个电口",
        "不再采用光模块的防火墙 4个电口",
        "不再选光模块的防火墙 4个电口",
        "不再采购光模块的防火墙 4个电口",
        "不再使用光模块的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }
    for text in [
        "不选配防火墙 4个电口",
        "不选配带PoE的防火墙 4个电口",
        "不选配PoE防火墙 4个电口",
        "不再采购PoE的防火墙 4个电口",
        "不再使用PoE的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "firewall" || l["class"] == "gateway"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }

    // ㉔ round 640 返工 12（T28 r61 BLOCK）：并列连接词补 `或` 与 `以及`。
    for text in [
        "不选配光模块或PoE的防火墙 4个电口",
        "不选配PoE或光模块的防火墙 4个电口",
        "不选配光模块以及PoE的防火墙 4个电口",
        "不选配光模块及PoE的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }

    // ㉕ round 640 返工 13（T28 r62 BLOCK）：并列连接词补 `或者`/`或是`/`抑或`。
    for text in [
        "不选配光模块或者PoE的防火墙 4个电口",
        "不选配PoE或者光模块的防火墙 4个电口",
        "不选配 光模块 或者 PoE 的防火墙 4个电口",
        "不选配POE或者光模块的防火墙 4个电口",
        "不选配光模块抑或PoE的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }

    // ㉖ round 641：`不再` 分支补齐属性修饰口径（T28 r63 观察项）。
    //   ① `不再选配PoE的` 与 `不选配PoE的` 同口径——否定组件属性，不否定设备；
    //   ② `不再配置的` / `不再安装的` 是属性修饰，不是否定设备存在；
    //   ③ `不再配置PoE的` / `不再安装PoE的` / `不再选择的` 维持原有存在否定。
    for text in [
        "不再选配PoE的防火墙 4个电口",
        "不再选配poe的防火墙 4个电口",
        "不再选配光模块的防火墙 4个电口",
        "不再选配光模块和PoE的防火墙 4个电口",
        "不再配置的防火墙 4个电口",
        "不再安装的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }
    for text in [
        "不再配置PoE的防火墙 4个电口",
        "不再安装PoE的防火墙 4个电口",
        "不再选择的防火墙 4个电口",
        "不再选配带PoE的防火墙 4个电口",
        "不再选配PoE防火墙 4个电口",
        "不再采购PoE的防火墙 4个电口",
        "不再使用PoE的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "firewall" || l["class"] == "gateway"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }

    // ㉗ round 642：组件属性并列连接词补口语/方言写法 `亦或` 与 `跟`（T28 r63 观察项）。
    for text in [
        "不选配光模块亦或PoE的防火墙 4个电口",
        "不选配PoE亦或光模块的防火墙 4个电口",
        "不选配光模块跟PoE的防火墙 4个电口",
        "不选配PoE跟光模块的防火墙 4个电口",
        "不选配 光模块 跟 PoE 的防火墙 4个电口",
        "不再选配光模块亦或PoE的防火墙 4个电口",
        "不再选配光模块跟PoE的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "firewall")
                && !lines.iter().any(|l| l["class"] == "switch"),
            "{text} 应仍是防火墙：{d}"
        );
    }
    for text in [
        "不选配光模块跟电源的防火墙 4个电口",
        "不选配PoE跟光口的防火墙 4个电口",
        "不选配带PoE跟光模块的防火墙 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "switch")
                && !lines.iter().any(|l| l["class"] == "firewall" || l["class"] == "gateway"),
            "{text} 否定句不许判成防火墙/网关：{d}"
        );
    }
    // ㉘ round 643：无端口路径也统一走 device_clause_class，否定/禁止句不再误落成防火墙/路由器层；
    // 拒答文案也不许把「不需要防火墙 2台」说成「你写了 2 台防火墙」。
    for text in ["防火墙 2台", "路由器 2台", "网关 2台", "需要防火墙 2台"] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        let expected = if text.contains("防火墙") { "firewall" } else { "gateway" };
        assert!(
            lines.iter().any(|l| l["class"] == expected && l["qty"] == 2),
            "{text} 应保留 {expected} 层：{d}"
        );
    }
    for (text, dev) in [
        ("不需要防火墙 2台", "防火墙"),
        ("严禁防火墙 2台", "防火墙"),
        ("不再采购防火墙 2台", "防火墙"),
        ("不含防火墙 2台", "防火墙"),
        ("不需要路由器 2台", "路由器"),
    ] {
        let e = demand_of_err(text).expect_err(&format!("{text} 不该配出设备层"));
        assert!(e.contains(&format!("没有要采购{dev}")), "{text} 拒答要说清否定了{dev}：{e}");
        assert!(!e.contains("你写了"), "{text} 拒答不许改写成「你写了」：{e}");
    }
    // 带端口路径的既有口径保持
    let d = demand_of("不需要防火墙 4个电口");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        lines.iter().any(|l| l["class"] == "switch")
            && !lines.iter().any(|l| l["class"] == "firewall"),
        "带端口逆否句仍按既有 switch 口径：{d}"
    );
    // ㉙ round 643 返工（T28 r66 B1/B2）：「无线」的「无」不是否定词，无线路由器 / 无线网关仍按网关层；
    // 否定防火墙 / 路由器在并列或带端口混合句里不许再落成 firewall 层，也不许把口挂到它头上。
    for text in [
        "无线路由器 2台",
        "无线网关 2台",
        "需要无线路由器 2台",
        "室外无线路由器 2台",
        "家用无线路由器 2台",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        assert!(
            lines.iter().any(|l| l["class"] == "gateway" && l["qty"] == 2)
                && !lines.iter().any(|l| l["class"] == "firewall"),
            "{text} 应保留 gateway ×2：{d}"
        );
    }
    let e = demand_of_err("不需要无线路由器 2台").expect_err("否定无线路由器不该出层");
    assert!(e.contains("没有要采购路由器"), "不需要无线路由器 2台 拒答要对：{e}");
    let d = demand_of("不需要防火墙 2台和路由器 2台");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        !lines.iter().any(|l| l["class"] == "firewall")
            && lines.iter().any(|l| l["class"] == "gateway" && l["qty"] == 2),
        "否定防火墙并列句不许出 firewall 层、路由器仍保留：{d}"
    );
    // round 644（T28 r67 观察项）：带端口混合句同时锁「不落防火墙 + 交换机 1 台 + 4 电口挂交换机」；
    // 否定段台数不许串到后段设备；网关否定句要给专门文案。
    for text in [
        "不需要防火墙 2台，交换机 4个电口",
        "不需要防火墙 2台，需要交换机 4个电口",
        "不需要防火墙 2台；需要交换机 4个电口",
    ] {
        let d = demand_of(text);
        let lines = d["lines"].as_array().expect("lines");
        let ok = lines.iter().any(|l| {
            l["class"] == "switch"
                && l["qty"] == 1
                && l["hard"].as_array().is_some_and(|h| {
                    h.iter()
                        .any(|x| x["slot"] == "copper_ports" && x["at_least"] == 4)
                })
        });
        assert!(
            !lines.iter().any(|l| l["class"] == "firewall") && ok,
            "否定防火墙混合句应得 switch×1 + ≥4 电口、无 firewall：{d}"
        );
        let notes = d["parse_notes"].as_array().expect("parse_notes");
        assert!(
            notes
                .iter()
                .any(|n| n.as_str().is_some_and(|s| s.contains("已跳过"))),
            "否定防火墙混合句要出声已跳过：{d}"
        );
    }
    let d = demand_of("不需要防火墙 2台，需要网关");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        !lines.iter().any(|l| l["class"] == "firewall")
            && lines.iter().any(|l| l["class"] == "gateway" && l["qty"] == 1),
        "否定防火墙后段的网关按 1 台占位，不能串成 2 台：{d}"
    );
    let d = demand_of("不需要防火墙 2台，需要网关 2台");
    let lines = d["lines"].as_array().expect("lines");
    assert!(
        !lines.iter().any(|l| l["class"] == "firewall")
            && lines.iter().any(|l| l["class"] == "gateway" && l["qty"] == 2),
        "否定防火墙后段的网关自己写了 2 台要保留：{d}"
    );
    for text in ["不需要网关 2台", "严禁网关 2台", "不需要无线网关 2台"] {
        let e = demand_of_err(text).expect_err("否定网关不该出层");
        assert!(e.contains("没有要采购网关"), "{text} 拒答应点名网关：{e}");
    }
    // round 645（T28 r68 观察项）：正整数无台数的网关拒答要台数，核对清单不许说「认出了台数」；
    // 摘句后只剩缺端口的交换机，拒答里不许出现占位用的「1 台」。
    let e = demand_of_err("需要网关").expect_err("没写台数要拒答");
    assert!(e.contains("没写要几台"), "需要网关 拒答应要台数：{e}");
    let why = explain_after_refusal(&digest("需要网关"), &e);
    assert!(
        why.contains("没写台数") && !why.contains("设备类型和台数"),
        "需要网关 的核对清单不许说认出了台数：{why}"
    );
    let e = demand_of_err("不需要防火墙 2台，需要交换机").expect_err("缺端口要拒答");
    assert!(
        e.contains("你写了交换机，但没写要几个口") && !e.contains("1 台"),
        "摘句后的交换机拒答不许把占位 1 台写成客户写的：{e}"
    );
    assert!(
        e.contains("已跳过"),
        "拒答走 Err 路径也要说明否定小句已跳过：{e}"
    );
    // round 648（T28 r72 观察项）：成功路径按 1 台占位的网关句，核对清单首行要认设备类型。
    let n = digest("不需要防火墙 2 台，需要网关");
    let d = to_demand(&n, "不需要防火墙 2 台，需要网关").expect("要能成需求");
    let why = explain_for_demand(&n, &d);
    assert!(
        why.contains("没写台数，已按 1 台占位") && !why.contains("没有认出任何可配单的信息"),
        "占位网关的成功清单不许说没认出：{why}"
    );
    // round 647 返工（T28 r71 BLOCK）：带空格台数的否定小句尾注不许污染 r70 摘要判定。
    for text in ["不需要防火墙 2 台，需要交换机", "不需要防火墙 3 台，需要交换机"] {
        let e = demand_of_err(text).expect_err("缺端口要拒答");
        assert!(e.contains("已跳过"), "{text} 拒答应带已跳过说明：{e}");
        let why = explain_after_refusal(&digest(text), &e);
        assert!(
            why.contains("没写端口") && !why.contains("设备类型和台数"),
            "{text} 尾注带「台」不许把摘要退回认出台数：{why}"
        );
    }
    // round 646（T28 r69 观察项）：只写设备名、没写端口也没写台数的句子，核对清单首行
    // 不许说「认出了设备类型和台数」。
    for text in ["需要交换机", "需要防火墙", "需要路由器"] {
        let e = demand_of_err(text).expect_err("没写端口要拒答");
        assert!(e.contains("没写要几个口"), "{text} 拒答应要端口：{e}");
        let why = explain_after_refusal(&digest(text), &e);
        assert!(
            why.contains("没写端口") && !why.contains("设备类型和台数"),
            "{text} 的核对清单不许说认出了台数：{why}"
        );
    }
}









#[test]
fn plus_port_spec_takes_the_first_number() {
    let d = demand_of("8+2口PoE交换机");
    let hard = d["lines"][0]["hard"].as_array().expect("hard");
    let copper = hard
        .iter()
        .find(|h| h["slot"] == "copper_ports")
        .and_then(|h| h["at_least"].as_f64());
    assert_eq!(copper, Some(8.0), "8+2口 要按 8 口算：{d}");
}

#[test]
fn max_poe_power_becomes_budget_hard_constraint() {
    let d = demand_of("24口PoE交换机 最大PoE功率300W");
    let hard = d["lines"][0]["hard"].as_array().expect("hard");
    let budget = hard
        .iter()
        .find(|h| h["slot"] == "poe_budget_w")
        .and_then(|h| h["at_least"].as_f64());
    assert_eq!(budget, Some(300.0), "最大 PoE 功率 300W 要落硬约束：{d}");
}

#[test]
fn managed_keywords_mark_the_line_and_non_managed_is_not_overridden() {
    let d = demand_of("24口交换机 支持VLAN ACL");
    assert_eq!(d["lines"][0]["managed_only"], true, "{d}");
    let d = demand_of("24口交换机 非网管");
    assert_eq!(d["lines"][0]["managed_only"], false, "{d}");
}

#[test]
fn module_sentence_does_not_create_gige_copper_constraint() {
    let d = demand_of("24口交换机 1台 配置2个千兆多模光模块");
    let hard = d["lines"][0]["hard"].as_array().expect("hard");
    assert!(
        !hard.iter().any(|h| h["slot"] == "copper_gige_ports"),
        "光模块语境不许生成千兆电口硬约束：{d}"
    );
    assert!(
        hard.iter().any(|h| h["slot"] == "fiber_ports" && h["at_least"] == 2.0),
        "2 个千兆多模光模块按千兆光口计：{d}"
    );
}

#[test]
fn single_line_core_frame_switch_keeps_frame_and_core() {
    let d = demand_of("24 口核心框式交换机");
    let l = &d["lines"][0];
    assert_eq!(l["class"], "chassis", "写了框式就要走机框装配：{d}");
    assert_eq!(l["label"], "核心层（框式）", "层名要带核心层，不能退成有线接入：{d}");
    let hard = l["hard"].as_array().expect("hard");
    assert!(
        hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"] == 24.0),
        "24 口要落硬约束：{d}"
    );
}

#[test]
fn single_line_core_and_aggregation_keep_layer_name_without_qty() {
    let core = demand_of("24口核心交换机");
    assert_eq!(core["lines"][0]["class"], "switch", "{core}");
    assert_eq!(core["lines"][0]["label"], "核心层", "{core}");

    let agg = demand_of("24口汇聚交换机");
    assert_eq!(agg["lines"][0]["label"], "汇聚层", "{agg}");

    // 反例：显式接入或「核心机房接入」仍按接入处理；「非框式」不许被判成机框。
    let access = demand_of("24口接入交换机");
    assert_eq!(access["lines"][0]["class"], "switch", "{access}");
    assert_eq!(access["lines"][0]["label"], "有线接入", "{access}");
    let core_room_access = demand_of("核心机房接入交换机 24口");
    assert_eq!(core_room_access["lines"][0]["label"], "有线接入", "{core_room_access}");
    let non_frame = demand_of("非框式核心交换机 24口");
    assert_eq!(non_frame["lines"][0]["class"], "switch", "{non_frame}");
    assert_eq!(non_frame["lines"][0]["label"], "核心层", "{non_frame}");
}
#[test]
fn single_line_frame_switch_48_ports_is_one_chassis_with_48_ports() {
    // 用户截图复现：48口框式交换机应是一台机箱装 2 块 24 口板，不能按 48/24 推成 2 台。
    let d = demand_of("48口框式交换机");
    let l = &d["lines"][0];
    assert_eq!(l["class"], "chassis", "要按框式整机：{d}");
    assert_eq!(l["qty"], 1, "口数是单台机箱的容量要求，不能反推出 2 台：{d}");
    let hard = l["hard"].as_array().expect("hard");
    assert!(
        hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"] == 48.0),
        "一台机箱要硬约束 48 口：{d}"
    );
    assert!(
        l["expect"].as_array().is_some_and(|a| a.iter().any(|e| e["slot"] == "copper_ports" && e["demand"] == 48.0)),
        "期望同样是 48 口：{d}"
    );

    // 写明 2 台时仍按 2 台，每台 48 口
    let two = demand_of("48口框式交换机 2台");
    let l2 = &two["lines"][0];
    assert_eq!(l2["class"], "chassis", "{two}");
    assert_eq!(l2["qty"], 2, "{two}");
    let hard2 = l2["hard"].as_array().expect("hard");
    assert!(
        hard2.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"] == 48.0),
        "写明两台时每台仍要 48 口：{two}"
    );
}

#[test]
fn single_line_negated_frame_and_negated_access_are_handled() {
    // B1（R-30 独立复核）：否定框式的常见写法都不能被判成机框。
    for text in [
        "24口核心交换机 不需要机框",
        "24口核心交换机 不需要主机箱",
        "24口核心交换机 取消机框",
        "24口核心交换机 不要用机框",
        "24口交换机 不需要框式",
        "24口核心交换机 不想要机框",
        "24口核心交换机 不要求框式",
        "24口核心交换机 拒绝机框",
        "24口核心交换机 不能配框式",
    ] {
        let d = demand_of(text);
        assert_ne!(d["lines"][0]["class"], "chassis", "否定句仍判成机框：{text} {d}");
    }
    // B2：「非接入核心」不能被接入子串抢先降成有线接入。
    for text in ["24口非接入核心交换机", "24口核心交换机 不是接入"] {
        let d = demand_of(text);
        assert_eq!(d["lines"][0]["label"], "核心层", "核心层名丢失：{text} {d}");
    }
    let d = demand_of("24口核心框式交换机（非接入）");
    assert_eq!(d["lines"][0]["class"], "chassis", "{d}");
    assert_eq!(d["lines"][0]["label"], "核心层（框式）", "{d}");
}

#[test]
fn layer2_only_requires_explicit_layer2_device_spec() {
    // B6 误伤：否定说法与能力描述都不算「只要二层」。
    for text in [
        "24口非二层核心交换机",
        "24口不是二层核心交换机",
        "24口不需要二层核心交换机",
        "24口核心交换机 1台 支持二层交换",
        "24口核心交换机 1台 支持二层网络",
        "24口核心交换机 1台 二层转发",
        "支持二层交换的24口核心交换机",
        "24口用于二层网络的核心交换机",
        "用于二层网络的核心交换机 24口",
        "24口核心交换机 1台 用于二层网络的交换机",
        "24口核心交换机 不要求支持二层交换机",
        "24口核心交换机 没有二层交换机",
        "24口核心交换机 禁止使用二层交换机",
        "24口核心交换机 不打算用二层交换机",
        "24口核心交换机 不能使用二层交换机",
        "24口核心交换机 不建议用二层交换机",
        "24口核心交换机 不准备采用二层交换机",
        "24口核心交换机 避免使用二层交换机",
        "24口核心交换机 反对使用二层交换机",
        "支持二层交换机功能的24口核心交换机",
        "24口核心交换机 不需要额外的二层交换机",
        "24口核心交换机 不需要额外部署的二层交换机",
        "24口核心交换机 无需额外采购的二层交换机",
        "24口核心交换机 不需要单独采购的二层交换机",
        "24口核心交换机 不需要多余的二层交换机",
        "24口核心交换机 不需要额外的二层网管交换机",
        "24口核心交换机 用于连接二层交换机",
        "24口核心交换机 连接二层交换机",
        "24口核心交换机 下挂二层交换机",
        "24口核心交换机 管理二层交换机",
        "24口核心交换机 兼容二层交换机",
        "24口核心交换机 支持二层交换机的功能",
        "24口核心交换机 支持二层交换机转发功能",
        "24口核心交换机 支持二层交换机 功能",
    ] {
        let d = demand_of(text);
        assert_ne!(d["lines"][0]["layer2_only"], true, "误标 layer2_only: {text} {d}");
    }
    // 正例：明确点出二层设备规格的仍要认（设备定语里的 无风扇 / 无阻塞 / 非网管 / 特别版不算否定）。
    for text in [
        "24口二层核心交换机",
        "24口二层网管交换机",
        "二层网管交换机，24口",
        "24口二层千兆PoE网管交换机",
        "二层24口千兆网管交换机",
        "汇聚层 二层24口千兆网管交换机 1台",
        "不需要冗余的二层交换机 24口",
        "24口无风扇二层交换机",
        "24口非网管二层交换机",
        "24口全千兆无阻塞二层交换机",
        "24口特别版二层交换机",
        "汇聚层 24口无风扇二层网管交换机 1台",
    ] {
        let d = demand_of(text);
        assert_eq!(d["lines"][0]["layer2_only"], true, "明写二层规格要认: {text} {d}");
    }
}

#[test]
fn single_line_core_layer_is_not_stolen_by_topology_verb() {
    // 第六轮复核 A：单行无台数路径的「接入现有网络 / 接入二层交换机 / 下联接入交换机 / 接入汇聚交换机」
    // 只是拓扑或动作描述，不能把已点名的核心层改判成有线接入。
    for text in [
        "24口核心交换机 接入现有网络",
        "24口核心交换机 接入二层交换机",
        "24口核心交换机 下联接入交换机",
        "24口核心交换机 接入汇聚交换机",
    ] {
        let d = demand_of(text);
        let l = &d["lines"][0];
        assert_eq!(l["label"], "核心层", "接入动词把核心层偷走了：{text} {d}");
        assert_eq!(l["class"], "switch", "{text} {d}");
    }
    let d = demand_of("24口核心框式交换机 接入现有网络");
    let l = &d["lines"][0];
    assert_eq!(l["label"], "核心层（框式）", "核心框式层名丢失：{d}");
    assert_eq!(l["class"], "chassis", "{d}");
}

#[test]
fn layer2_scene_variants_and_local_negation_scope() {
    // 第六轮复核 C：连接到 / 下联 / 上连 / 级联 / 带 / 作为 二层交换机是场景描述，不是设备规格。
    for text in [
        "24口核心交换机 连接到二层交换机",
        "24口核心交换机 下联二层交换机",
        "24口核心交换机 上连二层交换机",
        "24口核心交换机 级联二层交换机",
        "24口核心交换机 带二层交换机",
        "24口核心交换机 作为二层交换机",
        "核心层 24口 不需要二层交换机 1台",
        "核心层 24口 支持二层交换的交换机 1台",
    ] {
        let d = demand_of(text);
        assert_ne!(d["lines"][0]["layer2_only"], true, "场景/否定句误标 layer2_only：{text} {d}");
    }
    // 第六轮复核 D：否定的是 PoE / 光口（局部定语），不是「二层」这个规格。
    for text in [
        "汇聚层 24口 不需要PoE的二层网管交换机 1台",
        "汇聚层 24口 不需要光口的二层网管交换机 1台",
    ] {
        let d = demand_of(text);
        assert_eq!(d["lines"][0]["layer2_only"], true, "否定 PoE/光口误伤二层规格：{text} {d}");
    }
}

#[test]
fn chassis_lines_keep_layer2_flag_and_scene_qty_variants() {
    // 第七轮复核 A：框式分支也要写 layer2_only；多行清单路径与单行路径一致。
    for text in [
        "汇聚层 24口二层框式交换机 1台",
        "24口二层核心框式交换机",
        "汇聚层 24口 二层框式交换机 1台",
    ] {
        let d = demand_of(text);
        let l = &d["lines"][0];
        assert_eq!(l["class"], "chassis", "{text} {d}");
        assert_eq!(l["layer2_only"], true, "框式行漏写 layer2_only：{text} {d}");
    }
    // 第七条复核 A-R：上一行其它设备的「二层」不得污染下一行核心框式；真正的无台数框式标题才继承。
    let multi = demand_of("24口二层交换机 1台\n核心框式交换机 24口 1台");
    let ls = multi["lines"].as_array().expect("lines");
    assert!(ls.len() >= 2, "{multi}");
    assert_eq!(ls[0]["layer2_only"], true, "{multi}");
    assert_eq!(ls[1]["class"], "chassis", "{multi}");
    assert_ne!(ls[1]["layer2_only"], true, "上一行二层污染下一行核心框式：{multi}");
    for title in [
        "框式核心交换机 二层：",
        "框式核心交换机（二层）：",
        "框式核心交换机(二层)：",
        "框式核心交换机：二层",
    ] {
        let titled = demand_of(&format!("{title}\n24口 1台"));
        let lt = titled["lines"].as_array().expect("lines").last().cloned().unwrap();
        assert_eq!(lt["class"], "chassis", "{titled}");
        assert_eq!(lt["layer2_only"], true, "框式无台数标题的二层应继承到明细行：{titled}");
    }
    let single_bracket = demand_of("24口核心交换机（二层）：");
    let lsb = single_bracket["lines"].as_array().expect("lines");
    assert_eq!(lsb[0]["layer2_only"], true, "单行括号二层标题应识别：{single_bracket}");
    // 第七轮复核 C：场景动词 + 数量词 / 同义动词仍算场景描述，不是设备规格。
    for text in [
        "24口核心交换机 带一台二层交换机",
        "24口核心交换机 下挂一台二层交换机",
        "24口核心交换机 作为一台二层交换机",
        "24口核心交换机 管理一台二层交换机",
        "24口核心交换机 连接到一台二层交换机",
        "24口核心交换机 接入到二层交换机",
        "24口核心交换机 连接至二层交换机",
        "24口核心交换机 上联至二层交换机",
        "24口核心交换机 连至二层交换机",
        "24口核心交换机 下联至二层交换机",
        "24口核心交换机 管理这两台二层交换机",
        "24口核心交换机 带这两台二层交换机",
        // 第十轮复核 T-R：能力 / 用途描述不是「客户写的是二层」。
        "24口核心交换机 支持二层",
        "24口核心交换机 具备二层",
        "24口核心交换机 用于二层",
        "24口核心交换机 使用二层",
        "24口核心交换机 支持二层：",
    ] {
        let d = demand_of(text);
        assert_ne!(d["lines"][0]["layer2_only"], true, "场景+数量词误标 layer2_only：{text} {d}");
    }
    // 第七轮复核 D：否定属性的短语不得反向生成端口硬约束。
    for text in [
        "汇聚层 24口 不需要光口的二层网管交换机 1台",
        "24口不需要光口的交换机 1台",
        "24口非光口交换机 1台",
        "24口无光口交换机 1台",
        "24口不带光口交换机 1台",
        "24口不需要24个光口的交换机 1台",
        "24口不需要 24 个光口的交换机 1台",
        "24口交换机 不需要万兆光口 1台",
        "24口交换机 不需要千兆光口 1台",
        "24口交换机 不需要额外采购光口 1台",
        "24口交换机 无需另配光口 1台",
    ] {
        let d = demand_of(text);
        let hard = d["lines"][0]["hard"].as_array().expect("hard");
        assert!(
            !hard.iter().any(|h| h["slot"] == "fiber_ports"),
            "否定光口仍生成 fiber_ports 硬约束：{text} {d}"
        );
    }
}

#[test]
fn mixed_sentence_keeps_gateway_ap_and_explicit_poe_switch() {
    let text = "定位：中小机构/连锁分支多业务安全出口网关，带行为审计、防火墙、内置 AC、标配硬盘，适合合规日志留存场景，推荐一款路由器 26个面板ap，还有1台poe交换机 品牌不限";
    let d = demand_of(text);
    let lines = d["lines"].as_array().expect("lines");
    assert_eq!(lines.len(), 3, "一句混写要拆成网关 / AP / PoE 交换机三层：{d}");
    assert_eq!(lines[0]["class"], "gateway");
    assert_eq!(lines[0]["qty"], 1);
    assert_eq!(lines[0]["label"], "安全出口网关");
    assert_eq!(lines[1]["class"], "ap");
    assert_eq!(lines[1]["qty"], 26);
    assert_eq!(lines[1]["label"], "26台面板ap", "AP 层名不能把整段定位文案截断带上");
    assert_eq!(lines[2]["class"], "switch");
    assert_eq!(lines[2]["qty"], 1);
    assert!(lines[2]["pending_spec"].is_null(), "PoE 交换机按 26 台 AP 自动定端口，不再待定：{d}");
    assert!(lines[2]["pricing"].is_null(), "PoE 交换机要进入计价：{d}");
    let sw_hard = lines[2]["hard"].as_array().expect("PoE 交换机硬约束");
    assert!(sw_hard.iter().any(|h| h["slot"] == "copper_ports" && h["at_least"] == 26), "{d}");
    assert!(sw_hard.iter().any(|h| h["slot"] == "poe" && h["at_least"] == 26), "{d}");
    let gw_hard = lines[0]["hard"].as_array().expect("网关硬约束");
    for slot in ["behavior_audit", "stateful_firewall", "storage_expandable"] {
        assert!(gw_hard.iter().any(|h| h["slot"] == slot && h["at_least"] == 1), "网关要带 {slot} 硬约束：{d}");
    }
    assert_eq!(lines[0]["storage_drive"], true, "标配硬盘要落成硬盘槽位+1个硬盘：{d}");
    let notes = d["parse_notes"].as_array().expect("notes").iter().filter_map(|n| n.as_str()).collect::<Vec<_>>().join("\n");
    assert!(notes.contains("行为审计") && notes.contains("硬盘槽位"), "要说清按官网参数硬筛：{notes}");
    assert!(!notes.contains("没有机检槽位") && !notes.contains("人工核对"), "不许再把参数表里有的能力推给人工：{notes}");
    assert!(notes.contains("自动定端口"), "要说明 PoE 交换机已按 AP 数定端口：{notes}");
    assert!(!notes.contains("未定价"), "PoE 交换机不再未定价：{notes}");
}

/// 口语省写「24光24电核心交换机」（不写「口」字）必须读出 24 光口 + 24 电口，
/// 不能因为少了「口」字就拒答「没写端口」；「光模块 / 电源」等非端口词不受影响。
#[test]
fn compact_optical_electrical_port_pair_is_recognized() {
    use ictwb_ingest::nlq::PortCapacity;
    use ictwb_ingest::text_request::{parse_rule, ParsedKind};

    for text in [
        "24光24电核心交换机",
        "24光24电核心交换机1台",
        "24光+24电核心交换机1台",
        "24电24光核心交换机1台",
    ] {
        let p = parse_rule(text, &PortCapacity::default());
        assert!(matches!(p.kind, ParsedKind::Success), "{text} 应解析成功：{}", p.human);
        let v = p.obj.expect("success must carry obj");
        let lines = v["lines"].as_array().expect("lines");
        assert_eq!(lines.len(), 1, "{text}: {v}");
        let hard = lines[0]["hard"].as_array().expect("hard");
        let at = |slot: &str| {
            hard.iter()
                .find(|r| r["slot"] == slot)
                .and_then(|r| r["at_least"].as_u64())
        };
        assert_eq!(at("fiber_ports"), Some(24), "{text}: {hard:?}");
        assert_eq!(at("copper_ports"), Some(24), "{text}: {hard:?}");
    }

    for text in ["24光模块交换机1台", "24电源交换机1台"] {
        let p = parse_rule(text, &PortCapacity::default());
        assert!(matches!(p.kind, ParsedKind::Refused(_)), "{text} 不应被误当端口：{}", p.human);
    }
}
