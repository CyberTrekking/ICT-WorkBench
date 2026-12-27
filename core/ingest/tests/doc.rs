//! 无头参数表反推（M3-3a，plans/022，D-629）。
//!
//! 用户 2026-12-14 当场纠正的口径：**无头参数表必须能解析**（A 档自动归槽 / B 档转人工），
//! 只有「整表没有任何归槽依据」才是 C 档拒答并返回 `E_NO_HEAD_TABLE`。
//! 这些用例钉住三件事：① 三列无头表能归槽；② 认不出参数名时是转人工、不是拒答；
//! ③ 不许按列位置猜列义。

use ictwb_ingest::doc::{infer_headerless, maybe_bool, to_demand_json, Grade, NO_HEAD_TABLE};

fn rows(v: &[&[&str]]) -> Vec<Vec<String>> {
    v.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect()
}

#[test]
fn headerless_three_column_table_is_parsed() {
    // 没有表头：型号 | 参数 | 值 —— 这是客户最常丢过来的一种参数表。
    let t = rows(&[
        &["S5735-L24T4S", "电口", "24"],
        &["S5735-L24T4S", "光口", "4"],
        &["S5735-L24T4S", "带机量", "200台"],
        &["S5735-L24T4S", "交换容量", "68.2Tbps"],
    ]);
    let out = infer_headerless(&t);
    assert_eq!(out.len(), 4, "四行都要有结论：{out:?}");
    let cu = out.iter().find(|x| x.slot == Some("copper_ports")).expect("电口要归槽");
    assert_eq!(cu.grade, Grade::Auto);
    assert_eq!(cu.value, "24");
    assert_eq!(cu.model_hint.as_deref(), Some("S5735-L24T4S"), "型号线索要带出去");
    let fi = out.iter().find(|x| x.slot == Some("fiber_ports")).expect("光口要归槽");
    assert_eq!(fi.value, "4");
    let cap = out.iter().find(|x| x.slot == Some("switch_capacity_gbps")).expect("交换容量要归槽");
    assert_eq!(cap.value, "68200", "68.2Tbps 要换成 68200 Gbps");
    assert!(
        out.iter().all(|x| x.grade != Grade::Refuse),
        "能解析的表不许整体拒答：{out:?}"
    );
}

#[test]
fn two_column_param_value_table_is_parsed() {
    let t = rows(&[&["PoE端口数", "8"], &["PoE供电功率", "120W"], &["包转发率", "51200Mpps"]]);
    let out = infer_headerless(&t);
    assert_eq!(out.len(), 3, "{out:?}");
    assert_eq!(out[0].slot, Some("poe_in_ports"));
    assert_eq!(out[0].value, "8");
    assert_eq!(out[1].slot, Some("poe_budget_w"));
    assert_eq!(out[1].value, "120");
    assert_eq!(out[2].slot, Some("forwarding_mpps"));
    assert_eq!(out[2].value, "51200");
}

#[test]
fn unknown_param_name_goes_to_manual_not_refuse() {
    // B 档：有数值但参数名认不出 —— 转人工，不阻断、不猜。
    let t = rows(&[&["管理方式", "Web"], &["包装尺寸", "440×300×44mm"], &["保修期", "3年"]]);
    let out = infer_headerless(&t);
    assert!(!out.is_empty());
    assert!(
        out.iter().all(|x| x.grade == Grade::Manual),
        "认不出参数名只能是 B 档：{out:?}"
    );
    assert!(
        out.iter().all(|x| x.slot.is_none()),
        "B 档不许硬塞一个槽位：{out:?}"
    );
    assert!(
        out.iter().all(|x| x.grade != Grade::Refuse),
        "有数字的表不是「完全无依据」，不许返 E_NO_HEAD_TABLE：{out:?}"
    );
}

#[test]
fn no_structure_at_all_is_refused_with_code() {
    // C 档：整表没有「参数名 + 值」结构。
    let t = rows(&[&["某某项目网络改造说明"], &["本页为示意图，详见附件"]], );
    let out = infer_headerless(&t);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].grade, Grade::Refuse);
    assert!(
        out[0].why.contains(NO_HEAD_TABLE),
        "拒答要带错误码：{out:?}"
    );
    assert_eq!(out[0].slot, None);
}

#[test]
fn ambiguous_alias_is_manual_not_guessed() {
    // 「千兆电口」同时命中 copper_gige_ports 与 copper_ports（后者是子串），不许猜。
    let t = rows(&[&["千兆电口", "24"]]);
    let out = infer_headerless(&t);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].grade, Grade::Manual, "多候选必须转人工：{out:?}");
    assert!(out[0].why.contains("多个槽位"), "{out:?}");
}

#[test]
fn bool_words_are_conservative() {
    assert_eq!(maybe_bool("是否PoE", "支持"), Some(true));
    assert_eq!(maybe_bool("是否PoE", "不支持"), Some(false));
    assert_eq!(maybe_bool("是否PoE", "视型号"), None, "说不清的写法不许猜");
    assert_eq!(maybe_bool("端口数", "8"), None, "非布尔参数名不折布尔");
}

// ------------------------------------------------ round 494：真实工程量清单接入
use ictwb_ingest::doc::{infer_from_desc, is_bom_grid, markdown_tables, tables_to_demand, Table};

/// round 570：安全设备的授权年限写在「项目特征」长格里（名称列只写「防火墙」），
/// 原来这句在解析层就丢了，BOM 按 1 年配、第二年停更。年限要并进层名，配授权时按它走。
// round 583：Excel 合并单元格——名称只在第一行写，续行名称格是空串。
// 这种行以前整行丢掉，一张「一个型号三行规格」的清单只配出一行。
#[test]
fn merged_cell_continuation_rows_keep_the_name() {
    let t = Table {
        rows: rows(&[
            &["名称", "项目特征", "单位", "数量"],
            &["24口接入交换机", "24个电口", "台", "5"],
            &["", "24个电口", "台", "3"],
        ]),
    };
    let d = tables_to_demand(&[t]);
    let total: u64 = d
        .models
        .iter()
        .filter(|m| m.model.as_deref().unwrap_or("").contains("交换机"))
        .filter_map(|m| m.qty.as_deref().and_then(|q| q.parse::<u64>().ok()))
        .sum();
    assert_eq!(total, 8, "续行 3 台要并进来：{:?}", d.models);
    assert!(
        d.notes.iter().any(|n| n.contains("同上")),
        "继承了上一行要出声：{:?}",
        d.notes
    );
    // 反例：空名称且没有任何数量/特征的行（分段空行）不许凭空配设备
    let t = Table {
        rows: rows(&[
            &["名称", "项目特征", "单位", "数量"],
            &["24口接入交换机", "24个电口", "台", "2"],
            &["", "", "", ""],
        ]),
    };
    let d = tables_to_demand(&[t]);
    let total: u64 = d
        .models
        .iter()
        .filter(|m| m.model.as_deref().unwrap_or("").contains("交换机"))
        .filter_map(|m| m.qty.as_deref().and_then(|q| q.parse::<u64>().ok()))
        .sum();
    assert_eq!(total, 2, "空分段行不许配设备：{:?}", d.models);
}

// round 582：表格里第二行名字写「同上」时，原来这行既没名字也没台数，整行消失。
#[test]
fn ditto_rows_inherit_the_row_above() {
    let t = Table {
        rows: rows(&[
            &["名称", "项目特征", "单位", "数量"],
            &["24口接入交换机", "24个电口，非网管", "台", "5"],
            &["同上", "同上", "台", ""],
        ]),
    };
    let d = tables_to_demand(&[t]);
    let sw = d.models.iter().find(|m| m.model.as_deref().unwrap_or("").contains("交换机"));
    let sw = sw.expect("同上那行要展开成上一行的设备");
    assert_eq!(sw.qty.as_deref(), Some("10"), "5 + 5（同上继承台数）：{:?}", d.models);
    assert!(
        d.notes.iter().any(|n| n.contains("同上")),
        "继承了上一行要出声：{:?}",
        d.notes
    );

    // 台数格写「同上」，名字自己写：只继承台数
    let t = Table {
        rows: rows(&[
            &["名称", "项目特征", "单位", "数量"],
            &["24口接入交换机", "24个电口，非网管", "台", "4"],
            &["24口接入交换机", "24个电口，非网管", "台", "同上"],
        ]),
    };
    let d = tables_to_demand(&[t]);
    let sw = d.models.iter().find(|m| m.model.as_deref().unwrap_or("").contains("交换机")).unwrap();
    assert_eq!(sw.qty.as_deref(), Some("8"), "4 + 4：{:?}", d.models);

    // 反例：「—」在清单里是「无此项」，不当同上，不许把上一行再配一遍
    let t = Table {
        rows: rows(&[
            &["名称", "项目特征", "单位", "数量"],
            &["24口接入交换机", "24个电口", "台", "2"],
            &["—", "—", "台", "2"],
        ]),
    };
    let d = tables_to_demand(&[t]);
    let total: u64 = d
        .models
        .iter()
        .filter(|m| m.model.as_deref().unwrap_or("").contains("交换机"))
        .filter_map(|m| m.qty.as_deref().and_then(|q| q.parse::<u64>().ok()))
        .sum();
    assert_eq!(total, 2, "「—」不许当成同上：{:?}", d.models);
}

#[test]
fn security_device_license_years_survive_the_feature_column() {
    let t = Table {
        rows: rows(&[
            &["名称", "项目特征", "单位", "数量"],
            &[
                "防火墙",
                "3年IPS、AV、URL特征库升级授权license，吞吐不小于4Gbps",
                "台",
                "1",
            ],
        ]),
    };
    let d = tables_to_demand(&[t]);
    let fw = d
        .models
        .iter()
        .find(|m| m.model.as_deref().unwrap_or("").contains("防火墙"))
        .expect("防火墙这行要在");
    let name = fw.model.as_deref().unwrap_or("");
    assert!(
        name.contains("3年特征库授权"),
        "年限要并进层名，配授权时才认得：{name}"
    );
    // 反例：「3 年质保」不是授权年限，不许并进层名
    let t = Table {
        rows: rows(&[
            &["名称", "项目特征", "单位", "数量"],
            &["防火墙", "整机三年质保，吞吐不小于4Gbps", "台", "1"],
        ]),
    };
    let d = tables_to_demand(&[t]);
    let fw = d
        .models
        .iter()
        .find(|m| m.model.as_deref().unwrap_or("").contains("防火墙"))
        .expect("防火墙这行要在");
    let name = fw.model.as_deref().unwrap_or("");
    assert!(
        !name.contains("特征库授权"),
        "质保年限不是授权年限：{name}"
    );
}

