#!/usr/bin/env python3
"""D-878 外部 CLI 可选语义解析门禁。

检查：默认关闭 + 同意门禁、R-16 脱敏边界、非数字防幻觉、多分支统一 evidence/数字校验、
回退留痕、缓存口径、WorkBuddy 登录预检、无直连 HTTP/凭据、契约/AGENTS/FFI 文案一致、
UI 契约与 B 版引导文案一致、应用包内不随包第三方 CLI；并运行 B1–B5 Rust 向量测试（A 版已删除，仅 B 单壳）。

用法：
  python3 scripts/check_external_cli.py            # 静态检查 + 运行 Rust 复核向量
  python3 scripts/check_external_cli.py --self-test # 门禁自检（正例通过、逐项变异必红）
"""
from __future__ import annotations

import argparse
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def read(rel: str) -> str:
    p = ROOT / rel
    return p.read_text(encoding="utf-8", errors="replace") if p.exists() else ""


def check_core(ext: str, contract: str, ffi: str, svelte: str, tauri: str, agents: str, tr: str, pp: str, sem: str) -> list[str]:
    errors: list[str] = []

    def need(text: str, needle: str, label: str) -> None:
        if needle not in text:
            errors.append(f"{label} 缺少：{needle}")

    # 默认关闭 + 同意门禁
    need(ext, "Self { enabled: false, consent: false", "external_cli.rs 默认关闭")
    need(ext, "self.enabled\n            && self.consent", "external_cli.rs active 门禁") if "self.enabled\n            && self.consent" in ext else None
    if "enabled\n            && self.consent" not in ext and "enabled && self.consent" not in ext:
        errors.append("external_cli.rs active 未要求 enabled && consent")
    need(ext, "provider == PROVIDER_DOUBAO", "external_cli.rs provider 分支")
    # 脱敏（P0-1）
    for kw in ["[金额]", "[电话]", "[证件]", "[客户]", "match_phone", "match_id", "is_cn_num", "万元"]:
        need(ext, kw, "external_cli.rs 脱敏")
    if "len == 18" in ext and "is_id18" in ext:
        errors.append("external_cli.rs 仍残留旧版 18 位纯数字证件判断")
    # 非数字防幻觉 + 多分支统一校验（P0-2 / P1-1）
    need(ext, "pub fn ungrounded_terms", "external_cli.rs 词项核对")
    need(ext, "ungrounded_terms(sanitized, &ex.normalized_text)", "external_cli.rs 词项核对调用")
    need(ext, "if kept_evidence.is_empty()", "external_cli.rs evidence 统一校验")
    need(ext, "if ex.intent == \"multi_site_cctv\"", "external_cli.rs 多门店 intent 校验")
    need(ext, "if ex.intent == \"cross_site_cctv\"", "external_cli.rs 跨城 intent 校验")
    for term in ["PoE", "千兆", "万兆", "三层", "网管", "光口", "电口", "面板", "工业级", "SD-WAN"]:
        need(ext, f'("{term}"', "external_cli.rs 词表")
    # 回退留痕（P0-3）
    need(tr, "join_external_line", "text_request.rs 外部回退行合并")
    need(tr, "normalization_line: forced_external_line", "text_request.rs 规则成功携带回退行")
    need(tr, "cached_forced_external_outcome", "text_request.rs 带补充说明缓存复用")
    # 缓存（P1-2）
    need(tr, "text.trim().to_string()", "text_request.rs 缓存 key trim")
    need(tr, "cached_text == text.trim()", "text_request.rs 缓存命中 trim")
    need(tr, "clear_forced_external_cache();", "text_request.rs 改文本清缓存")
    need(pp, "cached_forced_external_outcome(text)", "plan_preview.rs 补充说明复用外部口径")
    need(tr, "clear_forced_external_cache();", "text_request.rs Force 入口清缓存")
    need(ext, "ungrounded_number_bindings", "external_cli.rs 数字角色绑定")
    # 第三轮：报价/预算脱敏语境、显式客户标签、过遮保护、同义词语境、个→台/端口
    need(ext, '["预算", "报价", "总价", "单价", "成本价", "成本", "售价", "价格", "合同价", "金额", "费用", "要花", "总花费"]', "external_cli.rs 金额语境")
    need(ext, '["带机量", "像素", "台", "口", "路", "家", "个", "层", "间", "摄像头", "摄像", "监控", "交换机", "网关", "路由", "设备", "电脑", "门禁", "服务器"]', "external_cli.rs 金额窗口排除带机量/像素/设备名词")
    need(ext, 'part.ends_with("人民币")', "external_cli.rs 人民币金额语境")
    need(ext, '"建设单位", "甲方", "乙方", "客户"', "external_cli.rs 客户标签")
    need(ext, "demand_at_start", "external_cli.rs 标签过遮保护")
    # 第四轮 M7/M9：数字/中文数字按量词识别需求，无标点公司/姓名后按需求词切出
    need(ext, "let measure = |c: char| matches!", "external_cli.rs 数字按量词识别需求")
    need(ext, '"帮我配", "帮忙配", "帮我们", "帮忙", "帮配", "请帮", "需要"', "external_cli.rs 标签值需求词边界")
    need(ext, 'let strong = ["帮我配", "帮忙配"', "external_cli.rs 需求强动词表")
    need(ext, '"求购", "订购", "定购", "我想", "预算", "采购", "购买", "配置", "部署", "安装", "新增", "扩容"]', "external_cli.rs 需求动词覆盖")
    need(ext, "let company_suffix_at = |idx: usize| -> Option<usize>", "external_cli.rs 标签值公司后缀")
    need(ext, "let unit_followed_by_demand = |measure_idx: usize| -> bool", "external_cli.rs 数字量词后需设备/需求名词")
    # 第四轮 M10/M11：AC 在前支持冒号/共/数量，SD-WAN 需双地点或总部分支，个千兆口按台
    need(ext, '["一共", "共有", "总共", "需要", "共", "有", "要", "需", "带", "含"]', "external_cli.rs AC 数量前介词")
    need(ext, 'c.contains("总部")\n        && (c.contains("分支") || c.contains("分公司"))', "external_cli.rs SD-WAN 总部分支双条件")
    need(ext, 'let multi_keywords = ["跨城", "异地", "两个办公"', "external_cli.rs SD-WAN 跨地点语境")
    need(ext, '"交换机", "ap", "路由器", "网关"', "external_cli.rs 个口后设备名")
    need(ext, 'let kou_is_count = port_type && device_after_kou && !preceded_by_count_unit;', "external_cli.rs 个千兆口/电口/SFP口按台")
    need(ext, 'let cross_pair = if let Some(pos) = net_pos {', "external_cli.rs SD-WAN 跨城地点对语境")
    need(ext, '["监控", "摄像", "门禁", "电脑", "收银", "设备"', "external_cli.rs SD-WAN 排除设备并列")
    if 'let non_site = ["办公",' in ext:
        errors.append("external_cli.rs SD-WAN 设备词仍含裸「办公」，会误拒办公区/办公室地点对")
    # 第六轮 M16–M19：多段公司/分支、需求中厂商名保留前缀、跨分句金额、1000万像素、AC 一共/共有/有、城市/网点屏障
    need(ext, '"有限公司", "分公司", "分行", "支行", "营业部"', "external_cli.rs 分公司/分行后缀")
    need(ext, "连续公司段/分支/多公司", "external_cli.rs 多段公司链式脱敏")
    need(ext, "p.min(first_k)", "external_cli.rs 需求中厂商名保留数量前缀")
    need(ext, "跨分句/多金额：同一句", "external_cli.rs 跨分句金额语境")
    need(ext, "let after_wan_device = {", "external_cli.rs 万后设备单位识别")
    need(ext, "预算1000万像素 / 预算10万带机量10万 / 万兆 等设备/容量事实", "external_cli.rs 1000万像素保护")
    need(ext, '"一共", "共有", "总共", "需要"', "external_cli.rs AC 一共/共有/有前缀")
    # 第七轮 M21–M24：需求前缀数字/中文数字公司名、逗号客户列表、想买类需求词、跨分句直接金额、办公区/办公室地点对
    need(ext, "if q < hard_limit && measure(chars[q])", "external_cli.rs 需求前缀只跳数量+量词")
    need(ext, "while scan < hard_limit", "external_cli.rs 公司链扫描可跨逗号")
    need(ext, "while s_idx < hard_limit", "external_cli.rs 公司链终点可跨逗号")
    need(ext, '"准备部署", "准备采购", "准备配置", "准备买", "准备装", "准备上"', "external_cli.rs 想买/打算买需求词")
    need(ext, '"求购", "订购", "定购", "我想", "预算", "采购", "购买", "配置", "部署", "安装", "新增", "扩容", "要", "配", "买"]', "external_cli.rs 需求前缀含买")
    need(ext, "let mut seen_quantity = false", "external_cli.rs 需求前缀记录已消费数量")
    need(ext, "if weak && seen_quantity", "external_cli.rs 弱单字动词不吞公司前缀")
    need(ext, "需求后面再用逗号补公司名", "external_cli.rs 逗号后补公司名不吞需求")
    need(ext, "let amount_range_tail = |after: usize| -> Option<usize>", "external_cli.rs 金额区间识别")
    need(ext, "amount_range_tail(end)", "external_cli.rs 金额区间尾巴调用")
    need(ext, "amount_range_tail(k)", "external_cli.rs 无万金额区间调用")
    need(ext, "同一句（句号/分号前）任意前序分句含金额关键词", "external_cli.rs 多金额句预算语境")
    need(ext, "while seg < clause_start", "external_cli.rs 多金额句前序分句扫描")
    need(ext, "let maybe_wan = if m < chars.len() && matches!(chars[m], '多' | '余')", "external_cli.rs 20多万识别")
    need(ext, "let site_like = |part: &str| -> bool", "external_cli.rs SD-WAN 地点封闭判定")
    need(ext, "let device_suffix = [", "external_cli.rs SD-WAN 设备后缀封闭")
    need(ext, "let capability_words = [", "external_cli.rs SD-WAN 能力词排除")
    need(ext, "let role_words = [", "external_cli.rs SD-WAN 角色/人员词排除")
    need(ext, "if role_words.iter().any(|w| lower.contains(w))", "external_cli.rs SD-WAN 角色/人员词生效")
    need(ext, "let safe_suffix = [", "external_cli.rs SD-WAN 安全后缀封闭")
    need(ext, "let capability_after =", "external_cli.rs SD-WAN 能力词后置拒绝")
    need(ext, "let non_site = [", "external_cli.rs SD-WAN 设备词排除")
    need(ext, "let cn_device_tail = {", "external_cli.rs 中文数字设备事实保护")
    need(ext, 'let non_site = ["监控", "摄像", "门禁", "电脑", "收银", "设备"', "external_cli.rs 办公区/办公室不作设备词")
    need(ext, '"工单", "库存表", "订单", "文件", "报表", "台账", "值班表", "视频会议", "信息", "数据", "信号", "系统", "平台", "主机", "存储"', "external_cli.rs M83 地点主体外物/通用名词封闭词表")
    need(ext, 'if lower != "分公司" && lower.contains("公司") {', "external_cli.rs M83 地点主体夹带公司前缀排除")
    need(ext, 'fn covers_twenty_eighth_review_m83', "external_cli.rs 第二十八轮 M83 单测")
    need(ext, '工单总部和库存表办公区监控20台回传总部', "external_cli.rs M83 地点前缀外物反例")
    need(ext, 'let center_mods =', "external_cli.rs M84 业务中心前缀封闭白名单")
    need(ext, 'let site_mods =', "external_cli.rs M84 普通地点词前缀封闭白名单")
    need(ext, 'fn covers_twenty_ninth_review_m84_site_closed', "external_cli.rs 第二十九轮 M84 单测")
    need(ext, '总部和日志办公区监控20台回传总部', "external_cli.rs M84 地点前缀外物反例")
    need(ext, '总部和公司研发中心监控20台回传总部', "external_cli.rs M84 公司业务中心反例")
    need(ext, 'for loc in ["公司", "总部"] {', "external_cli.rs M86 marker 前缀公司/总部后通用名词封闭")
    need(ext, 'fn covers_marker_prefix_generic_m86', "external_cli.rs M86 单测")
    need(ext, '总部和办公区监控20台要公司监控系统把画面回传总部', "external_cli.rs M86 公司+业务词+通用名词反例")
    need(ext, 'fn location_segment_ok', "external_cli.rs M87 多地点/总部分支地点片段封闭校验")
    need(ext, 'fn covers_thirtieth_review_m87_location_shortcuts', "external_cli.rs 第三十轮 M87 单测")
    need(ext, '总部和工单分公司监控20台回传总部', "external_cli.rs M87 分公司前缀外物反例")
    need(ext, '总部和日志跨城监控20台回传总部', "external_cli.rs M87 跨城前缀外物反例")
    need(ext, 'fn location_expression_prefix_ok', "external_cli.rs M89 关键字前整段地点表达式封闭校验")
    need(ext, 'let prefix_ok = |idx: usize, kw: &str| -> bool {', "external_cli.rs M89 多地点/总部分支统一走整段前缀校验")
    need(ext, 'location_expression_prefix_ok(&c[..idx])', "external_cli.rs M89 普通关键字前缀仍走整段表达式校验")
    need(ext, 'if kw == "总部" && c[..idx].ends_with("公司") {', "external_cli.rs M97 公司总部按复合地点词整体校验前缀")
    need(ext, 'fn covers_thirty_first_review_m89_location_expression', "external_cli.rs 第三十一轮 M89 单测")
    need(ext, '总部和日志，跨城监控20台回传总部', "external_cli.rs M89 逗号前外物反例")
    need(ext, '总部和日志到分公司要组网', "external_cli.rs M89 到/和连接符前外物反例")
    need(ext, 'fn location_segment_atoms_ok', "external_cli.rs M90 地点原子封闭组合")
    need(ext, 'let suffix_end = |from: usize|', "external_cli.rs M90 关键字后地点后缀边界")
    need(ext, 'fn location_expression_suffix_ok', "external_cli.rs M90 关键字后地点后缀封闭校验")
    need(ext, 'c.match_indices(k).any(|(idx, _)| prefix_ok(idx, k) && suffix_ok(idx, k))', "external_cli.rs M90 多地点关键字后后缀校验")
    need(ext, 'prefix_ok(idx, "总部") && suffix_ok(idx, "总部")', "external_cli.rs M90 总部分支关键字后后缀校验")
    need(ext, 'location_expression_suffix_ok(&c[from..end])', "external_cli.rs M90 后缀白名单调用")
    need(ext, 'for lead in ["客户", "我们", "我司", "我"] {', "external_cli.rs M91 可选主语前缀附着地点词")
    need(ext, 'fn covers_thirty_second_review_m90_m91_location_suffix_and_subject', "external_cli.rs 第三十二轮 M90/M91 单测")
    need(ext, '总部跨城日志监控20台回传总部', "external_cli.rs M90 关键字后外物反例")
    need(ext, '总部和分公司工单监控20台要组网', "external_cli.rs M90 总部分支后缀外物反例")
    need(ext, '我们总部和分公司要组网', "external_cli.rs M91 可选主语前缀正例")
    need(ext, '客户有工单异地要组网', "external_cli.rs M91 可选前缀外物反例")
    need(ext, 'fn sdwan_clause_tail_ok', "external_cli.rs M92 整句需求白名单")
    need(ext, '(multi_site || hub_branch || cross_pair) && sdwan_clause_tail_ok(&c)', "external_cli.rs M92 命中后整句白名单兜底")
    need(ext, 'fn covers_thirty_third_review_m92_clause_tail_whitelist', "external_cli.rs 第三十三轮 M92 单测")
    need(ext, '总部跨城要日志回传总部', "external_cli.rs M92 关键字后分句尾外物反例")
    need(ext, '总部和分公司要工单回传总部', "external_cli.rs M92 总部分支分句尾外物反例")
    need(ext, '总部跨城要2台出口网关，公司组网用', "external_cli.rs M92 合法需求正例")
    need(ext, 'fn covers_thirty_fourth_review_m93_single_char_tokens', "external_cli.rs 第三十四轮 M93 单测")
    need(ext, 'let take_quantity = |s: &str| -> Option<usize>', "external_cli.rs M93 数字紧邻单位才消费数量")
    need(ext, 'fn sdwan_clause_tail_ok(text: &str) -> bool {\n    #[derive(Clone, Copy, PartialEq, Eq)]\n    enum K {', "external_cli.rs M93/M94 整句白名单入口不得前置恒真返回")
    need(ext, 'enum St {\n        Start,', "external_cli.rs M94 SD-WAN 尾句状态机")
    need(ext, 'let classify = |s: &str| -> Option<(K, usize)> {', "external_cli.rs M94 整词最长匹配分类器")
    need(ext, 'let obj_after_loc_ok = |tok: &str| -> bool {', "external_cli.rs M94 地点后业务对象限定")
    need(ext, 'let obj_after_prep_ok = |tok: &str| -> bool {', "external_cli.rs M94 介词后业务宾语限定")
    need(ext, 'let is_company_prefix = |tok: &str| matches!(tok, "公司" | "公司总部");', "external_cli.rs M97 公司总部与公司同为公司前缀语义")
    need(ext, 'let concrete_site = |tok: &str| -> bool {', "external_cli.rs M97 客户前缀具体地点限定")
    need(ext, 'let is_company = tok.contains("公司") && tok != "分公司";', "external_cli.rs M97 客户前缀排除所有公司前缀 token（分公司除外）")
    need(ext, '!is_company && !matches!(tok, "中心" | "区域")', "external_cli.rs M97 公司总部/中心/区域不得当具体站点")
    need(ext, 'last_loc_company = is_site && is_company_prefix(tok);', "external_cli.rs M97 公司总部消费即置公司前缀语义")
    need(ext, 'if !last_loc_company && obj_after_loc_ok(tok) {', "external_cli.rs M94 公司前缀后不得接业务对象")
    need(ext, 'if !ok {\n                return false;\n            }', "external_cli.rs M94 状态机非法转移必须拒绝")
    need(ext, 'fn covers_thirty_fifth_review_m94_multi_token_composition', "external_cli.rs 第三十五轮 M94 单测")
    need(ext, '总部和分公司要公司研发中心监控20台回传总部', "external_cli.rs M94 公司+研发中心反例")
    need(ext, '总部和分公司要控制面板监控20台回传总部', "external_cli.rs M94 控制+面板反例")
    need(ext, '总部和分公司要客户研发中心监控20台回传总部', "external_cli.rs M94 客户+研发中心反例")
    need(ext, '总部和分公司要远程面板监控20台回传总部', "external_cli.rs M94 远程+面板反例")
    need(ext, '总部和分公司要客户数据中心监控20台回传总部', "external_cli.rs M94 客户+数据中心反例")
    need(ext, 'enum Guard {\n        None,\n        Company,\n        CustomerStrict,\n        CustomerModal,\n    }', "external_cli.rs M96 公司/客户前缀 guard 状态")
    need(ext, 'let mut guard = Guard::None;', "external_cli.rs M96 guard 初始化")
    need(ext, 'let mut company_action_seen = false;', "external_cli.rs M96 公司动作已见标记")
    need(ext, 'guard = Guard::CustomerStrict;', "external_cli.rs M96 客户前缀严格限制")
    need(ext, 'guard = Guard::CustomerModal;', "external_cli.rs M96 客户前缀情态限制")
    need(ext, 'if matches!(kind, K::LocCenter | K::LocAdmin) && guard != Guard::None {', "external_cli.rs M96 公司/客户前缀限制跨分隔符禁止业务中心")
    need(ext, 'if guard == Guard::Company {\n                        // 公司前缀后默认不得消费业务对象', "external_cli.rs M96 公司前缀后业务对象限制保持")
    need(ext, '// guard == Company 跨 SCAF 保持，不清公司前缀限制。\n                            st = St::Start;\n                            last_was_city = false;\n                            last_loc_company = false;', "external_cli.rs M96 SCAF 不得清空 guard")
    need(ext, '// M96：分隔符只重置语法状态，不重置 guard；公司/客户前缀限制跨 `的`、标点保持。\n            st = St::Start;\n            last_was_city = false;\n            last_loc_company = false;', "external_cli.rs M96 分隔符不得清空 guard")
    need(ext, 'fn covers_thirty_seventh_review_m97_company_hq_guard', "external_cli.rs 第三十七轮 M97 单测")
    need(ext, '总部和分公司要公司总部的研发中心监控20台回传总部', "external_cli.rs M97 公司总部+研发中心反例")
    need(ext, '总部和分公司要客户，公司总部的研发中心监控20台回传总部', "external_cli.rs M97 客户逗号+公司总部反例")
    need(ext, '总部和分公司要客户公司总部的研发中心监控20台回传总部', "external_cli.rs M97 客户公司总部连写反例")
    need(ext, '总部和分公司要公司总部，研发中心组网', "external_cli.rs M97 公司总部+标点+研发中心组网反例")
    need(ext, 'fn covers_thirty_sixth_review_m96_guard_persistence', "external_cli.rs 第三十六轮 M96 单测")
    need(ext, '总部和分公司要公司的研发中心监控20台回传总部', "external_cli.rs M96 公司+的+研发中心反例")
    need(ext, '总部和分公司要客户的研发中心监控20台回传总部', "external_cli.rs M96 客户+的+研发中心反例")
    need(ext, '总部和分公司要公司，研发中心监控20台回传总部', "external_cli.rs M96 公司+标点+研发中心反例")
    need(ext, '总部和分公司要公司要研发中心监控20台回传总部', "external_cli.rs M96 公司+SCAF+研发中心反例")
    need(ext, '总部和分公司要平台监控20台回传总部', "external_cli.rs M93 单字拼接外物反例")
    need(ext, '总部和分公司要公司平台组网', "external_cli.rs M93 公司+平台组合反例")
    need(ext, '总部和分公司要老人监控20台回传总部', "external_cli.rs M93 老人扩展反例")
    need(ext, '总部跨城要公司后台监控20台回传总部', "external_cli.rs M93 公司+后台扩展反例")
    tok_start = ext.find("const LOC_MULTI: &[&str] = &[")
    tok_end = ext.find("    let classify = |s: &str|", tok_start) if tok_start != -1 else -1
    if tok_start == -1 or tok_end == -1:
        errors.append("external_cli.rs M93/M94 未找到 sdwan_clause_tail_ok 词表封闭区")
    else:
        tok_area = ext[tok_start:tok_end]
        for bad in ['"平"', '"台"', '"后"', '"家"', '"人"', '"主"', '"路"', '"米"', '"新"', '"老"', '"每"', '"各"']:
            if bad in tok_area:
                errors.append(f"external_cli.rs M93/M94 词表含危险单字 token：{bad}")
    need(ext, '"wifi", "wi-fi", "无线", "电视", "空调", "投影"', "external_cli.rs SD-WAN 排除 WiFi/无线/电视/空调")
    need(ext, '"条并发", "条连接", "条会话", "条路由"', "external_cli.rs 带机量/并发设备事实保护")
    need(ext, "let device_context_before = |start_idx: usize| -> bool", "external_cli.rs 设备容量语境前置识别")
    need(ext, "let demand_verb_end = |start: usize| -> Option<usize>", "external_cli.rs 复合需求动词识别")
    need(ext, '"还要", "要再", "还", "再", "又", "也"', "external_cli.rs 需求副词前缀（还/再/又/也）")
    need(ext, "if demand_verb_end(k).is_some()", "external_cli.rs demand_at 复合需求动词")
    need(ext, "if let Some(vend) = demand_verb_end(p)", "external_cli.rs 标签前缀复合需求动词")
    need(ext, 'let connectors = ["至少等于", "最多等于", "大于等于", "小于等于",', "external_cli.rs 容量词系词/约数语境（最长优先）")
    need(ext, 'let clause_prefix = prefix', "external_cli.rs M51 容量类级判据同分句前缀")
    need(ext, 'let amount_words = ["预算", "总价", "单价", "报价", "价格", "费用", "成本", "合同", "金额"];', "external_cli.rs M51 容量词与数字间金额词排除")
    need(ext, 'if terms.iter().any(|term| {', "external_cli.rs M51 容量类级判据入口")
    need(ext, 'clause_prefix.rfind(term).is_some_and', "external_cli.rs M51 容量词向前回看同分句")
    need(ext, '!amount_words.iter().any(|w| between.contains(w))', "external_cli.rs M51 容量与数字间不含金额词")
    need(ext, '"至少等于", "最多等于"', "external_cli.rs M51 至少等于/最多等于")
    need(ext, '"不少于", "不多于"', "external_cli.rs M51 不少于/不多于")
    need(ext, '"高于", "低于", "大于", "小于", "最高", "等于", "现在"', "external_cli.rs M51 高于/低于/现在")
    need(ext, '"我们", "我司", "我", "需要"', "external_cli.rs 需求代词前缀 我们/我司/我")
    need(ext, '"增加", "新购", "添置", "加购", "新增"', "external_cli.rs 需求复合动词 增加/新购/添置/加购")
    need(ext, 'let clause_clean = business_cut(&last_clause(right_full));', "external_cli.rs M44 能力词同样剥离业务分句")
    need(ext, 'let right_center = is_business_center(&right_site);', "external_cli.rs M46 业务中心先于设备词判定")
    need(ext, 'if is_business_center(t) {', "external_cli.rs M46 业务中心早退放行")
    need(ext, '"新区", "开发区", "高新区", "保税区"', "external_cli.rs M46 城市+开发区后缀")
    need(ext, '"带宽", "像素"', "external_cli.rs 容量词含像素")
    need(ext, "let last_clause = |text: &str| -> String", "external_cli.rs SD-WAN 能力词限紧邻分句")
    need(ext, "last_clause(right_full)", "external_cli.rs SD-WAN 能力词按分句检查")
    need(ext, "let business_cut = |part: &str| -> String", "external_cli.rs 摄像头回传业务分句剥离")
    need(ext, 'let relay_follows = |text: &str| -> bool {', "external_cli.rs M54/M55 业务回传同分句续句判定")
    need(ext, 'let has_business_relay = ["摄像头", "视频监控", "摄像", "监控"]', "external_cli.rs M55/M58/M60 无业务词不触发回传/上墙兜底")
    need(ext, 'fn monitor_center_tail(tail: &str) -> bool', "external_cli.rs M58 复合监控中心排除")
    need(ext, '"指挥中心", "调度中心", "管理中心", "运营中心", "数据中心"', "external_cli.rs M58 复合监控中心词表")
    need(ext, 'if monitor_center_tail(tail) {', "external_cli.rs M58 业务词触发前排除监控中心")
    need(ext, '!monitor_center_tail(after)', "external_cli.rs M58 业务截断前排除监控中心")
    need(ext, 'let continuation_ok = |after_action: &str| -> bool {', "external_cli.rs M57 回传/上墙后续只接受业务动作")
    need(ext, 'let foreign_subject = |prefix: &str| -> bool {', "external_cli.rs M57 回传/上墙前外物主语排除")
    need(ext, '"日志", "文件", "报表", "台账", "值班表", "视频会议", "上传", "下载", "交换机"', "external_cli.rs M57/M63 外物主语词表")
    need(ext, '"的报表", "的交换机日志", "的日志", "的台账", "台账", "报表", "日志", "文件", "视频会议", "值班表"', "external_cli.rs M61 动作后续外物/台账排除")
    need(ext, 'for tok in ["上墙", "组网", "联网", "互联", "展示", "并", "再", "后", "要", "需"]', "external_cli.rs M61/M63/M67 完整后续动作词串")
    need(ext, 'fn consume_quantity_prefix(s: &str) -> Option<&str>', "external_cli.rs M68 数量+单位前缀识别")
    need(ext, 'fn business_phrase_ok(text: &str) -> bool', "external_cli.rs M68 监控业务短语语法")
    need(ext, 'fn business_phrase_qualified_ok(text: &str, allow_connectors: bool, allow_leading_generic: bool) -> bool', "external_cli.rs M80 业务短语通用名词限定语法")
    need(ext, 'if !(prev_business || (allow_leading_generic && !any)) {', "external_cli.rs M80 通用名词须由业务词限定")
    need(ext, "matches!(ch, '和' | '与' | '及' | '、')", "external_cli.rs M80 连接词集合含 及/顿号")
    need(ext, 'fn business_phrase_ok_with_leading(text: &str) -> bool', "external_cli.rs M80 尾段首通用名词允许（监控前缀已消费）")
    need(ext, '"视频流", "监控画面"', "external_cli.rs M70 视频流/监控画面业务复合词")
    need(ext, '"扩容", "升级", "改造"', "external_cli.rs M70 业务主体状态修饰")
    need(ext, '"录像", "回放", "摄像"', "external_cli.rs M73 监控录像回放业务词")
    need(ext, '"电视墙", "球机", "枪机", "预览", "探头", "IPC", "ipc"', "external_cli.rs M73/M75 监控电视墙/前端设备/探头/IPC 业务词")
    need(ext, '"可以", "可", "已经", "已", "能够", "支持", "计划", "准备", "打算", "想", "必须", "能", "会",', "external_cli.rs M75/M77 监控业务时态/情态词")
    need(ext, '"NVR", "nvr", "面板"', "external_cli.rs M77 监控面板/NVR 业务词")
    need(ext, 'fn relay_scaffold_ok(text: &str) -> bool', "external_cli.rs M72 动作前需求脚手架语法")
    need(ext, 'fn relay_marker_prefix_ok(text: &str) -> bool', "external_cli.rs M82 marker 前严格前缀语法")
    need(ext, 'if !relay_marker_prefix_ok(&cleaned[..pos]) || !business_phrase_ok(&cleaned[pos + len..]) {', "external_cli.rs M82 marker 前走严格前缀校验")
    need(ext, 'if !(prev_business || !any) {', "external_cli.rs M82 标记前通用名词须由业务词限定")
    need(ext, 'fn covers_twenty_seventh_review_m82', "external_cli.rs 第二十七轮 M82 单测")
    need(ext, '要公司信息把画面回传总部', "external_cli.rs M82 要/回+公司信息+把画面反例")
    need(ext, 'fn relay_bare_subject_ok(text: &str) -> bool', "external_cli.rs M76 无 marker 裸主语结构校验")
    need(ext, 'if generic.iter().any(|g| rest.contains(g)) {', "external_cli.rs M76/M78/M79 公司/总部后缀通用名词排除")
    need(ext, 'if !tail_segment_ok(&text[*end..seg_end]) {', "external_cli.rs M78/M79 动作前 pivot 分段校验")
    need(ext, 'if !business_phrase_with_connectors_ok(&text[..positions[0].0]) {', "external_cli.rs M79 首个 pivot 之前文本校验")
    need(ext, 'if positions.is_empty() {', "external_cli.rs M79 无 pivot 整段校验")
    need(ext, 'return business_phrase_with_connectors_ok(text);', "external_cli.rs M79 无 pivot 走整段业务短语检查")
    need(ext, 'if !relay_bare_subject_ok(&cleaned) {', "external_cli.rs M76 无 marker 路径改用裸主语结构校验")
    need(ext, 'fn covers_twenty_third_review_m76_m77', "external_cli.rs 第二十三轮 M76-M77 单测")
    need(ext, 'fn covers_twenty_fourth_review_m78', "external_cli.rs 第二十四轮 M78 单测")
    need(ext, 'fn covers_twenty_fifth_review_m79', "external_cli.rs 第二十五轮 M79 单测")
    need(ext, 'fn covers_twenty_sixth_review_m80', "external_cli.rs 第二十六轮 M80 单测")
    need(ext, '及信息要回传总部', "external_cli.rs M80 及+信息反例")
    need(ext, '及服务器要回传总部', "external_cli.rs M80 及+服务器反例")
    need(ext, '、信息要回传总部', "external_cli.rs M80 顿号+信息反例")
    need(ext, '并公司回信息', "external_cli.rs M79 并+回+通用名词反例")
    need(ext, '并公司回服务器', "external_cli.rs M79 服务器反例")
    need(ext, '并公司传信息', "external_cli.rs M79 传+通用名词反例")
    need(ext, 'fn carrier_qualifier_ok(q: &str) -> bool', "external_cli.rs M71/M73 承载通道修饰语校验")
    need(ext, 'fn strip_carrier_phrases(input: &str) -> String', "external_cli.rs M71/M73 承载通道路由剥离")
    need(ext, 'let cleaned = strip_carrier_phrases(&prefix.to_lowercase())', "external_cli.rs M71 外物主语先剥离承载通道")
    need(ext, '.replace("可以", "能")', "external_cli.rs M75 可以/已经 情态归一防误当标记")
    need(ext, 'for m in ["通过", "经过", "经由", "使用", "采用", "应用", "经", "用", "走", "由"]', "external_cli.rs M63/M69/M71/M73 承载通道标记")
    need(ext, 'for m in ["通过", "按照", "根据", "依据", "使用", "采用", "应用", "将", "把", "用", "拿", "以", "借", "经", "凭", "靠", "由"]', "external_cli.rs M65/M69/M71 将把及使用采用应用介词识别")
    need(ext, '} else if !relay_bare_subject_ok(&cleaned) {', "external_cli.rs M72/M76 无介词裸主语完整消费")
    if any(x in ext for x in ['.replace("使用", "")', '.replace("采用", "")', '.replace("应用", "")']):
        errors.append("external_cli.rs M71 使用/采用/应用 被整词剥离")
    need(ext, 'None => return false,', "external_cli.rs M61 完整后续校验拒绝未消费后缀")
    need(ext, 'let mut s = rest.strip_prefix("要2台出口网关").unwrap_or(rest);', "external_cli.rs M44/M61 要2台出口网关后续动作")
    need(ext, '!business_phrase_ok_with_leading(head)', "external_cli.rs M66/M68/M70/M80 非业务场所主体排除")
    need(ext, 'fn covers_nineteenth_review_m65_m67', "external_cli.rs 第十九轮 M65-M67 单测")
    need(ext, 'fn covers_twentieth_review_m68_m70', "external_cli.rs 第二十轮 M68-M70 单测")
    need(ext, 'fn covers_twenty_first_review_m71_m73', "external_cli.rs 第二十一轮 M71-M73 单测")
    need(ext, 'fn covers_twenty_second_review_m74_m75', "external_cli.rs 第二十二轮 M74-M75 单测")
    need(ext, 'fn covers_eighteenth_review_m61_m64', "external_cli.rs 第十八轮 M61-M64 单测")
    need(ext, '!foreign_subject(&first[..pos]) && continuation_ok(rest)', "external_cli.rs M57 首分句主语与后续校验")
    need(ext, 'if !foreign_subject(first) && continuation_ok(after) {', "external_cli.rs M57/M74 逗号续句前首分句校验")
    need(ext, 'let first_end = clause_end(text);', "external_cli.rs M54/M57 首分句边界")
    need(ext, 'let mut orig_used = vec![false; orig.len()];', "external_cli.rs M59 数量绑定按原句出现次数消费")
    need(ext, '!orig_used[*i] && ou == &u && (o - n).abs() < 1e-6', "external_cli.rs M59 数量绑定逐项消费未用槽")
    need(ext, 'orig_used[idx] = true;', "external_cli.rs M59 数量绑定消费后标记")
    need(ext, '!extract_number_bindings(&orig_compact)', "external_cli.rs M59 原句已有显式 2 台不再追加默认网关 2 台")
    need(ext, 'fn covers_seventeenth_review_m57_m60', "external_cli.rs 第十七轮 M57-M60 单测")
    need(ext, 'fn unattached_device_segments(normalized: &str, demand: &Value) -> Vec<String>', "external_cli.rs M59 未接入设备文本记录")
    need(ext, 'demand["unattached_text"] = json!(unattached);', "external_cli.rs M59 未接入文本挂 demand")
    need(ext, "c.is_whitespace() || matches!(c, '，' | ',' | '。' | '；' | ';' | '\\n' | '、')", "external_cli.rs M64 顿号/空白未接入分段")
    need(ext, 'd.ends_with("交换机") && attached.contains("交换机")', "external_cli.rs M64 未接入设备覆盖判定")
    need(ext, 'if has_business_relay {', "external_cli.rs M55 回传/上墙兜底需业务词门控")
    need(ext, 'relay_follows(after) || relay_follows(global_after)', "external_cli.rs M54 业务分句剥离限同分句")
    need(ext, 'let global_after = c.find(w).map(|g| &c[g + w.len()..]).unwrap_or("");', "external_cli.rs M50 业务分句查看原句后置回传/上墙")
    need(ext, 'let mut implicit_two_left = if implicit_gateway_two(original, candidate) { 1 } else { 0 };', "external_cli.rs M53 默认 2 台网关豁免仅一次")
    need(ext, 'implicit_two_left -= 1;', "external_cli.rs M53 默认 2 台网关消费后不再豁免其他数量")
    need(ext, '"金额", "费用", "要花", "总花费"', "external_cli.rs M56 裸成本/费用/要花金额语境")
    need(ext, '["回传", "上墙"].iter().filter_map(|k| c.find(k)).min()', "external_cli.rs M50 无组网句的回传/上墙联网位置兜底")
    need(ext, 'let right_site = right_clean;', "external_cli.rs M50 right_site 与 capability 统一裁剪")
    need(ext, 'fn implicit_gateway_two(original: &str, candidate: &str) -> bool', "external_cli.rs M50 未写网关台数的 2 台背书边界")
    need(ext, '!orig_compact.contains("台出口网关")', "external_cli.rs M50 显式网关数量仍按原句核对")
    need(ext, "part.strip_suffix(w).is_some_and(|rem| center_prefix_ok(rem))", "external_cli.rs M49/M84 业务中心前缀排除")
    need(ext, "if rl.contains(\"公司\") || role_words.iter().any(|r| rl.contains(r)) || non_site.iter().any(|d| rl.contains(d)) {", "external_cli.rs M49/M84 业务中心前缀不得带公司/设备/家具/角色词")
    need(ext, "let business_centers = [", "external_cli.rs SD-WAN 业务中心明确词")
    need(ext, 't == format!("{c}{suf}")', "external_cli.rs 城市+行政后缀放行")
    need(ext, '"椅子", "桌子", "沙发", "茶几", "电梯", "家具", "衣柜", "货架", "经销商", "代理商", "分销商", "渠道商"', "external_cli.rs SD-WAN 家具/销售对象封闭排除")
    need(ext, "「二十多万」", "external_cli.rs 中文多金额合并")
    need(sem, '"城市", "网点"', "semantic.rs 摄像头数量场所屏障含城市/网点")
    if "map(str::trim_start)" in ffi:
        errors.append("FFI 状态首行判定仍 trim_start，与 A/B 裸前缀不一致")
    need(ext, "has_ac_device_context", "external_cli.rs AC 设备语境")
    need(ext, "has_sdwan_context", "external_cli.rs SD-WAN 语境")
    need(ext, 'strip_prefix(rate)', "external_cli.rs 个 端口速率识别")
    need(ext, 'if is_port { "port".to_string() } else { "台".to_string() }', "external_cli.rs 个→台/端口")
    need(sem, '"办公点", "办公区"', "semantic.rs 摄像头数量场所屏障")
    need(ext, "ungrounded_number_binding:", "external_cli.rs 数字角色回退原因")
    # 第二轮 N3：状态分类仅认「结果=已采用」；UI 同步判定
    need(ffi, "fn preview_status_for_line", "FFI 状态纯函数")
    need(ffi, 'first.starts_with("【外部CLI解析】结果=已采用")', "FFI external 仅认首行已采用")
    need(ffi, "d878_status_tests", "FFI 状态单测")
    need(svelte, "startsWith('【外部CLI解析】结果=已采用')", "B 版仅首行已采用显示 external")
    # 第二轮 N7：界面实际渲染边界，不再绝对化「不发客户标识」
    need(svelte, "请勿在需求句里填写客户名称等敏感标识", "B 版边界提示")
    need(svelte, "自动脱敏无法可靠识别未带标签的客户名称等敏感标识", "B 版同意弹窗边界")
    if "不发……客户标识" in svelte or "不发客户标识" in svelte:
        errors.append("B 版仍绝对化「不发客户标识」")
    need(contract, "只发当前需求句、不发文件原文或报价", "model-contract 同意弹窗口径")
    need(contract, "请勿在需求句里填写客户名称等敏感标识", "model-contract UI 边界文案")
    need(contract, "ungrounded_number_binding", "model-contract 数字角色绑定")
    need(contract, "preview_status_for_line", "model-contract 状态口径")
    # WorkBuddy 未登录预检（P1-4）
    need(ext, "workbuddy_logged_in(&bin, PROBE_TIMEOUT)", "external_cli.rs WorkBuddy 预检")
    if "extract_model_text_via_bin(provider, &bin, &prompt)" in ext:
        pre = ext.find("workbuddy_logged_in(&bin, PROBE_TIMEOUT)")
        call = ext.find("extract_model_text_via_bin(provider, &bin, &prompt)", ext.find("pub fn try_external("))
        if pre < 0 or call < 0 or pre > call:
            errors.append("try_external 中 WorkBuddy 预检未放在抽取调用之前")
    # 无直连 HTTP / 凭据字段
    for bad in ["http://", "https://", "api_key", "Authorization", "Bearer "]:
        if bad in ext:
            errors.append(f"external_cli.rs 出现禁止的直连/凭据痕迹：{bad}")
    # 契约（P2-1 / B7）
    need(contract, "default_enabled: false", "model-contract")
    need(contract, "consent_required: true", "model-contract")
    need(contract, "用大模型重新解析", "model-contract position")
    if "WorkBuddy.app/Contents/Resources/app.asar.unpacked" in contract or "CODEBUDDY_FORCE_LITE_WB_BUNDLE" in contract:
        errors.append("model-contract 仍残留旧 WorkBuddy 内置 CLI 配置")
    for kw in ["ungrounded_term", "trim", "补充说明不参与缓存 key", "independent_review: R-30 首轮 FAIL", "D-878"]:
        need(contract, kw, "model-contract")
    # AGENTS / FFI 文档同步
    if "WorkBuddy 内置 `/Applications/WorkBuddy.app" in agents or "必须带 `CODEBUDDY_FORCE_LITE_WB_BUNDLE=1`" in agents:
        errors.append("AGENTS.md 仍残留已作废的 WorkBuddy 内置 CLI 描述")
    for kw in ["R-30 首轮复核 FAIL", "ungrounded_term", "统一校验", "A→B→A"]:
        need(agents, kw, "AGENTS.md")
    need(ffi, "同意并启用", "FFI note")
    if "勾选同意" in ffi:
        errors.append("FFI 仍写「勾选同意」（D-885 已取消勾选）")
    # UI 契约与 B 版
    ui_contract = read("contracts/ui-contract.yaml")
    for kw in ["UI-EXT-CLI", "UI-P10-ext-hint"]:
        need(ui_contract, kw, "ui-contract.yaml")
    need(svelte, "normalization_line", "B 版回退原因显示")
    need(svelte, "请先到设置 → 智能解析中启用", "B 版未启用引导文案")
    need(svelte, "externalWorking", "B 版防重复点击")
    need(svelte, "draft.trim()", "B 版生案传 trim")
    need(tauri, "async fn parse_demand_preview_external", "Tauri 外部解析异步命令")
    need(tauri, "spawn_blocking", "Tauri 外部解析 spawn_blocking")
    # 测试落点
    tests = read("core/ingest/tests/external_cli_review.rs")
    need(tests, "m59-unattached-", "external_cli_review.rs M59 未接入文本测试")
    for kw in ["review_remediation_b1_to_b5", "ungrounded_term", "ungrounded_number_binding", "evidence_not_grounded", "fallback_reason=cli_failed", "A→B→A", "走明线", "N1 残留", "报价10万", "摄像头=20", "WiFi AC", "2个千兆交换机", "客户 要2台", "一汽大众", "预算约10万", "M9 需求被吞", "M10 单点 SD-WAN", "2个千兆口交换机", "M12", "M13", "M14", "M15", "三只松鼠", "360路桥", "报价不高于10万", "两个城市要组网", "要2个GE口交换机", "要2个SFP口交换机", "M16", "M17", "M18", "M19", "中国移动通信集团广东有限公司", "华为技术", "预算不清楚，大概10万", "1000万像素", "AC一共2台", "仓库需要组网", "两个网点", "M21", "M22", "M23", "要2台360科技有限公司", "想买2台腾讯科技有限公司", "预算还没定，10万", "腾讯科技有限公司，华为技术有限公司", "M25", "M26", "M27", "M28", "预算还没定，说是10万", "预算还没定，10万到20万", "预算还没定，十万台交换机", "客户：采购2台腾讯科技有限公司", "客户：采购2台交换机", "总部和WiFi要组网", "客户：要2台交换机，360科技有限公司", "M29", "M30", "M31", "预算还没定，但大概10万", "预算还没定，10万左右，封顶20万", "预算还没定，20多万", "客户：要买2台腾讯科技有限公司的交换机", "客户：要买2台交换机", "总部和手机要组网", "办公室和扫描仪要组网", "m18-phone", "M33", "M34", "要2台万兆交换机", "带机量10万", "支持10万条并发", "单价3万", "二十多万", "客户：要加2台腾讯科技有限公司的交换机", "客户：要加2台交换机", "M35", "总部和办公区要2台出口网关", "总部和椅子区要组网", "m35-hq-office", "M37", "M38", "M39", "M40", "带机量是10万", "像素为1000万", "客户：还要买2台腾讯科技有限公司的交换机", "客户：要换腾讯科技有限公司的交换机", "总部和办公区摄像头20路回传", "深圳和烟台市要组网", "总部和椅子中心要组网", "总部和区域经销商要组网", "m39-cam-before", "m40-yantai-city", "M42", "M43", "M44", "M46", "可达10万", "不低于10万", "我们还要买2台", "要加购2台腾讯科技有限公司", "总部和办公区摄像头20路回传要2台出口网关组网", "总部和烟台开发区要组网", "总部和沙发大厦要组网", "m44-cam-nocomma", "m46-yantai-dev", "M47", "M48", "M49", "带机量最低10万", "带机量不到10万", "监控20台要组网", "沙发监控中心要组网", "总部和办公区监控20台要组网", "M50", "M51", "M52", "带机量高于10万", "带宽现在10万", "总部和办公区摄像头20路需要回传总部上墙", "m50-upper", "m50-mon20", "m48-mon20-yao", "总部和设备研发中心要组网", "总部和生产监控中心要组网", "m52", "M53", "M54", "M55", "M56", "2台核心交换机", "交换机日志要回传总部", "总部和办公区要上墙展示", "成本10万", "总花费10万", "m53-extra", "m54-cross", "m55-bare", "M57", "M58", "M59", "M60", "m57-object-", "m58-center-", "m59-repeat-binding", "m59-unattached-", "m60-video-center", "视频监控", "监控指挥中心", "2台出口网关，2台核心交换机", "M61", "M62", "M64", "m61-object-", "m62-place-", "m63-good-", "m64-unattached-", "回传总部上墙的报表", "监控大厅要上墙展示", "2台出口网关、核心交换机、需SD-WAN", "M65", "M66", "M67", "m65-object-", "m65-good-", "m66-place-", "m67-good-", "并将工单回传总部", "监控楼要上墙展示", "需要回传总部再上墙", "M68", "M69", "M70", "m68-place-", "m68-good-", "m69-object-", "m70-good-", "监控1楼要上墙展示", "监控视频流要上墙展示", "通过工单回传总部", "M71", "M72", "M73", "m71-object-", "m71-good-", "m72-object-", "m72-good-", "m73-good-", "使用工单回传总部", "工单回传总部", "监控电视墙要上墙展示", "M74", "M75", "m74-object-", "m74-good-", "m75-good-", "总部和办公区监控20台要组网工单，回传总部", "总部和办公区监控探头要上墙展示", "总部和办公区监控IPC要上墙展示", "M76", "M77", "m76-object-", "m76-good-", "m77-good-", "公司信息回传总部", "能够回传总部", "监控面板要上墙展示", "M78", "m78-object-", "m78-good-", "公司也要信息", "需要实时回传", "M79", "m79-object-", "m79-control-", "m79-good-", "并公司回信息", "并公司回数据", "并公司回服务器", "并公司传信息", "M80", "m80-object-", "m80-control-", "m80-good-", "及信息要回传总部", "及服务器要回传总部", "、信息要回传总部", "摄像头20路及信息", "M82", "m82-object-", "m82-control-", "m82-good-", "要公司信息把画面回传总部", "要公司信息回传总部", "M83", "m83-object-", "m83-control-", "m83-good-", "工单总部和库存表办公区监控20台回传总部", "公司信息总部和办公区监控20台回传总部", "m86-object-", "m86-good-", "公司监控系统把画面回传总部", "公司监控信息把画面回传总部", "m84-site-", "m84-good-", "总部和日志办公区监控20台回传总部", "公司研发中心监控20台回传总部", "m87-object-", "m87-good-", "总部和工单分公司监控20台回传总部", "总部和日志跨城监控20台回传总部", "m89-object-", "m89-good-", "总部和日志，跨城监控20台回传总部", "总部和日志到分公司要组网", "M90", "M91", "m90-object-", "m90-good-", "m91-object-", "m91-good-", "总部跨城日志监控20台回传总部", "总部和分公司工单监控20台要组网", "我们总部和分公司要组网", "客户有工单异地要组网", "M92", "m92-object-", "m92-good-", "总部跨城要日志回传总部", "总部和分公司要工单回传总部", "总部跨城要2台出口网关，公司组网用", "总部跨城，日志监控20台回传总部", "7家连锁门店，每店6路日志回传总部上墙", "M93", "m93-object-", "m93-good-", "总部和分公司要平台监控20台回传总部", "总部和分公司要公司平台组网", "总部和分公司要老人监控20台回传总部", "M94", "m94-object-", "m94-matrix-", "m94-good-", "公司研发中心监控20台回传总部", "控制面板", "远程面板", "客户数据中心", "M96", "m96-object-", "m96-matrix-", "m96-sep-", "m96-good-", "公司的研发中心监控20台回传总部", "客户的研发中心监控20台回传总部", "M97", "m97-rep-", "m97-matrix-", "m97-good-", "公司总部的研发中心监控20台回传总部", "客户，公司总部的研发中心监控20台回传总部", "客户公司总部的研发中心监控20台回传总部"]:
        need(tests, kw, "external_cli_review.rs")
    need(ext, "sanitize_covers_review_p0_examples", "external_cli.rs 脱敏反例测试")
    need(ext, "build_outcome_rejects_non_numeric_hallucination", "external_cli.rs 非数字幻觉测试")
    need(ext, "build_outcome_multi_site_rejects", "external_cli.rs 多门店校验测试")
    need(ext, "sanitize_covers_fourth_review_m7_to_m9", "external_cli.rs M7-M9 单测")
    need(ext, "sanitize_covers_fourth_review_m8_amount_modifiers", "external_cli.rs M8 单测")
    need(ext, "terms_cover_fourth_review_m10_and_m11", "external_cli.rs M10-M11 单测")
    need(ext, "sanitize_covers_fifth_review_m12_customer_and_m13_amount", "external_cli.rs M12-M13 单测")
    need(ext, "terms_and_bindings_cover_fifth_review_m14_m15", "external_cli.rs M14-M15 单测")
    need(ext, "sanitize_covers_sixth_review_m16_m19", "external_cli.rs M16-M19 单测")
    need(ext, "terms_cover_sixth_review_m18", "external_cli.rs M18 单测")
    need(ext, "sanitize_covers_seventh_review_m21_m23", "external_cli.rs M21-M23 单测")
    need(ext, "sanitize_covers_eighth_review_m25_m28", "external_cli.rs M25-M28 单测")
    need(ext, "sanitize_covers_ninth_review_m29_m30", "external_cli.rs M29-M30 单测")
    need(ext, "terms_cover_ninth_review_m31", "external_cli.rs M31 单测")
    need(ext, "sanitize_covers_tenth_review_m33_m34", "external_cli.rs M33-M34 单测")
    need(ext, "terms_cover_tenth_review_m35", "external_cli.rs M35 单测")
    need(ext, "sanitize_covers_eleventh_review_m37_m38", "external_cli.rs M37-M38 单测")
    need(ext, "terms_cover_eleventh_review_m39_m40", "external_cli.rs M39-M40 单测")
    need(ext, "sanitize_covers_twelfth_review_m42_m43", "external_cli.rs M42-M43 单测")
    need(ext, "terms_cover_twelfth_review_m44_m46", "external_cli.rs M44-M46 单测")
    need(ext, "covers_fifteenth_review_m50_m51", "external_cli.rs M50-M51 单测")
    return errors


