//! 需求评估与案例的标准交付：AI 交结构化数据，这里校验、生成固定格式的正文再存成品。
//! 换哪个模型，流程依据（配方 + 预取的能力与案例）、格式与校验规则都一样，只剩判断质量的差别。
//! 正文里「## 内部依据」之后不出去（`pieces::public_part`）：引用的案例编号、仓库、客户名都放在那一节。

use rusqlite::Connection;
use serde_json::{json, Value};

/// 四档：现成 / 改造 / 新开发 / 有前提
pub const VERDICTS: [(&str, &str); 4] = [("ready", "✓ 现成"), ("adapt", "↻ 改造"), ("new", "＋ 新开发"), ("blocked", "⚠ 有前提")];

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}

fn list(v: &Value, k: &str) -> Vec<String> {
    v[k].as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

/// 表格格子里不能有竖线和换行
fn cell(t: &str) -> String {
    t.replace('|', "／").replace(['\n', '\r'], " ")
}

fn days(x: f64) -> String {
    if x.fract() == 0.0 { format!("{x:.0}") } else { format!("{x:.1}") }
}

/// 引用：`piece:<编号>` 要是存在的案例成品；`github:<owner>/<repo>`；`nuttle:<平台>/<类型>/<编号>`。返回内部依据里的一行写法与是否算「做过」的证据
fn check_ref(db: &Connection, r: &str) -> Result<(String, bool), String> {
    if let Some(id) = r.strip_prefix("piece:") {
        let id: i64 = id.trim().parse().map_err(|_| format!("引用 {r} 不对：piece: 后面是成品编号"))?;
        let p = crate::pieces::get(db, id).map_err(|_| format!("引用 {r}：没有这篇成品"))?;
        if p["kind"] != "case" {
            return Err(format!("引用 {r}：这篇不是案例（kind={}）", p["kind"].as_str().unwrap_or("")));
        }
        return Ok((format!("案例《{}》（成品 #{id}）", p["title"].as_str().unwrap_or("")), true));
    }
    if let Some(repo) = r.strip_prefix("github:") {
        let ok = repo.split('/').count() == 2 && repo.split('/').all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
        return if ok { Ok((format!("仓库 {repo}"), true)) } else { Err(format!("引用 {r} 不对：写成 github:<owner>/<repo>")) };
    }
    if crate::mcp::parse_ref(r).is_some() {
        return Ok((r.to_string(), false));
    }
    Err(format!("引用 {r} 不认识：只能是 piece:<案例编号>、github:<owner>/<repo> 或 nuttle:<平台>/<类型>/<编号>"))
}

/// 重写已有评估时的标题：已有非空标题一律保留（人改名时可能留着「需求评估：」前缀，按格式分不出谁写的）；
/// 只有新建或原标题为空才用新标题。要换标题走现有的改名入口
pub fn keep_title(old: &str, new: String) -> String {
    if old.trim().is_empty() { new } else { old.to_string() }
}

/// 校验需求评估，通过返回 (标题, 正文, refs)；不通过返回全部问题（一次说清，模型改一次就够）
pub fn render_assessment(db: &Connection, a: &Value) -> Result<(String, String, Vec<Value>), String> {
    let mut errs = vec![];
    let req = s(a, "requirement");
    let concl = s(a, "conclusion");
    if req.is_empty() {
        errs.push("requirement（需求原文）不能空".to_string());
    }
    // 内容短标题：对象 + 要解决的事；旧调用不带就退回需求首行截取（兼容）
    let title = s(a, "title");
    if title.chars().count() > 40 || title.contains('\n') {
        errs.push(format!("title 要一行、不超过 40 字（最好 24 字内）：写「对象 + 要解决的事」，如「训练营图片采集、打标与学员匹配」，不是需求原文截断；现在 {} 字", title.chars().count()));
    }
    if concl.is_empty() {
        errs.push("conclusion（一句话结论）不能空".to_string());
    }
    let points = a["points"].as_array().cloned().unwrap_or_default();
    if points.is_empty() || points.len() > 30 {
        errs.push(format!("points 要 1～30 个功能点，现在 {}", points.len()));
    }
    let (mut rows, mut internal, mut refs) = (vec![], vec![], vec![]);
    let (mut lo, mut hi, mut open) = (0.0, 0.0, 0);
    for (i, p) in points.iter().enumerate() {
        let n = i + 1;
        let name = s(p, "point");
        let v = s(p, "verdict");
        let basis = s(p, "basis");
        let blocker = s(p, "blocker");
        if name.is_empty() {
            errs.push(format!("功能点 {n}：point 不能空"));
        }
        let Some((_, label)) = VERDICTS.iter().find(|(k, _)| *k == v) else {
            errs.push(format!("功能点 {n}：verdict 只能是 ready / adapt / new / blocked，现在是「{v}」"));
            continue;
        };
        if basis.is_empty() {
            errs.push(format!("功能点 {n}：basis（依据 / 技术路线）不能空"));
        }
        let mut evid = false;
        let mut lines = vec![];
        for r in list(p, "refs") {
            match check_ref(db, &r) {
                Ok((line, e)) => {
                    evid |= e;
                    if r.starts_with("nuttle:") || r.starts_with("piece:") {
                        refs.push(json!({ "ref": if let Some(id) = r.strip_prefix("piece:") { format!("piece:{}", id.trim()) } else { r.clone() }, "label": name }));
                    }
                    lines.push(line);
                }
                Err(e) => errs.push(format!("功能点 {n}：{e}")),
            }
        }
        if v == "ready" && !evid {
            errs.push(format!("功能点 {n}「{name}」标了现成，必须引用至少一个案例（piece:<编号>）或仓库（github:<owner>/<repo>）；引用不出就改成 adapt 或 new"));
        }
        if v == "adapt" && lines.is_empty() {
            errs.push(format!("功能点 {n}「{name}」标了改造，要引用相近的案例、仓库或原文"));
        }
        if v == "blocked" && blocker.is_empty() {
            errs.push(format!("功能点 {n}「{name}」标了有前提，blocker 要写明卡在哪（平台不开放接口、要客户给权限、合规风险……）"));
        }
        let (mn, mx) = (p["effort_min"].as_f64(), p["effort_max"].as_f64());
        let effort = match (mn, mx) {
            (Some(a), Some(b)) if a >= 0.0 && a <= b && b <= 365.0 => {
                lo += a;
                hi += b;
                if a == b { format!("{} 人天", days(a)) } else { format!("{}～{} 人天", days(a), days(b)) }
            }
            (None, None) if v == "blocked" => {
                open += 1;
                "待确认后估".to_string()
            }
            _ => {
                errs.push(format!("功能点 {n}：effort_min / effort_max 要是人天数字，0 ≤ 下限 ≤ 上限 ≤ 365（有前提的可以都不填）"));
                String::new()
            }
        };
        let basis_cell = if v == "blocked" { format!("{basis}；卡在：{blocker}") } else { basis.to_string() };
        rows.push(format!("| {} | {label} | {} | {effort} |", cell(name), cell(&basis_cell)));
        if !lines.is_empty() {
            internal.push(format!("- 功能点 {n}「{name}」：{}", lines.join("；")));
        }
    }
    if !errs.is_empty() {
        return Err(errs.join("\n"));
    }
    let total = if open > 0 { format!("合计约 {}～{} 人天（另有 {open} 项待确认后估；供参考，不是报价）", days(lo), days(hi)) } else { format!("合计约 {}～{} 人天（供参考，不是报价）", days(lo), days(hi)) };
    let mut md = format!("{}\n\n{total}\n\n## 功能点\n\n| 功能点 | 结论 | 依据 | 工作量 |\n| --- | --- | --- | --- |\n{}\n", concl.trim_end_matches('。'), rows.join("\n"));
    let qs = list(a, "questions");
    if !qs.is_empty() {
        md += &format!("\n## 要问客户的问题\n\n{}\n", qs.iter().map(|q| format!("- {q}")).collect::<Vec<_>>().join("\n"));
    }
    let rs = list(a, "risks");
    if !rs.is_empty() {
        md += &format!("\n## 风险\n\n{}\n", rs.iter().map(|q| format!("- {q}")).collect::<Vec<_>>().join("\n"));
    }
    md += &format!("\n## 内部依据\n\n- 需求原文：{}\n", req.replace('\n', " "));
    internal.extend(list(a, "internal").into_iter().map(|x| format!("- {x}")));
    md += &internal.join("\n");
    md.push('\n');
    let short: String = if title.is_empty() { req.lines().next().unwrap_or("").chars().take(40).collect() } else { title.trim_start_matches("需求评估：").to_string() };
    Ok((format!("需求评估：{short}"), md, refs))
}

/// 校验案例，通过返回 (标题, 正文)
pub fn render_case(a: &Value) -> Result<(String, String), String> {
    let mut errs = vec![];
    let title = s(a, "title");
    let summary = s(a, "summary");
    if title.is_empty() || title.chars().count() > 60 {
        errs.push("title 要 1～60 个字：一句话「给谁做了什么」".to_string());
    }
    if summary.is_empty() {
        errs.push("summary（一句话：给什么样的客户解决了什么问题）不能空".to_string());
    }
    let need = list(a, "need");
    let how = list(a, "approach");
    if need.is_empty() {
        errs.push("need（客户要什么）至少一条".to_string());
    }
    if how.is_empty() || how.len() > 8 {
        errs.push(format!("approach（怎么做的）要 1～8 条，现在 {}", how.len()));
    }
    let abs = a["abilities"].as_array().cloned().unwrap_or_default();
    if abs.is_empty() || abs.len() > 15 {
        errs.push(format!("abilities 要 1～15 个，现在 {}", abs.len()));
    }
    for (i, x) in abs.iter().enumerate() {
        let n = s(x, "name");
        if n.chars().count() < 2 || n.chars().count() > 20 || n.contains(['（', '(', '）', ')']) {
            errs.push(format!("能力 {}「{n}」：名字 2～20 个字、不带括号说明，用简短通用的叫法（如「小红书图片采集」），说明写进正文", i + 1));
        }
        if !["tool", "product", "work"].contains(&s(x, "kind")) {
            errs.push(format!("能力 {}「{n}」：kind 只能是 tool / product / work", i + 1));
        }
        if x["maturity"].as_i64().is_some_and(|m| !(0..=4).contains(&m)) {
            errs.push(format!("能力 {}「{n}」：maturity 只能是 0～4", i + 1));
        }
    }
    if !errs.is_empty() {
        return Err(errs.join("\n"));
    }
    let bul = |l: &[String]| l.iter().map(|x| format!("- {x}")).collect::<Vec<_>>().join("\n");
    let effect = s(a, "effect");
    let used = s(a, "effort");
    let mut md = format!("{summary}\n\n## 要什么\n\n{}\n\n## 怎么做的\n\n{}\n\n## 用到的能力\n\n{}\n\n## 效果\n\n{}\n\n## 实际用时\n\n{}\n\n## 内部依据\n\n",
        bul(&need), bul(&how), abs.iter().map(|x| format!("- {}", s(x, "name"))).collect::<Vec<_>>().join("\n"),
        if effect.is_empty() { "未记录" } else { effect }, if used.is_empty() { "未记录" } else { used });
    if let Some(p) = a["project"].as_i64() {
        md += &format!("- 在做项目编号 {p}\n");
    }
    md += &bul(&list(a, "internal"));
    md.push('\n');
    Ok((title.to_string(), md))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;

    fn app() -> (store::App, store::TempDir) {
        let d = std::env::temp_dir().join(format!("nuttle-assess-{}-{}", std::process::id(), store::now()));
        (store::open(d.clone()).unwrap(), store::TempDir(d))
    }

    #[test]
    fn assessment_is_validated_and_rendered_the_same_way() {
        let (app, _rm) = app();
        let db = app.db();
        let case = crate::pieces::save(&db, &json!({ "kind": "case", "title": "某客户图片采集", "body": "x" }), "human").unwrap()["id"].as_i64().unwrap();
        let art = crate::pieces::save(&db, &json!({ "kind": "article", "title": "随笔" }), "human").unwrap()["id"].as_i64().unwrap();
        let bad = json!({ "requirement": "", "conclusion": "能做", "points": [
            { "point": "采集", "verdict": "ready", "basis": "做过", "refs": [], "effort_min": 1, "effort_max": 2 },
            { "point": "推飞书", "verdict": "maybe", "basis": "x" },
            { "point": "接 ERP", "verdict": "blocked", "basis": "看接口" },
            { "point": "打标", "verdict": "adapt", "basis": "改", "refs": [format!("piece:{art}")], "effort_min": 3, "effort_max": 1 },
        ] });
        let e = render_assessment(&db, &bad).unwrap_err();
        for want in ["requirement", "标了现成，必须引用", "verdict 只能是", "blocker 要写明", "这篇不是案例", "effort_min"] {
            assert!(e.contains(want), "缺「{want}」：{e}");
        }
        let good = json!({ "requirement": "减肥营采集对比图\n推飞书", "conclusion": "大部分能做。", "points": [
            { "point": "采集 | 小红书", "verdict": "ready", "basis": "已有采集", "refs": [format!("piece:{case}"), "github:acme/rpa"], "effort_min": 1, "effort_max": 2 },
            { "point": "推飞书", "verdict": "new", "basis": "开放接口新建", "effort_min": 2, "effort_max": 4 },
            { "point": "接 ERP", "verdict": "blocked", "basis": "看接口", "blocker": "客户 ERP 是否开放 API" },
        ], "questions": ["ERP 是哪套"], "risks": ["封号"], "internal": ["客户 Acme"] });
        let (t, md, refs) = render_assessment(&db, &good).unwrap();
        assert_eq!(t, "需求评估：减肥营采集对比图");
        assert!(md.starts_with("大部分能做\n\n合计约 3～6 人天（另有 1 项待确认后估；供参考，不是报价）"), "{md}");
        assert!(md.contains("| 采集 ／ 小红书 | ✓ 现成 | 已有采集 | 1～2 人天 |") && md.contains("| 接 ERP | ⚠ 有前提 | 看接口；卡在：客户 ERP 是否开放 API | 待确认后估 |"), "{md}");
        let public = crate::pieces::public_part(&md);
        assert!(!public.contains("Acme") && !public.contains("acme/rpa") && !public.contains("成品 #") && md.contains(&format!("案例《某客户图片采集》（成品 #{case}）")), "{md}");
        assert_eq!(refs.len(), 1);
        // 内容短标题：带了就用它，需求原文照旧整段进内部依据；太长 / 多行退回让模型改；人改过的标题重写时不覆盖
        let mut titled = good.clone();
        titled["title"] = json!("减肥营对比图采集与飞书推送");
        let (t2, md2, _) = render_assessment(&db, &titled).unwrap();
        assert!(t2 == "需求评估：减肥营对比图采集与飞书推送" && md2.contains("需求原文：减肥营采集对比图 推飞书"), "{t2}");
        titled["title"] = json!("一".repeat(41));
        assert!(render_assessment(&db, &titled).unwrap_err().contains("title 要一行、不超过 40 字"));
        titled["title"] = json!("两行\n标题");
        assert!(render_assessment(&db, &titled).unwrap_err().contains("title 要一行"));
        assert_eq!(keep_title("需求评估：减肥训练营对比图", t2.clone()), "需求评估：减肥训练营对比图", "人改名留着前缀也不覆盖");
        assert_eq!(keep_title("减肥训练营对比图", t2.clone()), "减肥训练营对比图", "人改过的不覆盖");
        assert_eq!(keep_title("  ", t2.clone()), t2, "原标题为空才用新的");
    }

    #[test]
    fn case_is_validated_and_rendered() {
        let e = render_case(&json!({ "title": "", "summary": "s", "need": ["a"], "approach": [], "abilities": [{ "name": "小红书图片采集（含实况）", "kind": "tool" }, { "name": "飞书", "kind": "skill", "maturity": 9 }] })).unwrap_err();
        for want in ["title", "approach", "不带括号", "kind 只能是", "maturity 只能是"] {
            assert!(e.contains(want), "缺「{want}」：{e}");
        }
        let (t, md) = render_case(&json!({ "title": "给某客户团队做官网改版项目", "summary": "按关键词采图并打标", "need": ["按品类采图"], "approach": ["分类 → 关键词 → 采集"],
            "abilities": [{ "name": "小红书图片采集", "kind": "tool", "maturity": 2 }], "project": 1, "internal": ["需求方 Ariel"] })).unwrap();
        assert_eq!(t, "给某客户团队做官网改版项目");
        assert!(md.contains("## 用到的能力\n\n- 小红书图片采集") && md.contains("## 效果\n\n未记录") && md.contains("## 实际用时\n\n未记录"), "{md}");
        assert!(!crate::pieces::public_part(&md).contains("Ariel") && md.contains("- 在做项目编号 1"));
    }
}