/// round 571：工程量清单把「堆叠」写在特征格里，解析层以前一字不提；
/// 库里没有堆叠参数，不能拿它筛，但要进总账让客户知道要自己确认型号。
#[test]
fn stacking_requirement_in_feature_column_is_reported() {
    let t = Table {
        rows: rows(&[
            &["名称", "项目特征", "单位", "数量"],
            &[
                "接入交换机",
                "24个电口，其中2台需堆叠，堆叠带宽不小于20Gbps",
                "台",
                "5",
            ],
        ]),
    };
    let d = tables_to_demand(&[t]);
    assert!(
        d.notes.iter().any(|n| n.contains("堆叠")),
        "堆叠需求不许静默：{:?}",
        d.notes
    );
}

#[test]
fn markdown_tables_splits_rows_and_drops_alignment() {
    let md = "前言\n\n| 型号 | 参数 | 值 |\n| --- | :---: | --- |\n| S5735 | 电口 | 24 |\n\n| 另表 |\n| --- |\n| 空 |  | 24 |\n";
    let ts = markdown_tables(md);
    assert_eq!(ts.len(), 2, "两张表要分开：{ts:?}");
    assert_eq!(ts[0].rows.len(), 2, "对齐行不算数据行");
    assert_eq!(ts[0].rows[0], vec!["型号", "参数", "值"]);
    // 空单元格必须保留，否则「空 | 24」会错位成两列
    assert_eq!(ts[1].rows[1], vec!["空", "", "24"]);
}

#[test]
fn desc_sentence_yields_switch_slots() {
    // 原句来自案例5 真实需求表（项目特征栏）
    let text = "二层网管交换机，交换容量336Gbps，包转发率78Mpps，24口10/100/1000Mbps自适应电口交换机，固化4个SFP千兆光口，支持VLAN、ACL、端口镜像、端口聚合等功能";
    let out = infer_from_desc(text, Some("交换机"));
    let get = |s: &str| out.iter().find(|x| x.slot == Some(s)).map(|x| x.value.clone());
    assert_eq!(get("switch_capacity_gbps").as_deref(), Some("336"));
    assert_eq!(get("forwarding_mpps").as_deref(), Some("78"));
    assert_eq!(get("copper_ports").as_deref(), Some("24"), "「24口…电口」要就近归槽：{out:?}");
    assert_eq!(get("fiber_ports").as_deref(), Some("4"));
    assert!(out.iter().all(|x| x.grade == Grade::Auto));
}

#[test]
fn desc_requires_unit_right_after_number() {
    // 「24 个机柜」不是电口；「交换容量」后面没单位也不许当 Gbps
    let out = infer_from_desc("机房共 24 个机柜，交换容量待定", None);
    assert!(out.is_empty(), "没有「指标名+数值+单位」就什么都不出：{out:?}");
}

#[test]
fn bom_grid_names_each_row_and_skips_code_lines() {
    // 案例1/5 的形状：子目编码 | 子目名称 | 项目特征 | 单位 | 合同数量
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["916-10-2-1", "24口接入层交换机POE", "1.名称:24口接入层交换机POE 2.规格、型号:交换容量：336Gbps，包转发率：108Mpps，支持24个10/100/1000BASE-T电口,支持4个1G/10G BASE-X SFP+端口", "台", "5.00"],
            &["916-3-2", "信息插座", "1.名称:单口六类有线数据信息插座 2.安装方式:综合考虑", "个", "109.00"],
        ]),
    }];
    assert!(is_bom_grid(&t[0].rows), "名称 + 数量 列 = 清单网格");
    let d = tables_to_demand(&t);
    assert!(!d.refused);
    let sw = d.models.iter().find(|m| m.model.as_deref() == Some("24口接入层交换机POE")).expect("要按名称分组");
    assert_eq!(sw.slots.len(), 4, "容量/转发率/电口/光口四项：{sw:?}");
    // 编码+数量那种行不许变成「有数字没参数名」的假待办。
    // round 520（D-657）口径变更：`信息插座` 是**库外物料**（六类信息插座不在本产品库里），
    // 现在不再按型号建条目，改为进「另有 N 行属于库外物料…」这条总账——
    // 旧断言「models 里有信息插座」记录的是当时「建空条目」的行为，随口径更新。
    let names: Vec<_> = d.models.iter().filter_map(|m| m.model.clone()).collect();
    assert!(!names.contains(&"信息插座".to_string()), "库外物料不建型号条目：{names:?}");
    assert!(
        d.notes.iter().any(|n| n.contains("信息插座") && n.contains("库外物料")),
        "要写明它按另需采购处理：{:?}",
        d.notes
    );
}