def app_has_bundled_cli(app: Path) -> bool:
    if not app.exists():
        return False
    for base, dirs, files in os.walk(app):
        low = base.lower()
        if "codebuddy" in low or "doubao-cli" in low:
            return True
        for name in dirs + files:
            n = name.lower()
            if "codebuddy" in n or "doubao-cli" in n:
                return True
    return False


def run_vectors() -> tuple[bool, str]:
    cargo = os.environ.get("CARGO") or ("cargo" if os.environ.get("PATH", "").find("cargo") >= 0 else str(Path.home() / ".cargo/bin/cargo"))
    try:
        r = subprocess.run(
            [cargo, "test", "-p", "ictwb-ingest", "--test", "external_cli_review", "--offline"],
            cwd=str(ROOT), capture_output=True, text=True, timeout=600,
        )
    except Exception as e:  # noqa: BLE001
        return False, f"无法运行 cargo 复核向量：{e}"
    out = (r.stdout or "") + (r.stderr or "")
    ok = r.returncode == 0 and "test result: ok" in out and "1 passed" in out
    return ok, out[-1200:]


def self_test() -> int:
    good = {
        "ext": read("core/ingest/src/external_cli.rs"),
        "contract": read("contracts/model-contract.yaml"),
        "ffi": read("core/ffi/src/lib.rs"),
        "svelte": read("ui-tauri/src/App.jsx"),  # B 版壳已迁移到 React（ui-tauri/src/App.jsx）
        "tauri": read("ui-tauri/src-tauri/src/lib.rs"),
        "agents": read("AGENTS.md"),
        "tr": read("core/ingest/src/text_request.rs"),
        "pp": read("core/ingest/src/plan_preview.rs"),
        "sem": read("core/ingest/src/semantic.rs"),
    }
    if check_core(good["ext"], good["contract"], good["ffi"], good["svelte"], good["tauri"], good["agents"], good["tr"], good["pp"], good["sem"]):
        print("FAIL 自检正例未通过：", check_core(good["ext"], good["contract"], good["ffi"], good["svelte"], good["tauri"], good["agents"], good["tr"], good["pp"], good["sem"])[:3])
        return 1
    mutants = [
        ("脱敏缺失", "ext", lambda s: s.replace("[证件]", "")),
        ("词项核对缺失", "ext", lambda s: s.replace("pub fn ungrounded_terms", "pub fn removed_terms")),
        ("WorkBuddy 预检缺失", "ext", lambda s: s.replace("workbuddy_logged_in(&bin, PROBE_TIMEOUT)", "")),
        ("直连 HTTP", "ext", lambda s: s + "\nconst X: &str = \"https://example.com\";\n"),
        ("默认值变开启", "ext", lambda s: s.replace("Self { enabled: false, consent: false", "Self { enabled: true, consent: true")),
        ("契约残留旧 WorkBuddy", "contract", lambda s: s + "\ndefault_binary: /Applications/WorkBuddy.app/Contents/Resources/app.asar.unpacked/cli/bin/codebuddy\n"),
        ("AGENTS 矛盾残留", "agents", lambda s: s + "\n必须带 `CODEBUDDY_FORCE_LITE_WB_BUNDLE=1`\n"),
        ("FFI 旧勾选文案", "ffi", lambda s: s + "\n勾选同意\n"),
        ("B 版无防重复", "svelte", lambda s: s.replace("externalWorking", "removedWorking")),
        ("B 版非异步", "tauri", lambda s: s.replace("async fn parse_demand_preview_external", "fn parse_demand_preview_external")),
        ("缓存 key 不去空白", "tr", lambda s: s.replace("text.trim().to_string()", "text.to_string()")),
        ("Force 不清缓存", "tr", lambda s: s.replace("clear_forced_external_cache();", "")),
        ("补充说明不复用外部口径", "pp", lambda s: s.replace("cached_forced_external_outcome(text)", "None")),
        ("FFI 回退也算 external", "ffi", lambda s: s.replace('first.starts_with("【外部CLI解析】结果=已采用")', 'first.starts_with("【外部CLI解析】")')),
        ("B 版边界提示缺失", "svelte", lambda s: s.replace("请勿在需求句里填写客户名称等敏感标识", "")),
        ("数字角色绑定缺失", "ext", lambda s: s.replace("ungrounded_number_bindings", "removed_bindings")),
        ("报价/预算金额语境缺失", "ext", lambda s: s.replace('["预算", "报价", "总价", "单价", "成本价", "成本", "售价", "价格", "合同价", "金额", "费用", "要花", "总花费"]', '["预算"]')),
        ("单价/成本价/售价关键字缺失", "ext", lambda s: s.replace('"单价", "成本价", "成本", "售价", ', '')),
        ("设备容量语境前置识别缺失", "ext", lambda s: s.replace("let device_context_before = |start_idx: usize| -> bool", "let removed_device_ctx = |start_idx: usize| -> bool")),
        ("复合需求动词识别缺失", "ext", lambda s: s.replace("let demand_verb_end = |start: usize| -> Option<usize>", "let removed_demand_verb = |start: usize| -> Option<usize>")),
        ("复合需求动词未接入 demand_at", "ext", lambda s: s.replace("if demand_verb_end(k).is_some()", "if false")),
        ("复合需求动词未接入标签前缀", "ext", lambda s: s.replace("if let Some(vend) = demand_verb_end(p)", "if let Some(vend) = Some(0)")),
        ("条并发/连接设备事实保护缺失", "ext", lambda s: s.replace('["条并发", "条连接", "条会话", "条路由"]', '["zzz"]')),
        ("二十多万金额合并缺失", "ext", lambda s: s.replace("「二十多万」", "removed_cn_multi_amount")),
        ("SD-WAN 能力词排除缺失", "ext", lambda s: s.replace("let capability_words = [", "let removed_capability = [")),
        ("SD-WAN 能力词后置拒绝缺失", "ext", lambda s: s.replace("let capability_after =", "let removed_capability_after =")),
        ("SD-WAN 角色/人员词排除缺失", "ext", lambda s: s.replace("let role_words = [", "let removed_role = [")),
        ("SD-WAN 安全后缀封闭缺失", "ext", lambda s: s.replace("let safe_suffix = [", "let removed_safe_suffix = [")),
        ("SD-WAN 非地点旁路放行", "ext", lambda s: s.replace("if role_words.iter().any(|w| lower.contains(w))", "if false")),
        ("人民币金额语境缺失", "ext", lambda s: s.replace('part.ends_with("人民币")', 'false')),
        ("客户标签缺失", "ext", lambda s: s.replace('"建设单位", "甲方", "乙方", "客户"', '"客户"')),
        ("数字公司名保护缺失", "ext", lambda s: s.replace("let measure = |c: char| matches!", "let measure = |_c: char| false && matches!")),
        ("无标点需求词边界缺失", "ext", lambda s: s.replace('let strong = ["帮我配", "帮忙配", "帮我们", "帮忙", "帮配", "请帮", "需要", "要部署", "要安装", "要配置", "要采购", "要买", "要装", "要上", "打算部署", "打算采购", "打算配置", "打算买", "打算装", "打算上", "打算配", "准备部署", "准备采购", "准备配置", "准备买", "准备装", "准备上", "想部署", "想配置", "想采购", "想买", "想装", "想上", "计划部署", "计划配置", "计划采购", "计划买", "计划装", "计划上", "求购", "订购", "定购", "我想", "预算", "采购", "购买", "配置", "部署", "安装", "新增", "扩容"]', 'let strong = ["需要", "要"]')),
        ("公司后缀脱敏缺失", "ext", lambda s: s.replace("let company_suffix_at = |idx: usize| -> Option<usize>", "let removed_suffix = |idx: usize| -> Option<usize>")),
        ("量词后需求名词判断缺失", "ext", lambda s: s.replace("let unit_followed_by_demand = |measure_idx: usize| -> bool", "let removed_unit = |measure_idx: usize| -> bool")),
        ("金额窗口设备名词排除缺失", "ext", lambda s: s.replace('["带机量", "像素", "台", "口", "路", "家", "个", "层", "间", "摄像头", "摄像", "监控", "交换机", "网关", "路由", "设备", "电脑", "门禁", "服务器"]', '[]')),
        ("AC 共数量语境缺失", "ext", lambda s: s.replace('["一共", "共有", "总共", "需要", "共", "有", "要", "需", "带", "含"]', '["共"]')),
        ("SD-WAN 总部单点放行", "ext", lambda s: s.replace('let hub_branch = c.contains("总部")\n        && (c.contains("分支") || c.contains("分公司"))', 'let hub_branch = c.contains("总部") || c.contains("分公司")')),
        ("个千兆口设备名未判", "ext", lambda s: s.replace('"交换机", "ap", "路由器", "网关"', '"ap", "路由器", "网关"')),
        ("个千兆口/电口/SFP口按台条件缺失", "ext", lambda s: s.replace('let kou_is_count = port_type && device_after_kou && !preceded_by_count_unit;', 'let kou_is_count = false;')),
        ("SD-WAN 跨城地点对语境缺失", "ext", lambda s: s.replace('let cross_pair = if let Some(pos) = net_pos {', 'let cross_pair = false; if let Some(pos) = net_pos {')),
        ("SD-WAN 设备并列排除缺失", "ext", lambda s: s.replace('["监控", "摄像", "门禁", "电脑", "收银", "设备"', '["zzz"')),
        ("分公司/分行后缀缺失", "ext", lambda s: s.replace('"有限公司", "分公司", "分行", "支行", "营业部"', '"有限公司"')),
        ("多段公司链缺失", "ext", lambda s: s.replace("连续公司段/分支/多公司", "removed_chain")),
        ("需求句厂商名前缀保留缺失", "ext", lambda s: s.replace("p.min(first_k)", "val_start")),
        ("跨分句金额语境缺失", "ext", lambda s: s.replace("跨分句/多金额", "removed_cross_amount")),
        ("万后设备单位保护缺失", "ext", lambda s: s.replace("let after_wan_device = {", "let after_wan_device = false; let _unused = {")),
        ("1000万像素保护缺失", "ext", lambda s: s.replace("预算1000万像素 / 预算10万带机量10万 / 万兆 等设备/容量事实", "removed_pixel_protect")),
        ("AC 一共/共有/有前缀缺失", "ext", lambda s: s.replace('"一共", "共有", "总共", "需要"', '"需要"')),
        ("FFI 恢复 trim_start", "ffi", lambda s: s + '\n// map(str::trim_start)\n'),
        ("标签过遮保护缺失", "ext", lambda s: s.replace("demand_at_start", "demand_never")),
        ("AC 语境缺失", "ext", lambda s: s.replace("has_ac_device_context", "removed_ac_context")),
        ("SD-WAN 语境缺失", "ext", lambda s: s.replace("has_sdwan_context", "removed_sdwan_context")),
        ("个→台单位映射缺失", "ext", lambda s: s.replace('if is_port { "port".to_string() } else { "台".to_string() }', 'if is_port { "port".to_string() } else { "个".to_string() }')),
        ("B 版不看首行已采用", "svelte", lambda s: s.replace("startsWith('【外部CLI解析】结果=已采用')", "includes('结果=已采用')")),
        ("摄像头场所屏障缺失", "sem", lambda s: s.replace('"办公点", "办公区", ', '')),
        ("摄像头城市/网点屏障缺失", "sem", lambda s: s.replace('"城市", "网点",', '')),
        ("需求前缀裸数字保护缺失", "ext", lambda s: s.replace("if q < hard_limit && measure(chars[q])", "if q < hard_limit")),
        ("逗号客户列表硬上限缺失", "ext", lambda s: s.replace("while scan < hard_limit", "while scan < value_limit")),
        ("想买/打算买需求词缺失", "ext", lambda s: s.replace('"准备部署", "准备采购", "准备配置", "准备买", "准备装", "准备上"', '"x"')),
        ("跨分句直接金额缺失", "ext", lambda s: s.replace("while seg < clause_start", "while false && seg < clause_start")),
        ("办公区/办公室地点对误拒", "ext", lambda s: s.replace('let non_site = ["监控", "摄像", "门禁", "电脑", "收银", "设备"', 'let non_site = ["办公", "监控", "摄像", "门禁", "电脑", "收银", "设备"')),
        ("金额区间识别缺失", "ext", lambda s: s.replace("let amount_range_tail = |after: usize| -> Option<usize>", "let removed_range_tail = |after: usize| -> Option<usize>")),
        ("多金额句前序分句扫描缺失", "ext", lambda s: s.replace("while seg < clause_start", "while false && seg < clause_start")),
        ("中文设备事实保护缺失", "ext", lambda s: s.replace("let cn_device_tail = {", "let cn_device_tail = false; let _unused = {")),
        ("需求强动词缺失", "ext", lambda s: s.replace('"求购", "订购", "定购", "我想", "预算", "采购", "购买", "配置", "部署", "安装", "新增", "扩容"', '"需要"')),
        ("弱动词吞公司前缀", "ext", lambda s: s.replace("if weak && seen_quantity", "if false")),
        ("逗号后补公司名吞需求", "ext", lambda s: s.replace("需求后面再用逗号补公司名", "removed_comma_company")),
        ("SD-WAN WiFi 设备漏网", "ext", lambda s: s.replace('"wifi", "wi-fi", "无线", "电视", "空调", "投影", ', '')),
        ("20多万识别缺失", "ext", lambda s: s.replace("let maybe_wan = if m < chars.len() && matches!(chars[m], '多' | '余')", "let maybe_wan = { let _ = m; m }")),
        ("复合需求动词缺失", "ext", lambda s: s.replace('"求购", "订购", "定购", ', '')),
        ("SD-WAN 地点封闭缺失", "ext", lambda s: s.replace("let site_like = |part: &str| -> bool", "let removed_site_like = |part: &str| -> bool")),
        ("容量词系词/约数语境缺失", "ext", lambda s: s.replace('let connectors = ["至少等于", "最多等于",', 'let connectors = ["zzz"]; let _unused = ["至少等于", "最多等于",')),
        ("M51 类级容量判据缺失", "ext", lambda s: s.replace("clause_prefix.rfind(term).is_some_and", "clause_prefix.find(term).is_some_and")),
        ("M51 金额词排除缺失", "ext", lambda s: s.replace('!amount_words.iter().any(|w| between.contains(w))', 'true')),
        ("M43 需求代词前缀缺失", "ext", lambda s: s.replace('"我们", "我司", "我", "需要"', '"需要"')),
        ("M43 增加/新购/添置/加购缺失", "ext", lambda s: s.replace('"增加", "新购", "添置", "加购", ', '')),
        ("M44 capability_after 未用 business_cut", "ext", lambda s: s.replace('let clause_clean = business_cut(&last_clause(right_full));', 'let clause_clean = last_clause(right_full);')),
        ("M46 业务中心早退放行缺失", "ext", lambda s: s.replace('if is_business_center(t) {', 'if false {')),
        ("M46 开发区后缀缺失", "ext", lambda s: s.replace('"新区", "开发区", "高新区", "保税区"', '"新区"')),
        ("M46 沙发排除缺失", "ext", lambda s: s.replace('"沙发", "茶几", ', '')),
        ("M47 最低/不到/大于等于等容量限定词缺失", "ext", lambda s: s.replace('"高于", "低于", "大于", "小于", "最高", "等于", "现在"', '"高于"')),
        ("M48/M50 后置回传/上墙剥离缺失", "ext", lambda s: s.replace('relay_follows(after) || relay_follows(global_after)', 'after.contains("回传") || after.contains("上墙") || global_after.contains("回传") || global_after.contains("上墙")')),
        ("M54 relay_follows 首分句边界缺失", "ext", lambda s: s.replace('let first_end = clause_end(text);', 'let first_end = text.len();')),
        ("M57 首分句外物主语/后续校验缺失", "ext", lambda s: s.replace('!foreign_subject(&first[..pos]) && continuation_ok(rest)', 'true')),
        ("M57 逗号续句日志/的尾词校验缺失", "ext", lambda s: s.replace('if !foreign_subject(first) && continuation_ok(after) {', 'if true {')),
        ("M74 逗号续句未校验首分句", "ext", lambda s: s.replace('if !foreign_subject(first) && continuation_ok(after) {', 'if continuation_ok(after) {')),
        ("M75 时态/情态词缺失", "ext", lambda s: s.replace('"可以", "可", "已经", "已",', '')),
        ("M75 探头/IPC 词缺失", "ext", lambda s: s.replace('"探头", "IPC", "ipc", ', '')),
        ("M75 可以/已经 情态归一缺失", "ext", lambda s: s.replace('.replace("可以", "能")', '')),
        ("M76/M78/M79 公司/总部后缀通用名词排除缺失", "ext", lambda s: s.replace('if generic.iter().any(|g| rest.contains(g)) {', 'if false {')),
        ("M78/M79 动作前 pivot 分段校验缺失", "ext", lambda s: s.replace('if !tail_segment_ok(&text[*end..seg_end]) {', 'if false {')),
        ("M79 首个 pivot 之前文本未校验", "ext", lambda s: s.replace('if !business_phrase_with_connectors_ok(&text[..positions[0].0]) {', 'if false {')),
        ("M79 无 pivot 整段未校验", "ext", lambda s: s.replace('return business_phrase_with_connectors_ok(text);', 'return true;')),
        ("M79 监控主体并截断回归", "ext", lambda s: s.replace('!business_phrase_ok_with_leading(head)', '{ let h = head_raw.split(\'并\').next().unwrap_or(""); !business_phrase_ok_with_leading(h) }')),
        ("M80 通用名词业务限定缺失", "ext", lambda s: s.replace('if !(prev_business || (allow_leading_generic && !any)) {', 'if false {')),
        ("M83 地点主体外物/公司前缀排除缺失", "ext", lambda s: s.replace('if lower != "分公司" && lower.contains("公司") {', 'if false {').replace('"工单", "库存表", "订单", "文件", "报表", "台账", "值班表", "视频会议", "信息", "数据", "信号", "系统", "平台", "主机", "存储"', '"工单"')),
        ("M84 地点主体封闭白名单缺失", "ext", lambda s: s.replace("let center_mods =", "let removed_center_mods =")),
        ("M86 marker 前缀公司后通用名词封闭缺失", "ext", lambda s: s.replace('for loc in ["公司", "总部"] {', 'for loc in ["总部"] {')),
        ("M87 多地点/总部分支地点片段封闭校验缺失", "ext", lambda s: s.replace("fn location_segment_ok", "fn removed_location_segment_ok")),
        ("M89 关键字前整段地点表达式校验缺失", "ext", lambda s: s.replace("fn location_expression_prefix_ok", "fn removed_location_expression_prefix_ok")),
        ("M89 退回只校验最后分隔片段", "ext", lambda s: s.replace("location_expression_prefix_ok(&c[..idx])", "true")),
        ("M90 关键字后地点后缀校验缺失", "ext", lambda s: s.replace("prefix_ok(idx, k) && suffix_ok(idx, k)", "prefix_ok(idx, k)").replace('prefix_ok(idx, "总部") && suffix_ok(idx, "总部")', 'prefix_ok(idx, "总部")').replace("prefix_ok(idx, kw) && suffix_ok(idx, kw)", "prefix_ok(idx, kw)")),
        ("M90 关键字后地点后缀白名单恒真", "ext", lambda s: s.replace("        let end = suffix_end(from);\n        location_expression_suffix_ok(&c[from..end])", "        let _ = suffix_end(from);\n        true")),
        ("M91 可选主语脚手架缺失", "ext", lambda s: s.replace('for lead in ["客户", "我们", "我司", "我"] {', 'for lead in ["我司"] {')),
        ("M92 整句白名单兜底缺失", "ext", lambda s: s.replace("(multi_site || hub_branch || cross_pair) && sdwan_clause_tail_ok(&c)", "multi_site || hub_branch || cross_pair")),
        ("M93 单字 token 回归拼接", "ext", lambda s: s.replace('"多个地点", "多地点",', '"平", "台", "多个地点", "多地点",', 1)),
        ("M93 整句白名单恒真", "ext", lambda s: s.replace("fn sdwan_clause_tail_ok(text: &str) -> bool {", "fn sdwan_clause_tail_ok(text: &str) -> bool {\n    return true;", 1)),
        ("M93 数量单位识别缺失", "ext", lambda s: s.replace("let take_quantity = |s: &str| -> Option<usize>", "let removed_take_quantity = |s: &str| -> Option<usize>")),
        ("M94 状态机非法转移放行", "ext", lambda s: s.replace("if !ok {\n                return false;\n            }", "if !ok {\n                // mutated\n            }", 1)),
        ("M94 整词最长匹配分类器缺失", "ext", lambda s: s.replace("let classify = |s: &str| -> Option<(K, usize)> {", "let removed_classify = |s: &str| -> Option<(K, usize)> {", 1)),
        ("M94 公司前缀后业务对象限制缺失", "ext", lambda s: s.replace("if !last_loc_company && obj_after_loc_ok(tok) {", "if obj_after_loc_ok(tok) {", 1)),
        ("M94 公司前缀后业务对象限制缺失", "ext", lambda s: s.replace("if !last_loc_company && obj_after_loc_ok(tok) {", "if obj_after_loc_ok(tok) {", 1)),
        ("M96 公司/客户前缀业务中心限制缺失", "ext", lambda s: s.replace("if matches!(kind, K::LocCenter | K::LocAdmin) && guard != Guard::None {", "if false {", 1)),
        ("M96 分隔符重置清空 guard", "ext", lambda s: s.replace("// M96：分隔符只重置语法状态，不重置 guard；公司/客户前缀限制跨 `的`、标点保持。\n            st = St::Start;", "// M96：分隔符只重置语法状态，不重置 guard；公司/客户前缀限制跨 `的`、标点保持。\n            guard = Guard::None;\n            st = St::Start;", 1)),
        ("M96 SCAF 重置清空 guard", "ext", lambda s: s.replace("// guard == Company 跨 SCAF 保持，不清公司前缀限制。\n                            st = St::Start;", "// guard == Company 跨 SCAF 保持，不清公司前缀限制。\n                            guard = Guard::None;\n                            st = St::Start;", 1)),
        ("M97 公司总部未置公司前缀 guard", "ext", lambda s: s.replace('matches!(tok, "公司" | "公司总部")', 'matches!(tok, "公司")', 1)),
        ("M97 concrete_site 放行公司总部并清客户 guard", "ext", lambda s: s.replace('let is_company = tok.contains("公司") && tok != "分公司";', 'let is_company = tok == "公司";', 1)),
        ("M97 公司总部消费未置 last_loc_company", "ext", lambda s: s.replace('last_loc_company = is_site && is_company_prefix(tok);', 'last_loc_company = is_site && tok == "公司";')),
        ("M97 公司总部前缀复合词整体校验缺失", "ext", lambda s: s.replace('if kw == "总部" && c[..idx].ends_with("公司") {', 'if false {', 1)),
        ("M82 marker 前缀退回开放脚手架", "ext", lambda s: s.replace('if !relay_marker_prefix_ok(&cleaned[..pos]) || !business_phrase_ok(&cleaned[pos + len..]) {', 'if !relay_scaffold_ok(&cleaned[..pos]) || !business_phrase_ok(&cleaned[pos + len..]) {')),
        ("M80 及/顿号连接词限定缺失", "ext", lambda s: s.replace('matches!(ch, \'和\' | \'与\' | \'及\' | \'、\')', 'matches!(ch, \'和\' | \'与\')')),
        ("M76 无 marker 路径退回开放脚手架", "ext", lambda s: s.replace('if !relay_bare_subject_ok(&cleaned) {', 'if !relay_scaffold_ok(&cleaned) {')),
        ("M77 能够/支持/计划等词缺失", "ext", lambda s: s.replace('"可以", "可", "已经", "已", "能够", "支持", "计划", "准备", "打算", "想", "必须", "能", "会",', '"可以", "可", "已经", "已",')),
        ("M77 面板/NVR 词缺失", "ext", lambda s: s.replace('"NVR", "nvr", "面板", ', '')),
        ("M61 动作后续外物/台账排除缺失", "ext", lambda s: s.replace('"的报表", "的交换机日志", "的日志", "的台账", "台账", "报表", ', '"报表", ')),
        ("M61 完整后续未消费后缀仍放行", "ext", lambda s: s.replace('None => return false,', 'None => return true,')),
        ("M66/M68/M70 监控业务主体语法缺失", "ext", lambda s: s.replace('!business_phrase_ok_with_leading(head)', 'false')),
        ("M68 数量+单位前缀识别缺失", "ext", lambda s: s.replace('fn consume_quantity_prefix(s: &str) -> Option<&str>', 'fn removed_quantity_prefix(s: &str) -> Option<&str>')),
        ("M65/M69/M71 非将把介词识别缺失", "ext", lambda s: s.replace('for m in ["通过", "按照", "根据", "依据", "使用", "采用", "应用", "将", "把", "用", "拿", "以", "借", "经", "凭", "靠", "由"]', 'for m in ["将", "把"]')),
        ("M69/M71 整段业务宾语拒绝缺失", "ext", lambda s: s.replace('if !relay_marker_prefix_ok(&cleaned[..pos]) || !business_phrase_ok(&cleaned[pos + len..]) {', 'if false {')),
        ("M71 使用/采用/应用 marker 缺失", "ext", lambda s: s.replace('for m in ["通过", "按照", "根据", "依据", "使用", "采用", "应用", "将", "把", "用", "拿", "以", "借", "经", "凭", "靠", "由"]', 'for m in ["通过", "按照", "根据", "依据", "将", "把", "用", "拿", "以", "借", "经", "凭", "靠", "由"]')),
        ("M71 使用/采用/应用 被整词剥离", "ext", lambda s: s.replace('let cleaned = strip_carrier_phrases(&prefix.to_lowercase())', 'let cleaned = strip_carrier_phrases(&prefix.to_lowercase()).replace("使用", "").replace("采用", "").replace("应用", "")')),
        ("M72 无介词裸主语脚手架缺失", "ext", lambda s: s.replace('} else if !relay_bare_subject_ok(&cleaned) {', '} else if false {')),
        ("M73 监控回放/电视墙词缺失", "ext", lambda s: s.replace('"录像", "回放", "摄像",', '"录像", "摄像",').replace('"电视墙", "球机", "枪机", "预览", ', '')),
        ("M70 视频流/状态修饰词缺失", "ext", lambda s: s.replace('"视频流", "监控画面"', '"画面", "视频"').replace('"扩容", "升级", "改造", ', '')),
        ("M67 再/后动作词缺失", "ext", lambda s: s.replace('"并", "再", "后", "要", "需"', '"并", "要", "需"')),
        ("M63/M69/M71/M73 承载通道路由缺失", "ext", lambda s: s.replace('let cleaned = strip_carrier_phrases(&prefix.to_lowercase())', 'let cleaned = prefix.to_lowercase()')),
        ("M64 顿号/空白未接入分段缺失", "ext", lambda s: s.replace("c.is_whitespace() || matches!(c, '，' | ',' | '。' | '；' | ';' | '\\n' | '、')", "matches!(c, '，' | ',' | '。' | '；' | ';' | '\\n')")),
        ("M58 复合监控中心排除缺失", "ext", lambda s: s.replace('"指挥中心", "调度中心", "管理中心", "运营中心", "数据中心", ', '')),
        ("M58 监控中心触发排除缺失", "ext", lambda s: s.replace('if monitor_center_tail(tail) {', 'if false {')),
        ("M59 数量绑定逐值未消费槽", "ext", lambda s: s.replace('!orig_used[*i] && ou == &u && (o - n).abs() < 1e-6', 'ou == &u && (o - n).abs() < 1e-6')),
        ("M59 原句显式 2 台仍追加默认网关豁免", "ext", lambda s: s.replace('&& !extract_number_bindings(&orig_compact)', '&& true')),
        ("M50 回传/上墙联网位置兜底缺失", "ext", lambda s: s.replace('["回传", "上墙"].iter().filter_map(|k| c.find(k)).min()', 'None')),
        ("M53 默认 2 台网关豁免可重复", "ext", lambda s: s.replace('let mut implicit_two_left = if implicit_gateway_two(original, candidate) { 1 } else { 0 };', 'let mut implicit_two_left = if implicit_gateway_two(original, candidate) { 999 } else { 0 };')),
        ("M55 裸上墙/回传兜底门控缺失", "ext", lambda s: s.replace('if has_business_relay {', 'if true {')),
        ("M56 裸成本/费用关键词缺失", "ext", lambda s: s.replace('"成本价", "成本", ', '"成本价", ').replace('"金额", "费用", "要花", "总花费"', '"金额"')),
        ("M50 默认 2 台网关背书缺失", "ext", lambda s: s.replace("fn implicit_gateway_two", "fn removed_gateway_two")),
        ("M49/M84 业务中心前缀排除失效", "ext", lambda s: s.replace('if rl.contains("公司") || role_words.iter().any(|r| rl.contains(r)) || non_site.iter().any(|d| rl.contains(d)) {', 'if false {')),
        ("需求副词前缀缺失", "ext", lambda s: s.replace('"订购", "定购", "还要", "要再", "还", "再", "又", "也", "要", "想",', '"订购", "定购", "要", "想",')),
        ("SD-WAN 能力词跨分句漏检", "ext", lambda s: s.replace("last_clause(right_full)", "right_full")),
        ("SD-WAN 家具/销售对象排除缺失", "ext", lambda s: s.replace('"椅子", "桌子", "沙发", "茶几", "电梯", "家具", "衣柜", "货架", "经销商", "代理商", "分销商", "渠道商"', '""')),
        ("城市+行政后缀放行缺失", "ext", lambda s: s.replace('safe_suffix.iter().any(|suf| t == format!("{c}{suf}"))', 'false')),
    ]
    for name, key, fn in mutants:
        mutated = {**good, key: fn(good[key])}
        errs = check_core(mutated["ext"], mutated["contract"], mutated["ffi"], mutated["svelte"], mutated["tauri"], mutated["agents"], mutated["tr"], mutated["pp"], mutated["sem"])
        if not errs:
            print(f"FAIL 自检变异未被拦截：{name}")
            return 1
    if app_has_bundled_cli(ROOT / ".local" / "nonexistent") is not False:
        print("FAIL 包扫描自检失败")
        return 1
    print("EXTERNAL_CLI_GATE_SELF_TEST_OK")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    ext = read("core/ingest/src/external_cli.rs")
    tr = read("core/ingest/src/text_request.rs")
    pp = read("core/ingest/src/plan_preview.rs")
    sem = read("core/ingest/src/semantic.rs")
    contract = read("contracts/model-contract.yaml")
    ffi = read("core/ffi/src/lib.rs")
    svelte = read("ui-tauri/src/App.jsx")
    tauri = read("ui-tauri/src-tauri/src/lib.rs")
    agents = read("AGENTS.md")
    errors = check_core(ext, contract, ffi, svelte, tauri, agents, tr, pp, sem)
    if app_has_bundled_cli(Path("/Applications/ICT WorkBench.app")):
        errors.append("B 版应用包内出现第三方 CLI（codebuddy / doubao-cli）")
    # .local 配置只允许三字段且无凭据（文件不存在视为默认关闭）
    cfg = read(".local/external-cli.json")
    if cfg:
        import json
        try:
            obj = json.loads(cfg)
            if not isinstance(obj, dict) or not set(obj).issubset({"enabled", "consent", "provider"}):
                errors.append(f".local/external-cli.json 字段超出白名单：{sorted(obj) if isinstance(obj, dict) else type(obj)}")
        except Exception as e:  # noqa: BLE001
            errors.append(f".local/external-cli.json 非法：{e}")
    if errors:
        print("EXTERNAL_CLI_FAIL")
        for e in errors[:20]:
            print("  -", e)
        return 1
    ok, out = run_vectors()
    if not ok:
        print("EXTERNAL_CLI_FAIL 复核向量未通过")
        print(out)
        return 1
    print("EXTERNAL_CLI_OK static=PASS vectors=B1-B5+N1-N5+M1-M97 PASS bundled_cli=none")
    return 0


if __name__ == "__main__":
    sys.exit(main())
