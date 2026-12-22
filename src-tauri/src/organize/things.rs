//! 事物（跨平台关联二期）：
//! 一个工具 / 模型 / 产品 / 作品在各平台被提到的内容放在一起看。来源 = 知识编译顺带建议（不另开模型调用），
//! 进「待你拍板」由用户确认或拆开；确认过的别名用在统一检索（展开）、知识页事物页签、MCP。不收人，不做跨平台认人。
//! 匹配不落表：按确认过的别名现查标题 / 正文 / 描述 / 文字四个字段。

use std::collections::{BTreeMap, HashSet};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::store::{self, now};

/// 能收的类型；人不收
const KINDS: [&str; 4] = ["tool", "model", "product", "work"];
/// 一次建议最多收几个事物、一个事物最多几个别名
const SUGGEST_MAX: usize = 30;
const ALIAS_MAX: usize = 8;
/// 现查时最多看多少条候选
const SCAN: i64 = 3000;
/// 详情每个平台最多列几条
const PER_PLATFORM: usize = 30;

fn ie(e: impl ToString) -> String {
    e.to_string()
}

/// 别名的比较形式：小写、去首尾空白、连续空白并成一个
pub fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// 至少 2 个字符；纯英文数字的至少 2 个字母（「a1」「v2」这种太泛）
fn usable(n: &str) -> bool {
    let c = n.chars().count();
    if !(2..=40).contains(&c) {
        return false;
    }
    if n.is_ascii() {
        return n.chars().filter(|c| c.is_ascii_alphabetic()).count() >= 2;
    }
    true
}

fn pair(a: &str, b: &str) -> (String, String) {
    if a < b { (a.to_string(), b.to_string()) } else { (b.to_string(), a.to_string()) }
}

fn split(db: &Connection, a: &str, b: &str) -> bool {
    let (a, b) = pair(a, b);
    db.query_row("SELECT 1 FROM thing_splits WHERE a=?1 AND b=?2", params![a, b], |_| Ok(())).optional().ok().flatten().is_some()
}

fn add_split(db: &Connection, a: &str, b: &str) -> rusqlite::Result<()> {
    if a == b {
        return Ok(());
    }
    let (a, b) = pair(a, b);
    db.execute("INSERT OR IGNORE INTO thing_splits (a, b, created) VALUES (?1, ?2, ?3)", params![a, b, now()]).map(|_| ())
}

fn aliases(db: &Connection, id: i64) -> rusqlite::Result<Vec<(String, String, bool)>> {
    db.prepare("SELECT norm, alias, confirmed FROM thing_aliases WHERE thing_id=?1 ORDER BY confirmed DESC, created, rowid")?
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? == 1)))?
        .collect()
}