#[test]
fn name_and_desc_port_mismatch_is_flagged() {
    // 案例1 原表 916-10-2-3：名称写 12 口，特征却写 24 个电口（客户表自身矛盾）
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["916-10-2-3", "12口接入层交换机POE", "1.名称:12口接入层交换机POE 2.规格、型号:交换容量：336Gbps，包转发率：108Mpps，支持24个10/100/1000BASE-T电口", "台", "1.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let sw = &d.models[0];
    assert_eq!(sw.model.as_deref(), Some("12口接入层交换机POE"));
    assert!(
        sw.unresolved.iter().any(|u| u.contains("名称写「12口」")),
        "差异必须出声：{sw:?}"
    );
}

#[test]
fn text_only_doc_still_refuses() {
    let t = vec![Table { rows: rows(&[&["说明"], &["本表仅描述安装要求，无参数"]]) }];
    let d = tables_to_demand(&t);
    assert!(d.refused, "整份文档无「参数名+值」依据 → C 档：{d:?}");
    assert!(d.notes.iter().any(|n| n.contains(NO_HEAD_TABLE)));
}

#[test]
fn grid_carries_contract_quantity() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["916-10-2-1", "24口接入层交换机POE", "支持24个10/100/1000BASE-T电口", "台", "5.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    assert_eq!(d.models[0].qty.as_deref(), Some("5"), "合同数量要带出来：{d:?}");
}

#[test]
fn title_row_with_gongchengliang_does_not_hijack_qty_column() {
    // 案例1 原表前面有一行标题「…工程量清单勘误汇总表…」，按「工程量」定位会把数量读到编码列。
    let t = vec![Table {
        rows: rows(&[
            &["乐广高速公路源潭服务区 工程量清单勘误汇总表"],
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量", "单价"],
            &["916-10-2-1", "24口接入层交换机POE", "支持24个电口", "台", "5.00", ""],
        ]),
    }];
    let d = tables_to_demand(&t);
    assert_eq!(d.models[0].qty.as_deref(), Some("5"), "标题行不许抢走数量列：{d:?}");
    assert_eq!(d.models[0].model.as_deref(), Some("24口接入层交换机POE"), "名称列也不许被标题行抢走");
}

// ------------------------------------------------ round 496：T28 round 494 两条 P2
#[test]
fn desc_tbps_scales_to_gbps_same_as_headerless() {
    // P2-494-1：desc 通道与 infer_headerless 必须同口径（Gbps 为存储单位）
    let a = infer_from_desc("交换容量68.2Tbps，包转发率51200Mpps", None);
    let cap = a.iter().find(|x| x.slot == Some("switch_capacity_gbps")).unwrap();
    assert_eq!(cap.value, "68200", "68.2Tbps 必须是 68200 Gbps");
    let small = infer_from_desc("交换容量 1.2 Tbps", None);
    assert_eq!(
        small.iter().find(|x| x.slot == Some("switch_capacity_gbps")).unwrap().value,
        "1200",
        "1.2Tbps 不许缩成 1"
    );
    // 同一条文本在竖表通道里的答案必须一致
    let h = infer_headerless(&rows(&[&["交换容量", "68.2Tbps"]]));
    assert_eq!(h[0].value, "68200", "两条通道同一事实只能有一个答案");
}

#[test]
fn port_values_reject_rate_strings() {
    // P2-494-2：速率不是口数
    let t = rows(&[
        &["电口", "1000M"],
        &["网口", "10/100/1000M"],
        &["光口", "10GbE"],
    ]);
    let out = infer_headerless(&t);
    assert!(
        out.iter().all(|x| x.grade == Grade::Manual),
        "速率串一律不认证为口数：{out:?}"
    );
    assert!(out.iter().all(|x| x.slot.is_none()), "更不许落到端口槽：{out:?}");
}

#[test]
fn port_rate_header_maps_to_uplink_speed_not_port_count() {
    let t = rows(&[&["光口速率", "10G"]]);
    let out = infer_headerless(&t);
    assert_eq!(out[0].slot, Some("uplink_speed"), "「光口速率」是速率槽：{out:?}");
    assert_eq!(out[0].grade, Grade::Auto);
}

#[test]
fn port_count_with_unit_still_auto() {
    // 反例不许误伤：真口数（24 / 24口 / 4个）仍是 A 档
    let t = rows(&[&["电口", "24"], &["光口", "4个"]]);
    let out = infer_headerless(&t);
    assert!(out.iter().all(|x| x.grade == Grade::Auto), "真口数不许被拦：{out:?}");
}

#[test]
fn port_value_accepts_medium_word_after_count() {
    // P3-496-1：白名单收得过紧，`4个SFP` / `24个电口` 这类真值被打成转人工。
    let t = rows(&[&["光口", "4个SFP"], &["电口", "24个电口"],]);
    let out = infer_headerless(&t);
    let vals: Vec<_> = out.iter().filter(|x| x.grade == Grade::Auto).map(|x| (x.slot, x.value.clone())).collect();
    assert_eq!(vals.len(), 2, "两个真口数要 A 档：{out:?}");
    assert_eq!(vals[0].1, "4");
    assert_eq!(vals[1].1, "24");
}

// round 517（M3 真实清单）：口数常写在**名称栏**里，不写在项目特征里。
#[test]
fn port_count_in_name_column_is_read_when_desc_has_nothing() {
    // 案例2 原表的形状：名称「18口全千兆POE交换机」，项目特征只有「符合设计图纸」这类空话
    let t = vec![Table {
        rows: rows(&[
            &["序号", "项目编码", "项目名称", "项目特征描述", "计量单位", "工程量"],
            &["7", "030501015001", "18口全千兆POE交换机", "符合设计图纸、施工规范要求", "台", "1"],
            &["9", "030501015002", "8口POE交换机", "符合设计图纸、施工规范要求", "台", "1"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let a = d.models.iter().find(|m| m.model.as_deref() == Some("18口全千兆POE交换机")).expect("按名称分组");
    assert!(
        a.slots.iter().any(|(k, v)| k == "copper_ports" && v == "18"),
        "名称写 18 口要读成电口：{a:?}"
    );
    assert!(
        a.unresolved.iter().all(|u| !u.contains("没抽到可识别的指标")),
        "已经抽到口数，就不能再说「什么都没抽到」：{a:?}"
    );
    let b = d.models.iter().find(|m| m.model.as_deref() == Some("8口POE交换机")).expect("按名称分组");
    assert!(b.slots.iter().any(|(k, v)| k == "copper_ports" && v == "8"), "{b:?}");
}

#[test]
fn name_ports_do_not_override_desc_ports() {
    // 名称与特征两个口径时以特征为准，并保留既有的「名称写 N 口」差异提示
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["916-10-2-3", "12口接入层交换机POE", "1.名称:12口接入层交换机POE 2.规格、型号:交换容量：336Gbps，包转发率：108Mpps，支持24个10/100/1000BASE-T电口", "台", "1.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let sw = &d.models[0];
    assert!(
        sw.slots.iter().any(|(k, v)| k == "copper_ports" && v == "24"),
        "以特征为准：{sw:?}"
    );
    assert!(
        !sw.slots.iter().any(|(k, v)| k == "copper_ports" && v == "12"),
        "名称的口数不许盖掉特征：{sw:?}"
    );
}

#[test]
fn distribution_patch_panel_name_port_is_not_a_switch_port() {
    // 「24口配线架」「4芯光缆」不是交换机：名称兜底只在整机（含交换机/路由器/网关）时生效
    let t = vec![Table {
        rows: rows(&[
            &["序号", "项目名称", "项目特征描述", "计量单位", "工程量"],
            &["1", "24口配线架", "含安装", "个", "3"],
        ]),
    }];
    let d = tables_to_demand(&t);
    // 这一行没有任何参数名+值结构，连型号都建不起来（正常）；关键是**不许**凭空多出一个电口槽
    assert!(
        d.models
            .iter()
            .all(|m| !m.slots.iter().any(|(k, _)| k == "copper_ports")),
        "配线架的口数不能当交换机端口：{:?}",
        d.models
    );
}

// round 520：库外物料（线材/管材/空调/弱电系统/施工调试）不许塞进人工队列。
// 案例1 原来一次给 68 条「长描述里没抽到可识别的指标」，其中大半是「双绞线缆 / 配管 / 出入口系统调试」
// 这种永远抽不出网络参数的项——人工队列被淹，真缺口看不见。
#[test]
fn out_of_scope_material_rows_do_not_enter_the_manual_queue() {
    let t = vec![Table {
        rows: rows(&[
            &["序号", "项目编码", "项目名称", "项目特征描述", "计量单位", "工程量"],
            &["1", "030502001001", "双绞线缆", "UTP CAT6 4P 非屏蔽 低烟无卤 穿管敷设 按设计图纸施工", "m", "3200"],
            &["2", "030502003001", "配管", "JDG20 镀锌钢管 明配 含固定支架", "m", "860"],
            &["3", "030501015001", "24口接入交换机", "24 个千兆电口 4 个万兆光口 支持堆叠", "台", "2"],
        ]),
    }];
    let d = tables_to_demand(&t);
    // 线材/管材两行不进人工队列
    for name in ["双绞线缆", "配管"] {
        assert!(
            d.models.iter().all(|m| m.model.as_deref() != Some(name)),
            "库外物料不该按型号建条目：{name} / {:#?}",
            d.models.iter().map(|m| m.model.clone()).collect::<Vec<_>>()
        );
    }
    assert!(
        d.notes.iter().any(|n| n.contains("库外物料")),
        "要有一条总账说明这些另行采购：{:?}",
        d.notes
    );
    // 真设备照旧归槽，不许被这条规则一起吞掉
    let sw = d.models.iter().find(|m| m.model.as_deref() == Some("24口接入交换机")).expect("交换机要留下");
    assert!(sw.slots.iter().any(|(k, v)| k == "copper_ports" && v == "24"), "{sw:?}");
}

// round 544（T28 P2-539-1）：人工队列只收「本该是网络设备、但参数读不出来」的行。
// 案例1 待人工 26 条里 19 条是 `电控锁 / 开门按钮 / 双门控制器 / 发卡器 / 一卡通卡片 /
// 流媒体服务器 / 视频综合管理服务器 / 系统电源 / 数据采集器 / 远程抄表` —— 它们按名字就不是
// 网络设备（也不是线材，进不了库外词表），抽不出交换容量是正常的；各占一条「转人工」会把真正的
// 7 条缺口（无线AP/12口/8口/路由器/AC/广播/照明网关）淹掉。
#[test]
fn non_network_rows_do_not_take_a_manual_queue_slot() {
    let t = vec![Table {
        rows: rows(&[
            &["序号", "项目编码", "项目名称", "项目特征描述", "计量单位", "工程量"],
            &["1", "030506001001", "电控锁", "单门磁力锁 12V 含安装附件及调试", "把", "8"],
            &["2", "030506002001", "发卡器", "USB 接口 读写 IC 卡 含驱动软件", "台", "2"],
            &["3", "030503001001", "流媒体服务器", "机架式 2U 含流媒体转发软件与三年质保", "台", "1"],
            &["4", "030501001001", "无线AP", "室内放装型 支持双频并发 含安装支架", "台", "20"],
            // 整表必须有一条能归槽的行，否则这张表会被判成「没有任何参数名+值」（E_NO_HEAD_TABLE）
            &["5", "030501015001", "24口接入交换机", "24 个千兆电口 4 个万兆光口 支持堆叠", "台", "2"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let manual: Vec<String> = d
        .models
        .iter()
        .filter(|m| m.slots.is_empty())
        .map(|m| m.model.clone().unwrap_or_default())
        .collect();
    for name in ["电控锁", "发卡器", "流媒体服务器"] {
        assert!(!manual.contains(&name.to_string()), "{name} 不该占人工队列：{manual:?}");
    }
    assert!(
        d.notes.iter().any(|n| n.contains("看不出是网络设备") && n.contains("电控锁")),
        "要单列一句点名这些非网络设备行：{:?}",
        d.notes
    );
    // 真设备（无线AP）照旧进人工队列 —— 它参数确实没抽出来，缺口要留着
    assert!(manual.contains(&"无线AP".to_string()), "无线AP 的缺口要留着：{manual:?}");
}

// round 521（M3 端到端）：清单 → 需求 JSON，直接喂 `plan_network --demand`。
// 这条链路原来不存在——解析完就停在半路，方案页永远拿不到清单里读出来的东西。
#[test]
fn doc_demand_json_carries_class_qty_and_ports() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["1", "24口接入交换机", "24 个千兆电口 4 个万兆光口 交换容量 336Gbps", "台", "2.00"],
            &["2", "吸顶AP", "支持双频 802.11ax", "台", "6.00"],
            &["3", "双绞线缆", "UTP CAT6 低烟无卤 穿管敷设", "m", "1200.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, notes) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let lines = v["lines"].as_array().unwrap();
    let sw = lines
        .iter()
        .find(|l| l["label"] == "24口接入交换机")
        .expect("交换机要成一层");
    assert_eq!(sw["class"], "switch");
    assert_eq!(sw["qty"], 2.0, "台数取数量列：{sw}");
    assert!(
        sw["hard"].as_array().unwrap().iter().any(|h| h["slot"] == "copper_ports" && h["at_least"] == 24.0),
        "端口进硬约束：{sw}"
    );
    assert!(
        sw["expect"].as_array().unwrap().iter().any(|h| h["slot"] == "switch_capacity_gbps"),
        "容量是期望项不是硬约束（D-525）：{sw}"
    );
    let ap = lines.iter().find(|l| l["label"] == "吸顶AP").expect("AP 要成一层");
    assert_eq!(ap["class"], "ap");
    assert_eq!(ap["qty"], 6.0);
    // 线材不进层，进「另需采购」
    assert!(
        v["out_of_scope"].as_array().map(|a| a.iter().any(|x| x == "双绞线缆")).unwrap_or(false),
        "没有设备词的行进另需采购：{v}"
    );
    assert!(notes.iter().any(|n| n.contains("需求 JSON")), "{notes:?}");
}

// 客户清单里明确写了光模块数量：要按数量进 context，不再被当「另需采购」丢掉。
#[test]
fn explicit_optical_module_rows_are_kept_with_counts() {
    let t = vec![Table {
        rows: rows(&[
            &["清单编码", "清单项目名称", "清单项目特征描述", "单位", "工程量"],
            &["RD04.7", "千兆光模块", "SFP千兆光模块-(1310nm,10km,LX,LC)", "个", "218.0"],
            &["RD04.8", "万兆光模块", "SFP+ 万兆光模块-(1310nm,10km,LX,LC)", "个", "22.0"],
            &["RD04.9", "24光24电核心交换机", "24个电口，8个SFP万兆光口", "台", "2.0"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, _notes) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["context"]["module_gigabit_sm_qty"], "218", "{v}");
    assert_eq!(v["context"]["module_10g_sm_qty"], "22", "{v}");
    let oos = v["out_of_scope"].as_array().cloned().unwrap_or_default();
    assert!(!oos.iter().any(|x| x == "千兆光模块" || x == "万兆光模块"), "光模块不许再进另需采购：{oos:?}");
    let pn: Vec<String> = serde_json::from_value(v["parse_notes"].clone()).unwrap_or_default();
    assert!(pn.iter().any(|n| n.contains("清单明确写了光模块")), "要提示按清单数量配：{pn:?}");
    assert!(v["lines"].as_array().unwrap().iter().any(|l| l["label"] == "24光24电核心交换机"), "整机行仍要成层：{v}");
}

// 名称说 8 口、项目特征说 24 口：硬约束按特征配（规格优先），但必须点名，不许静默买贵。
#[test]
fn name_feature_port_clash_is_named_on_the_results_page() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["1", "8口接入层交换机", "24个千兆电口，4个万兆光口，交换容量336Gbps", "台", "1.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, notes) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let hard = v["lines"][0]["hard"].as_array().unwrap();
    let cu = hard.iter().find(|h| h["slot"] == "copper_ports").unwrap();
    assert_eq!(cu["at_least"], 24.0, "硬约束取特征：{v}");
    assert!(
        notes.iter().any(|n| n.contains("名称 8 口 / 特征 24 口")),
        "冲突要出声：{notes:?} / {json}"
    );
    // 光进解析窗口不够——方案页读的是 JSON 里的 `parse_notes`，这里必须有。
    let jn: Vec<String> = serde_json::from_value(v["parse_notes"].clone()).unwrap();
    assert!(
        jn.iter().any(|n| n.contains("名称 8 口 / 特征 24 口")),
        "冲突提示要进需求 JSON：{jn:?}"
    );
}

// round 524：清单里「24 个千兆电口」这种「数字 + 空格 + 量词 + 速率词」的写法，
// 原来要求量词紧贴数字，整条抽不到口数（案例1 实测）。doc 层按铜口记，
// 「千兆」这一层细化由文本解析层（nlq）负责，口径仍是请求「≥24 个电口」。
#[test]
fn port_count_with_space_before_the_unit_is_read() {
    let out = infer_from_desc("24 个千兆电口，4 个万兆光口", Some("交换机"));
    let got: Vec<(&str, String)> = out
        .iter()
        .filter_map(|x| x.slot.map(|s| (s, x.value.clone())))
        .collect();
    assert!(
        got.iter().any(|(s, v)| *s == "copper_ports" && v == "24"),
        "应抽到 24 个铜口：{got:?}"
    );
    assert!(
        got.iter().any(|(s, v)| *s == "fiber_10g_ports" && v == "4"),
        "应抽到 4 个万兆光口：{got:?}"
    );
}

// round 527（D-664）：JSON 里那条「清单见各型号 unresolved」的承诺必须兑现。
// 以前 `unresolved` 只有计数，JSON 这条路一份清单都没有；还要证明含引号的说明文字不会把 JSON 拼坏。
#[test]
fn models_json_carries_the_unresolved_list_and_stays_parseable() {
    let d = ictwb_ingest::doc::DocDemand {
        models: vec![ictwb_ingest::doc::ModelDraft {
            desc: None,
            feature_text: None,
            model: Some("弱电交换机".into()),
            qty: Some("1".into()),
            slots: vec![("copper_ports".to_string(), "24".to_string())],
            unresolved: vec![
                "长描述里没抽到可识别的指标（交换容量/包转发率/口数/PoE 功率都没对上）——转人工".to_string(),
                "这里有个引号 \" 和反斜杠 \\ 也不能把 JSON 拼坏".to_string(),
            ],
        }],
        notes: vec!["一条说明".to_string()],
        refused: false,
        out_of_scope: Vec::new(),
        explicit_modules: Vec::new(),
    };
    let json = ictwb_ingest::doc::models_json(&d);
    let v: serde_json::Value = serde_json::from_str(&json).expect("必须是合法 JSON");
    let m = &v["models"][0];
    assert_eq!(m["unresolved"], 2, "计数保留，老读取方不破");
    assert_eq!(m["unresolved_items"].as_array().map(|a| a.len()), Some(2), "{json}");
    assert!(
        m["unresolved_items"][1].as_str().unwrap().contains("引号"),
        "清单里的原文要原样带出来：{json}"
    );
}

// ── round 531：真实清单写「16个千兆电接口」，不写「电口」 ─────────────────────
#[test]
fn port_media_written_as_jie_kou_is_read() {
    // 案例1 防火墙原文：`16个千兆电接口,4个千兆光接口,6个万兆光接口,4个Combo电接口`
    let got = ictwb_ingest::doc::infer_from_desc(
        "支持16个千兆电接口,4个千兆光接口,6个万兆光接口,4个Combo电接口",
        Some("防火墙"),
    );
    let of = |slot: &str| -> Vec<String> {
        got.iter()
            .filter(|i| i.slot == Some(slot))
            .map(|i| i.value.clone())
            .collect()
    };
    assert!(of("copper_ports").contains(&"16".to_string()), "16 个千兆电接口要读成铜口：{got:?}");
    assert!(of("fiber_ports").contains(&"4".to_string()), "4 个千兆光接口要读成千兆光口：{got:?}");
    assert!(of("fiber_10g_ports").contains(&"6".to_string()), "6 个万兆光接口要读成万兆光口：{got:?}");
}

// ── round 536：Combo 口是另一种物理口，不许和固定铜口撞成一个槽 ──────────────
#[test]
fn combo_ports_get_their_own_slot_instead_of_colliding_with_copper() {
    let got = ictwb_ingest::doc::infer_from_desc(
        "支持16个千兆电接口,4个千兆光接口,6个万兆光接口,4个Combo电接口",
        Some("防火墙"),
    );
    let of = |slot: &str| -> Vec<String> {
        got.iter()
            .filter(|i| i.slot == Some(slot))
            .map(|i| i.value.clone())
            .collect()
    };
    assert_eq!(of("copper_ports"), vec!["16".to_string()], "固定铜口只该有 16：{got:?}");
    assert_eq!(of("combo_ports"), vec!["4".to_string()], "4 个 Combo 口要单独立槽：{got:?}");
}

#[test]
fn ten_gig_combo_does_not_come_back_as_gigabit_combo() {
    // 万兆复用口减的是万兆那侧的账，不能混进千兆组合账（D-444 口径）
    let got = ictwb_ingest::doc::infer_from_desc("2个万兆光电复用口", Some("交换机"));
    let of = |slot: &str| -> Vec<String> {
        got.iter()
            .filter(|i| i.slot == Some(slot))
            .map(|i| i.value.clone())
            .collect()
    };
    assert_eq!(of("combo_10g_ports"), vec!["2".to_string()], "{got:?}");
    assert!(of("combo_ports").is_empty(), "万兆复用不许落到千兆槽：{got:?}");
}

// ── round 539：无线制式（Wi-Fi 4/5/6/7）要读得出来，兼容列表不许当上限 ────────
#[test]
fn wifi_standard_is_read_from_the_highest_grade_mentioned() {
    use ictwb_ingest::doc::wifi_standard_in;
    // 真实清单三种写法
    assert_eq!(wifi_standard_in("支持Wi-Fi 6 协议"), Some(6), "Wi-Fi 空格写法");
    assert_eq!(wifi_standard_in("802.11ax双频四流WIFI6"), Some(6), "无空格大写 + IEEE 代号");
    assert_eq!(wifi_standard_in("支持802.11a/b/g/n/ac Wave2"), Some(5), "只有 ac");
    // 兼容列表不能当上限：这是官网原值里最常见的写法
    assert_eq!(
        wifi_standard_in("Wi-Fi 6（IEEE 802.11ax）标准，兼容IEEE 802.11a/b/g/n/ac标准"),
        Some(6),
        "兼容 802.11ac 不等于它是 Wi-Fi 5"
    );
    assert_eq!(wifi_standard_in("Wi-Fi 7（IEEE 802.11be）"), Some(7));
    assert_eq!(wifi_standard_in("Wi-Fi 4（IEEE 802.11b/g/n）"), Some(4));
    // 认不出就不猜：只写 a/b/g 的老机型不给档位，别臆造 4
    assert_eq!(wifi_standard_in("支持802.11a/b/g"), None);
    assert_eq!(wifi_standard_in("完成本清单项目所需的一切相关工作"), None);
}

#[test]
fn wifi_standard_lands_in_its_own_slot_from_a_bill_row() {
    let got = ictwb_ingest::doc::infer_from_desc("放装AP | 支持Wi-Fi 6 协议 | 整机速率2.975Gbps", Some("AP"));
    let std: Vec<&String> = got
        .iter()
        .filter(|i| i.slot == Some("wifi_standard"))
        .map(|i| &i.value)
        .collect();
    assert_eq!(std, vec![&"6".to_string()], "整单特征里写的制式要落到 wifi_standard：{got:?}");
}

// ── round 532（T28 P3-527-1）：汇总那个数必须等于各型号明细之和 ────────────────
#[test]
fn the_summary_count_equals_the_sum_of_every_model_s_unresolved() {
    let mk = |name: &str, un: Vec<&str>| ictwb_ingest::doc::ModelDraft {
        desc: None,
        feature_text: None,
        model: Some(name.into()),
        qty: Some("1".into()),
        slots: vec![],
        unresolved: un.into_iter().map(|x| x.to_string()).collect(),
    };
    let models = vec![
        mk("甲", vec!["认不准 A", "认不准 B"]),
        mk("乙", vec!["认不准 C"]),
    ];
    let note = ictwb_ingest::doc::unresolved_note(&models).expect("有明细就要有汇总");
    assert!(note.starts_with("3 项"), "汇总要等于明细之和 3：{note}");

    let d = ictwb_ingest::doc::DocDemand {
        models,
        notes: vec![],
        refused: false,
        out_of_scope: Vec::new(),
        explicit_modules: Vec::new(),
    };
    let json = ictwb_ingest::doc::models_json(&d);
    let v: serde_json::Value = serde_json::from_str(&json).expect("合法 JSON");
    let listed: usize = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["unresolved_items"].as_array().map(|a| a.len()).unwrap_or(0))
        .sum();
    assert_eq!(listed, 3, "JSON 明细也必须是 3 条：{json}");
    assert!(ictwb_ingest::doc::unresolved_note(&[]).is_none(), "没有明细就不该有这句话");
}

// ── round 534（用户 2026-12-14 拍板）：分部标题行不是设备 ────────────────────────
#[test]
fn a_bom_section_header_is_not_a_device() {
    // 案例1 原表：916-10-2 只有「编码 + 名称」，没有单位/数量/特征，底下的 -2-1 才是设备。
    // 以前按「只写名字就当要一台」配出去（白配 1503 元的机器）。
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量", "金额"],
            &["916-10-2", "弱电交换机", "", "", "", "0"],
            &["916-10-2-1", "24口接入层交换机", "1.名称:24口接入层交换机 2.规格、型号:支持24个10/100/1000BASE-T电口", "台", "5.00", ""],
        ]),
    }];
    let d = tables_to_demand(&t);
    let names: Vec<_> = d.models.iter().filter_map(|m| m.model.clone()).collect();
    assert!(!names.contains(&"弱电交换机".to_string()), "分部标题不许变成设备：{names:?}");
    assert!(names.contains(&"24口接入层交换机".to_string()), "底下的真设备要留着：{names:?}");
    assert!(
        d.notes.iter().any(|n| n.contains("分部标题")),
        "跳过了什么要出声：{:?}",
        d.notes
    );
}

// round 543（收 T28 P3-534-1）：标题行在单位栏写了「项」也一样是标题。
// 原来判据是硬等号「有内容格 == 2」，多出一格就漏判、回落成「配一台」且不出声。
#[test]
fn a_section_header_with_a_unit_word_is_still_a_header() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量", "金额"],
            &["916-10-2", "弱电交换机", "", "项", "", "0"],
            &["916-10-2-1", "24口接入层交换机", "1.名称:24口接入层交换机 2.规格、型号:支持24个10/100/1000BASE-T电口", "台", "5.00", ""],
        ]),
    }];
    let d = tables_to_demand(&t);
    let names: Vec<_> = d.models.iter().filter_map(|m| m.model.clone()).collect();
    assert!(!names.contains(&"弱电交换机".to_string()), "单位栏写「项」的标题行也不许变成设备：{names:?}");
    assert!(d.notes.iter().any(|n| n.contains("分部标题")), "跳过了什么要出声：{:?}", d.notes);
}

#[test]
fn an_empty_quantity_cell_is_not_a_quantity() {
    // round 534：空数量格原来被读成 Some("")（`"".chars().all(..)` 空真），
    // 于是「数量」后面跟着空白打出来，分部标题判据也永远不成立。
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["916-10-2-9", "办公网核心交换机", "1.名称:办公网核心交换机", "台", ""],
        ]),
    }];
    let d = tables_to_demand(&t);
    let m = d.models.iter().find(|m| m.model.as_deref() == Some("办公网核心交换机")).expect("这行是设备");
    assert!(m.qty.is_none(), "空数量格不许读成空串数量：{m:?}");
}

// round 554：同一个项目名称在清单里出现多行（工程量不同）时，不许按名字合并。
// 案例5 实测：`路由器` 两行（1 台 / 13 台，第二行的规格其实是 802.11ax 无线 AP），
// 合并后只剩 1 台，13 台整段静默消失，连提示都没有；`交换机` 两行（1 台 / 3 台）
// 也一样，端口被并到 1 台那行上。
#[test]
fn same_name_rows_with_different_quantity_are_not_merged() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["1", "路由器", "按设计图纸配置", "台", "1.00"],
            &["2", "路由器", "802.11ax 双频四流，最大接入速率 1775Mbps", "台", "13.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, notes) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let lines = v["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "两行要各算一层：{v}");
    let qty: Vec<f64> = lines.iter().filter_map(|l| l["qty"].as_f64()).collect();
    assert_eq!(qty, vec![1.0, 13.0], "13 台不许被 1 台吃掉：{qty:?}");
    assert!(
        notes.iter().any(|n| n.contains("路由器") && n.contains("多行")),
        "要在结果页点名同名多行：{notes:?}"
    );
}

