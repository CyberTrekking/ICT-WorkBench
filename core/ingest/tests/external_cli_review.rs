//! D-878 R-30 复核整改向量（B1–B5 + 第二轮 N1–N5）：脱敏、非数字防幻觉、多分支校验、回退留痕、缓存口径、数字角色绑定。
//! 仅使用本机临时假 CLI，不读写用户真实配置/登录态，结束后清理。

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use ictwb_ingest::external_cli::{self, ExternalCliConfig, ExternalOutcome, PROVIDER_DOUBAO};
use ictwb_ingest::nlq::PortCapacity;
use ictwb_ingest::plan_preview;
use ictwb_ingest::text_request::{self, TextParseOutcome};
use serde_json::Value;

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, body).unwrap();
    let mut perms = std::fs::metadata(&p).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&p, perms).unwrap();
    p
}

fn has_slot(demand: &Value, slot: &str) -> bool {
    demand
        .get("lines")
        .and_then(Value::as_array)
        .is_some_and(|lines| {
            lines.iter().any(|l| {
                l.get("hard").and_then(Value::as_array).is_some_and(|hs| {
                    hs.iter().any(|h| h.get("slot").and_then(Value::as_str) == Some(slot))
                })
            })
        })
}

#[test]
fn review_remediation_b1_to_b5() {
    let dir = TempDir(std::env::temp_dir().join(format!(
        "ictwb-ext-review-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )));
    std::fs::create_dir_all(&dir.0).unwrap();

    // B1 脱敏：复核报告全部反例 + 设备数字保留
    let input = "预算两千元 预算1.2万元 预算12000 元 电话138-1234-5678 电话138 1234 5678 身份证44030119900101123X 2台24口交换机";
    let (sanitized, changed) = external_cli::sanitize_for_external(input);
    assert!(changed);
    for bad in ["两千", "万元", "12000", "138", "440301", "X"] {
        assert!(!sanitized.contains(bad), "B1 残留 {bad}: {sanitized}");
    }
    assert!(sanitized.contains("2台24口交换机"), "{sanitized}");

    // N1 第二轮脱敏边界：带前缀手机、括号/空格客户名、预算中文金额必须遮；设备事实必须保留
    let n1 = "电话+8613812345678 客户：腾讯科技（深圳）有限公司，要2台交换机 客户名称：腾讯科技（深圳）有限公司 公司名称：腾讯科技 深圳 有限公司 预算十万 预算两万 带机量10万 10万台 1000万像素 2台24口交换机";
    let (n1s, n1c) = external_cli::sanitize_for_external(n1);
    assert!(n1c);
    for bad in ["+8613812345678", "腾讯科技", "（深圳）有限公司", "深圳 有限公司", "预算十万", "预算两万"] {
        assert!(!n1s.contains(bad), "N1 残留 {bad}: {n1s}");
    }
    for keep in ["带机量10万", "10万台", "1000万像素", "2台24口交换机"] {
        assert!(n1s.contains(keep), "N1 误吞 {keep}: {n1s}");
    }

    // 第十二轮 M42/M43 静态向量：容量限定词保留、需求代词/复合动词不吞需求不伪造 [客户]。
    // 第十三轮 M47/M48/M49 静态向量：新增容量限定词不过遮、裸设备数量不剥离、业务中心不得借设备前缀旁路。
    for (raw, fact) in [
        ("预算10万，带机量最低10万", "带机量最低10万"),
        ("预算10万，带机量最少10万", "带机量最少10万"),
        ("预算10万，带机量大于等于10万", "带机量大于等于10万"),
        ("预算10万，带机量小于等于10万", "带机量小于等于10万"),
        ("预算10万，带机量不到10万", "带机量不到10万"),
        ("预算10万，带机量不足10万", "带机量不足10万"),
        ("预算10万，带机量多于10万", "带机量多于10万"),
        ("预算10万，带机量少于10万", "带机量少于10万"),
        ("预算10万，带机量大于10万", "带机量大于10万"),
        ("预算10万，带机量小于10万", "带机量小于10万"),
        ("预算10万，带机量=10万", "带机量=10万"),
        ("预算10万，带机量在10万以上", "带机量在10万以上"),
        ("预算10万，带机量接近10万", "带机量接近10万"),
        ("预算10万，像素不到1000万", "像素不到1000万"),
        ("预算10万，带宽不到1000M", "带宽不到1000M"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && out.starts_with("预算[金额]，"), "M47 前序预算漏遮/串遮：{raw} -> {out}");
        assert!(out.contains(fact), "M47 容量限定词事实被遮：{raw} -> {out}");
    }
    for raw in ["预算10万，总价20万", "预算10万，单价3万"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && out.starts_with("预算[金额]，") && !out.contains("20万") && !out.contains("3万"), "M47 非容量金额漏遮：{raw} -> {out}");
    }
    for (raw, fact) in [
        ("预算10万，带机量可达10万", "带机量可达10万"),
        ("预算10万，带机量不低于10万", "带机量不低于10万"),
        ("预算10万，带机量高达10万", "带机量高达10万"),
        ("预算10万，像素不低于1000万", "像素不低于1000万"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M42 预算金额应被遮：{raw} -> {out}");
        assert!(out.starts_with("预算[金额]，") && out.contains(fact), "M42 容量限定词事实被遮：{raw} -> {out}");
    }
    for (raw, need) in [
        ("客户：我们还要买2台腾讯科技有限公司的交换机", "我们还要买2台"),
        ("客户：我司还需要2台腾讯科技有限公司的交换机", "我司还需要2台"),
        ("客户：要增加2台腾讯科技有限公司的交换机", "要增加2台"),
        ("客户：要加购2台腾讯科技有限公司的交换机", "要加购2台"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && !out.contains("腾讯科技"), "M43 未脱敏/残留：{raw} -> {out}");
        assert!(out.contains(need) && out.contains("[客户]") && out.contains("交换机"), "M43 吞代词/动词或伪造客户：{raw} -> {out}");
    }
    for raw in ["客户：我们还要买2台交换机", "客户：我们需要2台交换机", "客户：要增加2台交换机", "客户：要新购2台交换机"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(!changed && out == raw && !out.contains("[客户]"), "M43 无公司需求被改写/伪造客户：{raw} -> {out}");
    }

    // 第三轮 M1/P0-B：报价/预算变体与甲方/采购方/用户单位必须遮，prompt 需求段不含原文；保留设备需求
    for raw in [
        "报价10万，要2台交换机",
        "报价十万，要2台交换机",
        "报价：10万，要2台交换机",
        "报价：十万，要2台交换机",
        "报价 10 万，要2台交换机",
        "总价50万，要2台交换机",
        "价格十万，要2台交换机",
        "合同金额10万，要2台交换机",
        "预算：十万，要2台交换机",
        "预算：10万，要2台交换机",
        "预算为10万，要2台交换机",
        "预算金额10万，要2台交换机",
        "预算:10万，要2台交换机",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M1 未脱敏：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(!prompt.contains("10万") && !prompt.contains("十万") && !prompt.contains("50万"), "M1 prompt 残留金额：{raw} -> {out}");
        assert!(prompt.contains("2台交换机"), "M1 prompt 需求丢失：{raw} -> {out}");
    }
    for raw in ["甲方：腾讯科技有限公司，要2台交换机", "采购方：腾讯科技有限公司，要2台交换机", "用户单位：腾讯科技有限公司，要2台交换机"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        let prompt = external_cli::build_prompt(&out);
        assert!(changed && !prompt.contains("腾讯") && prompt.contains("2台交换机"), "M1 标签客户名出机：{raw} -> {out}");
    }
    let (company, _) = external_cli::sanitize_for_external("公司名称：腾讯科技 深圳 有限公司，要2台交换机");
    assert!(!company.contains("腾讯") && !company.contains("有限公司") && company.contains("2台交换机"), "{company}");

    // 第三轮 M2/P1-E：客户标签不得吞掉需求
    for raw in ["客户 要2台交换机，预算两千元", "客户 需要2台交换机", "客户：要2台交换机", "客户：需要2台交换机", "联系人：要2台交换机"] {
        let (out, _) = external_cli::sanitize_for_external(raw);
        assert!(out.contains("2台交换机"), "M2 需求被吞：{raw} -> {out}");
    }
    let (spaced, _) = external_cli::sanitize_for_external("客户 要 2 台交换机");
    assert!(spaced.contains("2 台交换机"), "M2 空格需求被吞：{spaced}");

    // 第四轮 M7/P0-A：数字/中文数字/动词前缀公司名必须脱敏，prompt 不含公司名，需求保留
    for (raw, needle) in [
        ("客户：一汽大众汽车有限公司，要2台交换机", "一汽"),
        ("甲方：三一重工股份有限公司，要2台交换机", "三一"),
        ("客户：360科技有限公司，要2台交换机", "360"),
        ("公司名称：58同城信息技术有限公司，要2台交换机", "58"),
        ("采购方：万达集团有限公司，要2台交换机", "万达"),
        ("用户单位：百果园集团有限公司，要2台交换机", "百果园"),
        ("客户：四方科技股份有限公司，要2台交换机", "四方"),
        ("客户：用友网络科技股份有限公司，要2台交换机", "用友"),
        ("客户：建设银行，要2台交换机", "建设银行"),
        ("客户：有友食品股份有限公司，要2台交换机", "有友"),
        ("客户：共进电子股份有限公司，要2台交换机", "共进"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M7 未脱敏：{raw} -> {out}");
        assert!(!out.contains(needle), "M7 残留 {needle}：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(!prompt.contains(needle), "M7 prompt 残留 {needle}：{raw} -> {out}");
        assert!(prompt.contains("2台交换机"), "M7 prompt 需求丢失：{raw} -> {out}");
    }
    for raw in ["客户：2台交换机", "客户：要2台交换机"] {
        let (out, _) = external_cli::sanitize_for_external(raw);
        assert!(out.contains("2台交换机"), "M7 需求被吞：{raw} -> {out}");
    }

    // 第四轮 M8/P0-B：金额限定词与合同价必须脱敏，prompt 不含金额
    for raw in [
        "预算约10万，要2台交换机",
        "报价约10万，要2台交换机",
        "报价不超过10万，要2台交换机",
        "预算大概十万，要2台交换机",
        "预算为人民币10万，要2台交换机",
        "总预算约10万，要2台交换机",
        "合同价10万，要2台交换机",
        "预算：约十万，要2台交换机",
        "项目预算约10万，要2台交换机",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M8 未脱敏：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(!prompt.contains("10万") && !prompt.contains("十万") && !prompt.contains("50万"), "M8 prompt 残留金额：{raw} -> {out}");
        assert!(prompt.contains("2台交换机"), "M8 prompt 需求丢失：{raw} -> {out}");
    }

    // 第四轮 M9/P1-C：无标点公司/姓名/帮忙/我们公司后不得吞掉需求
    for raw in [
        "客户：腾讯科技有限公司要2台交换机",
        "客户：腾讯科技有限公司需要2台交换机",
        "甲方：腾讯科技有限公司要2台交换机",
        "客户：张三要2台交换机",
        "联系人：张三要2台交换机",
        "客户：帮忙配2台交换机",
        "客户 帮我们配2台交换机",
        "客户 我们公司要2台交换机",
        "公司名称：腾讯科技 深圳 有限公司要2台交换机",
    ] {
        let (out, _) = external_cli::sanitize_for_external(raw);
        assert!(out.contains("2台交换机"), "M9 需求被吞：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(prompt.contains("2台交换机"), "M9 prompt 需求丢失：{raw} -> {out}");
    }
    let (full_mask, _) = external_cli::sanitize_for_external("客户：腾讯科技（深圳）有限公司，要2台交换机");
    assert!(full_mask.contains("[客户]") && !full_mask.contains("腾讯") && full_mask.contains("2台交换机"), "M9 括号公司名：{full_mask}");
    // 第五轮 M12/P0-A2：数字+量词/我们/我司/打算/计划/采购 开头时仍遮公司名
    for (raw, needle) in [
        ("客户：三只松鼠股份有限公司，要2台交换机", "三只松鼠"),
        ("客户：三只松鼠，预算约10万，要2台交换机", "三只松鼠"),
        ("客户：360路桥有限公司，要2台交换机", "360路桥"),
        ("客户：我们公司是腾讯科技有限公司，要2台交换机", "腾讯科技"),
        ("客户：我司是腾讯科技有限公司，要2台交换机", "腾讯科技"),
        ("客户：我们公司叫一汽大众汽车有限公司，要2台交换机", "一汽大众"),
        ("客户：打算采购腾讯科技有限公司的设备，要2台交换机", "腾讯科技"),
        ("客户：计划上腾讯科技有限公司的交换机2台", "腾讯科技"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M12 未脱敏：{raw} -> {out}");
        assert!(!out.contains(needle), "M12 残留 {needle}：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(!prompt.contains(needle), "M12 prompt 残留 {needle}：{raw} -> {out}");
    }
    for raw in ["客户：2台交换机", "客户：要2台交换机"] {
        let (out, _) = external_cli::sanitize_for_external(raw);
        assert!(out.contains("2台交换机"), "M12 误吞需求：{raw} -> {out}");
    }

    // 第五轮 M13/P1-E2：报价/预算句式、1万5 尾巴、人民币金额
    for raw in [
        "报价不高于10万，要2台交换机",
        "报价在10万左右，要2台交换机",
        "预算控制在10万，要2台交换机",
        "报价在十万以内，要2台交换机",
        "预算最多10万，要2台交换机",
        "报价封顶10万，要2台交换机",
        "人民币10万，要2台交换机",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M13 未脱敏：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(!prompt.contains("10万") && !prompt.contains("十万"), "M13 prompt 残留金额：{raw} -> {out}");
        assert!(prompt.contains("2台交换机"), "M13 prompt 需求丢失：{raw} -> {out}");
    }
    for raw in ["预算1万5", "预算1万5千"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && !out.ends_with('5') && !out.contains("5千"), "M13 尾巴残留：{raw} -> {out}");
    }

    // M17：两个网点 等跨城地点词不当作摄像头路数（摄像头计数由 semantic 单测锁定）
    // 第六轮 M16/M19：多段公司名/分支/多公司、需求中厂商名保留台数、跨分句金额
    for (raw, needles) in [
        ("客户：中国移动通信集团广东有限公司，要2台交换机", vec!["中国移动", "广东有限公司"]),
        ("客户：中国移动通信集团广东有限公司要2台交换机", vec!["中国移动", "广东有限公司"]),
        ("客户：腾讯科技（深圳）有限公司东莞分公司，要2台交换机", vec!["腾讯科技", "东莞分公司"]),
        ("客户：腾讯科技有限公司（深圳）有限公司，要2台交换机", vec!["腾讯科技", "（深圳）有限公司"]),
        ("客户：中国银行股份有限公司广东省分行，要2台交换机", vec!["中国银行", "广东省分行"]),
        ("客户：中国电信集团有限公司广东分公司，要2台交换机", vec!["中国电信", "广东分公司"]),
        ("客户：腾讯科技有限公司与华为技术有限公司合作，要2台交换机", vec!["腾讯科技", "华为技术"]),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M16 未脱敏：{raw} -> {out}");
        for n in &needles {
            assert!(!out.contains(n), "M16 残留 {n}：{raw} -> {out}");
        }
        assert!(out.contains("2台交换机"), "M16 吞需求：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        for n in &needles {
            assert!(!prompt.contains(n), "M16 prompt 残留 {n}：{raw} -> {out}");
        }
        assert!(prompt.contains("2台交换机"), "M16 prompt 吞需求：{raw} -> {out}");
    }
    for (raw, tail) in [
        ("客户：要2台腾讯科技有限公司的交换机", "要2台"),
        ("客户：需要2台华为技术有限公司的交换机", "需要2台"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M19 未脱敏：{raw} -> {out}");
        assert!(out.contains(tail), "M19 丢台数：{raw} -> {out}");
        assert!(!out.contains("腾讯科技") && !out.contains("华为技术"), "M19 残留厂商：{raw} -> {out}");
    }
    for raw in ["预算不清楚，大概10万，要2台交换机", "预算还没定，约10万", "报价还没出，大概10万"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M19 金额未脱敏：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(!prompt.contains("10万"), "M19 prompt 残留金额：{raw} -> {out}");
        if raw.contains("2台交换机") {
            assert!(prompt.contains("2台交换机"), "M19 prompt 丢需求：{raw} -> {out}");
        }
    }
    let (pixel, _) = external_cli::sanitize_for_external("预算1000万像素摄像头2台");
    assert!(pixel.contains("1000万像素") && pixel.contains("2台"), "M19 像素事实被过遮：{pixel}");

    // 第七轮 M21–M23：需求前缀+数字/中文数字公司名、逗号客户列表/想买类、跨分句直接金额
    for (raw, needle, tail) in [
        ("客户：要2台360科技有限公司的交换机", "360", "要2台"),
        ("客户：需要2台360科技有限公司的交换机", "360", "需要2台"),
        ("客户：要2台58同城信息技术有限公司的交换机", "58", "要2台"),
        ("客户：要2台三一重工股份有限公司的交换机", "三一", "要2台"),
        ("客户：帮我们配2台三一重工股份有限公司的交换机", "三一", "2台"),
        ("客户：请帮配2台360科技有限公司的交换机", "360", "2台"),
        ("客户：要2台一汽大众汽车有限公司的交换机", "一汽", "要2台"),
        ("客户：要2台万达集团有限公司的交换机", "万达", "要2台"),
        ("客户：要2台百果园集团有限公司的交换机", "百果园", "要2台"),
        ("客户：要2台四方科技股份有限公司的交换机", "四方", "要2台"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M21 未脱敏：{raw} -> {out}");
        assert!(!out.contains(needle), "M21 残留 {needle}：{raw} -> {out}");
        assert!(out.contains(tail) && out.contains("交换机"), "M21 吞需求：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(!prompt.contains(needle), "M21 prompt 残留 {needle}：{raw} -> {out}");
        assert!(prompt.contains(tail) && prompt.contains("交换机"), "M21 prompt 丢需求：{raw} -> {out}");
    }
    for raw in [
        "客户：腾讯科技有限公司，华为技术有限公司，要2台交换机",
        "客户：腾讯科技有限公司，华为技术有限公司",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M22 未脱敏：{raw} -> {out}");
        for needle in ["腾讯科技", "华为技术", "有限公司"] {
            assert!(!out.contains(needle), "M22 残留 {needle}：{raw} -> {out}");
        }
        if raw.contains("2台交换机") {
            assert!(out.contains("2台交换机"), "M22 吞需求：{raw} -> {out}");
        }
        let prompt = external_cli::build_prompt(&out);
        for needle in ["腾讯科技", "华为技术", "有限公司"] {
            assert!(!prompt.contains(needle), "M22 prompt 残留 {needle}：{raw} -> {out}");
        }
        if raw.contains("2台交换机") {
            assert!(prompt.contains("2台交换机"), "M22 prompt 丢需求：{raw} -> {out}");
        }
    }
    for raw in [
        "客户：想买2台腾讯科技有限公司的交换机",
        "客户：打算买2台腾讯科技有限公司的交换机",
        "客户：我想买2台腾讯科技有限公司的交换机",
        "客户：准备采购2台腾讯科技有限公司的交换机",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M22 未脱敏：{raw} -> {out}");
        assert!(out.contains("2台") && out.contains("交换机"), "M22 吞台数：{raw} -> {out}");
        assert!(!out.contains("腾讯科技"), "M22 残留厂商：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(prompt.contains("2台") && prompt.contains("交换机"), "M22 prompt 丢需求：{raw} -> {out}");
        assert!(!prompt.contains("腾讯科技"), "M22 prompt 残留厂商：{raw} -> {out}");
    }
    for raw in ["客户：2台交换机", "客户：要2台交换机", "客户：需要2台交换机", "客户：帮忙配2台交换机"] {
        let (out, _) = external_cli::sanitize_for_external(raw);
        assert!(out.contains("2台交换机"), "M22 误吞需求：{raw} -> {out}");
    }
    for raw in [
        "预算还没定，10万，要2台交换机",
        "预算不清楚，10万，要2台交换机",
        "报价还没出，10万，要2台交换机",
        "预算还没定，10万左右，要2台交换机",
        "预算还没定，十万，要2台交换机",
        "预算还没定，10万",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M23 金额未脱敏：{raw} -> {out}");
        assert!(!out.contains("10万") && !out.contains("十万"), "M23 金额残留：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(!prompt.contains("10万") && !prompt.contains("十万"), "M23 prompt 金额残留：{raw} -> {out}");
        if raw.contains("2台交换机") {
            assert!(prompt.contains("2台交换机"), "M23 prompt 丢需求：{raw} -> {out}");
        }
    }
    for raw in ["预算1000万像素摄像头2台", "预算带机量10万", "预算带机量10万台", "10万像素摄像头2台"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(!changed, "M23 设备事实被过遮：{raw} -> {out}");
    }

    // 第八轮 M25–M28：金额修饰/区间/多逗号/中文设备事实、需求动词、逗号后补公司名
    for raw in [
        "预算还没定，说是10万",
        "预算还没定，好像10万",
        "预算还没定，预计10万",
        "预算还没定，暂定10万",
        "预算还没定，10万到20万",
        "预算还没定，10万-20万",
        "预算还没定，十万到二十万",
        "预算还没定，10到20万",
        "预算还没定，跟去年一样，10万",
        "预算还没定，10万到20万，要2台交换机",
        "预算还没定，说是10万，要2台交换机",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M25 未脱敏：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        for bad in ["10万", "20万", "十万", "二十万"] {
            assert!(!out.contains(bad), "M25 残留 {bad}：{raw} -> {out}");
            assert!(!prompt.contains(bad), "M25 prompt 残留 {bad}：{raw} -> {out}");
        }
        if raw.contains("2台交换机") {
            assert!(prompt.contains("2台交换机"), "M25 prompt 丢需求：{raw} -> {out}");
        }
    }
    for raw in ["预算还没定，十万台交换机", "两万台交换机", "十万像素摄像头2台", "十万个摄像头"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(!changed && !out.contains("[金额]"), "M25 中文设备事实被过遮：{raw} -> {out}");
    }
    for (raw, needle) in [
        ("客户：采购2台腾讯科技有限公司的交换机", "腾讯科技"),
        ("客户：购买2台腾讯科技有限公司的交换机", "腾讯科技"),
        ("客户：配置2台腾讯科技有限公司的交换机", "腾讯科技"),
        ("客户：部署2台腾讯科技有限公司的交换机", "腾讯科技"),
        ("客户：帮我配2台腾讯科技有限公司的交换机", "腾讯科技"),
        ("客户：配2台腾讯科技有限公司的交换机", "腾讯科技"),
        ("客户：来2台腾讯科技有限公司的交换机", "腾讯科技"),
        ("客户：帮我配2台一汽大众汽车有限公司的交换机", "一汽"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && !out.contains(needle), "M26 未脱敏/残留：{raw} -> {out}");
        assert!(out.contains("2台") && out.contains("交换机"), "M26 吞需求：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(prompt.contains("2台") && prompt.contains("交换机") && !prompt.contains(needle), "M26 prompt 异常：{raw} -> {out}");
    }
    for raw in ["客户：采购2台交换机", "客户：购买2台交换机", "客户：配置2台交换机", "客户：部署2台交换机", "客户：帮我配2台交换机", "客户：配2台交换机", "客户：来2台交换机"] {
        let (out, _) = external_cli::sanitize_for_external(raw);
        assert!(!out.contains("[客户]") && out.contains("2台交换机"), "M26 无公司需求被假脱敏：{raw} -> {out}");
    }
    let (tail_company, changed) = external_cli::sanitize_for_external("客户：要2台交换机，360科技有限公司");
    assert!(changed && !tail_company.contains("360") && tail_company.contains("2台交换机"), "M28 逗号后补公司名吞需求：{tail_company}");
    let prompt = external_cli::build_prompt(&tail_company);
    assert!(!prompt.contains("360") && prompt.contains("2台交换机"), "M28 prompt 异常：{tail_company}");

    // 第九轮 M29–M31：金额自然修饰/多金额/X多、复合需求动词、SD-WAN 地点封闭
    for raw in [
        "预算还没定，但大概10万",
        "预算还没定，不过10万左右",
        "预算还没定，听说10万",
        "预算还没定，听说是10万",
        "预算还没定，额度大概10万",
        "预算还没定，最高不超过20万",
        "预算还没定，至多20万",
        "预算还没定，20多万",
        "预算还没定，大概20多万",
        "预算还没定，10万左右，封顶20万",
        "预算还没定，5万到10万，最高不超过20万",
        "预算还没定，去年是10万，今年20万",
        "预算还没定，去年10万，今年大概20万",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed, "M29 未脱敏：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        for bad in ["10万", "20万", "十万", "二十万", "20多"] {
            assert!(!out.contains(bad), "M29 残留 {bad}：{raw} -> {out}");
            assert!(!prompt.contains(bad), "M29 prompt 残留 {bad}：{raw} -> {out}");
        }
    }
    for raw in ["预算还没定，十万台交换机", "两万台交换机", "十万像素摄像头2台", "十万个摄像头", "十万口交换机", "两万套设备", "二十万人", "预算还没定，十万张桌子"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(!changed && !out.contains("[金额]"), "M29 设备事实被过遮：{raw} -> {out}");
    }
    for (raw, needle, verb) in [
        ("客户：要买2台腾讯科技有限公司的交换机", "腾讯科技", "要买"),
        ("客户：要采购2台腾讯科技有限公司的交换机", "腾讯科技", "要采购"),
        ("客户：要配置2台腾讯科技有限公司的交换机", "腾讯科技", "要配置"),
        ("客户：打算上2台腾讯科技有限公司的交换机", "腾讯科技", "打算上"),
        ("客户：准备上2台腾讯科技有限公司的交换机", "腾讯科技", "准备上"),
        ("客户：准备装2台腾讯科技有限公司的交换机", "腾讯科技", "准备装"),
        ("客户：准备部署2台腾讯科技有限公司的交换机", "腾讯科技", "准备部署"),
        ("客户：想配置2台腾讯科技有限公司的交换机", "腾讯科技", "想配置"),
        ("客户：计划部署2台腾讯科技有限公司的交换机", "腾讯科技", "计划部署"),
        ("客户：打算配2台腾讯科技有限公司的交换机", "腾讯科技", "打算配"),
        ("客户：求购2台腾讯科技有限公司的交换机", "腾讯科技", "求购"),
        ("客户：订购2台腾讯科技有限公司的交换机", "腾讯科技", "订购"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && !out.contains(needle), "M30 未脱敏/残留：{raw} -> {out}");
        assert!(out.contains(&format!("{verb}2台")) && out.contains("交换机"), "M30 吞需求/动词：{raw} -> {out}");
        let prompt = external_cli::build_prompt(&out);
        assert!(prompt.contains("2台") && prompt.contains("交换机") && !prompt.contains(needle), "M30 prompt 异常：{raw} -> {out}");
    }
    for raw in ["客户：要买2台交换机", "客户：要采购2台交换机", "客户：要配置2台交换机", "客户：打算上2台交换机", "客户：准备上2台交换机", "客户：准备装2台交换机", "客户：准备部署2台交换机", "客户：想配置2台交换机", "客户：计划部署2台交换机", "客户：打算配2台交换机", "客户：求购2台交换机", "客户：订购2台交换机"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(!changed && !out.contains("[客户]") && out.contains("2台交换机"), "M30 无公司需求被假脱敏：{raw} -> {out}");
    }
    for raw in ["总部和手机要组网", "总部和平板要组网", "总部和考勤机要组网", "总部和门铃要组网", "办公室和扫描仪要组网", "总部和生产线要组网", "总部和椅子要组网", "总部和桌子要组网"] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M31 设备并列仍放行：{raw} -> {u:?}");
    }

    // 第十轮 M33 金额语境不过遮设备/容量事实、不漏遮单价/超长前序句；M36 二十多万不拆两块
    for (raw, must_keep) in [
        ("预算10万，要2台万兆交换机", "要2台万兆交换机"),
        ("预算10万，要2台万兆光口交换机", "要2台万兆光口交换机"),
        ("预算10万，要万兆交换机", "要万兆交换机"),
        ("预算还没定，要2台万兆交换机", "要2台万兆交换机"),
        ("报价10万，含3年维保，要2台万兆交换机", "要2台万兆交换机"),
        ("预算10万，要2个万兆口", "要2个万兆口"),
        ("预算10万，带机量10万", "带机量10万"),
        ("预算10万，需要1台带机量10万的出口网关", "带机量10万"),
        ("预算10万，带机量10万用户", "带机量10万用户"),
        ("预算还没定，要1台带机量10万的网关", "带机量10万"),
        ("预算10万，支持10万条并发", "支持10万条并发"),
    ] {
        let (out, _) = external_cli::sanitize_for_external(raw);
        assert!(out.contains(must_keep), "M33 设备/容量事实被过遮：{raw} -> {out}");
        assert!(!out.contains("[金额]兆") && !out.contains("带机量[金额]") && !out.contains("支持[金额]条并发"), "M33 过遮：{raw} -> {out}");
    }
    let (price_out, price_changed) = external_cli::sanitize_for_external("单价3万，预算还没定，总价30万");
    assert!(price_changed && !price_out.contains("3万") && !price_out.contains("30万"), "M33 单价/总价漏遮：{price_out}");
    let long_raw = format!("预算还没定,{}，10万", "说".repeat(140));
    let (long_out, long_changed) = external_cli::sanitize_for_external(&long_raw);
    assert!(long_changed && !long_out.contains("10万") && long_out.contains("[金额]"), "M33 超长前序句漏遮：{long_out}");
    let (cn_multi, cn_changed) = external_cli::sanitize_for_external("预算还没定，二十多万");
    assert!(cn_changed && cn_multi == "预算还没定，[金额]", "M36 二十多万应整体金额块：{cn_multi}");

    // 第十轮 M34 复合需求动词：有公司保留原动词+2台；无公司不得改写或伪造 [客户]
    for (raw, verb) in [
        ("客户：要加2台腾讯科技有限公司的交换机", "要加"),
        ("客户：想加2台腾讯科技有限公司的交换机", "想加"),
        ("客户：打算加2台腾讯科技有限公司的交换机", "打算加"),
        ("客户：准备加2台腾讯科技有限公司的交换机", "准备加"),
        ("客户：打算安装2台腾讯科技有限公司的交换机", "打算安装"),
        ("客户：准备安装2台腾讯科技有限公司的交换机", "准备安装"),
        ("客户：想安装2台腾讯科技有限公司的交换机", "想安装"),
        ("客户：计划安装2台腾讯科技有限公司的交换机", "计划安装"),
        ("客户：要换2台腾讯科技有限公司的交换机", "要换"),
        ("客户：打算换2台腾讯科技有限公司的交换机", "打算换"),
        ("客户：准备换2台腾讯科技有限公司的交换机", "准备换"),
        ("客户：要新增2台腾讯科技有限公司的交换机", "要新增"),
        ("客户：要扩容2台腾讯科技有限公司的交换机", "要扩容"),
        ("客户：打算扩容2台腾讯科技有限公司的交换机", "打算扩容"),
        ("客户：准备新增2台腾讯科技有限公司的交换机", "准备新增"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && !out.contains("腾讯科技"), "M34 未脱敏/残留：{raw} -> {out}");
        assert!(out.contains(&format!("{verb}2台")) && out.contains("交换机"), "M34 吞需求/动词：{raw} -> {out}");
    }
    // 无公司例：客户：要加2台交换机 应保持原句且不伪造 [客户]
    for verb in ["要加", "想加", "打算加", "准备加", "打算安装", "准备安装", "想安装", "计划安装", "要换", "打算换", "准备换", "要新增", "要扩容", "打算扩容", "准备新增"] {
        let raw = format!("客户：{verb}2台交换机");
        let (out, changed) = external_cli::sanitize_for_external(&raw);
        assert!(!changed && !out.contains("[客户]") && out.contains(&format!("{verb}2台交换机")), "M34 无公司需求被假脱敏/吞：{raw} -> {out}");
    }

    // 第十轮 M35 SD-WAN 地点对：非地点旁路拒绝、合法地点/出口网关句放行
    for raw in ["总部和椅子区要组网，2台出口网关", "总部和桌子区要组网，2台出口网关", "总部和电梯区要组网，2台出口网关", "总部和椅子广场要组网，要2台出口网关", "总部和区域代理要组网，要2台出口网关，公司组网用", "总部和中心负责人要组网，要2台出口网关，公司组网用"] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M35 非地点旁路仍放行：{raw} -> {u:?}");
    }
    for raw in ["总部和办公区要2台出口网关，公司组网用，摄像头20路回传", "办公室和仓库要2台出口网关，公司组网用", "深圳和北京要2台出口网关，公司组网用", "深圳到北京要2台出口网关，公司组网用", "深圳和烟台要组网", "北京和烟台要组网", "深圳和台北要组网", "总部和机房要组网", "总部和机场要组网", "总部和生产基地要组网", "总部和生产厂区要组网"] {
        let u = external_cli::ungrounded_terms(raw, "异地组网（SD-WAN），2台出口网关，20路摄像头回传总部上墙");
        assert!(!u.iter().any(|x| x.contains("SD-WAN")), "M35 合法地点/网关句被误拒：{raw} -> {u:?}");
    }

    // 第十一轮 M37 容量事实在系词/冒号/空格/约数/达到/超过 后仍保留；前序预算仍遮掉
    for raw in [
        "预算10万，带机量是10万",
        "预算10万，带机量：10万",
        "预算10万，带机量 10万",
        "预算10万，带机量约10万",
        "预算10万，带机量为10万",
        "预算10万，带机量达10万",
        "预算10万，带机量达到10万",
        "预算10万，带机量最高10万",
        "预算10万，带机量超过10万",
        "预算10万，并发是10万",
        "预算10万，带宽是10万",
        "预算10万，带宽：10万",
        "预算10万，像素是1000万",
        "预算10万，像素为1000万",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        let fact = raw.split('，').nth(1).expect("M37 句式应含逗号");
        assert!(changed && out.starts_with("预算[金额]，") && out.contains(fact), "M37 容量事实被遮/预算漏遮：{raw} -> {out}");
    }

    // 第十一轮 M38 副词前缀（还/再/又/也）复合需求：有公司保留完整需求；无公司不改写不伪造
    for (raw, need) in [
        ("客户：还要买2台腾讯科技有限公司的交换机", "还要买2台"),
        ("客户：要再买2台腾讯科技有限公司的交换机", "要再买2台"),
        ("客户：还要加2台腾讯科技有限公司的交换机", "还要加2台"),
        ("客户：还要换2台腾讯科技有限公司的交换机", "还要换2台"),
        ("客户：还要2台腾讯科技有限公司的交换机", "还要2台"),
        ("客户：还需要2台腾讯科技有限公司的交换机", "还需要2台"),
        ("客户：想再配2台腾讯科技有限公司的交换机", "想再配2台"),
        ("客户：准备再采购2台腾讯科技有限公司的交换机", "准备再采购2台"),
        ("客户：打算再买2台腾讯科技有限公司的交换机", "打算再买2台"),
        ("客户：要换腾讯科技有限公司的交换机", "要换"),
        ("客户：要加腾讯科技有限公司的交换机", "要加"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && !out.contains("腾讯科技") && out.contains(need) && out.contains("交换机"), "M38 吞副词/动词/残留：{raw} -> {out}");
    }
    for raw in [
        "客户：还要买2台交换机",
        "客户：要再买2台交换机",
        "客户：还要加2台交换机",
        "客户：还要换2台交换机",
        "客户：还要2台交换机",
        "客户：还需要2台交换机",
        "客户：想再配2台交换机",
        "客户：准备再采购2台交换机",
        "客户：打算再买2台交换机",
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(!changed && !out.contains("[客户]") && out == raw, "M38 无公司需求被改写/假脱敏：{raw} -> {out}");
    }

    // 第十一轮 M39 摄像头回传分句不因语序误拒；M40 行政后缀城市放行、家具/销售对象封闭拒绝
    for raw in [
        "总部和办公区要2台出口网关，摄像头20路回传，需要组网",
        "总部和办公区摄像头20路回传，要2台出口网关组网",
        "深圳和北京要2台出口网关，摄像头20路回传，需要组网",
        "深圳和烟台市要组网",
        "深圳市和烟台市要组网",
        "深圳和台北市要组网",
        "总部和烟台市要组网",
        "总部和研发中心要组网",
        "总部和客服中心要组网",
    ] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(!u.iter().any(|x| x.contains("SD-WAN")), "M39/M40 合法地点/摄像头语序被误拒：{raw} -> {u:?}");
    }
    for raw in [
        "总部和椅子中心要组网，2台出口网关",
        "总部和桌子中心要组网，2台出口网关",
        "总部和电梯区域要组网，2台出口网关",
        "总部和椅子区域要组网，2台出口网关",
        "总部和区域经销商要组网，要2台出口网关，公司组网用",
    ] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M39/M40 非地点旁路仍放行：{raw} -> {u:?}");
    }

    let cap = PortCapacity::default();

    // B2 非数字防幻觉：假 CLI 新增千兆/PoE 必须回退
    let hallu = write_script(
        &dir.0,
        "hallu.sh",
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "doubao 2.39.2"; exit 0; fi
printf '%s\n' '{"type":"result","result":{"type":"text","content":"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口，需PoE\",\"evidence\":[\"两台24口交换机\"],\"missing\":[]}"}}'
"#,
    );
    match external_cli::try_external_with_binary("要两台24口交换机", &cap, PROVIDER_DOUBAO, &hallu) {
        ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term"), "{line}"),
        _ => panic!("B2：新增非数字能力词项必须回退"),
    }

    // N2 误回退：合法归一化（千兆口→千兆电口、AC→AC控制器、GE口→电口、跨城→SD-WAN）必须采用
    let say = |name: &str, resp: &str| -> PathBuf {
        write_script(
            &dir.0,
            name,
            &format!("#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"doubao 2.39.2\"; exit 0; fi\nprintf '%s\\n' '{{\"type\":\"result\",\"result\":{{\"type\":\"text\",\"content\":\"{resp}\"}}}}'\n"),
        )
    };
    let gige_ok = say("gige-ok.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口\",\"evidence\":[\"2台24口千兆交换机\"],\"missing\":[]}"#);
    match external_cli::try_external_with_binary("要2台24口千兆交换机", &cap, PROVIDER_DOUBAO, &gige_ok) {
        ExternalOutcome::Parsed { demand, .. } => {
            assert!(has_slot(&demand, "copper_gige_ports"), "{demand}");
        }
        other => panic!("N2 千兆口→千兆电口被误回退：{}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
    }
    let gige2 = say("gige2-ok.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口\",\"evidence\":[\"2台24个千兆口交换机\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要2台24个千兆口交换机", &cap, PROVIDER_DOUBAO, &gige2), ExternalOutcome::Parsed { .. }), "N2 千兆口复数被误回退");
    let geok = say("ge-ok.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口\",\"evidence\":[\"2台24个GE口交换机\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要2台24个GE口交换机", &cap, PROVIDER_DOUBAO, &geok), ExternalOutcome::Parsed { .. }), "N2 GE口被误回退");
    let acok = say("ac-ok.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"1台AC控制器\",\"evidence\":[\"要1台AC\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要1台AC", &cap, PROVIDER_DOUBAO, &acok), ExternalOutcome::Parsed { .. }), "N2 1台AC 被误回退");
    let cross = "深圳和北京两个办公点要组网，摄像头20路要回总部上墙";
    let crossok = say("cross-ok.sh", r#"{\"intent\":\"cross_site_cctv\",\"normalized_text\":\"两个地点异地组网（SD-WAN），20路摄像头回传总部上墙\",\"evidence\":[\"深圳和北京两个办公点要组网\",\"20路摄像头要回总部上墙\"],\"missing\":[]}"#);
    match external_cli::try_external_with_binary(cross, &cap, PROVIDER_DOUBAO, &crossok) {
        ExternalOutcome::Parsed { demand, line, .. } => {
            assert_eq!(demand["context"]["cameras_total"], "20", "P0-C 跨城摄像头应为20: {demand}");
            assert!(line.contains("摄像头=20"), "P0-C 行内应写摄像头=20: {line}");
            let sw = demand["lines"].as_array().unwrap().iter().find(|l| l["class"] == "switch").expect("跨城应有 PoE 交换机");
            let hard = sw["hard"].as_array().unwrap();
            assert!(hard.iter().any(|h| h["slot"] == "poe_budget_w" && h["at_least"] == 160), "P0-C PoE 功率应按20路×8W=160W: {sw}");
            assert!(hard.iter().any(|h| h["slot"] == "poe" && h["at_least"] == 20), "P0-C PoE 口应按20路: {sw}");
        }
        other => panic!("N2 跨城 SD-WAN 被误回退：{}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
    }
    // 第三轮 P1-G：WiFi AC 不得误判 AC 控制器；泛「组网」不得为 SD-WAN 背书
    let wifi = say("wifi-ac-ok.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"4台无线AP，支持WiFi AC\",\"evidence\":[\"要4台无线AP\",\"WiFi5\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要4台无线AP，WiFi5", &cap, PROVIDER_DOUBAO, &wifi), ExternalOutcome::Parsed { .. }), "P1-G WiFi AC 被误回退");
    let generic_net = say("generic-net.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台出口网关，需SD-WAN\",\"evidence\":[\"要2台出口网关\",\"公司组网用\"],\"missing\":[]}"#);
    match external_cli::try_external_with_binary("要2台出口网关，公司组网用", &cap, PROVIDER_DOUBAO, &generic_net) {
        ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "{line}"),
        _ => panic!("P1-G 泛组网不得采用 SD-WAN"),
    }
    // 第三轮 P1-H：口语「个」在千兆交换机/AP 前应与「台」兼容，24个千兆电口仍按端口
    let ge_count = say("ge-count.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口\",\"evidence\":[\"要2个千兆交换机\",\"24口\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要2个千兆交换机，24口", &cap, PROVIDER_DOUBAO, &ge_count), ExternalOutcome::Parsed { .. }), "P1-H 2个千兆交换机被误杀");
    let ge_ap = say("ge-ap.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"3台无线AP\",\"evidence\":[\"要3个千兆AP\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要3个千兆AP", &cap, PROVIDER_DOUBAO, &ge_ap), ExternalOutcome::Parsed { .. }), "P1-H 3个千兆AP 被误杀");
    // 第四轮 M10/P1-D：AC 前后数量语境、总部/分公司单点 SD-WAN 回退、无总部跨城放行
    for (name, raw, resp) in [
        ("ac-2", "要AC 2台", r#"{\"intent\":\"general\",\"normalized_text\":\"2台AC控制器\",\"evidence\":[\"要AC 2台\"],\"missing\":[]}"#),
        ("ac-colon", "AC：2台", r#"{\"intent\":\"general\",\"normalized_text\":\"2台AC控制器\",\"evidence\":[\"AC：2台\"],\"missing\":[]}"#),
        ("ac-gong", "AC共2台", r#"{\"intent\":\"general\",\"normalized_text\":\"2台AC控制器\",\"evidence\":[\"AC共2台\"],\"missing\":[]}"#),
        ("ac-cn1", "要AC一台", r#"{\"intent\":\"general\",\"normalized_text\":\"1台AC控制器\",\"evidence\":[\"要AC一台\"],\"missing\":[]}"#),
        ("ac-en1", "要AC 1台", r#"{\"intent\":\"general\",\"normalized_text\":\"1台AC控制器\",\"evidence\":[\"要AC 1台\"],\"missing\":[]}"#),
    ] {
        let script = say(&format!("{name}.sh"), resp);
        assert!(matches!(external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script), ExternalOutcome::Parsed { .. }), "M10 AC 被误回退：{raw}");
    }
    for raw in ["总部要2台出口网关，公司组网用", "分公司要2台出口网关，公司组网用"] {
        let script = say(&format!("sdwan-{}.sh", if raw.starts_with("总部") { "hq" } else { "branch" }), r#"{\"intent\":\"general\",\"normalized_text\":\"2台出口网关，需SD-WAN\",\"evidence\":[\"要2台出口网关\",\"公司组网用\"],\"missing\":[]}"#);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "{line}"),
            _ => panic!("M10 单点 SD-WAN 不得采用：{raw}"),
        }
    }
    let cross2 = "深圳和北京两个办公区要组网，摄像头20路要回传";
    let cross2ok = say("cross2-ok.sh", r#"{\"intent\":\"cross_site_cctv\",\"normalized_text\":\"两个地点异地组网（SD-WAN），20路摄像头回传总部上墙\",\"evidence\":[\"深圳和北京两个办公区要组网\",\"20路摄像头要回传\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary(cross2, &cap, PROVIDER_DOUBAO, &cross2ok), ExternalOutcome::Parsed { .. }), "M10 无总部跨城 SD-WAN 被误拒");
    // 第五轮 M14/P1-F2：地点对/城市/多地点跨城 SD-WAN 放行，AC要2台 放行
    for (name, raw, evidence) in [
        ("m14-city-pair-1", "深圳和北京要组网，摄像头20路要回总部上墙", r#"[\"深圳和北京要组网\",\"20路摄像头要回总部上墙\"]"#),
        ("m14-city-pair-2", "北京和上海要组网，摄像头20路要回总部上墙", r#"[\"北京和上海要组网\",\"20路摄像头要回总部上墙\"]"#),
        ("m14-two-city", "两个城市要组网，摄像头20路要回总部上墙", r#"[\"两个城市要组网\",\"20路摄像头要回总部上墙\"]"#),
        ("m14-multi-place", "多地点要组网，摄像头20路要回总部上墙", r#"[\"多地点要组网\",\"20路摄像头要回总部上墙\"]"#),
    ] {
        let resp = format!(r#"{{\"intent\":\"cross_site_cctv\",\"normalized_text\":\"异地组网（SD-WAN），20路摄像头回传总部上墙\",\"evidence\":{evidence},\"missing\":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, line, .. } => {
                assert_eq!(demand["context"]["cameras_total"], "20", "M17 跨城摄像头应保持20：{raw} -> {demand}");
                assert!(line.contains("摄像头=20"), "M17 行内应写摄像头=20：{raw} -> {line}");
                let sw = demand["lines"].as_array().unwrap().iter().find(|l| l["class"] == "switch").expect("M17 跨城应有 PoE 交换机");
                let hard = sw["hard"].as_array().unwrap();
                assert!(hard.iter().any(|h| h["slot"] == "poe_budget_w" && h["at_least"] == 160), "M17 PoE 功率应按20路×8W=160W：{raw} -> {sw}");
                assert!(hard.iter().any(|h| h["slot"] == "poe" && h["at_least"] == 20), "M17 PoE 口应按20路：{raw} -> {sw}");
            }
            other => panic!("M14 跨城 SD-WAN 被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    let ac_yao = say("ac-yao.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台AC控制器\",\"evidence\":[\"AC要2台\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("AC要2台", &cap, PROVIDER_DOUBAO, &ac_yao), ExternalOutcome::Parsed { .. }), "M14 AC要2台 被误拒");

    // 第六轮 M18：单场所设备并列/泛组网不得为 SD-WAN 背书；AC 一共/共有/有 放行
    for (name, raw, evidence) in [
        ("m18-hq-office", "总部要2台出口网关，公司组网用，办公和监控回传", r#"[\"总部要2台出口网关\",\"公司组网用\",\"办公和监控回传\"]"#),
        ("m18-hq-cam", "总部要2台出口网关，公司组网用，摄像头和门禁回传", r#"[\"总部要2台出口网关\",\"公司组网用\",\"摄像头和门禁回传\"]"#),
        ("m18-warehouse", "仓库需要组网，摄像头和门禁回传", r#"[\"仓库需要组网\",\"摄像头和门禁回传\"]"#),
        ("m18-office", "办公室要组网，电脑和摄像头回传", r#"[\"办公室要组网\",\"电脑和摄像头回传\"]"#),
        ("m18-shop", "门店要组网，收银和摄像头回传", r#"[\"门店要组网\",\"收银和摄像头回传\"]"#),
        // 第八轮 M27：WiFi/无线/电视/空调等设备能力并列不得背书 SD-WAN
        ("m18-wifi", "总部和WiFi要组网", r#"[\"总部和WiFi要组网\"]"#),
        ("m18-wireless", "总部办公和无线要组网", r#"[\"总部办公和无线要组网\"]"#),
        ("m18-store-wifi", "总部和门店要WiFi组网", r#"[\"总部和门店要WiFi组网\"]"#),
        ("m18-tv", "办公室和电视要组网", r#"[\"办公室和电视要组网\"]"#),
        ("m18-aircon", "总部和空调要组网", r#"[\"总部和空调要组网\"]"#),
        ("m18-wifi-gw", "总部和WiFi要2台出口网关，公司组网用", r#"[\"总部和WiFi要2台出口网关\",\"公司组网用\"]"#),
        // 第九轮 M31：手机/平板/考勤机/门铃/扫描仪/生产线等设备并列不得背书 SD-WAN
        ("m18-phone", "总部和手机要2台出口网关，公司组网用", r#"[\"总部和手机要2台出口网关\",\"公司组网用\"]"#),
        ("m18-pad", "总部和平板要2台出口网关，公司组网用", r#"[\"总部和平板要2台出口网关\",\"公司组网用\"]"#),
        ("m18-attendance", "总部和考勤机要2台出口网关，公司组网用", r#"[\"总部和考勤机要2台出口网关\",\"公司组网用\"]"#),
        ("m18-doorbell", "总部和门铃要2台出口网关，公司组网用", r#"[\"总部和门铃要2台出口网关\",\"公司组网用\"]"#),
        ("m18-scanner", "办公室和扫描仪要2台出口网关，公司组网用", r#"[\"办公室和扫描仪要2台出口网关\",\"公司组网用\"]"#),
        ("m18-line", "总部和生产线要2台出口网关，公司组网用", r#"[\"总部和生产线要2台出口网关\",\"公司组网用\"]"#),
    ] {
        let resp = format!(r#"{{\"intent\":\"general\",\"normalized_text\":\"出口网关，需SD-WAN\",\"evidence\":{evidence},\"missing\":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M18 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M18 单场所不得采用 SD-WAN：{raw}"),
        }
    }
    for (name, raw) in [
        ("m18-ac-yigong", "AC一共2台"),
        ("m18-ac-gongyou", "AC共有2台"),
        ("m18-ac-you", "AC有2台"),
    ] {
        let evidence = raw;
        let resp = format!(r#"{{\"intent\":\"general\",\"normalized_text\":\"2台AC控制器\",\"evidence\":[\"{evidence}\"],\"missing\":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { .. } => {}
            other => panic!("M18 AC 变体被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第十轮 M35：合法地点对 + 出口网关请求句应采用（SD-WAN 不再因「出口网关」被误拒）；非地点旁路仍回退
    for (name, raw, evidence) in [
        ("m35-hq-office", "总部和办公区要2台出口网关，公司组网用，摄像头20路回传", r#"[\"总部和办公区要2台出口网关\",\"公司组网用\"]"#),
        ("m35-office-warehouse", "办公室和仓库要2台出口网关，公司组网用", r#"[\"办公室和仓库要2台出口网关\",\"公司组网用\"]"#),
        ("m35-sz-bj", "深圳和北京要2台出口网关，公司组网用", r#"[\"深圳和北京要2台出口网关\",\"公司组网用\"]"#),
        ("m35-sz-to-bj", "深圳到北京要2台出口网关，公司组网用", r#"[\"深圳到北京要2台出口网关\",\"公司组网用\"]"#),
        ("m35-yantai-sz", "深圳和烟台要2台出口网关，公司组网用", r#"[\"深圳和烟台要2台出口网关\",\"公司组网用\"]"#),
        ("m35-yantai-bj", "北京和烟台要2台出口网关，公司组网用", r#"[\"北京和烟台要2台出口网关\",\"公司组网用\"]"#),
        ("m35-taipei", "深圳和台北要2台出口网关，公司组网用", r#"[\"深圳和台北要2台出口网关\",\"公司组网用\"]"#),
        ("m35-idc", "总部和机房要2台出口网关，公司组网用", r#"[\"总部和机房要2台出口网关\",\"公司组网用\"]"#),
        ("m35-airport", "总部和机场要2台出口网关，公司组网用", r#"[\"总部和机场要2台出口网关\",\"公司组网用\"]"#),
        ("m35-base", "总部和生产基地要2台出口网关，公司组网用", r#"[\"总部和生产基地要2台出口网关\",\"公司组网用\"]"#),
        ("m35-plant", "总部和生产厂区要2台出口网关，公司组网用", r#"[\"总部和生产厂区要2台出口网关\",\"公司组网用\"]"#),
    ] {
        let resp = format!(r#"{{\"intent\":\"general\",\"normalized_text\":\"2台出口网关，需SD-WAN\",\"evidence\":{evidence},\"missing\":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, line, .. } => {
                assert_eq!(demand["context"]["need_sdwan"], "true", "M35 应采用且 need_sdwan=true：{raw} -> {demand}");
                assert!(line.contains("结果=已采用"), "M35 行内应标已采用：{raw} -> {line}");
            }
            other => panic!("M35 合法地点/网关句被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    for (name, raw, evidence) in [
        ("m35-chair", "总部和椅子区要组网，2台出口网关", r#"[\"总部和椅子区要组网\",\"2台出口网关\"]"#),
        ("m35-role", "总部和中心负责人要组网，2台出口网关", r#"[\"总部和中心负责人要组网\",\"2台出口网关\"]"#),
        ("m35-square", "总部和椅子广场要组网，2台出口网关", r#"[\"总部和椅子广场要组网\",\"2台出口网关\"]"#),
        ("m35-agent", "总部和区域代理要组网，2台出口网关", r#"[\"总部和区域代理要组网\",\"2台出口网关\"]"#),
    ] {
        let resp = format!(r#"{{\"intent\":\"general\",\"normalized_text\":\"2台出口网关，需SD-WAN\",\"evidence\":{evidence},\"missing\":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M35 非地点旁路应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M35 非地点旁路不得采用 SD-WAN：{raw}"),
        }
    }

    // 第十一轮 M39：摄像头回传分句三种语序均应采用且 need_sdwan=true
    for (name, raw, evidence) in [
        ("m39-cam-after", "总部和办公区要2台出口网关，摄像头20路回传，需要组网", r#"["总部和办公区要2台出口网关","摄像头20路回传"]"#),
        ("m39-cam-before", "总部和办公区摄像头20路回传，要2台出口网关组网", r#"["总部和办公区摄像头20路回传","要2台出口网关组网"]"#),
        ("m39-cam-city", "深圳和北京要2台出口网关，摄像头20路回传，需要组网", r#"["深圳和北京要2台出口网关","摄像头20路回传"]"#),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":{evidence},"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, line, .. } => {
                assert_eq!(demand["context"]["need_sdwan"], "true", "M39 应采用且 need_sdwan=true：{raw} -> {demand}");
                assert!(line.contains("结果=已采用"), "M39 行内应标已采用：{raw} -> {line}");
            }
            other => panic!("M39 摄像头语序被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    // 第十一轮 M40：城市+行政后缀应采用；家具中心/区域与销售角色必须回退 SD-WAN
    let yantai_city = say("m40-yantai-city.sh", r#"{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["深圳和烟台市要2台出口网关","公司组网用"],"missing":[]}"#);
    match external_cli::try_external_with_binary("深圳和烟台市要2台出口网关，公司组网用", &cap, PROVIDER_DOUBAO, &yantai_city) {
        ExternalOutcome::Parsed { demand, line, .. } => {
            assert_eq!(demand["context"]["need_sdwan"], "true", "M40 烟台市应采用且 need_sdwan=true：{demand}");
            assert!(line.contains("结果=已采用"), "M40 行内应标已采用：{line}");
        }
        other => panic!("M40 烟台市被误拒：{}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
    }
    for (name, raw, evidence) in [
        ("m40-chair-center", "总部和椅子中心要组网，2台出口网关", r#"["总部和椅子中心要组网","2台出口网关"]"#),
        ("m40-table-center", "总部和桌子中心要组网，2台出口网关", r#"["总部和桌子中心要组网","2台出口网关"]"#),
        ("m40-elevator-region", "总部和电梯区域要组网，2台出口网关", r#"["总部和电梯区域要组网","2台出口网关"]"#),
        ("m40-chair-region", "总部和椅子区域要组网，2台出口网关", r#"["总部和椅子区域要组网","2台出口网关"]"#),
        ("m40-dealer", "总部和区域经销商要组网，要2台出口网关，公司组网用", r#"["总部和区域经销商要组网","要2台出口网关"]"#),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":{evidence},"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M40 非地点对象应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M40 非地点对象不得采用 SD-WAN：{raw}"),
        }
    }

    // 第十二轮 M44：无逗号摄像头/监控回传前置句应采用且 need_sdwan=true；负例仍回退 SD-WAN
    for (name, raw, evidence) in [
        ("m44-cam-nocomma", "总部和办公区摄像头20路回传要2台出口网关组网", r#"["总部和办公区摄像头20路回传","要2台出口网关组网"]"#),
        ("m44-mon-nocomma", "总部和办公区监控回传要2台出口网关组网", r#"["总部和办公区监控回传","要2台出口网关组网"]"#),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":{evidence},"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, line, .. } => {
                assert_eq!(demand["context"]["need_sdwan"], "true", "M44 应采用且 need_sdwan=true：{raw} -> {demand}");
                assert!(line.contains("结果=已采用"), "M44 行内应标已采用：{raw} -> {line}");
            }
            other => panic!("M44 无逗号业务分句被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    for (name, raw, evidence) in [
        ("m44-neg-mon", "总部和监控要组网，2台出口网关", r#"["总部和监控要组网","2台出口网关"]"#),
        ("m44-neg-cam", "总部和摄像头要组网，2台出口网关", r#"["总部和摄像头要组网","2台出口网关"]"#),
        ("m44-neg-wifi", "总部和WiFi要组网，2台出口网关", r#"["总部和WiFi要组网","2台出口网关"]"#),
        ("m44-neg-shop-wifi", "总部和门店要WiFi组网，2台出口网关", r#"["总部和门店要WiFi组网","2台出口网关"]"#),
        ("m48-mon20", "总部和办公区监控20台要2台出口网关组网", r#"["总部和办公区监控20台要2台出口网关组网"]"#),
        ("m48-cam20", "总部和办公区摄像头20台要2台出口网关组网", r#"["总部和办公区摄像头20台要2台出口网关组网"]"#),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":{evidence},"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M44 负例应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M44 负例不得采用 SD-WAN：{raw}"),
        }
    }
    // 第十二轮 M46 P2：烟台开发区与监控中心放行；沙发大厦/沙发基地仍拒（静态原句）
    for raw in ["总部和烟台开发区要组网", "总部和监控中心要组网", "总部和上海研发中心要组网"] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M46 合法地点被误拒：{raw} -> {u:?}");
    }
    for raw in ["总部和沙发大厦要组网", "总部和沙发基地要组网", "总部和沙发监控中心要组网", "总部和椅子研发中心要组网", "总部和WiFi监控中心要组网", "总部和办公区监控20台要组网"] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M46 沙发地点仍放行：{raw} -> {u:?}");
    }
    for (name, raw, evidence) in [
        ("m46-yantai-dev", "总部和烟台开发区要2台出口网关组网", r#"["总部和烟台开发区要2台出口网关组网"]"#),
        ("m46-mon-center", "总部和监控中心要2台出口网关组网", r#"["总部和监控中心要2台出口网关组网"]"#),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":{evidence},"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, line, .. } => {
                assert_eq!(demand["context"]["need_sdwan"], "true", "M46 应采用且 need_sdwan=true：{raw} -> {demand}");
                assert!(line.contains("结果=已采用"), "M46 行内应标已采用：{raw} -> {line}");
            }
            other => panic!("M46 合法地点被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    for (name, raw, evidence) in [
        ("m46-sofa-building", "总部和沙发大厦要2台出口网关组网", r#"["总部和沙发大厦要2台出口网关组网"]"#),
        ("m46-sofa-base", "总部和沙发基地要2台出口网关组网", r#"["总部和沙发基地要2台出口网关组网"]"#),
        ("m46-sofa-mon-center", "总部和沙发监控中心要2台出口网关组网", r#"["总部和沙发监控中心要2台出口网关组网"]"#),
        ("m46-wifi-mon-center", "总部和WiFi监控中心要2台出口网关组网", r#"["总部和WiFi监控中心要2台出口网关组网"]"#),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":{evidence},"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M46 沙发地点应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M46 沙发地点不得采用 SD-WAN：{raw}"),
        }
    }

    // 第十四轮 M51：容量类级判据（高于/低于/不少于/不多于/至少等于/最多等于/现在等）保留数值，金额仍遮。
    for (raw, fact) in [
        ("预算10万，带机量高于10万", "带机量高于10万"),
        ("预算10万，带机量低于10万", "带机量低于10万"),
        ("预算10万，带机量不少于10万", "带机量不少于10万"),
        ("预算10万，带机量不多于10万", "带机量不多于10万"),
        ("预算10万，带宽高于10万", "带宽高于10万"),
        ("预算10万，带宽低于10万", "带宽低于10万"),
        ("预算10万，像素高于1000万", "像素高于1000万"),
        ("预算10万，像素低于1000万", "像素低于1000万"),
        ("预算10万，带机量至少等于10万", "带机量至少等于10万"),
        ("预算10万，带机量最多等于10万", "带机量最多等于10万"),
        ("预算10万，带宽现在10万", "带宽现在10万"),
    ] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && out.starts_with("预算[金额]，"), "M51 前序预算漏遮：{raw} -> {out}");
        assert!(out.contains(fact), "M51 容量事实被遮：{raw} -> {out}");
    }
    for raw in ["预算10万，总价20万", "预算10万，单价3万"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && out.starts_with("预算[金额]，") && !out.contains("20万") && !out.contains("3万"), "M51 非容量金额漏遮：{raw} -> {out}");
    }

    // 第十四轮 M50：业务分句在 要/需/需要 之后仍剥离；8 条自然业务句静态 + 假 CLI 均采用且 need_sdwan=true。
    for raw in [
        "总部和办公区摄像头20路需要回传总部上墙",
        "总部和办公区摄像头20路需要回传总部组网",
        "总部和办公区摄像头20路需要回传总部上墙组网",
        "总部和办公区摄像头20路要回传总部组网",
        "总部和办公区摄像头20路需上墙组网",
        "总部和办公区监控20台需要回传总部组网",
        "总部和办公区监控20台需要上墙组网",
        "总部和办公区摄像头20路需要把画面回传总部组网",
        "总部和办公区摄像头20路，需要回传总部组网",
    ] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M50 业务分句被误拒：{raw} -> {u:?}");
    }
    for (name, raw) in [
        ("m50-upper", "总部和办公区摄像头20路需要回传总部上墙"),
        ("m50-group", "总部和办公区摄像头20路需要回传总部组网"),
        ("m50-upper-group", "总部和办公区摄像头20路需要回传总部上墙组网"),
        ("m50-yao", "总部和办公区摄像头20路要回传总部组网"),
        ("m50-xu", "总部和办公区摄像头20路需上墙组网"),
        ("m50-mon20", "总部和办公区监控20台需要回传总部组网"),
        ("m50-mon20-upper", "总部和办公区监控20台需要上墙组网"),
        ("m50-scene", "总部和办公区摄像头20路需要把画面回传总部组网"),
        ("m50-comma", "总部和办公区摄像头20路，需要回传总部组网"),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, line, .. } => {
                assert_eq!(demand["context"]["need_sdwan"], "true", "M50 应采用且 need_sdwan=true：{raw} -> {demand}");
                assert!(line.contains("结果=已采用"), "M50 行内应标已采用：{raw} -> {line}");
            }
            other => panic!("M50 业务分句被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    for raw in [
        "总部和办公区监控20台要组网",
        "总部和办公区摄像头20台要组网",
        "总部和办公区监控20台要2台出口网关组网",
        "总部和办公区摄像头20台要2台出口网关组网",
        "总部和办公区监控20台要组网，公司组网用",
        "总部和办公区摄像头20路要2台出口网关组网",
    ] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M50 纯设备数量仍放行：{raw} -> {u:?}");
    }
    for (name, raw) in [
        ("m48-mon20-yao", "总部和办公区监控20台要组网"),
        ("m48-cam20-yao", "总部和办公区摄像头20台要组网"),
        ("m48-mon20-gw", "总部和办公区监控20台要2台出口网关组网"),
        ("m48-cam20-gw", "总部和办公区摄像头20台要2台出口网关组网"),
        ("m48-mon20-comma", "总部和办公区监控20台要组网，公司组网用"),
        ("m48-cam20-yao2", "总部和办公区摄像头20路要2台出口网关组网"),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M48 负例应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M48 负例不得采用 SD-WAN：{raw}"),
        }
    }
    // 第十四轮 M52 披露边界：设备/网络前缀中心保守拒绝；生产/运维监控中心放行。
    for raw in ["总部和设备研发中心要组网", "总部和网络监控中心要组网"] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "m52 设备/网络前缀中心应保守拒绝：{raw} -> {u:?}");
    }
    for raw in ["总部和生产监控中心要组网", "总部和运维监控中心要组网"] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M52 生产/运维监控中心被误拒：{raw} -> {u:?}");
    }

    // 第十五轮 M53：implicit_gateway_two 只豁免唯一一处 2 台出口网关，其他设备数量仍回退。
    for (idx, cand) in [
        "2台出口网关，2台核心交换机，需SD-WAN",
        "2台出口网关，另加2台接入交换机，需SD-WAN",
        "2台出口网关，2台路由器，需SD-WAN",
        "2台出口网关，2台服务器，需SD-WAN",
    ].iter().enumerate() {
        let raw = "总部和办公区要组网";
        let nums = external_cli::ungrounded_numbers(raw, cand);
        let binds = external_cli::ungrounded_number_bindings(raw, cand);
        assert!(!nums.is_empty() || !binds.is_empty(), "M53 额外数量绑定漏判：{raw} + {cand} -> nums={nums:?} binds={binds:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"{cand}","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m53-extra-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_number"), "M53 应因数量回退：{raw} + {cand} -> {line}"),
            _ => panic!("M53 不得采用额外数量候选：{raw} + {cand}"),
        }
    }
    for (name, raw, cand, evidence) in [
        ("m53-gw3", "总部和办公区要组网", "3台出口网关，需SD-WAN", r#"["总部和办公区要组网"]"#),
        ("m53-gw-two-cn", "总部和办公区要组网", "两台出口网关，需SD-WAN", r#"["总部和办公区要组网"]"#),
        ("m53-gw2-orig3", "总部和办公区要3台出口网关组网", "2台出口网关，需SD-WAN", r#"["总部和办公区要3台出口网关组网"]"#),
    ] {
        let resp = format!(r#"{{"intent":"general","normalized_text":"{cand}","evidence":{evidence},"missing":[]}}"#);
        let script = say(&format!("{name}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_number") || line.contains("ungrounded_term:SD-WAN"), "M53 原数量边界应回退：{raw} + {cand} -> {line}"),
            _ => panic!("M53 原数量边界不得采用：{raw} + {cand}"),
        }
    }
    for (raw, cand) in [("总部和办公区要2台出口网关组网", "2台出口网关，需SD-WAN")] {
        assert!(external_cli::ungrounded_numbers(raw, cand).is_empty(), "M53 原句已有 2 台网关仍误拒：{raw} -> {:?}", external_cli::ungrounded_numbers(raw, cand));
        assert!(external_cli::ungrounded_terms(raw, cand).is_empty(), "M53 原句已有 2 台网关仍误拒：{raw} -> {:?}", external_cli::ungrounded_terms(raw, cand));
        let resp = format!(r#"{{"intent":"general","normalized_text":"{cand}","evidence":["{raw}"],"missing":[]}}"#);
        let script = say("m53-explicit-gw2.sh", &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M53 显式 2 台网关应 Parsed：{raw} -> {demand}"),
            other => panic!("M53 显式 2 台网关被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第十五轮 M54：global_after 不跨分句取回传/上墙。
    for (idx, raw) in [
        "总部和办公区监控20台要组网，交换机日志要回传总部",
        "总部和办公区监控20台要组网，文件回传总部",
        "总部和办公区监控20台要组网，值班表要回传",
        "总部和办公区摄像头20台要组网，视频会议回传总部",
        "总部和办公区摄像头20台要组网，运维报表要上墙",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M54 跨分句不应构成业务回传：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m54-cross-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M54 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M54 不得采用跨分句回传：{raw}"),
        }
    }

    // 第十五轮 M55：裸上墙/裸回传不构成 SD-WAN；有摄像头/监控业务回传仍放行。
    for (idx, raw) in ["总部和办公区要上墙展示", "总部和办公区要上墙", "总部和办公区要回传"].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M55 裸展示动作不应构成 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m55-bare-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M55 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M55 不得采用裸动作：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要回传总部上墙",
        "总部和办公区摄像头20路需要回传总部组网",
        "总部和办公区监控20台需要回传总部组网",
        "总部和办公区摄像头20路回传要2台出口网关组网",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M55 业务回传仍被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m55-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, line, .. } => {
                assert_eq!(demand["context"]["need_sdwan"], "true", "M55 业务回传应采用：{raw} -> {demand}");
                assert!(line.contains("结果=已采用"), "M55 行内应标已采用：{raw} -> {line}");
            }
            other => panic!("M55 业务回传被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    for raw in ["总部和办公区要2台出口网关，公司组网用", "深圳和北京要2台出口网关，公司组网用"] {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M55 显式组网仍被误拒：{raw} -> {u:?}");
    }

    // 第十五轮 M56：裸成本/费用/要花/总花费均脱敏。
    for raw in ["成本10万", "费用10万", "费用约10万", "要花10万", "总花费10万"] {
        let (out, changed) = external_cli::sanitize_for_external(raw);
        assert!(changed && !out.contains("10万"), "M56 裸金额漏遮：{raw} -> {out}");
    }

    // 第十七轮 M57：回传/上墙需真是摄像头/监控业务动作，外物主语（日志/文件/报表/并将上传）不得洗白 SD-WAN。
    for (idx, raw) in [
        "总部和办公区监控20台要组网，需要回传总部的交换机日志",
        "总部和办公区监控20台要组网，需要回传总部的文件",
        "总部和办公区摄像头20台要组网，上墙总部的报表",
        "总部和办公区监控20台要组网，需要回传总部日志",
        "总部和办公区监控20台要组网，要回传总部日志",
        "总部和办公区监控20台要组网，回传总部日志",
        "总部和办公区监控20台要组网并将交换机日志回传总部",
        "总部和办公区摄像头20台要组网并上传文件回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M57 外物主语不应构成业务回传：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m57-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M57 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M57 不得采用外物回传：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要回传总部上墙",
        "总部和办公区摄像头20路需要回传总部组网",
        "总部和办公区监控20台需要回传总部组网",
        "总部和办公区摄像头20路回传要2台出口网关组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m57-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { .. } => {}
            other => panic!("M57 原业务正例被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第十七轮 M58：复合监控中心不触发裸上墙 SD-WAN；摄像头/监控系统/视频监控仍放行。
    for (idx, raw) in [
        "总部和办公区监控指挥中心要上墙展示",
        "总部和办公区监控调度中心要上墙展示",
        "总部和办公区监控管理中心要上墙展示",
        "总部和办公区监控运营中心要上墙展示",
        "总部和办公区监控数据中心要上墙展示",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert_eq!(u, vec!["SD-WAN".to_string()], "M58 复合监控中心应只拒 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m58-center-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M58 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M58 不得采用复合监控中心：{raw}"),
        }
    }
    for (idx, raw) in ["总部和办公区摄像头要上墙", "总部和办公区监控系统要上墙", "总部和办公区视频监控要上墙展示"].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m58-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M58 业务上墙应采用：{raw}"),
            other => panic!("M58 业务上墙被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第十七轮 M59：原句只有一处 2 台，候选两处 2 台必须按出现次数回退。
    {
        let raw = "总部和办公区要2台接入交换机组网";
        let cand = "2台出口网关，2台核心交换机，需SD-WAN";
        let binds = external_cli::ungrounded_number_bindings(raw, cand);
        assert!(!binds.is_empty(), "M59 原句单处 2 台被重复背书：{raw} + {cand} -> {binds:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"{cand}","evidence":["{raw}"],"missing":[]}}"#);
        let script = say("m59-repeat-binding.sh", &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_number"), "M59 应因数量绑定回退：{raw} + {cand} -> {line}"),
            _ => panic!("M59 不得采用重复数量绑定：{raw} + {cand}"),
        }
    }
    // M59 观察项：无数量「核心交换机」未生成设备行时，必须记录为未接入文本而非伪装成设备行已背书。
    for (idx, cand) in ["2台出口网关，核心交换机，需SD-WAN", "2台出口网关，新增核心交换机，需SD-WAN"].iter().enumerate() {
        let raw = "总部和办公区要组网";
        let resp = format!(r#"{{"intent":"general","normalized_text":"{cand}","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m59-unattached-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => {
                let unattached = demand["unattached_text"].as_array().expect("M59 未接入文本应记录").iter().filter_map(Value::as_str).collect::<Vec<_>>().join("|");
                assert!(unattached.contains("核心交换机"), "M59 未接入核心交换机漏记：{cand} -> {demand}");
                assert_eq!(demand["external_agent"]["unattached_text"].as_array().map(|a| a.len()), Some(1), "M59 external_agent 未接入记录缺失：{cand} -> {demand}");
            }
            other => panic!("M59 无数量核心交换机候选应记录未接入文本而非回退：{cand} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    // M60：视频监控中心仍拒，视频监控业务句放行（见 M58 正例）。
    {
        let raw = "总部和办公区视频监控中心要上墙展示";
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M60 视频监控中心应拒：{u:?}");
        let resp = r#"{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["总部和办公区视频监控中心要上墙展示"],"missing":[]}"#;
        let script = say("m60-video-center.sh", resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M60 应回退 SD-WAN：{line}"),
            _ => panic!("M60 视频监控中心不得采用"),
        }
    }

    // 第十八轮 M61：动作后续挂「的+外物」或台账，不得洗白 SD-WAN。
    for (idx, raw) in [
        "总部和办公区监控20台要组网，需要回传总部上墙的报表",
        "总部和办公区监控20台要组网，需要上墙总部展示的报表",
        "总部和办公区监控20台要组网，需要回传总部要看的报表",
        "总部和办公区监控20台要组网，需要回传总部展示的报表",
        "总部和办公区监控20台要组网，需要回传总部组网台账",
        "总部和办公区监控20台要组网，需要上墙总部展示的交换机日志",
        "总部和办公区监控20台要组网回传总部上墙的报表",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M61 动作后续外物不应构成业务回传：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m61-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M61 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M61 不得采用动作后续外物：{raw}"),
        }
    }
    // M61/M63 正例回归：摄像头业务回传变体（上墙组网、并、通过交换机）仍采用。
    for (idx, raw) in [
        "总部和办公区摄像头20路需要回传总部上墙组网",
        "总部和办公区摄像头20路需要回传总部并上墙",
        "总部和办公区摄像头20路需要回传总部并上墙组网",
        "总部和办公区摄像头20路并回传总部组网",
        "总部和办公区摄像头20路通过交换机回传总部组网",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M61/M63 摄像头业务变体被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m63-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M63 业务变体应采用：{raw}"),
            other => panic!("M61/M63 摄像头业务变体被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第十八轮 M62：监控大厅/展厅/值班室/总中心/总控中心等场所后缀不触发业务上墙。
    for (idx, raw) in [
        "总部和办公区监控大厅要上墙展示",
        "总部和办公区监控指挥大厅要上墙展示",
        "总部和办公区监控总中心要上墙展示",
        "总部和办公区监控总控中心要上墙展示",
        "总部和办公区监控值班室要上墙展示",
        "总部和办公区监控展厅要上墙展示",
        "总部和办公区视频监控大厅要上墙展示",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert_eq!(u, vec!["SD-WAN".to_string()], "M62 监控场所应只拒 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m62-place-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M62 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M62 不得采用监控场所：{raw}"),
        }
    }
    for (idx, raw) in ["总部和办公区摄像头要上墙", "总部和办公区监控系统要上墙", "总部和办公区视频监控要上墙展示"].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m62-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M62 业务上墙应采用：{raw}"),
            other => panic!("M62 业务上墙被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第十八轮 M64：顿号/空白分隔的无数量设备也记录未接入文本。
    for (idx, cand) in ["2台出口网关、核心交换机、需SD-WAN", "2台出口网关、新增核心交换机、需SD-WAN", "2台出口网关 核心交换机 需SD-WAN"].iter().enumerate() {
        let raw = "总部和办公区要组网";
        let resp = format!(r#"{{"intent":"general","normalized_text":"{cand}","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m64-unattached-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => {
                let unattached = demand["unattached_text"].as_array().expect("M64 未接入文本应记录").iter().filter_map(Value::as_str).collect::<Vec<_>>().join("|");
                assert!(unattached.contains("核心交换机"), "M64 顿号/空格分隔漏记：{cand} -> {demand}");
                assert!(!demand["external_agent"]["unattached_text"].as_array().map(|a| a.is_empty()).unwrap_or(true), "M64 external_agent 未接入记录缺失：{cand} -> {demand}");
            }
            other => panic!("M64 无数量核心交换机候选应记录未接入文本：{cand} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第十九轮 M65：将/把后的非业务宾语（工单/库存表/考勤表/订单）不得洗白 SD-WAN；摄像头画面业务仍放行。
    for (idx, raw) in [
        "总部和办公区监控20台要组网并将工单回传总部",
        "总部和办公区监控20台要组网并将库存表回传总部",
        "总部和办公区监控20台要组网并将考勤表回传总部",
        "总部和办公区监控20台要组网并将订单回传总部",
        "总部和办公区监控20台要组网并把工单回传总部",
        "总部和办公区监控20台要组网将工单上墙展示",
        "总部和办公区摄像头20路通过交换机将工单回传总部",
        "总部和办公区摄像头20路通过交换机把库存表回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M65 将/把外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m65-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M65 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M65 不得采用将/把外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要把画面回传总部组网",
        "总部和办公区摄像头20路通过交换机将画面回传总部组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m65-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M65 摄像头画面业务应采用：{raw}"),
            other => panic!("M65 摄像头画面业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第十九轮 M66：监控楼/办公楼/展示区/入口/门口等非业务主体不触发业务上墙。
    for (idx, raw) in [
        "总部和办公区监控楼要上墙展示",
        "总部和办公区监控办公楼要上墙展示",
        "总部和办公区监控大厅展示区要上墙展示",
        "总部和办公区监控大厅入口要上墙展示",
        "总部和办公区监控展厅门口要上墙展示",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert_eq!(u, vec!["SD-WAN".to_string()], "M66 监控场所应只拒 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m66-place-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M66 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M66 不得采用监控场所：{raw}"),
        }
    }

    // 第十九轮 M67：摄像头回传后再/后上墙是同一业务动作。
    for (idx, raw) in [
        "总部和办公区摄像头20路需要回传总部再上墙",
        "总部和办公区摄像头20路需要回传总部后再上墙",
        "总部和办公区摄像头20路需要回传总部再上墙组网",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M67 摄像头业务变体被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m67-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M67 摄像头业务应采用：{raw}"),
            other => panic!("M67 摄像头业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十轮 M68：编号监控场所（1楼/一楼/二号楼/一号楼大厅入口）不得按数字开头当数量。
    for (idx, raw) in [
        "总部和办公区监控1楼要上墙展示",
        "总部和办公区监控一楼要上墙展示",
        "总部和办公区监控二号楼要上墙展示",
        "总部和办公区监控十楼要上墙展示",
        "总部和办公区监控1号楼大厅要上墙展示",
        "总部和办公区监控一号楼大厅入口要上墙展示",
        "总部和办公区监控二楼大厅要上墙展示",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert_eq!(u, vec!["SD-WAN".to_string()], "M68 编号监控场所应只拒 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m68-place-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M68 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M68 不得采用编号监控场所：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台要上墙组网",
        "总部和办公区监控20路要上墙组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m68-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M68 业务数量应采用：{raw}"),
            other => panic!("M68 业务数量被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十轮 M69：混合宾语与其他介词后的非业务对象不得洗白 SD-WAN。
    for (idx, raw) in [
        "总部和办公区监控20台要组网并将工单和画面回传总部",
        "总部和办公区监控20台要组网并把库存表和视频回传总部",
        "总部和办公区监控20台要组网将工单与画面回传总部",
        "总部和办公区监控20台要组网将库存表和监控画面回传总部",
        "总部和办公区监控20台要组网通过工单回传总部",
        "总部和办公区监控20台要组网用工单回传总部",
        "总部和办公区监控20台要组网拿考勤表回传总部",
        "总部和办公区监控20台要组网以库存表回传总部",
        "总部和办公区监控20台要组网借订单回传总部",
        "总部和办公区监控20台要组网经工单回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M69 混合宾语/其他介词仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m69-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M69 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M69 不得采用混合宾语/其他介词：{raw}"),
        }
    }

    // 第二十轮 M70：业务派生词/状态修饰/名词后状语应放行，不得保守误拒。
    for (idx, raw) in [
        "总部和办公区监控视频流要上墙展示",
        "总部和办公区监控码流要上墙展示",
        "总部和办公区监控平台扩容后要上墙展示",
        "总部和办公区监控系统升级后要上墙展示",
        "总部和办公区摄像头20路需要把画面实时回传总部",
        "总部和办公区摄像头20路需要将视频高清回传总部",
        "总部和办公区摄像头20路需要把视频流回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M70 业务派生词/修饰被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m70-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M70 业务句应采用：{raw}"),
            other => panic!("M70 业务句被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十一轮 M71：使用/采用/应用后的非业务对象不得洗白 SD-WAN；承载交换机正例回归。
    for (idx, raw) in [
        "总部和办公区监控20台要组网使用工单回传总部",
        "总部和办公区监控20台要组网采用工单回传总部",
        "总部和办公区监控20台要组网应用工单回传总部",
        "总部和办公区监控20台要组网使用工单系统回传总部",
        "总部和办公区监控20台要组网采用工单系统回传总部",
        "总部和办公区监控20台要组网使用库存表和画面回传总部",
        "总部和办公区监控20台要组网使用考勤表回传总部",
        "总部和办公区监控20台要组网通过交换机使用工单回传总部",
        "总部和办公区监控20台要组网使用库存表回传总部",
        "总部和办公区监控20台要组网采用订单回传总部",
        "总部和办公区监控20台要组网使用画面以及工单回传总部",
        "总部和办公区监控20台要组网通过交换机使用画面以及工单回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M71 使用/采用/应用外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m71-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M71 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M71 不得采用使用/采用/应用外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要使用交换机将画面回传总部组网",
        "总部和办公区摄像头20路需要经过交换机将画面回传总部组网",
        "总部和办公区摄像头20路需要经由交换机将画面回传总部组网",
        "总部和办公区摄像头20路需要走交换机将画面回传总部组网",
        "总部和办公区摄像头20路需要由交换机将画面回传总部组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m71-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M71 承载交换机业务应采用：{raw}"),
            other => panic!("M71 承载交换机业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十一轮 M72：无介词的裸外物主语不得洗白 SD-WAN；业务回传/上墙仍采用。
    for (idx, raw) in [
        "总部和办公区监控20台要组网工单回传总部",
        "总部和办公区监控20台要组网库存表回传总部",
        "总部和办公区监控20台要组网考勤表回传总部",
        "总部和办公区监控20台要组网订单回传总部",
        "总部和办公区监控20台要组网工单上墙展示",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M72 裸外物主语仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m72-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M72 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M72 不得采用裸外物主语：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要回传总部组网",
        "总部和办公区监控20台需要回传总部组网",
        "总部和办公区监控20台要上墙组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m72-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M72 业务回传应采用：{raw}"),
            other => panic!("M72 业务回传被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十一轮 M73：PoE 承载通道、监控电视墙/球机/枪机/预览、录像回放均应采用。
    for (idx, raw) in [
        "总部和办公区摄像头20路需要通过PoE交换机将画面回传总部组网",
        "总部和办公区监控电视墙要上墙展示",
        "总部和办公区监控球机要上墙展示",
        "总部和办公区监控枪机要上墙展示",
        "总部和办公区监控预览要上墙展示",
        "总部和办公区摄像头20路需要将录像回放回传总部组网",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M73 监控业务被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m73-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M73 监控业务应采用：{raw}"),
            other => panic!("M73 监控业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十二轮 M74：逗号前裸外物主语不得借裸「，回传/上墙总部」洗白 SD-WAN；合法续句仍采用。
    for (idx, raw) in [
        "总部和办公区监控20台要组网工单，回传总部",
        "总部和办公区监控20台要组网库存表，回传总部",
        "总部和办公区监控20台要组网考勤表，回传总部",
        "总部和办公区监控20台要组网订单，回传总部",
        "总部和办公区监控20台要组网使用工单，回传总部",
        "总部和办公区监控20台要组网文件，回传总部",
        "总部和办公区监控20台要组网报表，回传总部",
        "总部和办公区摄像头20路需要工单，回传总部",
        "总部和办公区监控20台要组网工单，需要回传总部",
        "总部和办公区监控20台要组网工单，上墙总部展示",
        "总部和办公区监控20台要组网工单，回传总部组网",
        "总部和办公区摄像头20路需要工单，回传总部组网",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M74 逗号前外物主语仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m74-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M74 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M74 不得采用逗号前外物主语：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台要组网，回传总部",
        "总部和办公区摄像头20路需要回传总部组网",
        "总部和办公区监控20台需要回传总部组网",
        "总部和办公区监控20台要上墙组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m74-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M74 合法续句应采用：{raw}"),
            other => panic!("M74 合法续句被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十二轮 M75：时态/情态词与探头/IPC 属监控业务，应放行；外物+时态仍回退。
    for (idx, raw) in [
        "总部和办公区摄像头20路可以回传总部组网",
        "总部和办公区摄像头20路已经回传总部组网",
        "总部和办公区摄像头20路可回传总部组网",
        "总部和办公区摄像头20路已回传总部组网",
        "总部和办公区监控探头要上墙展示",
        "总部和办公区监控IPC要上墙展示",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M75 监控业务被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m75-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M75 监控业务应采用：{raw}"),
            other => panic!("M75 监控业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }
    let raw = "总部和办公区监控20台要组网工单可以回传总部";
    let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
    let script = say("m75-object-0.sh", &resp);
    match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
        ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M75 外物+时态应回退：{line}"),
        _ => panic!("M75 外物+时态不得采用"),
    }

    // 第二十三轮 M76：无介词/无处置标记的裸主语不得用公司/总部 + 信息/数据拼接洗白 SD-WAN。
    for (idx, raw) in [
        "总部和办公区监控20台要组网公司信息回传总部",
        "总部和办公区监控20台要组网公司数据回传总部",
        "总部和办公区监控20台要组网总部信息回传总部",
        "总部和办公区监控20台要组网总部数据回传总部",
        "总部和办公区摄像头20路需要公司信息回传总部",
        "总部和办公区摄像头20路需要公司信息，回传总部",
        "总部和办公区摄像头20路需要公司信息，上墙总部展示",
        "总部和办公区摄像头20路需要公司信息、总部数据回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M76 无 marker 拼接外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m76-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M76 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M76 不得采用无 marker 拼接外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台要组网将公司信息回传总部",
        "总部和办公区监控20台要组网使用公司信息回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M76 有 marker 外物回归：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m76-marker-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M76 有 marker 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M76 有 marker 外物不得采用：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要回传总部组网",
        "总部和办公区监控20台要组网，回传总部",
        "总部和办公区监控20台要上墙组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m76-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M76 合法业务应采用：{raw}"),
            other => panic!("M76 合法业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十三轮 M77：时态/情态词与监控面板/NVR 属监控业务，应放行。
    for (idx, raw) in [
        "总部和办公区摄像头20路能够回传总部组网",
        "总部和办公区摄像头20路支持回传总部组网",
        "总部和办公区摄像头20路计划回传总部组网",
        "总部和办公区摄像头20路准备回传总部组网",
        "总部和办公区摄像头20路打算回传总部组网",
        "总部和办公区摄像头20路想回传总部组网",
        "总部和办公区摄像头20路必须回传总部组网",
        "总部和办公区摄像头20路需要支持回传总部组网",
        "总部和办公区监控面板要上墙展示",
        "总部和办公区监控NVR要上墙展示",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M77 监控业务被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m77-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M77 监控业务应采用：{raw}"),
            other => panic!("M77 监控业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十四轮 M78：连接词插在公司/总部与通用名词之间 + 末尾再补「要」不得重置 pivot 校验。
    for (idx, raw) in [
        "总部和办公区监控20台要组网公司和信息要回传总部",
        "总部和办公区监控20台要组网公司及数据要回传总部",
        "总部和办公区监控20台要组网公司、信息要回传总部",
        "总部和办公区监控20台要组网公司再信息要回传总部",
        "总部和办公区监控20台要组网公司之后信息要回传总部",
        "总部和办公区监控20台要组网总部和信息要回传总部",
        "总部和办公区监控20台要组网总部、数据要回传总部",
        "总部和办公区监控20台要组网公司也要信息要回传总部",
        "总部和办公区监控20台要组网公司与数据要回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M78 连接词拆分外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m78-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M78 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M78 不得采用连接词拆分外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台要组网公司信息回传总部",
        "总部和办公区监控20台要组网公司和信息回传总部",
        "总部和办公区监控20台要组网公司与信息回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M78 对照外物回归：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m78-control-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M78 对照应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M78 对照外物不得采用：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要实时回传总部组网",
        "总部和办公区监控20台要组网并回传总部",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m78-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M78 合法业务应采用：{raw}"),
            other => panic!("M78 合法业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十五轮 M79：`并` 后接「公司/总部 + 回/传 + 通用名词」，带/不带尾部「要」共 20 条均回退 SD-WAN。
    let m79_bases = [
        "总部和办公区监控20台并公司回信息",
        "总部和办公区监控20台并公司回数据",
        "总部和办公区监控20台并公司回系统",
        "总部和办公区监控20台并公司回设备",
        "总部和办公区监控20台并公司传信息",
        "总部和办公区监控20台并总部回信息",
        "总部和办公区监控20台并公司回平台",
        "总部和办公区监控20台并公司回服务器",
        "总部和办公区摄像头20路并公司回信息",
        "总部和办公区监控20台并公司回信息",
    ];
    for (idx, base) in m79_bases.iter().enumerate() {
        let raw_no = if idx == 9 { format!("{base}上墙展示") } else { format!("{base}回传总部") };
        let raw_yes = if idx == 9 { format!("{base}要上墙展示") } else { format!("{base}要回传总部") };
        for (tag, raw) in [("no", raw_no), ("yes", raw_yes)] {
            let u = external_cli::ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M79 并+回/传仍放行 SD-WAN：{raw} -> {u:?}");
            let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
            let script = say(&format!("m79-object-{idx}-{tag}.sh"), &resp);
            match external_cli::try_external_with_binary(&raw, &cap, PROVIDER_DOUBAO, &script) {
                ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M79 应回退 SD-WAN：{raw} -> {line}"),
                _ => panic!("M79 不得采用并+回/传外物：{raw}"),
            }
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台并公司信息要回传总部",
        "总部和办公区监控20台并公司信息回传总部",
        "总部和办公区监控20台回公司信息要回传总部",
        "总部和办公区监控20台要组网公司回信息要回传总部",
        "总部和办公区监控20台公司到信息回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M79 对照外物回归：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m79-control-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M79 对照应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M79 对照外物不得采用：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要实时回传总部组网",
        "总部和办公区监控20台要组网并回传总部",
        "总部和办公区监控20台要组网和回传总部",
        "总部和办公区监控20台并回传总部",
        "总部和办公区监控系统要上墙展示",
        "总部和办公区监控20台要组网，回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M79 合法业务被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m79-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M79 合法业务应采用：{raw}"),
            other => panic!("M79 合法业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十六轮 M80：`及`/`、` 连接通用名词不得当作摄像头业务，16 条均回退 SD-WAN。
    let m80_bad = [
        "总部和办公区监控20台及信息要回传总部",
        "总部和办公区监控20台及数据要回传总部",
        "总部和办公区监控20台及系统要回传总部",
        "总部和办公区监控20台及设备要回传总部",
        "总部和办公区监控20台及平台要回传总部",
        "总部和办公区监控20台及服务器要回传总部",
        "总部和办公区监控20台及信号要回传总部",
        "总部和办公区监控20台及存储要回传总部",
        "总部和办公区监控20台及主机要回传总部",
        "总部和办公区监控20台及信息回传总部",
        "总部和办公区监控20台、信息要回传总部",
        "总部和办公区监控20台、数据回传总部",
        "总部和办公区监控20台及信息要上墙展示",
        "总部和办公区摄像头20路及信息回传总部",
        "总部和办公区监控20台及信息回传总部组网",
        "总部和办公区监控20台及信息、数据回传总部",
    ];
    for (idx, raw) in m80_bad.iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M80 及/顿号挂通用名词仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m80-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M80 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M80 不得采用及/顿号外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台及信息回传总部",
        "总部和办公区监控20台、数据回传总部",
        "总部和办公区摄像头20路及数据回传总部",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m80-control-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M80 对照应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M80 对照外物不得采用：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台及回传总部",
        "总部和办公区监控系统要上墙展示",
        "总部和办公区监控20台及监控系统要回传总部",
        "总部和办公区摄像头20路需要实时回传总部组网",
        "总部和办公区监控20台要组网并回传总部",
        "总部和办公区监控20台要组网和回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M80 合法业务被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m80-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M80 合法业务应采用：{raw}"),
            other => panic!("M80 合法业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // M86：marker 前缀中公司+业务词+通用名词及数量后首通用名词不得洗白 SD-WAN
    let m84_bad = [
        "总部和办公区监控20台要公司监控系统把画面回传总部",
        "总部和办公区监控20台要公司监控信息把画面回传总部",
        "总部和办公区监控20台要公司监控数据把画面回传总部",
        "总部和办公区监控20台回公司监控系统把画面回传总部",
        "总部和办公区监控20台回公司监控平台把画面回传总部",
        "总部和办公区监控20台要总部监控系统把画面回传总部",
        "总部和办公区监控20台要公司监控主机把画面回传总部",
        "总部和办公区监控20台要系统把画面回传总部",
        "总部和办公区监控20台要平台把画面回传总部",
        "总部和办公区监控20台回系统把画面回传总部",
        "总部和办公区监控20台要20台系统把画面回传总部",
    ];
    for (idx, raw) in m84_bad.iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M86 marker 前缀通用名词仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m86-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M86 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M86 不得采用 marker 前缀外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台要公司信息把画面回传总部",
        "总部和办公区摄像头20路需要把画面回传总部组网",
        "总部和办公区监控20台需要实时回传总部组网",
        "总部和办公区监控20台要组网并回传总部",
        "总部和办公区监控系统要上墙展示",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m86-good-{idx}.sh"), &resp);
        if raw.contains("要公司信息") {
            match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
                ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M86 对照应回退 SD-WAN：{raw} -> {line}"),
                _ => panic!("M86 对照不得采用：{raw}"),
            }
        } else {
            match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
                ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M86 合法业务应采用：{raw}"),
                other => panic!("M86 合法业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
            }
        }
    }

    // 第三十轮 M87：multi_site/hub_branch 关键字前的地点片段必须封闭校验
    for (idx, raw) in [
        "总部和工单分公司监控20台回传总部",
        "总部和库存表分公司监控20台回传总部",
        "总部和公司信息分公司监控20台回传总部",
        "总部和邮件分公司监控20台回传总部",
        "总部和日志分公司监控20台回传总部",
        "总部和考勤表分公司监控20台回传总部",
        "总部和日志分支监控20台回传总部",
        "总部和工单分支监控20台回传总部",
        "总部和日志两个办公区监控20台回传总部",
        "总部和工单两个办公区监控20台回传总部",
        "总部和日志跨城监控20台回传总部",
        "总部和库存表异地监控20台回传总部",
        "总部和日志多门店监控20台回传总部",
        "总部和日志多地点监控20台回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M87 多地点/总部分支前缀外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m87-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M87 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M87 不得采用多地点/总部分支外物前缀：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和分公司要组网，摄像头20路要回总部上墙",
        "深圳和北京监控20台回传总部",
        "深圳和北京两个办公区要组网，摄像头20路要回传",
        "深圳和北京两个办公点要组网，摄像头20路要回总部上墙",
        "总部和生产监控中心要组网",
        "总部和上海研发中心要组网",
        "两个城市要组网，摄像头20路要回总部上墙",
        "两个办公区要组网，摄像头20路要回总部上墙",
        "多地点要组网，摄像头20路要回总部上墙",
        "7家连锁门店，每店6路摄像头回传总部上墙",
        "总部和办公区监控20台回传总部",
        "总部和办公区摄像头20路需要把画面回传总部组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m87-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M87 合法多地点/总部分支/业务应采用：{raw}"),
            other => panic!("M87 合法多地点/总部分支/业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第三十一轮 M89：关键字前整段地点表达式必须封闭校验，分隔符前外物不得丢弃
    for (idx, raw) in [
        "总部和日志，跨城监控20台回传总部",
        "日志和跨城监控20台回传总部",
        "工单和跨城监控20台回传总部",
        "日志和异地监控20台回传总部",
        "总部和日志到异地监控20台回传总部",
        "总部和日志到两个办公区监控20台回传总部",
        "总部和日志到分公司要组网",
        "总部和日志到两个办公区要组网",
        "总部和日志和两个办公区要组网",
        "总部和日志和分公司要组网",
        "总部和日志，分公司要组网",
        "日志和跨城要组网",
        "日志和异地要组网",
        "工单和异地要组网",
        "库存表和跨城监控20台回传总部",
        "总部和库存表到分公司要组网",
        "总部和邮件，异地监控20台回传总部",
        "总部和日志到两个办公点要组网",
        "总部和日志到多门店要组网",
        "总部和日志到连锁门店要组网",
        "日志到多地点监控20台回传总部",
        "日志和两个城市要组网",
        "总部和日志两个办公区到分公司要组网",
        "总部和日志至多地点要组网",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M89 地点表达式前缀含外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m89-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M89 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M89 不得采用地点表达式前缀外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和分公司要组网，摄像头20路要回总部上墙",
        "深圳和北京两个办公区要组网，摄像头20路要回传",
        "深圳和北京两个办公点要组网，摄像头20路要回总部上墙",
        "总部和生产监控中心要组网",
        "总部和上海研发中心要组网",
        "两个城市要组网，摄像头20路要回总部上墙",
        "两个办公区要组网，摄像头20路要回总部上墙",
        "多地点要组网，摄像头20路要回总部上墙",
        "7家连锁门店，每店6路摄像头回传总部上墙",
        "总部和办公区监控20台回传总部",
        "总部和办公区摄像头20路需要把画面回传总部组网",
        "异地组网（SD-WAN），20路摄像头回传总部上墙",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m89-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M89 合法地点表达式/业务应采用：{raw}"),
            other => panic!("M89 合法地点表达式/业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第三十二轮 M90：关键字后到监控/组网前的外物必须回退 SD-WAN
    for (idx, raw) in [
        "总部跨城日志监控20台回传总部",
        "总部跨城工单监控20台回传总部",
        "总部跨城库存表监控20台回传总部",
        "跨城日志监控20台回传总部",
        "跨城工单监控20台回传总部",
        "总部异地日志监控20台回传总部",
        "总部多地点日志监控20台回传总部",
        "两个城市日志监控20台回传总部",
        "多地点工单监控20台回传总部",
        "总部和分公司日志监控20台要组网",
        "总部跨城日志要组网，摄像头20路回传总部",
        "总部跨城邮件监控20台回传总部",
        "总部跨城合同监控20台回传总部",
        "总部跨城客户监控20台回传总部",
        "总部跨城视频会议监控20台回传总部",
        "总部和分公司工单监控20台要组网",
        "总部和分公司邮件监控20台要组网",
        "总部和分公司日志要组网，摄像头20路回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M90 关键字后外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m90-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M90 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M90 不得采用关键字后外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部跨城监控20台回传总部",
        "总部和分公司监控20台要组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m90-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M90 合法多地点/总部分支应采用：{raw}"),
            other => panic!("M90 合法多地点/总部分支被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第三十二轮 M91：可选主语前缀附着地点词，外物前缀仍回退
    for (idx, raw) in [
        "客户有日志总部跨城监控20台回传总部",
        "我们日志分公司监控20台回传总部",
        "客户有工单异地要组网",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M91 可选前缀外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m91-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M91 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M91 不得采用可选前缀外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "我们总部和分公司要组网",
        "我司总部和分公司要组网",
        "客户总部和分公司要组网",
        "客户有总部和分公司要组网",
        "客户在总部和分公司要组网",
        "我们在总部和分公司要组网",
        "我司有总部和分公司要组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m91-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M91 可选主语前缀应采用：{raw}"),
            other => panic!("M91 可选主语前缀被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第三十三轮 M92：整句尾/分句尾外物封闭白名单（要/需/，/回传/上墙之后夹带外物不得借 multi_site/hub_branch/cross_pair 背书 SD-WAN）
    for (idx, raw) in [
        "总部跨城要日志回传总部",
        "总部和分公司要工单回传总部",
        "总部跨城，日志监控20台回传总部",
        "总部跨城，工单监控20台回传总部",
        "跨城要日志回传总部",
        "总部和分公司要日志监控20台回传总部",
        "总部和分公司，要工单回传总部",
        "总部和分公司，监控工单回传总部",
        "总部跨城回传日志",
        "总部和分公司要上墙日志",
        "总部跨城要邮件",
        "多门店要合同",
        "总部和分公司要报表回传",
        "总部跨城，要发票",
        "两个城市要日志",
        "总部和分公司需要考勤表",
        "总部跨城要椅子",
        "总部和分公司要文档",
        "总部和分公司要订单",
        "总部跨城要库存表",
        "总部和分公司要值班表",
        "总部和分公司要客户资料",
        "总部和分公司要台账",
        "总部和分公司要视频会议",
        "总部跨城回传邮件",
        "总部跨城要上传文件",
        "总部跨城，预算监控20台回传总部",
        "总部和分公司要2台交换机，日志回传总部",
        "7家连锁门店，每店6路日志回传总部上墙",
        "多地点要组网，工单回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M92 分句尾/整句尾外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m92-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("结果=回退"), "M92 应回退：{raw} -> {line}"),
            _ => panic!("M92 不得采用分句尾外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部跨城要2台出口网关，公司组网用",
        "总部和分公司要组网，摄像头20路要回总部上墙",
        "总部跨城监控20台回传总部",
        "总部和分公司监控20台要组网",
        "我们总部和分公司要组网",
        "多地点要组网，摄像头20路要回总部上墙",
        "7家连锁门店，每店6路摄像头回传总部上墙",
        "异地组网（SD-WAN），20路摄像头回传总部上墙",
        "总部和分公司要2台出口网关组网",
        "两个办公区要组网，摄像头20路要回总部上墙",
        "深圳和北京两个办公区要组网，摄像头20路要回传",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m92-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M92 合法多地点/监控业务应采用：{raw}"),
            other => panic!("M92 合法多地点/监控业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第三十三轮 M93：整句白名单去掉可跨词界拼接的单字 token，平台/后台/家人/路人/主人/米家/老人/新人/个人不得洗白 SD-WAN
    let mut m93_cases: Vec<String> = [
        "总部和分公司要平台监控20台回传总部",
        "总部和分公司要后台监控20台回传总部",
        "总部和分公司要家人监控20台回传总部",
        "总部和分公司要人家监控20台回传总部",
        "总部和分公司要路人监控20台回传总部",
        "总部和分公司要主人监控20台回传总部",
        "总部和分公司要米家监控20台回传总部",
        "总部和分公司要公司平台监控20台回传总部",
        "总部和分公司要公司后台监控20台回传总部",
        "总部跨城要平台监控20台回传总部",
        "总部跨城要后台监控20台回传总部",
        "总部跨城要家人监控20台回传总部",
        "总部跨城要公司平台监控20台回传总部",
        "总部和分公司要平台监控20台回传总部上墙",
        "总部和分公司要平台监控20台要回传总部",
        "总部和分公司要老人监控20台回传总部",
        "总部和分公司要新人监控20台回传总部",
        "总部和分公司要个人监控20台回传总部",
        "总部和分公司要家人平台监控20台回传总部",
        "总部和分公司要公司平台组网",
        "总部跨城要公司后台监控20台回传总部",
    ].iter().map(|s| s.to_string()).collect();
    for pfx in ["总部和分公司要", "总部跨城要", "多地点要", "两个城市要"] {
        for mid in ["平台", "后台", "家人", "人家", "路人", "主人", "米家", "公司平台", "公司后台", "家人平台"] {
            for tail in ["监控20台回传总部", "组网", "要组网"] {
                m93_cases.push(format!("{pfx}{mid}{tail}"));
            }
        }
    }
    for (idx, raw) in m93_cases.iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M93 单字拼接外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m93-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("结果=回退"), "M93 应回退：{raw} -> {line}"),
            _ => panic!("M93 不得采用单字拼接外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和分公司要监控平台组网",
        "总部跨城要2台出口网关，公司组网用",
        "总部和分公司要组网，摄像头20路要回总部上墙",
        "总部跨城监控20台回传总部",
        "总部和分公司监控20台要组网",
        "多地点要组网，摄像头20路要回总部上墙",
        "7家连锁门店，每店6路摄像头回传总部上墙",
        "总部和分公司要2台出口网关组网",
        "两个办公区要组网，摄像头20路要回总部上墙",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m93-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M93 合法多地点/监控业务应采用：{raw}"),
            other => panic!("M93 合法多地点/监控业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第三十三轮 M94：sdwan_clause_tail_ok 整词/状态机消费，多字 token 不得跨词界拼成外物复合词
    let m94_objects = [
        "公司研发中心", "公司客服中心", "公司数据中心", "公司运营中心", "公司调度中心", "公司服务中心",
        "公司办公区域", "公司生产区域", "公司仓储区域", "控制面板", "管理面板", "配置面板", "展示面板",
        "远程面板", "客户公司", "客户中心", "客户研发中心", "客户数据中心", "客户服务中心",
        "公司结算中心", "公司培训中心", "公司会议中心", "公司管理中心", "公司指挥中心", "公司控制中心",
    ];
    // 23 条代表用例 × 要/需 两前缀，假 CLI 必须回退 ungrounded_term:SD-WAN
    for (idx, object) in m94_objects.iter().enumerate() {
        for (pi, prefix) in ["要", "需"].iter().enumerate() {
            let raw = format!("总部和分公司{prefix}{object}监控20台回传总部");
            let u = external_cli::ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M94 多字拼接外物仍放行 SD-WAN：{raw} -> {u:?}");
            let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
            let script = say(&format!("m94-object-{idx}-{pi}.sh"), &resp);
            match external_cli::try_external_with_binary(&raw, &cap, PROVIDER_DOUBAO, &script) {
                ExternalOutcome::Fallback { line } => assert!(line.contains("结果=回退"), "M94 应回退：{raw} -> {line}"),
                _ => panic!("M94 不得采用多字拼接外物：{raw}"),
            }
        }
    }
    // 4 地点上下文 × 23 对象 × 2 前缀 × 3 动作 = 552 条矩阵
    for place in ["总部和分公司", "总部跨城", "多地点", "两个城市"] {
        for object in m94_objects {
            for prefix in ["要", "需"] {
                for tail in ["监控20台回传总部", "组网", "上墙展示"] {
                    let raw = format!("{place}{prefix}{object}{tail}");
                    let u = external_cli::ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                    assert!(u.iter().any(|x| x.contains("SD-WAN")), "M94 矩阵外物仍放行 SD-WAN：{raw} -> {u:?}");
                }
            }
        }
    }
    // 矩阵抽样 4 地点 × 2 前缀 × 3 动作走假 CLI 整链
    for (pi, place) in ["总部和分公司", "总部跨城", "多地点", "两个城市"].iter().enumerate() {
        let object = ["公司研发中心", "控制面板", "客户数据中心"][pi % 3];
        for (xi, prefix) in ["要", "需"].iter().enumerate() {
            for (ti, tail) in ["监控20台回传总部", "组网", "上墙展示"].iter().enumerate() {
                let raw = format!("{place}{prefix}{object}{tail}");
                let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
                let script = say(&format!("m94-matrix-{pi}-{xi}-{ti}.sh"), &resp);
                match external_cli::try_external_with_binary(&raw, &cap, PROVIDER_DOUBAO, &script) {
                    ExternalOutcome::Fallback { line } => assert!(line.contains("结果=回退"), "M94 矩阵应回退：{raw} -> {line}"),
                    _ => panic!("M94 矩阵不得采用外物：{raw}"),
                }
            }
        }
    }
    // M94 正例回归：旧 M87–M93 合法多地点/监控业务仍采用
    for (idx, raw) in [
        "总部和分公司要监控平台组网",
        "总部和分公司要监控系统组网",
        "总部和分公司要监控面板组网",
        "总部和分公司要视频监控组网",
        "总部跨城要2台出口网关，公司组网用",
        "总部和分公司要组网，摄像头20路要回总部上墙",
        "总部跨城监控20台回传总部",
        "多地点要组网，摄像头20路要回总部上墙",
        "总部和办公区摄像头20路需要经过交换机将画面回传总部组网",
        "总部和办公区监控20台要组网并回传总部",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m94-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M94 合法需求应采用：{raw}"),
            other => panic!("M94 合法需求被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第三十四轮 M96：公司/客户前缀限制必须跨 `的`、标点与 SCAF 保持，不得因状态重置重新放行 SD-WAN
    let m96_cases = [
        "总部和分公司要公司的研发中心监控20台回传总部",
        "总部和分公司要客户的研发中心监控20台回传总部",
        "总部和分公司要公司的客服中心监控20台回传总部",
        "总部和分公司要公司的数据中心监控20台回传总部",
        "总部和分公司要公司的运营中心监控20台回传总部",
        "总部和分公司要公司的服务中心监控20台回传总部",
        "总部和分公司要公司的调度中心监控20台回传总部",
        "总部和分公司要公司的控制中心监控20台回传总部",
        "总部和分公司要客户的客服中心监控20台回传总部",
        "总部和分公司要客户的数据中心监控20台回传总部",
        "总部和分公司要公司，研发中心监控20台回传总部",
        "总部和分公司要公司、研发中心监控20台回传总部",
        "总部和分公司要公司:研发中心监控20台回传总部",
        "总部和分公司要公司：研发中心监控20台回传总部",
        "总部和分公司要公司；研发中心监控20台回传总部",
        "总部和分公司要公司（研发中心）监控20台回传总部",
        "总部和分公司要客户，研发中心监控20台回传总部",
        "总部和分公司要客户、研发中心监控20台回传总部",
        "总部和分公司要公司要研发中心监控20台回传总部",
        "总部和分公司要公司之后研发中心监控20台回传总部",
        "总部和分公司要公司扩容后研发中心监控20台回传总部",
        "总部和分公司要客户要研发中心监控20台回传总部",
        "总部和分公司要客户之后研发中心监控20台回传总部",
        "总部和分公司要客户扩容后研发中心监控20台回传总部",
        "总部跨城要公司的研发中心监控20台回传总部",
        "多地点要公司的研发中心监控20台回传总部",
        "两个城市要公司的研发中心监控20台回传总部",
        "总部和分公司要公司的研发中心组网",
        "总部和分公司要客户的研发中心组网",
        "总部和分公司要客户的研发中心上墙展示",
    ];
    for raw in m96_cases {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M96 前缀限制被分隔符/SCAF 重置：{raw} -> {u:?}");
    }
    // 复核列出的 16 条代表绕过走假 CLI 整链，必须全部回退 ungrounded_term:SD-WAN。
    for (idx, raw) in [
        "总部和分公司要公司的研发中心监控20台回传总部",
        "总部和分公司要客户的研发中心监控20台回传总部",
        "总部和分公司要公司，研发中心监控20台回传总部",
        "总部和分公司要公司、研发中心监控20台回传总部",
        "总部和分公司要公司:研发中心监控20台回传总部",
        "总部和分公司要公司（研发中心）监控20台回传总部",
        "总部和分公司要客户，研发中心监控20台回传总部",
        "总部和分公司要客户、研发中心监控20台回传总部",
        "总部和分公司要公司要研发中心监控20台回传总部",
        "总部和分公司要公司之后研发中心监控20台回传总部",
        "总部和分公司要公司扩容后研发中心监控20台回传总部",
        "总部跨城要公司的研发中心监控20台回传总部",
        "多地点要公司的研发中心监控20台回传总部",
        "两个城市要公司的研发中心监控20台回传总部",
        "总部和分公司要公司的研发中心组网",
        "总部和分公司要客户的研发中心上墙展示",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m96-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M96 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M96 不得采用含公司/客户前缀业务中心的外物：{raw}"),
        }
    }
    // 第三十四轮 816 条 `的` 矩阵：4 地点 × 2 前缀 × 2 前缀词 × 17 中心/区域 × 3 动作
    let m96_places = ["总部和分公司", "总部跨城", "多地点", "两个城市"];
    let m96_centers = [
        "研发中心", "客服中心", "数据中心", "运营中心", "服务中心", "调度中心", "控制中心",
        "培训中心", "会议中心", "测试中心", "实验中心", "管理中心", "指挥中心", "结算中心",
        "办公区域", "生产区域", "仓储区域",
    ];
    let m96_tails = ["监控20台回传总部", "组网", "上墙展示"];
    for place in m96_places {
        for prefix in ["要", "需"] {
            for owner in ["公司", "客户"] {
                for center in m96_centers {
                    for tail in m96_tails {
                        let raw = format!("{place}{prefix}{owner}的{center}{tail}");
                        let u = external_cli::ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M96 的矩阵仍放行 SD-WAN：{raw} -> {u:?}");
                    }
                }
            }
        }
    }
    // 标点与 SCAF 变体矩阵（4 地点 × 2 前缀 × 2 前缀词 × 11 分隔/SCAF × 5 代表中心 × 3 动作）
    for place in m96_places {
        for prefix in ["要", "需"] {
            for owner in ["公司", "客户"] {
                for sep in ["的", "，", "、", ":", "：", "；", ";", "（", "要", "之后", "扩容后"] {
                    for center in ["研发中心", "客服中心", "数据中心", "结算中心", "办公区域"] {
                        for tail in m96_tails {
                            let raw = format!("{place}{prefix}{owner}{sep}{center}{tail}");
                            let u = external_cli::ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                            assert!(u.iter().any(|x| x.contains("SD-WAN")), "M96 分隔/SCAF 矩阵仍放行 SD-WAN：{raw} -> {u:?}");
                        }
                    }
                }
            }
        }
    }
    // 假 CLI 整链矩阵抽样：的矩阵 4 地点 × 3 动作（前缀词/公司客户轮换，覆盖全部值）
    for (pi, place) in m96_places.iter().enumerate() {
        let prefix = if pi % 2 == 0 { "要" } else { "需" };
        let owner = if pi % 2 == 0 { "公司" } else { "客户" };
        for (ti, tail) in m96_tails.iter().enumerate() {
            let center = m96_centers[(pi * 3 + ti) % m96_centers.len()];
            let raw = format!("{place}{prefix}{owner}的{center}{tail}");
            let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
            let script = say(&format!("m96-matrix-{pi}-{ti}.sh"), &resp);
            match external_cli::try_external_with_binary(&raw, &cap, PROVIDER_DOUBAO, &script) {
                ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M96 矩阵应回退 SD-WAN：{raw} -> {line}"),
                _ => panic!("M96 矩阵不得采用外物：{raw}"),
            }
        }
    }
    // 假 CLI 标点/SCAF 抽样：4 地点 × 3 分隔（前缀词/公司客户轮换，覆盖全部值）
    for (pi, place) in m96_places.iter().enumerate() {
        let prefix = if pi % 2 == 0 { "要" } else { "需" };
        let owner = if pi % 2 == 0 { "客户" } else { "公司" };
        for (si, sep) in ["，", "要", "之后"].iter().enumerate() {
            let center = ["研发中心", "客服中心", "数据中心"][(pi + si) % 3];
            let raw = format!("{place}{prefix}{owner}{sep}{center}监控20台回传总部");
            let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
            let script = say(&format!("m96-sep-{pi}-{si}.sh"), &resp);
            match external_cli::try_external_with_binary(&raw, &cap, PROVIDER_DOUBAO, &script) {
                ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M96 分隔/SCAF 应回退 SD-WAN：{raw} -> {line}"),
                _ => panic!("M96 分隔/SCAF 不得采用外物：{raw}"),
            }
        }
    }
    // M96 合法需求回归
    for (idx, raw) in [
        "总部跨城要2台出口网关，公司组网用",
        "总部和办公区要2台出口网关，公司组网用，摄像头20路回传",
        "总部和分公司要组网，摄像头20路要回总部上墙",
        "客户总部和分公司要组网",
        "客户有总部和分公司要组网",
        "客户在总部和分公司要组网",
        "客户，总部和分公司要组网",
        "总部和上海研发中心要组网",
        "总部和烟台开发区要组网",
        "总部和办公区摄像头20路需要把画面回传总部组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m96-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M96 合法需求应采用：{raw}"),
            other => panic!("M96 合法需求被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第三十五轮 M97：`公司总部` 与 `公司` 同为公司前缀语义；客户前缀不得把公司总部当具体站点并清 guard
    let m97_cases = [
        "总部和分公司要公司总部的研发中心监控20台回传总部",
        "总部和分公司要公司总部的客服中心监控20台回传总部",
        "总部和分公司要公司总部的数据中心监控20台回传总部",
        "总部和分公司要公司总部的控制中心监控20台回传总部",
        "总部和分公司要公司总部的结算中心监控20台回传总部",
        "总部和分公司要公司总部的办公区域监控20台回传总部",
        "总部和分公司要公司总部的生产区域监控20台回传总部",
        "总部和分公司要公司总部的仓储区域监控20台回传总部",
        "总部和分公司要公司总部的研发中心组网",
        "总部跨城要公司总部的研发中心监控20台回传总部",
        "多地点要公司总部的研发中心监控20台回传总部",
        "两个城市要公司总部的研发中心监控20台回传总部",
        "总部和分公司要公司总部，研发中心监控20台回传总部",
        "总部和分公司要公司总部、研发中心监控20台回传总部",
        "总部和分公司要公司总部:研发中心监控20台回传总部",
        "总部和分公司要公司总部：研发中心监控20台回传总部",
        "总部和分公司要公司总部；研发中心监控20台回传总部",
        "总部和分公司要公司总部（研发中心）监控20台回传总部",
        "总部和分公司要公司总部要研发中心监控20台回传总部",
        "总部和分公司要公司总部之后研发中心监控20台回传总部",
        "总部和分公司要公司总部扩容后研发中心监控20台回传总部",
        "总部和分公司要客户公司总部的研发中心监控20台回传总部",
        "总部和分公司要客户，公司总部的研发中心监控20台回传总部",
        "总部和分公司要客户的公司总部的研发中心监控20台回传总部",
        "总部和分公司要客户的公司总部的客服中心监控20台回传总部",
        "总部和分公司要客户的公司总部的结算中心监控20台回传总部",
        "总部和分公司要公司总部，研发中心组网",
        "总部和分公司要公司总部要监控20台回传总部",
    ];
    for raw in m97_cases {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M97 公司总部/客户公司总部绕过：{raw} -> {u:?}");
    }
    // 第三十五轮 §3.2 明确列出的代表绕过走假 CLI 整链，必须全部回退 ungrounded_term:SD-WAN。
    let mut m97_rep: Vec<String> = Vec::new();
    for center in [
        "研发中心", "客服中心", "数据中心", "控制中心", "结算中心", "办公区域", "生产区域", "仓储区域",
    ] {
        m97_rep.push(format!("总部和分公司要公司总部的{center}监控20台回传总部"));
    }
    for place in ["总部跨城", "多地点", "两个城市"] {
        m97_rep.push(format!("{place}要公司总部的研发中心监控20台回传总部"));
    }
    for sep in ["，", "、", ":", "：", "；", "（研发中心）", "要", "之后", "扩容后"] {
        if sep == "（研发中心）" {
            m97_rep.push("总部和分公司要公司总部（研发中心）监控20台回传总部".to_string());
        } else {
            m97_rep.push(format!("总部和分公司要公司总部{sep}研发中心监控20台回传总部"));
        }
    }
    m97_rep.push("总部和分公司要客户，公司总部的研发中心监控20台回传总部".to_string());
    m97_rep.push("总部和分公司要客户的公司总部的研发中心监控20台回传总部".to_string());
    m97_rep.push("总部和分公司要客户公司总部的研发中心监控20台回传总部".to_string());
    m97_rep.push("总部和分公司要公司总部，研发中心组网".to_string());
    for (idx, raw) in m97_rep.iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m97-rep-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M97 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M97 不得采用公司总部/客户公司总部外物：{raw}"),
        }
    }
    // 第三十五轮矩阵抽样假 CLI（门禁静态锚点 m97-matrix- 保留一条代表）。
    {
        let raw = "总部和分公司要公司总部的研发中心监控20台回传总部";
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say("m97-matrix-0.sh", &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M97 矩阵抽样应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M97 矩阵抽样不得采用：{raw}"),
        }
    }
    // 第三十五轮矩阵：4 地点 × 2 前缀 × 5 所有者形态 × 17 中心/区域 × 3 动作 = 2040 条。
    let m97_places = ["总部和分公司", "总部跨城", "多地点", "两个城市"];
    let m97_centers = [
        "研发中心", "客服中心", "数据中心", "运营中心", "服务中心", "调度中心", "控制中心",
        "培训中心", "会议中心", "测试中心", "实验中心", "管理中心", "指挥中心", "结算中心",
        "办公区域", "生产区域", "仓储区域",
    ];
    let m97_tails = ["监控20台回传总部", "组网", "上墙展示"];
    let m97_owner_forms = ["公司总部的", "客户的公司总部的", "客户，公司总部的", "客户有公司总部的", "客户公司总部的"];
    for place in m97_places {
        for prefix in ["要", "需"] {
            for owner in m97_owner_forms {
                for center in m97_centers {
                    for tail in m97_tails {
                        let raw = format!("{place}{prefix}{owner}{center}{tail}");
                        let u = external_cli::ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M97 公司总部矩阵仍放行 SD-WAN：{raw} -> {u:?}");
                    }
                }
            }
        }
    }
    // 公司总部后接标点/SCAF 变体矩阵：4 地点 × 2 前缀 × 12 分隔 × 5 代表中心 × 3 动作 = 1440 条。
    for place in m97_places {
        for prefix in ["要", "需"] {
            for sep in ["的", "，", "、", ":", "：", "；", ";", "（", "）", "要", "之后", "扩容后"] {
                for center in ["研发中心", "客服中心", "数据中心", "结算中心", "办公区域"] {
                    for tail in m97_tails {
                        let raw = format!("{place}{prefix}公司总部{sep}{center}{tail}");
                        let u = external_cli::ungrounded_terms(&raw, "2台出口网关，需SD-WAN");
                        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M97 公司总部分隔/SCAF 矩阵仍放行 SD-WAN：{raw} -> {u:?}");
                    }
                }
            }
        }
    }
    // M97 合法需求回归
    for (idx, raw) in [
        "总部跨城要2台出口网关，公司组网用",
        "总部和办公区要2台出口网关，公司组网用，摄像头20路回传",
        "客户，总部和分公司要组网",
        "总部和烟台开发区要组网",
        "公司总部和分公司要组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m97-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M97 合法需求应采用：{raw}"),
            other => panic!("M97 合法需求被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十九轮 M84：site_like 封闭白名单，外物/公司业务中心前缀不得洗白 SD-WAN
    for (idx, raw) in [
        "总部和日志办公区监控20台回传总部",
        "总部和邮件办公区监控20台回传总部",
        "总部和合同办公区监控20台回传总部",
        "总部和预算办公区监控20台回传总部",
        "总部和发票办公区监控20台回传总部",
        "总部和文档办公区监控20台回传总部",
        "总部和表格办公区监控20台回传总部",
        "总部和清单办公区监控20台回传总部",
        "总部和库存办公区监控20台回传总部",
        "总部和账单办公区监控20台回传总部",
        "总部和客户办公区监控20台回传总部",
        "总部和记录办公区监控20台回传总部",
        "总部和资料办公区监控20台回传总部",
        "日志总部和办公区监控20台回传总部",
        "总部和日志办公区监控20台回传总部组网",
        "总部和日志办公区监控20台把画面回传总部",
        "总部和邮件办公区监控20台将画面上墙展示",
        "总部和日志研发中心监控20台回传总部",
        "总部和公司研发中心监控20台回传总部",
        "总部和公司客服中心监控20台回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M84 地点主体仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m84-site-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M84 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M84 不得采用地点主体外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台回传总部",
        "总部和办公区摄像头20路需要把画面回传总部组网",
        "总部和分公司要组网，摄像头20路要回总部上墙",
        "深圳和北京监控20台回传总部",
        "总部和生产监控中心要组网",
        "总部和上海研发中心要组网",
        "总部和烟台开发区要组网",
        "深圳和北京两个办公区要组网，摄像头20路要回传",
        "总部和生产基地要组网",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m84-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M84 合法地点/业务应采用：{raw}"),
            other => panic!("M84 合法地点/业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十八轮 M83：地点主体夹带外物/公司通用名词不得借 site_like 后缀洗白 SD-WAN
    let m83_bad = [
        "总部和工单办公区监控20台回传总部",
        "总部和库存表办公区监控20台回传总部",
        "总部和订单办公区监控20台回传总部",
        "总部和文件办公区监控20台回传总部",
        "总部和报表办公区监控20台回传总部",
        "总部和公司信息办公区监控20台回传总部",
        "公司信息总部和办公区监控20台回传总部",
        "总部和公司数据办公区监控20台回传总部",
        "公司数据总部和办公区监控20台回传总部",
        "总部和公司系统办公区监控20台回传总部",
        "总部和公司平台办公区监控20台回传总部",
        "总部和公司信息数据系统平台主机存储办公区监控20台回传总部",
        "公司信息总部和办公区监控20台把画面回传总部",
        "总部和公司信息办公区监控20台把画面回传总部",
        "工单总部和库存表办公区监控20台回传总部",
        "总部和公司主机办公区监控20台回传总部",
        "公司主机总部和办公区监控20台回传总部",
        "总部和公司存储办公区监控20台回传总部",
        "公司信号总部和办公区监控20台回传总部",
        "工单总部和办公区监控20台回传总部",
    ];
    for (idx, raw) in m83_bad.iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M83 地点前缀外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m83-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M83 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M83 不得采用地点前缀外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台要公司信息把画面回传总部",
        "总部和办公区监控20台回公司信息把画面回传总部",
        "总部和办公区监控20台要公司信息回传总部",
        "总部和办公区工单回传总部，监控20台回传总部",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m83-control-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M83 对照应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M83 对照外物不得采用：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台回传总部",
        "总部和办公区摄像头20路需要把画面回传总部组网",
        "总部和办公区监控20台要组网并回传总部",
        "总部和办公区监控系统要上墙展示",
        "深圳和北京监控20台回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M83 合法地点/业务被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m83-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M83 合法业务应采用：{raw}"),
            other => panic!("M83 合法业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第二十七轮 M82：marker（把/将）前公司/总部+通用名词不得借合法业务宾语洗白 SD-WAN
    let m82_bad = [
        "总部和办公区监控20台回公司信息把画面回传总部",
        "总部和办公区监控20台回公司数据把画面回传总部",
        "总部和办公区监控20台回总部系统把画面回传总部",
        "总部和办公区监控20台回公司设备把画面回传总部",
        "总部和办公区监控20台回公司服务器把画面回传总部",
        "总部和办公区监控20台回公司信息将画面回传总部",
        "总部和办公区监控20台回公司信息把监控系统回传总部",
        "总部和办公区监控20台要公司信息把画面回传总部",
        "总部和办公区监控20台要公司数据把画面回传总部",
        "总部和办公区监控20台要总部信息把画面回传总部",
        "总部和办公区监控20台要公司系统把画面回传总部",
        "总部和办公区监控20台要公司设备把画面回传总部",
        "总部和办公区监控20台要公司平台把画面回传总部",
        "总部和办公区监控20台要公司服务器把画面回传总部",
        "总部和办公区监控20台要公司信号把画面回传总部",
        "总部和办公区监控20台要公司存储把画面回传总部",
        "总部和办公区监控20台要公司主机把画面回传总部",
        "总部和办公区监控20台要公司信息将画面回传总部",
        "总部和办公区摄像头20路要公司信息把画面回传总部",
        "总部和办公区监控20台要公司信息把监控系统回传总部",
        "总部和办公区监控20台要公司信息把画面回传总部组网",
    ];
    for (idx, raw) in m82_bad.iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.iter().any(|x| x.contains("SD-WAN")), "M82 marker 前外物仍放行 SD-WAN：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m82-object-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M82 应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M82 不得采用 marker 前外物：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区监控20台要公司信息回传总部",
        "总部和办公区监控20台公司信息把画面回传总部",
        "总部和办公区监控20台把公司信息回传总部",
        "总部和办公区监控20台回公司信息回传总部",
        "总部和办公区监控20台回公司信息把工单回传总部",
        "总部和办公区监控20台要公司信息把工单回传总部",
    ].iter().enumerate() {
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m82-control-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_term:SD-WAN"), "M82 对照应回退 SD-WAN：{raw} -> {line}"),
            _ => panic!("M82 对照外物不得采用：{raw}"),
        }
    }
    for (idx, raw) in [
        "总部和办公区摄像头20路需要把画面回传总部组网",
        "总部和办公区摄像头20路需将画面上墙组网",
        "总部和办公区摄像头20路通过交换机将画面回传总部组网",
        "总部和办公区监控20台及回传总部",
        "总部和办公区监控系统要上墙展示",
        "总部和办公区摄像头20路需要实时回传总部组网",
        "总部和办公区监控20台要组网并回传总部",
    ].iter().enumerate() {
        let u = external_cli::ungrounded_terms(raw, "2台出口网关，需SD-WAN");
        assert!(u.is_empty(), "M82 合法业务被误拒：{raw} -> {u:?}");
        let resp = format!(r#"{{"intent":"general","normalized_text":"2台出口网关，需SD-WAN","evidence":["{raw}"],"missing":[]}}"#);
        let script = say(&format!("m82-good-{idx}.sh"), &resp);
        match external_cli::try_external_with_binary(raw, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Parsed { demand, .. } => assert_eq!(demand["context"]["need_sdwan"], "true", "M82 合法业务应采用：{raw}"),
            other => panic!("M82 合法业务被误拒：{raw} -> {}", match other { ExternalOutcome::Fallback { line } => line, _ => "other".into() }),
        }
    }

    // 第四轮 M11/P2-E：个千兆口交换机按台，不再因 口 误绑定；旧角色互换仍回退
    let gige_kou = say("gige-kou.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口\",\"evidence\":[\"要2个千兆口交换机\",\"24口\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要2个千兆口交换机，24口", &cap, PROVIDER_DOUBAO, &gige_kou), ExternalOutcome::Parsed { .. }), "M11 2个千兆口交换机+24口 被误回退");
    // 第五轮 M15/P2-G2：GE口/千兆电口/SFP口 + 交换机按台
    let ge_port = say("ge-port.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口\",\"evidence\":[\"要2个GE口交换机\",\"24口\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要2个GE口交换机，24口", &cap, PROVIDER_DOUBAO, &ge_port), ExternalOutcome::Parsed { .. }), "M15 2个GE口交换机 被误回退");
    let gige_port = say("gige-port.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口\",\"evidence\":[\"要2个千兆电口交换机\",\"24口\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要2个千兆电口交换机，24口", &cap, PROVIDER_DOUBAO, &gige_port), ExternalOutcome::Parsed { .. }), "M15 2个千兆电口交换机 被误回退");
    let sfp_port = say("sfp-port.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个SFP光口\",\"evidence\":[\"要2个SFP口交换机\",\"24口\"],\"missing\":[]}"#);
    assert!(matches!(external_cli::try_external_with_binary("要2个SFP口交换机，24口", &cap, PROVIDER_DOUBAO, &sfp_port), ExternalOutcome::Parsed { .. }), "M15 2个SFP口交换机 被误回退");
    // 只写「2个千兆口交换机」不带端口数时，规则层本就要求补端口；此处核对数字角色不再误判为 port。
    assert!(external_cli::ungrounded_number_bindings("要2个千兆口交换机", "2台接入交换机").is_empty(), "M11 2个千兆口交换机 数字角色仍误判");

    // N4 数字角色互换：2台24口→24台2口、7家×6路→6家×7路 必须回退
    let swap = say("swap.sh", r#"{\"intent\":\"general\",\"normalized_text\":\"24台2口交换机\",\"evidence\":[\"2台24口交换机\"],\"missing\":[]}"#);
    match external_cli::try_external_with_binary("要2台24口交换机", &cap, PROVIDER_DOUBAO, &swap) {
        ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_number_binding"), "{line}"),
        _ => panic!("N4 数字角色互换必须回退"),
    }
    let swapmulti = say("swapmulti.sh", r#"{\"intent\":\"multi_site_cctv\",\"normalized_text\":\"6家连锁门店，每店7路摄像头回传总部上墙\",\"evidence\":[\"7家连锁门店\",\"每店6路摄像头\"],\"missing\":[]}"#);
    match external_cli::try_external_with_binary("7家连锁门店，每店6路摄像头需要传回总部上墙", &cap, PROVIDER_DOUBAO, &swapmulti) {
        ExternalOutcome::Fallback { line } => assert!(line.contains("ungrounded_number_binding"), "{line}"),
        _ => panic!("N4 多门店门店/摄像头角色互换必须回退"),
    }

    // B4 多门店/跨城统一校验：伪造/空 evidence 与编造数字都必须回退
    let multi = "7家连锁门店，每店6路摄像头需要传回总部上墙";
    for (name, json) in [
        ("ev", r#"{\"intent\":\"multi_site_cctv\",\"normalized_text\":\"7家连锁门店，每店6路摄像头回传总部上墙\",\"evidence\":[\"完全编造的句子\"],\"missing\":[]}"#),
        ("empty", r#"{\"intent\":\"other\",\"normalized_text\":\"\",\"evidence\":[],\"missing\":[]}"#),
        ("num", r#"{\"intent\":\"multi_site_cctv\",\"normalized_text\":\"70家门店，每店60路摄像头\",\"evidence\":[\"7家连锁门店\"],\"missing\":[]}"#),
    ] {
        let script = write_script(
            &dir.0,
            &format!("multi-{name}.sh"),
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"doubao 2.39.2\"; exit 0; fi\nprintf '%s\\n' '{{\"type\":\"result\",\"result\":{{\"type\":\"text\",\"content\":\"{json}\"}}}}'\n"
            ),
        );
        match external_cli::try_external_with_binary(multi, &cap, PROVIDER_DOUBAO, &script) {
            ExternalOutcome::Fallback { line } => {
                let want = if name == "num" { "ungrounded_number" } else { "evidence_not_grounded" };
                assert!(line.contains(want), "B4({name}) 期望 {want}: {line}");
            }
            _ => panic!("B4({name}) 必须回退"),
        }
    }

    // B3/B5 需要真实 config + binary 环境，集中在一个测试里顺序验证。
    let cfg_path = dir.0.join("external-cli.json");
    let fallback_bin = write_script(
        &dir.0,
        "fallback.sh",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"doubao 2.39.2\"; exit 0; fi\nif [ \"$1\" = \"auth\" ]; then echo \"登录成功\"; exit 0; fi\necho boom >&2; exit 1\n",
    );
    let ok_bin = write_script(
        &dir.0,
        "ok.sh",
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "doubao 2.39.2"; exit 0; fi
if [ "$1" = "auth" ]; then echo "登录成功"; exit 0; fi
printf '%s\n' '{"type":"result","result":{"type":"text","content":"{\"intent\":\"general\",\"normalized_text\":\"2台接入交换机，24个千兆电口，网管，需PoE\",\"evidence\":[\"两台24口千兆网口\",\"网管\",\"PoE\"],\"missing\":[]}"}}'
"#,
    );
    unsafe { std::env::set_var(external_cli::CONFIG_ENV, &cfg_path); }
    ExternalCliConfig { enabled: true, consent: true, provider: PROVIDER_DOUBAO.into() }
        .save_default()
        .unwrap();
    text_request::clear_forced_external_cache();

    // B3/N3：假 CLI exit 1 + 规则可解析 -> 回退行必须保留且不得标「已采用」
    unsafe { std::env::set_var("ICTWB_DOUBAO_CLI_BIN", &fallback_bin); }
    let rule_text = "2台24口千兆接入交换机，需PoE";
    match text_request::parse_text_forced_external(rule_text, &cap) {
        TextParseOutcome::Parsed { normalization_line, .. } => {
            let line = normalization_line.expect("B3 回退行丢失");
            assert!(line.contains("【外部CLI解析】结果=回退"), "{line}");
            assert!(line.contains("fallback_reason=cli_failed"), "{line}");
            assert!(!line.contains("结果=已采用"), "{line}");
        }
        _ => panic!("B3：规则可解析应返回 Parsed"),
    }

    // B5：trim 缓存复用、补充说明复用外部口径、A→B→A 不复用、关闭后失效
    unsafe { std::env::set_var("ICTWB_DOUBAO_CLI_BIN", &ok_bin); }
    text_request::clear_forced_external_cache();
    let t = "要两台24口千兆网口网管PoE交换机";
    let forced = text_request::parse_text_forced_external(t, &cap);
    match &forced {
        TextParseOutcome::Parsed { normalization_line, demand, .. } => {
            assert!(normalization_line.as_deref().is_some_and(|l| l.contains("已采用")), "{normalization_line:?}");
            assert!(has_slot(demand, "copper_gige_ports") && has_slot(demand, "poe"), "{demand}");
        }
        _ => panic!("B5：强制外部解析应成功"),
    }
    let with_newline = format!("{t}\n");
    match text_request::parse_text(&with_newline, &cap) {
        TextParseOutcome::Parsed { normalization_line, demand, .. } => {
            assert!(normalization_line.as_deref().is_some_and(|l| l.contains("已采用")));
            assert!(has_slot(&demand, "copper_gige_ports") && has_slot(&demand, "poe"), "{demand}");
        }
        _ => panic!("B5：尾随换行应命中同一个外部口径"),
    }
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    let preview = plan_preview::plan_preview_with_refinement(t, &[], &[], r#"{"note":"走明线"}"#, Some(repo_root))
        .expect("plan_preview 应可运行");
    assert!(
        preview.normalization_line.as_deref().is_some_and(|l| l.contains("已采用")),
        "B5：补充说明应复用外部口径，实际={:?}",
        preview.normalization_line
    );
    // 改文本（解析其他句子）后旧句外部结果不得复活
    let _ = text_request::parse_text("2台24口千兆接入交换机，需PoE", &cap);
    match text_request::parse_text(t, &cap) {
        TextParseOutcome::Parsed { normalization_line, .. } => {
            assert!(!normalization_line.as_deref().is_some_and(|l| l.contains("已采用")), "B5：A→B→A 旧缓存复活：{normalization_line:?}");
        }
        _ => {}
    }
    // 关闭外部 CLI 后缓存失效
    text_request::clear_forced_external_cache();
    let _ = text_request::parse_text_forced_external(t, &cap);
    ExternalCliConfig { enabled: false, consent: true, provider: PROVIDER_DOUBAO.into() }.save_default().unwrap();
    match text_request::parse_text(t, &cap) {
        TextParseOutcome::Parsed { normalization_line, .. } => {
            assert!(!normalization_line.as_deref().is_some_and(|l| l.contains("已采用")), "B5：关闭后仍命中：{normalization_line:?}");
        }
        _ => {}
    }

    // N5 Force A 成功 -> Force B 失败（清缓存）-> Auto A 不得复活旧外部结果
    ExternalCliConfig { enabled: true, consent: true, provider: PROVIDER_DOUBAO.into() }.save_default().unwrap();
    unsafe { std::env::set_var("ICTWB_DOUBAO_CLI_BIN", &ok_bin); }
    text_request::clear_forced_external_cache();
    match text_request::parse_text_forced_external(t, &cap) {
        TextParseOutcome::Parsed { normalization_line, .. } => {
            assert!(normalization_line.as_deref().is_some_and(|l| l.contains("结果=已采用")));
        }
        _ => panic!("N5 Force A 应成功"),
    }
    unsafe { std::env::set_var("ICTWB_DOUBAO_CLI_BIN", &fallback_bin); }
    match text_request::parse_text_forced_external(rule_text, &cap) {
        TextParseOutcome::Parsed { normalization_line, .. } => {
            assert!(normalization_line.as_deref().is_some_and(|l| l.contains("fallback_reason=cli_failed")), "{normalization_line:?}");
        }
        _ => panic!("N5 Force B 失败应回退到规则 Parsed"),
    }
    unsafe { std::env::set_var("ICTWB_DOUBAO_CLI_BIN", &ok_bin); }
    match text_request::parse_text(t, &cap) {
        TextParseOutcome::Parsed { normalization_line, .. } => {
            assert!(!normalization_line.as_deref().is_some_and(|l| l.contains("已采用")), "N5 Force 失败后 Auto A 复活：{normalization_line:?}");
        }
        _ => {}
    }

    unsafe {
        std::env::remove_var(external_cli::CONFIG_ENV);
        std::env::remove_var("ICTWB_DOUBAO_CLI_BIN");
    }
}
