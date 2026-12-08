//! 补参提问的铁律护栏（D-422 / plans/038）。
//!
//! 这里守的不是「代码能不能跑」，而是「会不会又去问客户参数名」——这是用户明确的抱怨点。

use ictwb_ingest::ask::{AskFlow, Basis, SizeInput};

/// 客户看不懂、也不该由客户回答的参数名。问题文案里出现任何一个就算违规。
const FORBIDDEN_WORDS: [&str; 10] = [
    "端口数", "PoE", "上联", "光纤", "预算", "带宽", "介质", "电口", "光口", "速率",
];

#[test]
fn builtin_flow_loads() {
    let f = AskFlow::builtin();
    assert!(f.questions.len() >= 6, "L1 场景问题至少 6 题");
    assert_eq!(f.max_questions, 3, "一次最多问 3 题");
}

#[test]
fn no_question_ever_mentions_a_parameter_name() {
    let f = AskFlow::builtin();
    for q in &f.questions {
        for w in FORBIDDEN_WORDS {
            assert!(
                !q.text.contains(w),
                "问题 `{}` 的文案 `{}` 出现了参数名 `{w}`——客户答不了这个",
                q.id,
                q.text
            );
        }
        for o in &q.options {
            for w in FORBIDDEN_WORDS {
                assert!(!o.label.contains(w), "选项 `{}` 出现了参数名 `{w}`", o.label);
            }
        }
    }
}

#[test]
fn plan_is_capped_and_sorted() {
    let f = AskFlow::builtin();
    let missing = [
        "scene", "copper_ports", "need_wireless", "poe", "fiber_ports", "need_sdwan",
    ];
    let plan = f.plan(&missing);
    assert!(plan.len() <= f.max_questions, "不得超过上限");
    assert!(!plan.is_empty(), "有缺口就该出题");
    // 命中多的排前面
    let head_hits = plan[0].fills.iter().filter(|x| missing.contains(&x.as_str())).count();
    assert!(head_hits >= 1, "首题至少要命中一个缺口");
}

#[test]
fn only_asks_about_real_gaps() {
    let f = AskFlow::builtin();
    // 只缺 need_sdwan，就不该问「什么场所」
    let plan = f.plan(&["need_sdwan"]);
    assert_eq!(plan.len(), 1, "只缺一个槽位只出一题");
    assert_eq!(plan[0].id, "q_sites");
}

#[test]
fn choice_answers_are_marked_as_answered() {
    let f = AskFlow::builtin();
    let vals = f.apply_choice("q_place", "office");
    assert_eq!(vals.len(), 1);
    assert_eq!(vals[0].slot, "scene");
    assert_eq!(vals[0].value, "office");
    assert!(matches!(&vals[0].basis, Basis::Answered { question } if question == "q_place"));
}

#[test]
fn copper_ports_is_derived_not_asked() {
    let f = AskFlow::builtin();
    let (n, why) = f
        .derive_copper_ports("office", SizeInput::Rooms(8))
        .expect("办公室 8 间房应能推出");
    // 办公室每间 2 点 × 8 间 × 1.2 富余 = 19.2 → 20
    assert_eq!(n, 20, "推导值不符合草案常数");
    assert!(why.contains("office"), "推导说明要能解释依据：{why}");
}

#[test]
fn unknown_size_yields_nothing_rather_than_zero() {
    let f = AskFlow::builtin();
    assert!(
        f.derive_copper_ports("office", SizeInput::Sqm(0.0)).is_none(),
        "零规模不得推出 0 个口当答案"
    );
}

#[test]
fn unanswerable_gaps_become_explicit_assumptions() {
    let f = AskFlow::builtin();
    let vals = f.assume_for(&["scene", "form"]);
    assert_eq!(vals.len(), 2);
    for v in &vals {
        assert!(
            matches!(&v.basis, Basis::Assumed { .. }),
            "答不出必须是 Assumed，不能冒充客户答的"
        );
    }
}

#[test]
fn scene_values_match_demand_schema() {
    // 与 contracts/demand-schema.yaml 的 scene 枚举一致，避免两边各写一套
    let f = AskFlow::builtin();
    let allow = [
        "residential", "office", "school", "hotel", "mall", "factory", "campus", "other",
    ];
    let q = f.questions.iter().find(|q| q.id == "q_place").unwrap();
    for o in &q.options {
        assert!(allow.contains(&o.value.as_str()), "场景值 `{}` 不在 demand-schema 枚举里", o.value);
    }
}