// round 557：项目特征用**全角冒号**写「名称：」时，原来的字节切法会切进「：」中间并 panic
// （`start byte index 9 is not a char boundary`）——案例1 一跑就崩。
#[test]
fn a_full_width_colon_in_the_feature_name_does_not_panic() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["7", "路由器", "1.名称：无线网络(AP) 2.规格:802.11ax 双频四流", "台", "13.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, _notes) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["lines"][0]["class"], "ap", "全角冒号也要能读出特征名：{v}");
}

// round 557：名字里带「交换机」不等于就是数据交换机。案例5 第 38 行名称列写「交换机」、
// 特征写「(1)名称:程控交换机 (2)规格:按系统配置，接入通信网络」——程控交换机是电话系统（PBX），
// 人工成品的 BOM 里根本没有这一项。原来它被判成 switch，凭空多出一层「交换机 1 台」。
#[test]
fn a_program_controlled_pbx_is_not_a_network_switch() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["38", "交换机", "1.名称:程控交换机 2.规格:按系统配置，接入通信网络 3.安装方式:机柜内安装", "台", "1.00"],
            &["39", "交换机", "1.名称:24口网络交换机 2.规格:24个千兆电口，4个SFP光口", "台", "3.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, notes) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let lines = v["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "程控交换机不许成层：{v}");
    assert_eq!(lines[0]["class"], "switch");
    assert_eq!(lines[0]["qty"], 3.0, "只剩那 3 台真的数据交换机：{v}");
    // 这句在 tables_to_demand 的 notes 里（to_demand_json 只拼需求侧那几条）。
    assert!(
        d.notes.iter().any(|n| n.contains("电话交换")),
        "要说清程控交换机为什么没进选型：{:?}",
        d.notes
    );
    let _ = notes;
}