/// 编译顺带建议的事物：[{name, kind, aliases}]。名字或别名有一个和已有事物相同 → 算它的新别名（等你拍板）；都不同 → 新建等你拍板的事物。
/// 拆开过的写法不再放在一起，删掉的事物不再建议。返回新加了几个别名
pub fn suggest(db: &Connection, items: &[Value], by: &str) -> Result<usize, String> {
    let t = now();
    let mut added = 0;
    for it in items.iter().take(SUGGEST_MAX) {
        let kind = it["kind"].as_str().unwrap_or("").to_lowercase();
        if !KINDS.contains(&kind.as_str()) {
            continue;
        }
        let name = it["name"].as_str().unwrap_or("").trim().to_string();
        let mut seen = HashSet::new();
        let forms: Vec<(String, String)> = std::iter::once(name.clone())
            .chain(it["aliases"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(|s| s.trim().to_string())))
            .map(|s| (norm(&s), s))
            .filter(|(n, _)| usable(n) && seen.insert(n.clone()))
            .take(ALIAS_MAX + 1)
            .collect();
        let Some((name_n, _)) = forms.first().cloned() else { continue };
        if !usable(&norm(&name)) {
            continue;
        }
        // 已有事物：任何一个写法对上
        let mut hit: Option<(i64, String)> = None;
        for (n, _) in &forms {
            if let Some(x) = db
                .query_row("SELECT t.id, t.state FROM thing_aliases a JOIN things t ON t.id = a.thing_id WHERE a.norm = ?1 ORDER BY t.state = 'confirmed' DESC LIMIT 1", [n], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()
                .map_err(ie)?
            {
                hit = Some(x);
                break;
            }
        }
        let id = match hit {
            Some((_, state)) if state == "dismissed" => continue,
            Some((id, _)) => id,
            None => {
                db.execute("INSERT INTO things (name, kind, state, created, updated) VALUES (?1, ?2, 'pending', ?3, ?3)", params![name, kind, t]).map_err(ie)?;
                db.last_insert_rowid()
            }
        };
        let have: Vec<String> = aliases(db, id).map_err(ie)?.into_iter().map(|a| a.0).collect();
        let mut fresh = 0;
        for (n, s) in &forms {
            if have.contains(n) || have.iter().any(|h| split(db, h, n)) || (n != &name_n && split(db, &name_n, n)) {
                continue;
            }
            fresh += db
                .execute("INSERT OR IGNORE INTO thing_aliases (thing_id, norm, alias, confirmed, by, created) VALUES (?1, ?2, ?3, 0, ?4, ?5)", params![id, n, s, by, t])
                .map_err(ie)?;
        }
        if fresh > 0 {
            db.execute("UPDATE things SET updated=?1 WHERE id=?2", params![t, id]).map_err(ie)?;
            added += fresh;
        } else if hit.is_none() {
            // 新建的却一个写法都没留下（都被拆开过）：不留空事物
            db.execute("DELETE FROM things WHERE id=?1", [id]).map_err(ie)?;
        }
    }
    Ok(added)
}

/// 等你拍板的：等你确认的事物，和确认过的事物里新冒出来的别名（首页只拿条数和第一个，事物页签全拿）
pub fn pending(db: &Connection, limit: i64) -> Value {
    let rows: Vec<(i64, String, String)> = db
        .prepare("SELECT DISTINCT t.id, t.name, t.state FROM things t JOIN thing_aliases a ON a.thing_id = t.id WHERE t.state <> 'dismissed' AND a.confirmed = 0 ORDER BY t.updated DESC, t.id LIMIT ?1")
        .and_then(|mut s| s.query_map([limit], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    json!(rows
        .into_iter()
        .map(|(id, name, state)| {
            let a = aliases(db, id).unwrap_or_default();
            json!({ "id": id, "name": name, "new": state == "pending",
                    "aliases": a.iter().filter(|x| !x.2).map(|x| &x.1).collect::<Vec<_>>(),
                    "known": a.iter().filter(|x| x.2).map(|x| &x.1).collect::<Vec<_>>() })
        })
        .collect::<Vec<_>>())
}

/// 是同一个（same）：等你拍板的别名全确认、事物变确认过；拆开：等你拍板的别名删掉并记下拆开，没确认过的事物整个删掉（不再建议）
pub fn decide(db: &Connection, id: i64, same: bool) -> Result<(), String> {
    let state: String = db.query_row("SELECT state FROM things WHERE id=?1", [id], |r| r.get(0)).map_err(|_| "这个事物不在了".to_string())?;
    let tx = db.unchecked_transaction().map_err(ie)?;
    if same {
        tx.execute("UPDATE thing_aliases SET confirmed=1 WHERE thing_id=?1", [id]).map_err(ie)?;
        tx.execute("UPDATE things SET state='confirmed', updated=?1 WHERE id=?2", params![now(), id]).map_err(ie)?;
    } else {
        let all = aliases(&tx, id).map_err(ie)?;
        let (fresh, known): (Vec<_>, Vec<_>) = all.iter().partition(|a| !a.2);
        // 新写法和已确认的拆开；事物还没确认过时，等你拍板的几个写法两两拆开（以后不再把它们放一起）
        let base: Vec<&String> = if state == "pending" { fresh.iter().map(|a| &a.0).collect() } else { known.iter().map(|a| &a.0).collect() };
        for f in &fresh {
            for b in &base {
                add_split(&tx, &f.0, b).map_err(ie)?;
            }
        }
        if state == "pending" {
            // 整个不要：别名留着当「不再建议」的记号（建议时按别名找到它、是 dismissed 就跳过）
            tx.execute("UPDATE things SET state='dismissed', updated=?1 WHERE id=?2", params![now(), id]).map_err(ie)?;
        } else {
            tx.execute("DELETE FROM thing_aliases WHERE thing_id=?1 AND confirmed=0", [id]).map_err(ie)?;
        }
    }
    tx.commit().map_err(ie)
}

/// 自己加一个别名（直接确认）；去掉一个（记拆开：以后不再建议回来）
pub fn alias(db: &Connection, id: i64, add: Option<&str>, remove: Option<&str>) -> Result<(), String> {
    db.query_row("SELECT 1 FROM things WHERE id=?1 AND state <> 'dismissed'", [id], |_| Ok(())).map_err(|_| "这个事物不在了".to_string())?;
    if let Some(a) = add.map(str::trim).filter(|a| !a.is_empty()) {
        let n = norm(a);
        if !usable(&n) {
            return Err("别名太短（至少 2 个字，英文至少 2 个字母）".into());
        }
        if let Some(other) = db.query_row("SELECT t.name FROM thing_aliases a JOIN things t ON t.id = a.thing_id WHERE a.norm=?1 AND a.thing_id<>?2 AND t.state='confirmed'", params![n, id], |r| r.get::<_, String>(0)).optional().map_err(ie)? {
            return Err(format!("「{a}」已经是「{other}」的别名"));
        }
        db.execute("INSERT INTO thing_aliases (thing_id, norm, alias, confirmed, by, created) VALUES (?1, ?2, ?3, 1, 'human', ?4) ON CONFLICT (thing_id, norm) DO UPDATE SET confirmed=1",
                   params![id, n, a, now()]).map_err(ie)?;
    }
    if let Some(r) = remove {
        let n = norm(r);
        let rest: Vec<String> = aliases(db, id).map_err(ie)?.into_iter().map(|a| a.0).filter(|x| *x != n).collect();
        if rest.is_empty() {
            return Err("至少留一个写法；整个不要就删掉这个事物".into());
        }
        for x in &rest {
            add_split(db, &n, x).map_err(ie)?;
        }
        db.execute("DELETE FROM thing_aliases WHERE thing_id=?1 AND norm=?2", params![id, n]).map_err(ie)?;
        // 去掉的正好是显示名：换成剩下的第一个
        let name: String = db.query_row("SELECT name FROM things WHERE id=?1", [id], |r| r.get(0)).map_err(ie)?;
        if norm(&name) == n {
            let first: String = db.query_row("SELECT alias FROM thing_aliases WHERE thing_id=?1 ORDER BY confirmed DESC, created LIMIT 1", [id], |r| r.get(0)).map_err(ie)?;
            db.execute("UPDATE things SET name=?1 WHERE id=?2", params![first, id]).map_err(ie)?;
        }
    }
    db.execute("UPDATE things SET updated=?1 WHERE id=?2", params![now(), id]).map_err(ie)?;
    Ok(())
}

/// A manually named object can refer to an original that does not contain the
/// new name. Keep the reference, never a second copy of the message.
pub fn from_record(db: &Connection, b: &Value) -> Result<i64, String> {
    let name = b["name"].as_str().unwrap_or("").trim();
    let kind = b["kind"].as_str().unwrap_or("");
    let n = norm(name);
    if !usable(&n) || name.chars().count() > 40 || name.chars().any(char::is_control) || !KINDS.contains(&kind) {
        return Err("请核对事物类型与名称 / Check type and name".into());
    }
    let source = &b["source"];
    let field = |key:&str| source[key].as_str().filter(|v| !v.is_empty() && v.len() <= 1024).ok_or("请选择已有记录 / Select an existing record");
    let (p,k,i) = (field("platform")?,field("kind")?,field("id")?);
    let tx = db.unchecked_transaction().map_err(ie)?;
    let exists = tx.query_row("SELECT EXISTS(SELECT 1 FROM entities WHERE platform=?1 AND kind=?2 AND id=?3)",
        params![p,k,i], |r| r.get::<_,bool>(0)).map_err(ie)?;
    if !exists {
        return Err("原始记录已变化，请重新选择 / Original record unavailable".into());
    }
    let conflict = tx.query_row("SELECT EXISTS(SELECT 1 FROM thing_aliases a JOIN things t ON t.id=a.thing_id
        WHERE t.state<>'dismissed' AND a.norm=?1)", [&n], |r| r.get::<_,bool>(0)).map_err(ie)?;
    if conflict {
        return Err("已有同名条目，请先回列表核对 / Name already in use".into());
    }
    let at=now();
    tx.execute("INSERT INTO things (name,kind,state,created,updated) VALUES (?1,?2,'confirmed',?3,?3)",params![name,kind,at]).map_err(ie)?;
    let id=tx.last_insert_rowid();
    tx.execute("INSERT INTO thing_aliases (thing_id,norm,alias,confirmed,by,created) VALUES (?1,?2,?3,1,'human',?4)",params![id,n,name,at]).map_err(ie)?;
    tx.execute("INSERT INTO thing_sources (thing_id,platform,kind,id,created) VALUES (?1,?2,?3,?4,?5)",params![id,p,k,i,at]).map_err(ie)?;
    tx.commit().map_err(ie)?;
    Ok(id)
}

/// 并入：from 的写法全挪到 into 名下并确认，成熟度取强的（1 产品化最强、4 只调研过最弱、0 不是能力）；from 变 dismissed（写法已挪走，不会再按它建议）
pub fn merge(db: &Connection, from: i64, into: i64) -> Result<(), String> {
    merge_checked(db, from, into, None)
}

pub fn merge_checked(db: &Connection, from: i64, into: i64, revisions: Option<&Value>) -> Result<(), String> {
    if from == into {
        return Err("不能并入自己".into());
    }
    let tx = db.unchecked_transaction().map_err(ie)?;
    if let Some(revisions) = revisions {
        for (key,id) in [("from",from),("into",into)] {
            if one(&tx,id)?["revision"] != revisions[key] {
                return Err("引用或别名已变化，请重新预览 / References changed. Review again".into());
            }
        }
    }
    let st = |id: i64| db.query_row("SELECT state, maturity FROM things WHERE id=?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).ok();
    let (_, m_from) = st(from).filter(|s| s.0 != "dismissed").ok_or("这个事物不在了")?;
    let (_, m_into) = st(into).filter(|s| s.0 == "confirmed").ok_or("要并入的事物不在了")?;
    tx.execute("INSERT OR IGNORE INTO thing_sources (thing_id,platform,kind,id,created)
        SELECT ?2,platform,kind,id,created FROM thing_sources WHERE thing_id=?1",params![from,into]).map_err(ie)?;
    tx.execute("DELETE FROM thing_sources WHERE thing_id=?1",[from]).map_err(ie)?;
    tx.execute("INSERT INTO thing_aliases (thing_id, norm, alias, confirmed, by, created) SELECT ?2, norm, alias, 1, 'human', ?3 FROM thing_aliases WHERE thing_id=?1
                ON CONFLICT (thing_id, norm) DO UPDATE SET confirmed=1", params![from, into, now()]).map_err(ie)?;
    tx.execute("DELETE FROM thing_aliases WHERE thing_id=?1", [from]).map_err(ie)?;
    // 并到一起的写法之间原来记过「拆开」的，去掉
    tx.execute("DELETE FROM thing_splits WHERE a IN (SELECT norm FROM thing_aliases WHERE thing_id=?1) AND b IN (SELECT norm FROM thing_aliases WHERE thing_id=?1)", [into]).map_err(ie)?;
    tx.execute("UPDATE things SET maturity=?1, updated=?2 WHERE id=?3", params![[m_from, m_into].into_iter().filter(|m| *m > 0).min().unwrap_or(0), now(), into]).map_err(ie)?;
    tx.execute("UPDATE things SET state='dismissed', updated=?1 WHERE id=?2", params![now(), from]).map_err(ie)?;
    tx.commit().map_err(ie)
}

/// 删掉：变 dismissed，之后不再建议
pub fn delete(db: &Connection, id: i64) -> Result<(), String> {
    // 别名留着：之后的建议按别名找到它、是 dismissed 就跳过
    let tx = db.unchecked_transaction().map_err(ie)?;
    tx.execute("DELETE FROM thing_sources WHERE thing_id=?1",[id]).map_err(ie)?;
    tx.execute("UPDATE things SET state='dismissed', updated=?1 WHERE id=?2", params![now(), id]).map_err(ie)?;
    tx.commit().map_err(ie)
}

/// 统一检索用：词是某个确认过的事物的名字或别名时，返回它全部确认过的别名；否则就是这个词本身
pub fn expand(db: &Connection, kw: &str) -> Vec<String> {
    let n = norm(kw);
    let id: Option<i64> = db
        .query_row("SELECT a.thing_id FROM thing_aliases a JOIN things t ON t.id = a.thing_id WHERE a.norm=?1 AND a.confirmed=1 AND t.state='confirmed' LIMIT 1", [&n], |r| r.get(0))
        .optional()
        .ok()
        .flatten();
    match id {
        Some(id) => {
            let mut v: Vec<String> = aliases(db, id).unwrap_or_default().into_iter().filter(|a| a.2).map(|a| a.1).collect();
            if !v.iter().any(|a| norm(a) == n) {
                v.insert(0, kw.trim().to_string());
            }
            v
        }
        None => vec![kw.trim().to_string()],
    }
}

/// 英文数字的写法按词边界认（「DS」不命中「ads」），中文的照字面包含
pub fn mentions_in(text: &str, alias_norm: &str) -> bool {
    mentions_in_low(&text.to_lowercase(), alias_norm)
}

/// 同上，正文已经转过小写（一条内容对多个写法时只转一次）
fn mentions_in_low(low: &str, alias_norm: &str) -> bool {
    if !alias_norm.is_ascii() {
        return low.contains(alias_norm);
    }
    let w = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    let mut from = 0;
    while let Some(i) = low[from..].find(alias_norm) {
        let at = from + i;
        let end = at + alias_norm.len();
        if !w(low[..at].chars().next_back()) && !w(low[end..].chars().next()) {
            return true;
        }
        from = at + alias_norm.len().max(1);
        if from >= low.len() {
            break;
        }
    }
    false
}

const TEXT: &str = "(coalesce(json_extract(data,'$.title'),'') || char(10) || coalesce(json_extract(data,'$.content'),'') || char(10) || coalesce(json_extract(data,'$.desc'),'') || char(10) || coalesce(json_extract(data,'$.text'),''))";

/// 提到这些写法的内容（标题 / 正文 / 描述 / 文字），新的在前
fn matches(db: &Connection, forms: &[String]) -> Result<Vec<store::Obj>, String> {
    let ns: Vec<String> = forms.iter().map(|f| norm(f)).filter(|n| usable(n)).collect();
    if ns.is_empty() {
        return Ok(vec![]);
    }
    let ors = (1..=ns.len()).map(|i| format!("t LIKE ?{i} ESCAPE '\\'")).collect::<Vec<_>>().join(" OR ");
    let sql = format!("SELECT platform, kind, id, last_seen, t, data FROM (SELECT platform, kind, id, last_seen, data, {TEXT} AS t FROM entities) WHERE {ors} ORDER BY last_seen DESC, platform, kind, id LIMIT {SCAN}");
    let likes: Vec<String> = ns.iter().map(|n| format!("%{}%", n.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))).collect();
    let rows = store::rows(db, &sql, rusqlite::params_from_iter(likes.iter())).map_err(ie)?;
    Ok(rows.into_iter().filter(|r| r.get("t").and_then(Value::as_str).is_some_and(|t| ns.iter().any(|n| mentions_in(t, n)))).collect())
}


/// 全部确认过的事物一次扫完（关联表重算用）：[(事物, 平台, 类型, id, 最后看到)]。
/// 原来每个事物各扫一遍 entities（各带 LIKE），15 个事物约 2.5 秒，点一次「追踪」就要等这么久；
/// 只扫一遍、在这里比对：SQLite 的 LIKE 对中文很慢（真实库 3.2 万条、30 个写法：LIKE 2.6 秒，只取正文 0.5 秒）。每个事物仍只留最近 SCAN 条
pub fn mentions_all(db: &Connection) -> Result<Vec<(i64, String, String, String, i64)>, String> {
    let ids: Vec<i64> = db.prepare("SELECT id FROM things WHERE state='confirmed'").and_then(|mut s| s.query_map([], |r| r.get(0))?.collect()).map_err(ie)?;
    let forms: Vec<(i64, Vec<String>)> = ids.into_iter().map(|id| (id, confirmed_forms(db, id).iter().map(|f| norm(f)).filter(|n| usable(n)).collect::<Vec<_>>())).filter(|(_, f)| !f.is_empty()).collect();
    if forms.is_empty() {
        return Ok(vec![]);
    }
    let sql = format!("SELECT platform, kind, id, last_seen, {TEXT} FROM entities ORDER BY last_seen DESC");
    let mut st = db.prepare(&sql).map_err(ie)?;
    let mut rows = st.query([]).map_err(ie)?;
    let mut left: Vec<i64> = vec![SCAN; forms.len()];
    let mut out = vec![];
    while let Some(r) = rows.next().map_err(ie)? {
        let t = r.get::<_, String>(4).map_err(ie)?.to_lowercase();
        for (k, (id, ns)) in forms.iter().enumerate() {
            if left[k] > 0 && ns.iter().any(|n| mentions_in_low(&t, n)) {
                left[k] -= 1;
                out.push((*id, r.get(0).map_err(ie)?, r.get(1).map_err(ie)?, r.get(2).map_err(ie)?, r.get::<_, Option<i64>>(3).map_err(ie)?.unwrap_or(0)));
            }
        }
        if left.iter().all(|n| *n == 0) {
            break;
        }
    }
    Ok(out)
}

fn confirmed_forms(db: &Connection, id: i64) -> Vec<String> {
    aliases(db, id).unwrap_or_default().into_iter().filter(|a| a.2).map(|a| a.1).collect()
}

/// 知识页事物页签：确认过的事物，被提到几条、在哪几个平台
/// 能力：把事物标成「我们的能力」并给成熟度，0 = 取消
pub fn set_maturity(db: &Connection, id: i64, m: i64) -> Result<(), String> {
    if !(0..=4).contains(&m) {
        return Err("成熟度只能是 0～4".into());
    }
    let n = db.execute("UPDATE things SET maturity=?1, updated=?2 WHERE id=?3", params![m, now(), id]).map_err(ie)?;
    if n == 0 {
        return Err("这个事物不在了".into());
    }
    Ok(())
}

/// 案例（成品 kind = case）里提到这个事物任一确认过的写法的：[(编号, 标题)]
fn cases_of(db: &Connection, id: i64, cases: &[(i64, String, String)]) -> Vec<Value> {
    let forms: Vec<String> = aliases(db, id).unwrap_or_default().into_iter().filter(|a| a.2).map(|a| a.0).collect();
    cases
        .iter()
        .filter(|(_, t, b)| forms.iter().any(|f| mentions_in(t, f) || mentions_in(b, f)))
        .map(|(i, t, _)| json!({ "id": i, "title": t }))
        .collect()
}

fn all_cases(db: &Connection) -> Vec<(i64, String, String)> {
    db.prepare("SELECT id, title, body FROM pieces WHERE kind='case'")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default()
}

/// 案例交回的能力（write_piece 的 abilities）：照常进「等你拍板」；给了成熟度且这个事物还没标过的，记上
pub fn suggest_abilities(db: &Connection, items: &[Value], by: &str) -> Result<usize, String> {
    let n = suggest(db, items, by)?;
    for it in items {
        let m = it["maturity"].as_i64().unwrap_or(0);
        let name = norm(it["name"].as_str().unwrap_or(""));
        if (1..=4).contains(&m) && usable(&name) {
            db.execute("UPDATE things SET maturity=?1 WHERE maturity=0 AND id IN (SELECT thing_id FROM thing_aliases WHERE norm=?2)", params![m, name]).map_err(ie)?;
        }
    }
    Ok(n)
}

pub fn list(db: &Connection) -> Result<Value, String> {
    let ts: Vec<(i64, String, String, i64)> = db
        .prepare("SELECT id, name, kind, maturity FROM things WHERE state='confirmed' ORDER BY updated DESC")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect())
        .map_err(ie)?;
    let cases = all_cases(db);
    // 被提到几条读对象层的关联表（原来每个事物都按别名现扫一遍全表）。调用方先 objects::ensure
    let counts = crate::objects::thing_counts(db);
    let mut out = vec![];
    for (id, name, kind, maturity) in ts {
        let forms = confirmed_forms(db, id);
        let plats: BTreeMap<String, usize> = counts.get(&id).cloned().unwrap_or_default();
        let cs = cases_of(db, id, &cases).len();
        out.push(json!({ "id": id, "name": name, "kind": kind, "aliases": forms, "mentions": plats.values().sum::<usize>(), "platforms": plats, "maturity": maturity, "cases": cs }));
    }
    out.sort_by_key(|x| std::cmp::Reverse(x["mentions"].as_u64().unwrap_or(0)));
    Ok(json!(out))
}

/// 一个事物：别名（含等你拍板的）、按平台分组的内容
pub fn one(db: &Connection, id: i64) -> Result<Value, String> {
    let (name, kind, state, maturity): (String, String, String, i64) = db
        .query_row("SELECT name, kind, state, maturity FROM things WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|_| "这个事物不在了".to_string())?;
    let als = aliases(db, id).map_err(ie)?;
    let by: BTreeMap<String, String> = db
        .prepare("SELECT norm, by FROM thing_aliases WHERE thing_id=?1")
        .and_then(|mut s| s.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(ie)?;
    let mut ms = store::rows(db, "SELECT e.platform,e.kind,e.id,e.last_seen,e.data,1 AS pinned
          FROM thing_sources s JOIN entities e ON e.platform=s.platform AND e.kind=s.kind AND e.id=s.id
          WHERE s.thing_id=?1 ORDER BY s.created DESC,s.platform,s.kind,s.id", [id]).map_err(ie)?;
    let identity = |x: &store::Obj| ["platform","kind","id"].map(|k| x.get(k).and_then(Value::as_str).unwrap_or("").to_owned());
    let fixed: HashSet<_>=ms.iter().map(identity).collect();
    ms.extend(matches(db, &als.iter().filter(|a| a.2).map(|a| a.1.clone()).collect::<Vec<_>>())?
        .into_iter().filter(|x|!fixed.contains(&identity(x))));
    let cases=cases_of(db,id,&all_cases(db));
    // Include references beyond the per-platform display limit. Do not ignore
    // two changes in a single second or an edit that keeps the same row count.
    use sha2::{Digest,Sha256};
    let mut version=Sha256::new();
    version.update(serde_json::to_vec(&(id,&name,&kind,&state,maturity,&als,&cases)).map_err(ie)?);
    for row in &ms {
        for key in ["platform","kind","id","data","pinned"] {
            if let Some(s)=row.get(key) {
                version.update(serde_json::to_vec(s).map_err(ie)?);
            }
            version.update([0]);
        }
    }
    let revision=hex::encode(version.finalize());
    let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for r in &ms {
        let mut r = r.clone();
        if let Some(d) = r.remove("data").and_then(|d| d.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok())) {
            r.insert("fields".into(), d);
        }
        let mut it = crate::api::find_item(&Value::Object(r.clone()));
        if r.contains_key("pinned") {it["pinned"]=json!(true);}
        groups.entry(it["platform"].as_str().unwrap_or("").to_string()).or_default().push(it);
    }
    let mut gs: Vec<Value> = groups.into_iter().map(|(p, v)| json!({ "platform": p, "count": v.len(), "items": v.into_iter().take(PER_PLATFORM).collect::<Vec<_>>() })).collect();
    gs.sort_by_key(|g| std::cmp::Reverse(g["count"].as_u64().unwrap_or(0)));
    Ok(json!({ "id": id, "name": name, "kind": kind, "state": state, "mentions": ms.len(), "maturity": maturity, "cases": cases, "revision": revision,
               "aliases": als.iter().map(|a| json!({ "alias": a.1, "confirmed": a.2, "by": by.get(&a.0) })).collect::<Vec<_>>(), "groups": gs }))
}

/// MCP get_thing：名字或任一确认过的别名
pub fn find_by_name(db: &Connection, name: &str) -> Option<i64> {
    db.query_row("SELECT a.thing_id FROM thing_aliases a JOIN things t ON t.id = a.thing_id WHERE a.norm=?1 AND t.state='confirmed' AND a.confirmed=1 LIMIT 1", [norm(name)], |r| r.get(0))
        .optional()
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    // 只给本模块测试用的辅助（从正式代码挪进来）
    /// 统一对象层：这个事物被提到的内容（平台, 类型, id, 最后看到）
    pub fn mentions(db: &Connection, id: i64) -> Result<Vec<(String, String, String, i64)>, String> {
        let s = |r: &store::Obj, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Ok(matches(db, &confirmed_forms(db, id))?.iter().map(|r| (s(r, "platform"), s(r, "kind"), s(r, "id"), r.get("last_seen").and_then(Value::as_i64).unwrap_or(0))).collect())
    }

    #[test]
    fn anchors_survive_merge_and_preview_rejects_changed_references() {
        let db=db();
        let add=|name:&str,id:&str| from_record(&db,&json!({"name":name,"kind":"work",
            "source":{"platform":"x","kind":"post","id":id}}));
        assert!(add("第一份","missing").is_err());
        let a=add("第一份","1").unwrap();
        let b=add("第二份","5").unwrap();
        assert!(add("第一份","5").is_err());
        let before=one(&db,a).unwrap();
        assert_eq!(before["groups"][0]["items"][0]["pinned"],true);
        let revision=||json!({"from":one(&db,a).unwrap()["revision"],"into":one(&db,b).unwrap()["revision"]});
        let old=revision();
        db.execute("UPDATE entities SET data=?1 WHERE platform='x' AND id='1'",[json!({"content":"updated"}).to_string()]).unwrap();
        assert!(merge_checked(&db,a,b,Some(&old)).is_err());
        let next=revision();
        alias(&db,a,Some("别名甲"),None).unwrap();
        assert!(merge_checked(&db,a,b,Some(&next)).is_err());
        merge_checked(&db,a,b,Some(&revision())).unwrap();
        assert_eq!(one(&db,b).unwrap()["mentions"],2);
        assert_eq!(one(&db,a).unwrap()["mentions"],0);
        delete(&db,b).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM thing_sources",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    fn db() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        let put = |p: &str, k: &str, id: &str, d: Value, t: i64| {
            db.execute("INSERT INTO entities (platform, kind, id, source, data, first_seen, last_seen) VALUES (?1,?2,?3,'t',?4,?5,?5)", params![p, k, id, d.to_string(), t]).unwrap();
        };
        put("x", "post", "1", json!({ "content": "Claude Code 写代码真快" }), 5);
        put("wechat-local", "message", "2", json!({ "content": "你们 CC 用的哪个版本" }), 4);
        put("weixin-mp", "article", "3", json!({ "title": "claude code 上手", "content": "..." }), 3);
        put("xiaohongshu", "note", "4", json!({ "title": "买了 ads 投放课", "desc": "没提那个工具" }), 2);
        put("x", "post", "5", json!({ "content": "DeepSeek 和 Kimi 对比" }), 1);
        db
    }

    #[test]
    fn suggest_confirm_split_and_search_expansion() {
        let db = db();
        // AI 建议：Claude Code = CC = claude code；人不收；太短的别名不收
        let n = suggest(&db, &[
            json!({ "name": "Claude Code", "kind": "tool", "aliases": ["CC", "claude  code", "c"] }),
            json!({ "name": "张三", "kind": "person", "aliases": [] }),
        ], "ai").unwrap();
        assert_eq!(n, 2, "Claude Code、CC（claude  code 与名字同形、c 太短）");
        let p = pending(&db, 100);
        assert_eq!(p[0]["aliases"], json!(["Claude Code", "CC"]));
        let id = p[0]["id"].as_i64().unwrap();
        assert_eq!(expand(&db, "CC"), vec!["CC"], "没确认前不展开");
        decide(&db, id, true).unwrap();
        assert!(pending(&db, 100).as_array().unwrap().is_empty());
        let mut e = expand(&db, "cc");
        e.sort();
        assert_eq!(e, ["CC", "Claude Code"], "搜任一别名展开成全部");
        // 列表：三条提到（x、微信、公众号），ads 不算 CC 之类的误命中。列表读对象层关联表（应用里由 objects::ensure 填），这里照它的算法填
        // 一次扫完全部（关联表实际用的）与逐个扫结果一样
        let one_by_one: Vec<_> = mentions(&db, id).unwrap().into_iter().map(|(p, k, i, ts)| (id, p, k, i, ts)).collect();
        assert_eq!(mentions_all(&db).unwrap(), one_by_one);
        for (p, k, i, ts) in mentions(&db, id).unwrap() {
            db.execute("INSERT INTO obj_links (obj, platform, kind, id, by, ts) VALUES (?1,?2,?3,?4,'ai',?5)", params![format!("thing:{id}"), p, k, i, ts]).unwrap();
        }
        let l = list(&db).unwrap();
        assert_eq!((l[0]["mentions"].as_u64(), l[0]["platforms"].as_object().unwrap().len()), (Some(3), 3));
        // 又建议 CC = Claude = Claude Code：Claude 进等你拍板；拆开后不再合并
        suggest(&db, &[json!({ "name": "Claude", "kind": "model", "aliases": ["CC"] })], "ai").unwrap();
        assert_eq!(pending(&db, 100)[0]["aliases"], json!(["Claude"]));
        decide(&db, id, false).unwrap();
        assert!(pending(&db, 100).as_array().unwrap().is_empty());
        suggest(&db, &[json!({ "name": "Claude", "kind": "model", "aliases": ["CC"] })], "ai").unwrap();
        assert!(pending(&db, 100).as_array().unwrap().is_empty(), "拆开过的不再合并进来");
        // 自己加、去掉别名；去掉的记拆开
        alias(&db, id, Some("克劳德代码"), None).unwrap();
        alias(&db, id, None, Some("CC")).unwrap();
        assert!(!confirmed_forms(&db, id).contains(&"CC".to_string()));
        suggest(&db, &[json!({ "name": "Claude Code", "kind": "tool", "aliases": ["CC"] })], "ai").unwrap();
        assert!(pending(&db, 100).as_array().unwrap().is_empty(), "去掉的别名不再建议回来");
        assert!(alias(&db, id, None, Some("Claude Code")).is_ok() && alias(&db, id, None, Some("克劳德代码")).is_err(), "至少留一个写法");
        // 新事物拆开 = 删掉，不再建议
        suggest(&db, &[json!({ "name": "DeepSeek", "kind": "model", "aliases": ["深度求索"] })], "ai").unwrap();
        let ds = pending(&db, 100)[0]["id"].as_i64().unwrap();
        decide(&db, ds, false).unwrap();
        suggest(&db, &[json!({ "name": "DeepSeek", "kind": "model", "aliases": ["深度求索"] })], "ai").unwrap();
        assert!(pending(&db, 100).as_array().unwrap().is_empty());
    }

    #[test]
    fn merge_moves_spellings() {
        let db = db();
        suggest(&db, &[json!({ "name": "小红书图片采集（含实况图）", "kind": "tool", "aliases": [] })], "ai").unwrap();
        let into = pending(&db, 100)[0]["id"].as_i64().unwrap();
        decide(&db, into, true).unwrap();
        set_maturity(&db, into, 3).unwrap();
        suggest(&db, &[json!({ "name": "小红书图片采集", "kind": "tool", "aliases": [], "maturity": 2 })], "ai").unwrap();
        let from = pending(&db, 100)[0]["id"].as_i64().unwrap();
        db.execute("UPDATE things SET maturity=2 WHERE id=?1", [from]).unwrap();
        assert!(merge(&db, from, from).is_err());
        merge(&db, from, into).unwrap();
        assert_eq!(pending(&db, 100), json!([]), "并入的不再待拍板");
        let t = one(&db, into).unwrap();
        assert_eq!(t["aliases"].as_array().unwrap().iter().filter(|a| a["confirmed"] == true).count(), 2);
        assert_eq!(t["maturity"], 2, "成熟度取强的：2 有可复用代码 强于 3 做过一次");
        assert_eq!(expand(&db, "小红书图片采集").len(), 2, "搜任一写法都展开到两个");
    }

    #[test]
    fn latin_aliases_match_whole_words_only() {
        assert!(mentions_in("你们 CC 用的哪个", "cc"));
        assert!(mentions_in("用了DS写的", "ds"), "中文挨着英文也算词边界");
        assert!(!mentions_in("买了 ads 投放课", "ds"));
        assert!(!mentions_in("success", "cc"));
        assert!(mentions_in("深度求索发布", "深度求索"));
    }
}