// round 555：工程项目清单的名称列写的是清单项目名，真实设备常写在「项目特征」第一项
// （`1.名称:无线网络(AP) 2.类别:802.11ax…`）。按名称判品类会把 13 台 AP 当路由器配，
// 跟人工成品（13 台吸顶 AP）差一个品类。特征里的「名称:」优先，并且要点名这个冲突。
#[test]
fn feature_name_wins_over_the_bill_item_name() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["51", "路由器", "1.名称:无线网络(AP) 2.规格:802.11ax双频四流,2.4G/5.8G 1775Mbps", "台", "13.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, notes) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let l = &v["lines"][0];
    assert_eq!(l["class"], "ap", "特征写的是 AP：{v}");
    assert_eq!(l["qty"], 13.0);
    assert!(
        l["label"].as_str().unwrap_or("").contains("AP"),
        "层名要跟着特征走，不能还写路由器：{l}"
    );
    assert!(
        notes.iter().any(|n| n.contains("特征") && n.contains("品类")),
        "冲突要点名：{notes:?}"
    );
}

// 反向：特征里的「类别:」整段不该被当名字读——`名称:10口全千兆PoE一体化路由器 2.类别:…集成统一网络控制器功能…`
// 一路读到底会先命中「网络控制器」判成 AC（案例2 实测），必须截在字段标记上。
#[test]
fn the_feature_name_stops_at_the_next_field() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["1", "网关", "1.名称:10口全千兆PoE一体化路由器 2.类别:集成统一网络控制器功能，最大可管理150台", "台", "1.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, _notes) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["lines"][0]["class"], "gateway", "不许读成 AC：{v}");
}

// round 562（T28 P2-554-1）：同名同量、规格不同是清单里的两行，不许合并成一行。
// 旧行为：`接入层交换机` 5 台（24 电口）+ 5 台（48 电口）→ 1 层 5 台只留 24 口，
// 48 口那 5 台连台数带规格一起消失。
#[test]
fn same_name_same_qty_but_different_spec_stays_two_lines() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["1", "接入层交换机", "支持24个10/100/1000BASE-T电口", "台", "5.00"],
            &["2", "接入层交换机", "支持48个10/100/1000BASE-T电口", "台", "5.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let sws: Vec<_> = d.models.iter().filter(|m| m.model.as_deref() == Some("接入层交换机")).collect();
    assert_eq!(sws.len(), 2, "两种规格要各算一层：{:?}", d.models);
    let ports: Vec<String> = sws
        .iter()
        .map(|m| {
            m.slots
                .iter()
                .find(|(k, _)| k == "copper_ports")
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        })
        .collect();
    assert!(ports.contains(&"24".to_string()), "24 口那层要留着：{ports:?}");
    assert!(ports.contains(&"48".to_string()), "48 口那层不许消失：{ports:?}");
    assert!(sws.iter().all(|m| m.qty.as_deref() == Some("5")), "两层各自 5 台：{sws:?}");
    let (json, _n) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["lines"].as_array().unwrap().len(), 2, "需求 JSON 也要两层：{v}");
    // 同名多行必须点名，否则结果页两个同名层像重复出单
    assert!(
        v["parse_notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap_or("").contains("出现了多行")),
        "要点名同名多行：{v}"
    );
}

// 完全重复的两行（同名、同量、同规格）→ 台数相加，不是只算第一行。
#[test]
fn identical_rows_add_up_instead_of_dropping_the_second() {
    let t = vec![Table {
        rows: rows(&[
            &["子目编码", "子目名称", "项目特征", "单位", "合同数量"],
            &["1", "接入层交换机", "支持24个10/100/1000BASE-T电口", "台", "5.00"],
            &["2", "接入层交换机", "支持24个10/100/1000BASE-T电口", "台", "5.00"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let sw = d
        .models
        .iter()
        .find(|m| m.model.as_deref() == Some("接入层交换机"))
        .expect("要有一层");
    assert_eq!(sw.qty.as_deref(), Some("10"), "两行 5 台要变 10 台：{:?}", d.models);
    assert_eq!(d.models.len(), 1, "同规格只留一层：{:?}", d.models);
    assert!(
        d.notes.iter().any(|n| n.contains("同台数、同规格") && n.contains("合计台数")),
        "相加必须出声：{:?}",
        d.notes
    );
}

// round 590：清单的「合计 / 小计 / 税金」和重复表头不是物料。
// 以前它们被归进「另需采购」，客户看到会以为还要去别家买一台「合计」；
// 页脚行还带着合计数，一旦被当设备就会把 20 台当型号去配。
#[test]
fn summary_and_header_rows_do_not_become_procurement_items() {
    let t = vec![Table {
        rows: rows(&[
            &["序号", "名称", "项目特征", "单位", "数量", "单价", "合价"],
            &["1", "24口接入交换机", "24个千兆电口", "台", "16", "3200", "51200"],
            &["2", "48口接入交换机", "48个千兆电口", "台", "4", "6800", "27200"],
            &["", "合计", "", "", "20", "", "78400"],
            &["", "小计", "", "", "", "", "78400"],
            &["", "税金（6%）", "", "", "", "", "4704"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let names: Vec<&str> = d.models.iter().filter_map(|m| m.model.as_deref()).collect();
    assert_eq!(names, vec!["24口接入交换机", "48口接入交换机"], "只留两行设备：{:?}", d.models);
    let (json, _n) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let oos: Vec<&str> = v["out_of_scope"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str()).collect())
        .unwrap_or_default();
    assert!(oos.is_empty(), "合计/小计/税金/表头都不该进另需采购：{oos:?}");
    assert_eq!(v["lines"].as_array().unwrap().len(), 2, "需求 JSON 也是两层：{v}");
}

// round 591：短特征格里「24个千兆电口，4个千兆光口」两个指标都要进硬约束。
// 以前这格只够当「参数名格」，系统拿右边的数量（16）当值 → 冒一条「同时命中多个槽位」的假待办，
// 真正的 4 个光口整条丢掉：客户要 4 光口，引擎会按只有电口的机型配。
#[test]
fn short_feature_cell_keeps_every_stated_port_count() {
    let t = vec![Table {
        rows: rows(&[
            &["序号", "名称", "项目特征", "单位", "数量"],
            &["1", "24口接入交换机", "24个千兆电口，4个千兆光口", "台", "16"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, _n) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let hard = v["lines"][0]["hard"].as_array().expect("要有硬约束").clone();
    let get = |slot: &str| {
        hard.iter()
            .find(|h| h["slot"].as_str() == Some(slot))
            .and_then(|h| h["at_least"].as_f64())
    };
    assert_eq!(get("copper_ports"), Some(24.0), "电口 24：{hard:?}");
    assert_eq!(get("fiber_ports"), Some(4.0), "光口 4 不许丢：{hard:?}");
    let notes = v["parse_notes"].as_array().unwrap();
    assert!(
        !notes.iter().any(|n| n.as_str().unwrap_or("").contains("认不准")),
        "这行参数很清楚，不该报认不准：{notes:?}"
    );
}

// round 592：整十/整百台数不许被腰斩。原来数量格无条件去掉尾部 0，
// 「10」读成「1」、「100」读成「1」——10 台交换机按 1 台报价，而且不出声。
#[test]
fn quantities_ending_in_zero_keep_their_value() {
    let t = vec![Table {
        rows: rows(&[
            &["序号", "名称", "单位", "数量"],
            &["1", "24口接入交换机", "台", "10"],
            &["2", "8口接入交换机", "台", "100"],
            &["3", "5口接入交换机", "台", "5.00"],
            &["4", "16口接入交换机", "台", "20.000"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let qty: Vec<(String, String)> = d
        .models
        .iter()
        .map(|m| (m.model.clone().unwrap_or_default(), m.qty.clone().unwrap_or_default()))
        .collect();
    let get = |name: &str| {
        qty.iter()
            .find(|(n, _)| n == name)
            .map(|(_, q)| q.clone())
            .unwrap_or_default()
    };
    assert_eq!(get("24口接入交换机"), "10", "10 不能变 1：{qty:?}");
    assert_eq!(get("8口接入交换机"), "100", "100 不能变 1：{qty:?}");
    assert_eq!(get("5口接入交换机"), "5", "5.00 要读成 5：{qty:?}");
    assert_eq!(get("16口接入交换机"), "20", "20.000 要读成 20：{qty:?}");
}

// round 593：「规格型号」列里的 `SW-24G4SFP` 不许被当成参数名。
// 型号里的 `SFP` 只是子串，原来会拿右边的数量（10）当值 → 硬约束「≥10 个光口」，
// 10 台普通接入交换机会被逼成 10 光口的贵机型，而且提示写着「认不准」。
#[test]
fn model_column_is_not_read_as_port_param_name() {
    let t = vec![Table {
        rows: rows(&[
            &["序号", "名称", "规格型号", "单位", "数量"],
            &["1", "接入交换机", "SW-24G4SFP", "台", "10"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, _n) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let hard = v["lines"][0]["hard"].as_array().cloned().unwrap_or_default();
    assert!(hard.is_empty(), "型号不能变成端口硬约束：{hard:?}");
    assert_eq!(v["lines"][0]["qty"].as_i64(), Some(10), "台数照读：{v}");
    let why: Vec<String> = d
        .models
        .iter()
        .flat_map(|m| m.unresolved.iter().cloned())
        .collect();
    assert!(
        why.iter().any(|w| w.contains("只给了型号")),
        "要说清「没写参数」，别说「认不准」：{why:?}"
    );
}

// round 594：没读到参数时不许说「拒答/无法归槽」又给出两个价位。
// 以前那句「整份文档没有任何参数名+值结构，无法归槽」后面照样出价 800 元和 15030 元，
// 客户看到「10 台接入交换机」被报成 8 口机还以为是省了钱。
#[test]
fn no_spec_table_says_prices_are_reference_only_instead_of_refusing() {
    let t = vec![Table {
        rows: rows(&[
            &["序号", "名称", "规格型号", "单位", "数量"],
            &["1", "接入交换机", "SW-24G4SFP", "台", "10"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, _n) = to_demand_json(std::path::Path::new("清单.xlsx"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let notes: Vec<String> = v["parse_notes"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let joined = notes.join("\n");
    assert!(joined.contains("价格仅供参考"), "要说清价格只是参考：{joined}");
    assert!(!joined.contains("无法归槽"), "既然还出价，就不能说无法归槽：{joined}");
    assert!(!joined.contains("已跳过"), "层建出来了，不能说已跳过：{joined}");
}

// M3 第 1 项（D-626）：本地 Tesseract 图片 OCR 只出原始文本，不重建单元格结构；
// 图片 / 扫描件一律按「无表格结构」报缺口，不许假装认出了表格（R-21）。
#[test]
fn ocr_text_is_unstructured_refusal_not_auto_structured() {
    use ictwb_ingest::doc::{ocr_unstructured_demand, to_demand_json};
    let d = ocr_unstructured_demand("交换机 2 台\n24 个千兆电口\n");
    assert!(d.models.is_empty(), "OCR 原文不许自动建层：{:?}", d.models);
    assert!(d.refused, "没有表格结构必须整份 C 档");
    let joined = d.notes.join("\n");
    assert!(joined.contains("未重建单元格"), "要说清没重建结构：{joined}");
    assert!(joined.contains("没有可归槽的表格结构"), "{joined}");
    assert!(joined.contains(NO_HEAD_TABLE), "{joined}");
    assert!(joined.contains("设备照片/拓扑图"), "要排除照片/拓扑图自动结构化：{joined}");
    let (json, _) = to_demand_json(std::path::Path::new("图片.png"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["lines"].as_array().map(|a| a.len()), Some(0), "OCR 路径不能自动出层：{v}");
    let pn = v["parse_notes"].to_string();
    assert!(pn.contains("未重建单元格"), "{pn}");
}

#[test]
fn ocr_image_fixture_reads_text_but_refuses_structure() {
    use ictwb_ingest::doc::ocr_image_document;
    use ictwb_ingest::ocr;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ocr/scan-sample.png");
    let bin = ocr::tesseract_bin();
    let probe = std::process::Command::new(&bin).arg("--list-langs").output();
    let Ok(out) = probe else {
        eprintln!("跳过本地 Tesseract 实测：本机没有 tesseract（{}）", bin.display());
        return;
    };
    let langs = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !langs.contains("chi_sim") || !langs.contains("eng") {
        eprintln!("跳过本地 Tesseract 实测：缺 chi_sim/eng 语言包（{langs}）");
        return;
    }
    let got = ocr_image_document(&fixture).expect("夹具图应能被本地 Tesseract 识别");
    assert!(got.demand.refused && got.demand.models.is_empty(), "只能当原始文本，不能自动建层");
    assert!(got.text.contains("交换机"), "应识别出中性文字：{:?}", got.text);
    assert!(got.demand.notes.iter().any(|n| n.contains("未重建单元格")), "{:?}", got.demand.notes);
}


// D-765：扫描 PDF 命中 AnyDoc NeedsOcr 后，整份逐页用 hayro 纯 Rust 栅格化
// + 本地 Tesseract OCR，只出原文、整份 C 档 E_NO_HEAD_TABLE；不自动建层、不出价。
#[test]
fn scan_pdf_rasterizes_in_memory_and_refuses_structure() {
    use ictwb_ingest::doc::{ocr_pdf_document, to_demand_json};
    use ictwb_ingest::ocr;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ocr/scan-sample.pdf");
    assert!(fixture.is_file(), "缺少中性扫描 PDF 夹具：{}", fixture.display());
    let mut pages = Vec::new();
    let count = ocr::with_rasterized_pdf_pages(&fixture, |no, png| {
        assert_eq!(no, 1);
        pages.push(png.to_vec());
        Ok(())
    })
    .expect("hayro 应能栅格化夹具 PDF");
    assert_eq!(count, 1, "夹具是 1 页纯图片 PDF");
    assert_eq!(pages.len(), 1);
    assert!(pages[0].starts_with(b"\x89PNG\r\n\x1a\n"), "页图应是内存 PNG");

    let bin = ocr::tesseract_bin();
    let probe = std::process::Command::new(&bin).arg("--list-langs").output();
    let Ok(out) = probe else {
        eprintln!("跳过本地 Tesseract 实测：本机没有 tesseract（{}）", bin.display());
        return;
    };
    let langs = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !langs.contains("chi_sim") || !langs.contains("eng") {
        eprintln!("跳过本地 Tesseract 实测：缺 chi_sim/eng 语言包（{langs}）");
        return;
    }
    let got = ocr_pdf_document(&fixture).expect("扫描 PDF 应能栅格化并 OCR");
    assert!(got.demand.refused && got.demand.models.is_empty(), "只能当原始文本，不能自动建层");
    assert!(got.text.contains("交换机"), "应识别出中性文字：{:?}", got.text);
    let joined = got.demand.notes.join("\n");
    assert!(joined.contains("逐页栅格化"), "要说清走了逐页栅格化：{joined}");
    assert!(joined.contains("未重建单元格"), "要说清没重建结构：{joined}");
    assert!(joined.contains(NO_HEAD_TABLE), "必须带 C 档码：{joined}");
    let (json, _) = to_demand_json(&fixture, &got.demand);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["lines"].as_array().map(|a| a.len()), Some(0), "扫描 PDF 不能自动出层：{v}");
    assert!(v["parse_notes"].to_string().contains(NO_HEAD_TABLE), "{v}");
}

#[test]
fn scan_pdf_multipage_rasterizes_each_page_and_refuses_structure() {
    use ictwb_ingest::doc::{ocr_pdf_document, to_demand_json};
    use ictwb_ingest::ocr;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ocr/scan-sample-2p.pdf");
    assert!(fixture.is_file(), "缺少 2 页中性扫描 PDF 夹具：{}", fixture.display());

    let mut page_sizes = Vec::new();
    let count = ocr::with_rasterized_pdf_pages(&fixture, |no, png| {
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "第 {no} 页应是内存 PNG");
        page_sizes.push((no, png.len()));
        Ok(())
    })
    .expect("hayro 应能逐页栅格化 2 页夹具");
    assert_eq!(count, 2, "夹具是 2 页纯图片 PDF");
    assert_eq!(page_sizes.iter().map(|(n, _)| *n).collect::<Vec<_>>(), vec![1, 2]);

    let bin = ocr::tesseract_bin();
    let probe = std::process::Command::new(&bin).arg("--list-langs").output();
    let Ok(out) = probe else {
        eprintln!("跳过本地 Tesseract 实测：本机没有 tesseract（{}）", bin.display());
        return;
    };
    let langs = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !langs.contains("chi_sim") || !langs.contains("eng") {
        eprintln!("跳过本地 Tesseract 实测：缺 chi_sim/eng 语言包（{langs}）");
        return;
    }
    let got = ocr_pdf_document(&fixture).expect("2 页扫描 PDF 应能逐页栅格化并 OCR");
    assert!(got.demand.refused && got.demand.models.is_empty(), "只能当原始文本，不能自动建层");
    assert!(
        got.text.matches("交换机").count() >= 2,
        "两页原文都应进 OCR 文本：{:?}",
        got.text
    );
    let joined = got.demand.notes.join("\n");
    assert!(joined.contains("逐页栅格化（2 页"), "要写清逐页页数：{joined}");
    assert!(joined.contains("未重建单元格"), "要说清没重建结构：{joined}");
    assert!(joined.contains(NO_HEAD_TABLE), "必须带 C 档码：{joined}");
    let (json, _) = to_demand_json(&fixture, &got.demand);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["lines"].as_array().map(|a| a.len()), Some(0), "多页扫描 PDF 不能自动出层：{v}");
    assert!(v["parse_notes"].to_string().contains(NO_HEAD_TABLE), "{v}");
}

#[test]
fn scan_pdf_missing_tesseract_is_explicit_error() {
    use ictwb_ingest::doc::ocr_pdf_document_with_bin;
    use ictwb_ingest::ocr::OcrError;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/ocr/scan-sample.pdf");
    let e = ocr_pdf_document_with_bin(&fixture, std::path::Path::new("/no/such/ictwb-tesseract"))
        .expect_err("缺本地 Tesseract 必须明确报错");
    assert!(matches!(e, OcrError::Unavailable { .. }), "{e:?}");
    let msg = e.to_string();
    assert!(msg.contains("找不到或无法启动本地 Tesseract"), "{msg}");
    assert!(msg.contains("不会改用云端 OCR"), "{msg}");
}

#[test]
fn short_feature_cell_still_marks_managed_and_industrial() {
    let t = vec![Table {
        rows: rows(&[
            &["序号", "名称", "单位", "数量", "项目特征"],
            &["1", "接入交换机", "台", "1", "支持VLAN，24个千兆电口"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, _) = to_demand_json(std::path::Path::new("中性清单.csv"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["lines"][0]["managed_only"], true, "短特征格里的 VLAN 也要锁网管：{v}");

    let t = vec![Table {
        rows: rows(&[
            &["序号", "名称", "单位", "数量", "项目特征"],
            &["1", "接入交换机", "台", "1", "工业级，8个千兆电口"],
        ]),
    }];
    let d = tables_to_demand(&t);
    let (json, _) = to_demand_json(std::path::Path::new("中性清单.csv"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["lines"][0]["industrial_only"], true, "短特征格里的工业级也要锁工业池：{v}");
}

#[test]
fn ocr_observations_rebuild_headless_table_and_slots() {
    use ictwb_ingest::doc::{reconstruct_ocr_table, tables_to_demand};
    use ictwb_ingest::ocr::OcrObservation;
    let o = |left: f32, top: f32, text: &str| OcrObservation {
        left,
        top,
        width: 40.0,
        height: 14.0,
        confidence: 0.9,
        text: text.to_string(),
    };
    let obs = vec![
        o(9.0, 22.0, "6"), o(37.0, 21.0, "AP"), o(193.0, 20.0, "高密广覆盖AP组网吸顶POE供电"),
        o(690.0, 20.0, "台"), o(750.0, 19.0, "17.00"),
        o(9.0, 70.0, "7"), o(37.0, 67.0, "POE交换机/AP"),
        o(190.0, 67.0, "4FSP+24千兆电口370W动率/网管交換机"),
        o(690.0, 67.0, "台"), o(752.0, 67.0, "1.00"),
        o(9.0, 116.0, "8"), o(37.0, 114.0, "AC控制器"),
        o(190.0, 114.0, "2.5G路由器ac管理AI多业务AI分析"),
        o(689.0, 114.0, "台"), o(752.0, 114.0, "1.00"),
    ];
    let table = reconstruct_ocr_table(&obs).expect("三行五列应能重建");
    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.rows[1][1], "POE交换机/AP");
    assert!(table.rows[1][2].contains("4SFP") && table.rows[1][2].contains("370W功率"));
    let d = tables_to_demand(&[table]);
    assert!(!d.refused, "重建后应进入归槽，不能整份拒答：{d:?}");
    let (json, _) = to_demand_json(std::path::Path::new("7563.png"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let lines = v["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 3, "{v}");
    assert_eq!(lines[0]["class"], "ap");
    assert_eq!(lines[0]["qty"], 17);
    assert_eq!(lines[1]["class"], "switch", "交换机/AP 优先按交换机：{v}");
    assert_eq!(lines[1]["qty"], 1);
    let hard = lines[1]["hard"].as_array().unwrap();
    let has = |slot: &str, n: f64| hard.iter().any(|h| h["slot"] == slot && h["at_least"] == n);
    assert!(has("copper_ports", 24.0), "{v}");
    assert!(has("fiber_ports", 4.0), "{v}");
    assert!(has("poe_budget_w", 370.0), "{v}");
    assert_eq!(lines[2]["class"], "gateway", "名称 AC控制器、规格 2.5G路由器 应按路由器成层：{v}");
    assert_eq!(lines[2]["label"], "路由器");
    assert_eq!(lines[2]["qty"], 1);
    assert_eq!(lines[2]["managed_only"], true, "AI 多业务 / AI 分析视同网管功能：{v}");
    let gw_hard = lines[2]["hard"].as_array().unwrap();
    assert!(
        gw_hard.iter().any(|h| h["slot"] == "copper_2_5g_ports" && h["at_least"] == 1.0),
        "2.5G 路由器至少 1 个 2.5G 电口：{v}"
    );
}

#[test]
fn ocr_merged_single_row_spec_table_is_reconstructed_and_slotted() {
    use ictwb_ingest::doc::{reconstruct_ocr_table, tables_to_demand};
    use ictwb_ingest::ocr::OcrObservation;
    let o = |left: f32, top: f32, width: f32, height: f32, text: &str| OcrObservation {
        left,
        top,
        width,
        height,
        confidence: 0.99,
        text: text.to_string(),
    };
    // 用户 2026-12-23 截图：左侧合并单元格设备名，右侧多行规格（繁体 + 英文）。
    let obs = vec![
        o(117.0, 1.0, 171.0, 22.0, "8埠以上 2.5G Managed"),
        o(117.0, 27.0, 50.0, 21.0, "Switch"),
        o(151.0, 54.8, 139.0, 15.3, "支援 802.1Q VLAN"),
        o(152.0, 80.5, 117.0, 14.1, "支援 Port VLAN"),
        o(5.0, 93.6, 106.0, 14.7, "管理型交換器"),
        o(152.0, 103.0, 83.0, 21.0, "支援 Trunk"),
        o(152.0, 131.6, 156.0, 14.7, "支援鏈路聚合(LACP)"),
        o(152.0, 153.0, 151.0, 22.0, "支援 DHCP Snooping"),
        o(152.0, 182.1, 113.0, 14.7, "支援 STP/RSTP"),
    ];
    let table = reconstruct_ocr_table(&obs).expect("合并单元格单行规格表应能重建");
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows[0][0], "管理型交换机", "繁体设备名要归一：{table:?}");
    let detail = &table.rows[0][1];
    assert!(detail.contains("8口以上"), "埠→口：{detail}");
    assert!(detail.contains("2.5G Managed Switch"), "{detail}");
    assert!(detail.contains("802.1Q VLAN") && detail.contains("STP/RSTP"), "{detail}");

    let d = tables_to_demand(&[table]);
    assert!(!d.refused, "重建后不能整份拒答：{d:?}");
    assert_eq!(d.models.len(), 1);
    let (json, _) = to_demand_json(std::path::Path::new("spec.jpg"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let line = &v["lines"][0];
    assert_eq!(line["class"], "switch");
    assert_eq!(line["label"], "管理型交换机");
    assert_eq!(line["managed_only"], true);
    let hard = line["hard"].as_array().unwrap();
    let has = |slot: &str, n: f64| hard.iter().any(|h| h["slot"] == slot && h["at_least"] == n);
    assert!(has("copper_ports", 8.0), "{v}");
    assert!(has("copper_2_5g_ports", 8.0), "{v}");
    let expect = line["expect"].as_array().unwrap();
    let has_soft = |slot: &str, n: f64| expect.iter().any(|h| h["slot"] == slot && h["demand"] == n);
    for slot in ["ieee8021q_vlan", "port_vlan", "trunk", "lacp", "dhcp_snooping", "stp", "rstp"] {
        assert!(has_soft(slot, 1.0), "截图写明的 {slot} 应进入软约束：{v}");
        assert!(!has(slot, 1.0), "{slot} 不得再混进硬约束：{v}");
    }
}

#[test]
fn negative_feature_wording_does_not_create_soft_constraint() {
    use ictwb_ingest::doc::tables_to_demand;
    let table = ictwb_ingest::doc::Table {
        rows: vec![vec![
            "管理型交换机".to_string(),
            "8口以上 2.5G Managed Switch，不支持 LACP，不支持 Port VLAN，不支持 Trunk".to_string(),
        ]],
    };
    let d = tables_to_demand(&[table]);
    let (json, _) = to_demand_json(std::path::Path::new("spec.jpg"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let expect = v["lines"][0]["expect"].as_array().unwrap();
    for slot in ["lacp", "port_vlan", "trunk"] {
        assert!(!expect.iter().any(|h| h["slot"] == slot), "否定的 {slot} 不能变成支持软约束：{v}");
    }
}

#[test]
fn ocr_non_device_caption_is_not_forced_into_table() {
    use ictwb_ingest::doc::reconstruct_ocr_table;
    use ictwb_ingest::ocr::OcrObservation;
    let o = |left: f32, top: f32, text: &str| OcrObservation {
        left,
        top,
        width: 90.0,
        height: 15.0,
        confidence: 0.99,
        text: text.to_string(),
    };
    let obs = vec![
        o(5.0, 50.0, "注意"),
        o(150.0, 10.0, "机房重地"),
        o(150.0, 40.0, "请勿随意触碰"),
        o(150.0, 70.0, "设备正在运行"),
    ];
    assert!(reconstruct_ocr_table(&obs).is_none(), "普通说明文字不能硬配成表格");
}

// D-900：用户 2026-12-23 在「官网参数归类与引擎约束盘点」中选定的官网参数，
// 必须按 O 列选择落 hard / expect，并能在无头参数表中按完整参数名归槽。
#[test]
fn selected_official_params_land_in_hard_or_soft_by_user_choice() {
    let t = rows(&[
        &["交换机", "IPTV", "支持"],
        &["交换机", "最大用户数量", "500"],
        &["交换机", "推荐桥接距离", "5km"],
    ]);
    let out = infer_headerless(&t);
    let slot = |s: &str| out.iter().find(|x| x.slot == Some(s)).unwrap_or_else(|| panic!("{s} 要归槽：{out:?}"));
    assert_eq!(slot("cap_p0977").value, "1", "IPTV 支持→1");
    assert_eq!(slot("cap_p1324").value, "500", "最大用户数量要保留数值");
    assert_eq!(slot("cap_p2757").value, "5000", "5km 要换算成米");
    let d = tables_to_demand(&[Table { rows: t }]);
    let (json, _n) = to_demand_json(std::path::Path::new("逐项参数.csv"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let line = &v["lines"][0];
    let hard = line["hard"].as_array().cloned().unwrap_or_default();
    let expect = line["expect"].as_array().cloned().unwrap_or_default();
    assert!(hard.iter().any(|x| x["slot"] == "cap_p0977" && x["at_least"] == 1.0), "IPTV 按硬约束落：{hard:?}");
    assert!(hard.iter().any(|x| x["slot"] == "cap_p2757" && x["at_least"] == 5000.0), "桥接距离按硬约束落：{hard:?}");
    assert!(expect.iter().any(|x| x["slot"] == "cap_p1324" && x["demand"] == 500.0), "最大用户数量按软约束落：{expect:?}");
}

#[test]
fn selected_param_longer_alias_wins_over_short_overlap() {
    // 「双线IPTV方案」不能因为包含 IPTV 而命中两个槽位。
    let t = rows(&[&["网关", "双线IPTV方案", "支持"], &["网关", "最大VLAN数量", "4094"]]);
    let out = infer_headerless(&t);
    assert!(out.iter().any(|x| x.slot == Some("cap_p3603")), "双线IPTV方案应精确命中 cap_p3603：{out:?}");
    assert!(out.iter().any(|x| x.slot == Some("cap_p3683")), "最大VLAN数量应精确命中 cap_p3683：{out:?}");
    assert!(out.iter().all(|x| x.grade == Grade::Auto), "精确长别名不应转人工：{out:?}");
}

// D-900 修正（R-30 复核 P0-1）：既有参数槽位优先，选定参数只做整格精确兜底。
#[test]
fn existing_aliases_keep_priority_over_selected_params() {
    let t = rows(&[
        &["AP", "最大整机带终端数", "64"],
        &["AP", "无线速率", "300Mbps"],
        &["交换机", "千兆SFP", "4"],
        &["交换机", "万兆SFP", "4"],
        &["交换机", "2.5G光口", "4"],
        &["交换机", "100G光口", "2"],
        &["交换机", "推荐交换容量", "34Gbps"],
        &["交换机", "支持终端数量", "100"],
        &["交换机", "分光口数", "8"],
    ]);
    let out = infer_headerless(&t);
    let find = |slot: &str| out.iter().find(|x| x.slot == Some(slot)).unwrap_or_else(|| panic!("{slot} 要保留：{out:?}"));
    assert_eq!(find("client_capacity").value, "64", "最大整机带终端数保留 client_capacity：{out:?}");
    assert_eq!(find("wifi_rate_mbps").value, "300", "无线速率保留 wifi_rate_mbps：{out:?}");
    assert_eq!(find("fiber_ports").value, "4", "千兆SFP/万兆SFP/2.5G光口/100G光口保留 fiber_ports：{out:?}");
    assert_eq!(find("switch_capacity_gbps").value, "34", "推荐交换容量保留 switch_capacity_gbps：{out:?}");
    assert!(out.iter().all(|x| x.slot != Some("cap_p4239")), "不应抢占 cap_p4239：{out:?}");
    assert!(out.iter().all(|x| x.slot != Some("cap_p4276")), "不应抢占 cap_p4276：{out:?}");
    assert!(out.iter().all(|x| x.slot != Some("cap_p4250")), "不应抢占 cap_p4250：{out:?}");
}

#[test]
fn unselected_parameter_name_is_not_captured_by_short_selected_alias() {
    let t = rows(&[&["交换机", "电源功率", "150W"]]);
    let out = infer_headerless(&t);
    assert!(out.iter().all(|x| x.slot != Some("cap_p4291")), "「电源功率」不能被「电源」硬抢：{out:?}");
}

#[test]
fn minimal_managed_poe_rows_become_managed_and_poe_hard_requirements() {
    let t = Table {
        rows: rows(&[
            &["序号", "名称", "项目特征", "单位", "数量"],
            &[
                "RD04.4",
                "24口POE千兆交换机",
                "极简管理交换机，交换容量：52Gbps，包转发率：38.8Mpps，24个10/100/1000Mbps自适应电口(支持POE/POE+，整机PoE最大输出功率370W，单端口最大输出功率35W)，2个SFP千兆光口；支持广播风暴抑制、MAC地址过滤、端口限速等功能",
                "台",
                "18",
            ],
            &[
                "RD04.9",
                "24口非管理交换机",
                "非管理型交换机，24个千兆电口，交换容量52Gbps",
                "台",
                "2",
            ],
        ]),
    };
    let d = tables_to_demand(&[t]);
    let (json, _) = to_demand_json(std::path::Path::new("t.xls"), &d);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let lines = v["lines"].as_array().unwrap();
    let poe_line = lines.iter().find(|l| l["label"] == "24口POE千兆交换机").unwrap();
    assert_eq!(poe_line["managed_only"], true, "「极简管理交换机」要识别为管理型：{poe_line}");
    let hard = poe_line["hard"].as_array().unwrap();
    assert!(hard.iter().any(|r| r["slot"] == "poe" && r["at_least"] == 1), "明确写 POE 要成硬约束：{hard:?}");
    assert!(hard.iter().any(|r| r["slot"] == "poe_budget_w" && r["at_least"].as_f64() == Some(370.0)), "整机PoE最大输出功率370W 要归槽：{hard:?}");
    let non_managed = lines.iter().find(|l| l["label"] == "24口非管理交换机").unwrap();
    assert_eq!(non_managed["managed_only"], false, "非管理型不能被当成管理要求：{non_managed}");
}
