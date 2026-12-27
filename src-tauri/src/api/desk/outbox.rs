//! Confirmed, scoped work updates. The receipt retains a digest and outcomes only.
//! Content is re-derived at confirmation. Internal attachments never enter push.
use super::*;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

const KIND: &str = "report_delivery";
const ID: &str = "report-settings";
const HISTORY: usize = 16;

fn settings(db: &Connection, ns: &str) -> ResultOf<Value> {
    briefs::personal(db, ns)?;
    Ok(read(db, ns, KIND, ID)?.unwrap_or_else(|| {
        json!({
            "id":ID,"rev":0,"blocked":[],"plans":{},"history":[]
        })
    }))
}
fn available(db: &Connection) -> Vec<Value> {
    crate::push::targets(db, false)
        .into_iter()
        .filter(|t| t["format"] != "feishu_bitable")
        .collect()
}
fn route(t: &Value) -> String {
    fingerprint(&json!([t["id"], t["name"], t["format"], t["url"]]))
}
fn blocked(d: &Value, id: i64) -> bool {
    d["blocked"]
        .as_array()
        .is_some_and(|ids| ids.contains(&json!(id)))
}
fn open(db: &Connection, ns: &str, d: &Value) -> ResultOf<Value> {
    let targets: Vec<_> = available(db)
        .iter()
        .map(|t| {
            json!({
                "id":t["id"],"name":t["name"],"format":t["format"],"enabled":t["enabled"],
                "blocked":blocked(d,t["id"].as_i64().unwrap_or(0))
            })
        })
        .collect();
    let mut output = d.clone();
    output["targets"] = json!(targets);
    if let Some(plans) = output["plans"].as_object_mut() {
        for plan in plans.values_mut() {
            if let Some(fields) = plan.as_object_mut() {
                fields.remove("routes");
            }
        }
    }
    output["latest"] = briefs::load(db, ns)?["runs"][0]["id"].clone();
    Ok(output)
}
/// 简报的文字跟界面语言走
fn english(db: &Connection) -> bool {
    crate::store::setting(db, "ui_lang", "zh") == "en"
}
fn daily(db: &Connection, level: i64, at: i64) -> ResultOf<(String, String)> {
    let en = english(db);
    let mut q = db.prepare(
        &format!("SELECT kind,status,count(*) FROM work_items WHERE dismissed=0 AND {} GROUP BY kind,status", crate::work::UNFINISHED),
    )?;
    let mut counts = [0i64; 4];
    for row in q.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })? {
        let (k, s, n) = row?;
        counts[match (k.as_str(), s.as_str()) {
            ("block", _) => 3,
            (_, "delivered") => 0,
            (_, "doing") => 1,
            _ => 2,
        }] += n;
    }
    let [review, doing, raised, stuck] = counts;
    let open = doing + raised + stuck;
    let mut body = match (en, review) {
        (true, 0) => format!("{open} to follow up."),
        (true, _) => format!("{review} awaiting sign-off, {open} to follow up."),
        (false, 0) => format!("{open} 项待跟进。"),
        (false, _) => format!("{review} 项等客户验收，{open} 项待跟进。"),
    };
    if level > 0 {
        let day = chrono::DateTime::from_timestamp(at, 0)
            .ok_or_else(missing)?
            .with_timezone(&chrono::Local);
        let day = day.format("%Y-%m-%d");
        if en {
            write!(body, "\n{day} · {doing} in progress, {raised} not started, {stuck} blocked.").ok();
        } else {
            write!(body, "\n{day} · 在做 {doing} 项，要做 {raised} 项，受阻 {stuck} 项。").ok();
        }
    }
    if level == 2 {
        let mut items = db.prepare(
            &format!("SELECT title,owner,criteria FROM work_items WHERE dismissed=0 AND {} ORDER BY updated DESC,id DESC LIMIT 100", crate::work::UNFINISHED),
        )?;
        body.push_str(if en {
            "\n\nInternal attachment · recently updated items (up to 100)"
        } else {
            "\n\n内部附件 · 最近更新的事项（最多 100 项）"
        });
        for it in items.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })? {
            let (title, owner, criteria) = it?;
            write!(body, "\n· {title} {owner}").ok();
            if !criteria.is_empty() {
                write!(body, "\n  {criteria}").ok();
            }
        }
    }
    let title = if en { "Today's work brief" } else { "今日工作简报" };
    Ok((title.into(), body))
}
fn historical(db: &Connection, ns: &str, run: i64, level: i64) -> ResultOf<(String, String)> {
    let en = english(db);
    let d = briefs::load(db, ns)?;
    let brief = briefs::recall(db, &d, run)?;
    let rows = brief["items"].as_array().ok_or_else(missing)?;
    if brief["missing"] != 0 || rows.is_empty() {
        return Err(bad("无法读取完整简报，请回到简报选择有内容的运行记录。 / Select a complete, nonempty brief."));
    }
    let at = d["runs"]
        .as_array()
        .and_then(|x| x.iter().find(|r| r["id"] == run))
        .and_then(|r| r["at"].as_i64())
        .ok_or_else(missing)?;
    let local = chrono::DateTime::from_timestamp(at, 0)
        .ok_or_else(missing)?
        .with_timezone(&chrono::Local);
    let groups = rows
        .iter()
        .filter_map(|r| r["group"].as_i64())
        .collect::<BTreeSet<_>>();
    // Group names, authors, text and source ids have no public designation.
    let mut body = if en {
        format!("{} records from {} sources.", rows.len(), groups.len())
    } else {
        format!("涉及 {} 组来源，共整理 {} 条记录。", groups.len(), rows.len())
    };
    if level > 0 {
        for (i, g) in groups.iter().enumerate() {
            let count = rows.iter().filter(|r| r["group"] == *g).count();
            if en {
                write!(body, "\nSource {} · {count} new records", i + 1).ok();
            } else {
                write!(body, "\n来源 {} · {count} 条新增记录", i + 1).ok();
            }
        }
    }
    if level == 2 {
        body.push_str(if en {
            "\n\nInternal attachment · original messages (up to 600 characters each)"
        } else {
            "\n\n内部附件 · 成员原话（每条最多 600 字）"
        });
        for r in rows {
            let t = chrono::DateTime::from_timestamp(r["time"].as_i64().unwrap_or_default(), 0)
                .unwrap_or_default()
                .with_timezone(&chrono::Local);
            write!(
                body,
                "\n{} {} · {}",
                t.format("%m-%d %H:%M"),
                string(r, "author"),
                string(r, "text")
            )
            .ok();
        }
    }
    let title = if en { "Daily work brief" } else { "每日工作简报" };
    Ok((format!("{title} · {}", local.format("%Y-%m-%d %H:%M")), body))
}
fn source(b: &Value) -> ResultOf<&str> {
    match string(b, "source") {
        x @ ("daily" | "brief") => Ok(x),
        _ => Err(bad("请核对简报类型 / Check report type")),
    }
}
struct Preview {
    config: Value,
    targets: Vec<Value>,
    routes: Value,
    display: Value,
}
fn preview(db: &Connection, ns: &str, d: &Value, b: &Value, at: i64) -> ResultOf<Preview> {
    let source = source(b)?;
    let level = number(b, "scope", 0, 2)?;
    let when = number(b, "when", 0, 2)?;
    let ids = b["ids"]
        .as_array()
        .filter(|v| v.len() <= 32)
        .ok_or_else(|| bad("每次最多 32 个目标 / Up to 32 destinations"))?;
    let mut used = HashSet::new();
    let all = available(db);
    let mut targets = Vec::new();
    let mut routes = Vec::new();
    let mut issue = if ids.is_empty() {
        "请先选择目标 / Choose a destination"
    } else {
        ""
    };
    let local = ids.contains(&json!(0));
    let (format, path) = if local {
        let format = string(b, "format");
        if !matches!(format, "PDF" | "Markdown" | "TXT") {
            return Err(bad("请选择导出格式 / Choose an export format"));
        }
        (format, number(b, "path", 0, 1)?)
    } else {
        ("PDF", 0)
    };
    for item in ids {
        let id = item
            .as_i64()
            .filter(|i| *i >= 0 && used.insert(*i))
            .ok_or_else(|| bad("请核对所选目标 / Check the destinations"))?;
        if id == 0 {
            targets.push(json!({"id":0,"name":"导出到本机"}));
            continue;
        }
        if level == 2 {
            issue="内部附件仅限本机，请更改范围或移除外部目标。 / Internal attachments are local only."
        }
        let Some(t) = all.iter().find(|t| t["id"] == id) else {
            issue = "目标已删除，请移除后重新选择。 / Remove the missing destination.";
            continue;
        };
        if blocked(d, id) || t["enabled"] != true {
            issue = "目标授权已取消或渠道已停用。 / Destination revoked or disabled.";
        }
        routes.push(route(t));
        targets.push(t.clone());
    }
    let run = if source == "brief" {
        number(b, "run", 1, i64::MAX)?
    } else {
        0
    };
    let (title, body) = if run == 0 {
        daily(db, level, at)?
    } else {
        historical(db, ns, run, level)?
    };
    let config = json!({"ids":ids,"source":source,"run":run,"scope":level,"when":when,"format":format,"path":path});
    let key = fingerprint(&json!([ns, &config, &routes, &title, &body]));
    Ok(Preview {
        config,
        targets,
        routes: json!(routes),
        display: json!({
            "key":key,"title":title,"body":body,"issue":issue
        }),
    })
}
fn next_morning(at: i64) -> i64 {
    // 09:00 Asia/Shanghai is 01:00 UTC.
    (at - 3600).div_euclid(86400) * 86400 + 86400 + 3600
}
fn verify(p: &Preview, b: &Value) -> ResultOf<()> {
    if b["approved"] != true {
        return Err(denied());
    }
    if p.display["key"] != b["key"] {
        return Err(conflict("内容或目标有变化，请重新预览 / Preview changed"));
    }
    if !string(&p.display, "issue").is_empty() {
        return Err(bad(string(&p.display, "issue")));
    }
    Ok(())
}

// Text-only PDF. A predefined CJK CID font and an explicit Unicode map let
// readers select the original Chinese text. Use fixed-size lines and A4 pages.
fn pdf(s: &str) -> Vec<u8> {
    let mut lines = vec![];
    for line in s.lines() {
        let mut row = String::new();
        for ch in line.chars() {
            let n = if ch == '\t' {
                0x20
            } else if ch as u32 > 0xffff || ch.is_control() {
                0x25a1
            } else {
                ch as u32
            };
            write!(row, "{n:04X}").unwrap();
            if row.len() >= 4 * 40 {
                lines.push(std::mem::take(&mut row))
            }
        }
        if !row.is_empty() || line.is_empty() {
            lines.push(row)
        }
    }
    let pages = lines.chunks(41);
    let kids = (0..pages.len())
        .map(|i| format!("{} 0 R", 7 + i * 2))
        .collect::<Vec<_>>()
        .join(" ");
    fn stream(data: &str) -> String {
        format!("<< /Length {} >>\nstream\n{}\nendstream", data.len(), data)
    }
    let mut objects=vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!("<< /Type /Pages /Count {} /Kids [{kids}] >>",pages.len()),
        "<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UCS2-H /DescendantFonts [4 0 R] /ToUnicode 6 0 R >>".into(),
        "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light /CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 4 >> /FontDescriptor 5 0 R /DW 1000 >>".into(),
        "<< /Type /FontDescriptor /FontName /STSong-Light /Flags 6 /FontBBox [-25 -254 1000 880] /ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 700 /StemV 80 >>".into(),
        stream("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /NuttleText def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n1 beginbfrange\n<0000> <FFFF> <0000>\nendbfrange\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend")
    ];
    for page in pages {
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /C 3 0 R >> >> /Contents {} 0 R >>",objects.len()+2));
        let mut text = "BT /C 12 Tf 54 780 Td 18 TL\n".to_owned();
        for row in page {
            writeln!(text, "<{row}> Tj T*").unwrap();
        }
        text.push_str("ET");
        objects.push(stream(&text));
    }
    let mut output = "%PDF-1.4\n".to_owned();
    let mut entries = "0000000000 65535 f \n".to_owned();
    for (i, obj) in objects.iter().enumerate() {
        writeln!(entries, "{:010} 00000 n ", output.len()).unwrap();
        writeln!(output, "{} 0 obj\n{obj}\nendobj", i + 1).unwrap();
    }
    let offset = output.len();
    let total = objects.len() + 1;
    writeln!(output,"xref\n0 {total}\n{entries}trailer\n<< /Size {total} /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF").unwrap();
    output.into_bytes()
}

fn folder(path: &Path) -> std::io::Result<PathBuf> {
    use std::fs;
    if !path.try_exists()? {
        fs::create_dir(path)?;
    }
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
    }
    if meta.is_symlink() || !meta.is_dir() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    path.canonicalize()
}
fn export(base: &Path, p: &Preview) -> std::io::Result<PathBuf> {
    let root = folder(base)?;
    let dir = if p.config["path"] == 1 {
        folder(&root.join("Archive"))?
    } else {
        root.clone()
    };
    if !dir.starts_with(&root) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let title = string(&p.display, "title");
    let body = string(&p.display, "body");
    let plain = format!("{title}\n\n{body}\n");
    let (ext, data) = match string(&p.config, "format") {
        "PDF" => ("pdf", pdf(&plain)),
        "Markdown" => {
            // Indent private literal text to keep arbitrary messages inert in Markdown readers.
            let content = if p.config["scope"] == 2 {
                body.lines()
                    .map(|s| format!("    {s}\n"))
                    .collect::<String>()
            } else {
                body.to_owned()
            };
            ("md", format!("# {title}\n\n{content}\n").into_bytes())
        }
        _ => ("txt", plain.into_bytes()),
    };
    let path = dir.join(format!(
        "Nuttle-{}-{}.{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        hex::encode(crate::carry::random::<6>()),
        ext
    ));
    let mut f = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    f.write_all(&data)?;
    f.sync_all()?;
    Ok(path)
}

fn changed() -> Failure {
    conflict("设置或回执已变化，请重新核对 / Settings or receipt changed")
}
fn plan(db: &Connection, ns: &str, d: &mut Value, p: Preview, at: i64) -> ResultOf<()> {
    let src = source(&p.config)?.to_owned();
    let briefs = briefs::load(db, ns)?;
    let stamp = briefs["runs"][0]["id"].as_i64().unwrap_or(0);
    let next = if p.config["when"] == 2 {
        next_morning(at)
    } else {
        0
    };
    d["plans"][&src] =
        json!({"spec":p.config,"routes":p.routes,"next":next,"last":stamp,"enabled":true});
    Ok(())
}
fn permit(db: &Connection, d: &mut Value, b: &Value) -> ResultOf<()> {
    let id = number(b, "id", 1, i64::MAX)?;
    if b["approved"] != true || !b["allow"].is_boolean() {
        return Err(denied());
    }
    if !available(db).iter().any(|t| t["id"] == id) {
        return Err(missing());
    }
    let list = d["blocked"].as_array_mut().ok_or_else(missing)?;
    list.retain(|v| *v != id);
    if b["allow"] == false {
        list.push(json!(id));
        for key in ["daily", "brief"] {
            if d["plans"][key]["spec"]["ids"]
                .as_array()
                .is_some_and(|ids| ids.contains(&json!(id)))
            {
                d["plans"][key]["enabled"] = json!(false);
                d["plans"][key]["issue"] = json!("目标授权已取消 / Authorization revoked");
            }
        }
    }
    Ok(())
}
struct Batch {
    ns: String,
    batch: String,
    packet: Preview,
    pending: Vec<i64>,
}
fn claim(
    db: &Connection,
    ns: &str,
    mut d: Value,
    p: Preview,
    retry: Option<&Value>,
    automatic: bool,
    at: i64,
) -> ResultOf<Batch> {
    if !string(&p.display, "issue").is_empty() {
        return Err(denied());
    }
    let history = d["history"].as_array_mut().ok_or_else(missing)?;
    let mut lines = Vec::new();
    let mut pending = Vec::new();
    if let Some(b) = retry {
        let prev = history
            .iter()
            .find(|r| r["key"] == p.display["key"])
            .filter(|r| r["batch"] == b["batch"])
            .ok_or_else(changed)?;
        lines = prev["lines"].as_array().ok_or_else(changed)?.clone();
        for line in &mut lines {
            if line["status"] == "failed" {
                pending.push(line["id"].as_i64().ok_or_else(missing)?);
                line["status"] = json!("pending");
                line["reason"] = Value::Null;
                line["tries"] = json!(line["tries"].as_i64().unwrap_or(1) + 1);
            }
        }
    } else {
        for t in &p.targets {
            pending.push(t["id"].as_i64().ok_or_else(missing)?);
            lines.push(json!({"id":t["id"],"name":t["name"],"status":"pending","tries":1}));
        }
    }
    if pending.is_empty() {
        return Err(changed());
    }
    let batch = hex::encode(crate::carry::random::<16>());
    history.insert(
        0,
        json!({"batch":batch,"key":p.display["key"],"at":at,
        "automatic":automatic,"title":p.display["title"],"spec":p.config,"lines":lines}),
    );
    history.truncate(HISTORY);
    save(db, ns, KIND, d)?;
    Ok(Batch {
        ns: ns.to_owned(),
        batch,
        packet: p,
        pending,
    })
}
fn settle(
    db: &Connection,
    ns: &str,
    batch: &str,
    id: i64,
    result: Result<Option<PathBuf>, &str>,
) -> ResultOf<()> {
    let mut d = settings(db, ns)?;
    let line = d["history"]
        .as_array_mut()
        .and_then(|h| h.iter_mut().find(|r| r["batch"] == batch))
        .and_then(|r| r["lines"].as_array_mut())
        .and_then(|rows| {
            rows.iter_mut()
                .find(|r| r["id"] == id && r["status"] == "pending")
        })
        .ok_or_else(changed)?;
    match result {
        Ok(path) => {
            line["status"] = json!("ok");
            // Display the normal drive path, while keeping the canonical name for I/O.
            let label = path.as_ref().map(|file| {
                let s = file.to_string_lossy();
                match s.strip_prefix(r"\\?\") {
                    Some(drive) if drive.as_bytes().get(1) == Some(&b':') => drive.to_string(),
                    _ => s.into_owned(),
                }
            });
            line["path"] = json!(label);
        }
        Err(reason) => {
            line["status"] = json!("failed");
            line["reason"] = json!(reason);
        }
    }
    save(db, ns, KIND, d)?;
    Ok(())
}
fn allowed(db: &Connection, ns: &str, packet: &Preview, id: i64) -> ResultOf<Value> {
    let d = settings(db, ns)?;
    if id == 0 {
        return Ok(Value::Null);
    }
    if packet.config["scope"] == 2 || blocked(&d, id) {
        return Err(denied());
    }
    let original = packet
        .targets
        .iter()
        .find(|t| t["id"] == id)
        .ok_or_else(missing)?;
    available(db)
        .into_iter()
        .find(|t| t["id"] == id && t["enabled"] == true && route(t) == route(original))
        .ok_or_else(changed)
}
async fn execute(app: &Shared, job: Batch) -> ResultOf<Value> {
    let Batch {
        ns,
        batch,
        packet,
        pending,
    } = job;
    let en = english(&app.db());
    for id in pending {
        let recipient = allowed(&app.db(), &ns, &packet, id);
        let result = match recipient {
            Err(_) => Err("目标授权或地址已变化 / Destination changed"),
            Ok(_) if id == 0 => export(&app.exports, &packet)
                .map(Some)
                .map_err(|_| "无法写入导出目录 / Cannot write to folder"),
            Ok(t) => crate::push::send_report(
                &t,
                string(&packet.display, "title"),
                string(&packet.display, "body"),
                en,
            )
            .await
            .map(|_| None)
            .map_err(|_| "发送未成功，请核对接收端 / Check the receiver"),
        };
        settle(&app.db(), &ns, &batch, id, result)?;
    }
    let db = app.db();
    open(&db, &ns, &settings(&db, &ns)?)
}
enum Action {
    Done(Value),
    Run(Batch),
}
const LIVE_TITLE: [&str; 2] = ["直播复盘", "Livestream review"];
// Only measured numbers cross the report boundary. Never copy chat, account
// labels, AI summaries, room IDs or source URLs into the file or project draft.
fn live_report(db: &Connection, base: &Path, ns: &str, b: &Value) -> ResultOf<Value> {
    let id = text(b, "live_id", 256)?;
    let platform = text(b, "platform", 64)?;
    if platform != crate::live::platform(&id) {
        return Err(denied());
    }
    let row = db.query_row(
        "SELECT data FROM entities WHERE platform=? AND kind='live' AND id=?",
        params![platform, id],
        |r| r.get::<_, String>(0),
    ).optional()?.ok_or_else(missing)?;
    let item: Value = serde_json::from_str(&row).map_err(store_error)?;
    let stats = crate::live::moments(db, &id);
    let max = stats["online"].as_array().into_iter().flatten()
        .filter_map(|p| p["viewers"].as_i64())
        .chain(item["online_max"].as_i64().filter(|v| *v > 0))
        .max();
    let en = english(db);
    let mut body = match (max, en) {
        (Some(n), false) => format!("在线峰值 {n} 人。"),
        (Some(n), true) => format!("Peak viewers: {n}."),
        (None, false) => "未提供在线峰值。".into(),
        (None, true) => "Peak viewers not provided.".into(),
    };
    if let Some(n) = crate::live::secs(&item) {
        let (m, s) = (n / 60, n % 60);
        if en { write!(body, "\nRecorded: {m} min {s} s.") } else { write!(body, "\n记录时长 {m} 分 {s} 秒。") }.ok();
    }
    if let Some(n) = item["orders"].as_i64().filter(|n| *n >= 0) {
        if en { write!(body, "\nOrders: {n}.") } else { write!(body, "\n成交订单 {n} 单。") }.ok();
    } else {
        let increments = stats["minutes"].as_array().into_iter().flatten()
            .flat_map(|m| m["sold"].as_array().into_iter().flatten())
            .filter_map(|s| s[1].as_i64().filter(|n| *n > 0))
            .fold(0_i64, i64::saturating_add);
        if increments > 0 {
            if en { write!(body, "\nProduct sales recorded: +{increments}.") } else { write!(body, "\n已记录的商品销量增量 {increments} 件。") }.ok();
        }
    }
    let format = string(b, "format");
    if !matches!(format, "PDF" | "Markdown" | "TXT") {
        return Err(bad("请选择导出格式 / Choose an export format"));
    }
    let title = item["start"].as_i64()
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|t| format!("{} · {}", LIVE_TITLE[en as usize], t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")))
        .unwrap_or_else(|| LIVE_TITLE[en as usize].to_owned());
    let key = fingerprint(&json!([ns,platform,id,title,body,format]));
    let mut result = json!({"title":title,"body":body,"key":key});
    if b["confirmed"] == true {
        if b["key"] != key {
            return Err(conflict("数据已变化，请重新预览 / Report changed"));
        }
        let p = Preview {
            config: json!({"format":format,"path":0,"scope":0}),
            display: result.clone(), targets: vec![], routes: json!([]),
        };
        let file = export(base, &p).map_err(store_error)?;
        result["path"] = json!(base.join(file.file_name().ok_or_else(missing)?));
    }
    Ok(result)
}

fn prepare(app: &Shared, b: &Value) -> ResultOf<Action> {
    let s = stamp(app, b)?;
    let ns = &s.namespace;
    let db = app.db();
    let mut d = settings(&db, ns)?;
    let act = string(b, "action");
    if act == "outbox.live" {
        return live_report(&db, &app.exports, ns, b).map(Action::Done);
    }
    let at = now();
    if act == "outbox.open" {
        return open(&db, ns, &d).map(Action::Done);
    }
    if b["revision"] != d["rev"] {
        return Err(changed());
    }
    match act {
        "outbox.permit" => permit(&db, &mut d, b)?,
        "outbox.pause" => {
            let src = source(b)?;
            if !d["plans"][src].is_object() {
                return Err(missing());
            }
            d["plans"][src]["enabled"] = json!(false);
        }
        "outbox.preview" | "outbox.save" | "outbox.test" | "outbox.retry" => {
            let p = preview(&db, ns, &d, b, at)?;
            if act == "outbox.preview" {
                return Ok(Action::Done(p.display));
            }
            verify(&p, b)?;
            if act == "outbox.save" {
                plan(&db, ns, &mut d, p, at)?
            } else {
                return claim(
                    &db,
                    ns,
                    d,
                    p,
                    (act == "outbox.retry").then_some(b),
                    false,
                    at,
                )
                .map(Action::Run);
            }
        }
        _ => return Err(missing()),
    }
    let saved = save(&db, ns, KIND, d)?;
    open(&db, ns, &saved).map(Action::Done)
}
pub(super) async fn handle(app: Shared, b: Value) -> R {
    // An HTTP disconnect must not lose the outcome of an already approved send.
    let result = tokio::spawn(async move {
        let lease = namespace::shared_read_lease().await;
        match lease.blocking(&app, move |a| prepare(a, &b)).await? {
            Action::Done(v) => Ok(v),
            Action::Run(job) => execute(&app, job).await,
        }
    })
    .await
    .unwrap_or_else(|_| Err(store_error("worker")));
    result.map(j).map_err(|Failure(code, msg)| err(code, msg))
}

// Only the most recent unprocessed, nonempty brief is eligible. Never replay a
// backlog after a pause or a library switch. Reserve each occurrence before I/O.
fn due(db: &Connection, src: &str, at: i64) -> ResultOf<Option<Batch>> {
    let (ns, _) = namespace::active(db).map_err(store_error)?;
    let Some(mut d) = read(db, &ns, KIND, ID)? else {
        return Ok(None);
    };
    let plan = &d["plans"][src];
    if plan["enabled"] != true {
        return Ok(None);
    }
    let mut cfg = plan["spec"].clone();
    let when = cfg["when"].as_i64().unwrap_or(0);
    if when == 0 || when == 2 && plan["next"].as_i64().is_none_or(|n| at < n) {
        return Ok(None);
    }
    let latest = briefs::load(db, &ns)?;
    let last = plan["last"].as_i64().unwrap_or(0);
    if when == 1 || src == "brief" {
        let run = latest["runs"].as_array().and_then(|rows| {
            rows.iter().find(|r| {
                r["refs"].as_array().is_some_and(|v| !v.is_empty())
                    && r["id"].as_i64().is_some_and(|x| x > last)
            })
        });
        if let Some(r) = run {
            d["plans"][src]["last"] = r["id"].clone();
            if src == "brief" {
                cfg["run"] = r["id"].clone();
            }
        } else {
            if when == 2 {
                d["plans"][src]["next"] = json!(next_morning(at));
                save(db, &ns, KIND, d)?;
            }
            return Ok(None);
        }
    }
    if when == 2 {
        d["plans"][src]["next"] = json!(next_morning(at));
    }
    let p = match preview(db, &ns, &d, &cfg, at) {
        Ok(p)
            if p.routes == d["plans"][src]["routes"] && string(&p.display, "issue").is_empty() =>
        {
            p
        }
        _ => {
            d["plans"][src]["enabled"] = json!(false);
            d["plans"][src]["issue"] =
                json!("来源或目标已变化，请重新核对 / Review source and destination changes");
            save(db, &ns, KIND, d)?;
            return Ok(None);
        }
    };
    claim(db, &ns, d, p, None, true, at).map(Some)
}
pub(super) async fn run_due(app: &Shared) {
    for src in ["daily", "brief"] {
        let lease = namespace::shared_read_lease().await;
        let next = lease.blocking(app, move |a| due(&a.db(), src, now())).await;
        let result = match next {
            Ok(Some(job)) => execute(app, job).await.map(|_| ()),
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        };
        if let Err(Failure(code, _)) = result {
            crate::elog!("[nuttle] scheduled report skipped ({code})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (store::TempDir, Shared, String, Value) {
        let path = std::env::temp_dir().join(format!(
            "nuttle-outbox-{}",
            hex::encode(crate::carry::random::<8>())
        ));
        let guard = store::TempDir(path.clone());
        let app = std::sync::Arc::new(store::open(path).unwrap());
        let (ns, _) = namespace::active(&app.db()).unwrap();
        app.db()
            .execute(
                "INSERT INTO push_targets(id,name,url,format,insights,contents,since,created)
            VALUES(5,'Testing','http://127.0.0.1:1/not-sent','json',0,0,0,0)",
                [],
            )
            .unwrap();
        (
            guard,
            app,
            ns,
            json!({"ids":[0,5],"source":"daily","scope":1,"when":2,"path":0,"format":"Markdown"}),
        )
    }
    #[test]
    fn private_attachment_and_changed_targets_cannot_leave() {
        let (_g, app, ns, mut cfg) = fixture();
        let db = app.db();
        let mut d = settings(&db, &ns).unwrap();
        let meta = open(&db, &ns, &d).unwrap().to_string();
        assert!(!meta.contains("http://") && !meta.contains("not-sent"));
        cfg["scope"] = json!(2);
        let p = preview(&db, &ns, &d, &cfg, 1000).unwrap();
        assert!(verify(&p, &json!({"approved":true,"key":p.display["key"]})).is_err());
        assert!(allowed(&db, &ns, &p, 5).is_err());
        assert!(claim(&db, &ns, d.clone(), p, None, false, 1000).is_err());
        cfg["scope"] = json!(0);
        let p = preview(&db, &ns, &d, &cfg, 1000).unwrap();
        assert!(verify(&p, &cfg).is_err());
        let approval = json!({"approved":true,"key":p.display["key"]});
        verify(&p, &approval).unwrap();
        plan(&db, &ns, &mut d, p, 1000).unwrap();
        save(&db, &ns, KIND, d).unwrap();
        assert!(due(&db, "daily", 1000).unwrap().is_none());
        db.execute(
            "UPDATE push_targets SET url='http://127.0.0.1:1/changed'",
            [],
        )
        .unwrap();
        let mut d = settings(&db, &ns).unwrap();
        assert!(verify(&preview(&db, &ns, &d, &cfg, 1000).unwrap(), &approval).is_err());
        assert!(due(&db, "daily", 3600).unwrap().is_none());
        d = settings(&db, &ns).unwrap();
        assert_eq!(d["plans"]["daily"]["enabled"], false);
        permit(&db, &mut d, &json!({"approved":true,"id":5,"allow":false})).unwrap();
        let p = preview(&db, &ns, &d, &cfg, 4000).unwrap();
        assert!(!string(&p.display, "issue").is_empty());
    }
    #[test]
    fn scheduled_claim_is_unique_and_retry_preserves_success() {
        let (_g, app, ns, cfg) = fixture();
        let db = app.db();
        let mut d = settings(&db, &ns).unwrap();
        let p = preview(&db, &ns, &d, &cfg, 3599).unwrap();
        plan(&db, &ns, &mut d, p, 3599).unwrap();
        save(&db, &ns, KIND, d).unwrap();
        assert!(due(&db, "daily", 3599).unwrap().is_none());
        let job = due(&db, "daily", 3600).unwrap().unwrap();
        assert_eq!(job.pending, vec![0, 5]);
        assert!(due(&db, "daily", 3601).unwrap().is_none());
        settle(&db, &ns, &job.batch, 0, Ok(None)).unwrap();
        settle(&db, &ns, &job.batch, 5, Err("receiver")).unwrap();
        let d = settings(&db, &ns).unwrap();
        let retry = claim(
            &db,
            &ns,
            d,
            job.packet,
            Some(&json!({"batch":job.batch})),
            false,
            3601,
        )
        .unwrap();
        assert_eq!(retry.pending, vec![5]);
        let state = settings(&db, &ns).unwrap();
        assert_eq!(state["history"][0]["lines"][0]["tries"], 1);
        assert_eq!(state["history"][0]["lines"][1]["tries"], 2);
        assert!(claim(
            &db,
            &ns,
            state,
            retry.packet,
            Some(&json!({"batch":job.batch})),
            false,
            3602
        )
        .is_err());
    }
    /// 英文界面的外发简报从核对到送达走一遍：本机起一个收件地址，看收到的那一份
    #[tokio::test(flavor = "multi_thread")]
    async fn english_brief_reaches_the_receiver() {
        use axum::{routing::post, Router};
        let got: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let g = got.clone();
        let stub = Router::new().route("/brief", post(move |body: String| {
            let g = g.clone();
            async move { g.lock().unwrap().push(body) }
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, stub).await.unwrap() });
        let (_g, app, ns, mut b) = fixture();
        b["ids"] = json!([5]);
        let job = {
            let db = app.db();
            db.execute("UPDATE push_targets SET url = ?1", [format!("http://localhost:{port}/brief")]).unwrap();
            crate::store::set_setting(&db, "ui_lang", "en").unwrap();
            let mut d = settings(&db, &ns).unwrap();
            permit(&db, &mut d, &json!({"approved":true,"id":5,"allow":true})).unwrap();
            let p = preview(&db, &ns, &d, &b, now()).unwrap();
            assert_eq!(string(&p.display, "issue"), "");
            verify(&p, &json!({"approved":true,"key":p.display["key"]})).unwrap();
            claim(&db, &ns, d, p, None, false, now()).unwrap()
        };
        execute(&app, job).await.unwrap();
        let got = got.lock().unwrap();
        assert_eq!(got.len(), 1);
        assert!(got[0].contains("Today's work brief") && got[0].contains("to follow up"), "{}", got[0]);
        assert!(!got[0].chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "{}", got[0]);
    }
    #[test]
    fn historical_message_is_local_only_and_never_copied_to_settings() {
        let (_g, app, ns, mut b) = fixture();
        let now = now();
        let spec =
            json!({"sources":[["wechat-local","a"]],"period":"recent","time":"08:30","zone":"cn"});
        let data = json!({"content":"PRIVATE text","chat_id":"a","chat_name":"PRIVATE chat","create_time":now,"nickname":"PRIVATE name"});
        app.db()
            .execute(
                "INSERT INTO entities(platform,kind,id,source,data,first_seen,last_seen)
            VALUES('wechat-local','message','a1','test',?1,?2,?2)",
                params![data.to_string(), now],
            )
            .unwrap();
        briefs::dispatch(&app, &ns, "brief.run", &json!({"revision":0,"spec":spec})).unwrap();
        b["source"] = json!("brief");
        b["run"] = json!(1);
        b["when"] = json!(1);
        b["ids"] = json!([0]);
        let mut d = settings(&app.db(), &ns).unwrap();
        let public = preview(&app.db(), &ns, &d, &b, now).unwrap();
        assert!(!public.display.to_string().contains("PRIVATE"));
        // 英文界面出英文简报
        crate::store::set_setting(&app.db(), "ui_lang", "en").unwrap();
        let english = preview(&app.db(), &ns, &d, &b, now).unwrap();
        crate::store::set_setting(&app.db(), "ui_lang", "zh").unwrap();
        assert!(string(&english.display, "title").starts_with("Daily work brief"));
        assert!(string(&english.display, "body").contains("records from"));
        b["scope"] = json!(2);
        let private = preview(&app.db(), &ns, &d, &b, now).unwrap();
        assert!(private.display.to_string().contains("PRIVATE text"));
        plan(&app.db(), &ns, &mut d, private, now).unwrap();
        save(&app.db(), &ns, KIND, d).unwrap();
        assert!(due(&app.db(), "brief", now).unwrap().is_none());
        briefs::dispatch(&app, &ns, "brief.run", &json!({"revision":1,"spec":spec})).unwrap();
        let batch = due(&app.db(), "brief", now).unwrap().unwrap();
        assert_eq!(batch.packet.config["run"], 2);
        assert!(due(&app.db(), "brief", now).unwrap().is_none());
        assert!(!settings(&app.db(), &ns)
            .unwrap()
            .to_string()
            .contains("PRIVATE"));
        app.db()
            .execute("DELETE FROM entities WHERE id='a1'", [])
            .unwrap();
        assert!(preview(&app.db(), &ns, &Value::Null, &b, now).is_err());
    }
    #[test]
    fn live_report_uses_only_verified_totals_and_requires_current_preview() {
        let (_g, app, ns, _) = fixture();
        let db = app.db();
        db.execute("INSERT INTO entities(platform,id,kind,source,data) VALUES('weixin','10086','live','fixture',?1)",
            [json!({"title":"PRIVATE room","author":"PRIVATE account","summary":"PRIVATE transcript",
                "online_max":350,"audio_secs":180,"start":1700000000}).to_string()]).unwrap();
        let mut b = json!({"platform":"weixin","live_id":"10086","format":"TXT"});
        let report = live_report(&db,&app.exports,&ns,&b).unwrap();
        assert!(!report.to_string().contains("PRIVATE"));
        assert!(string(&report,"body").contains("350"));
        assert!(report["path"].is_null());
        crate::store::set_setting(&db, "ui_lang", "en").unwrap();
        let en = live_report(&db,&app.exports,&ns,&b).unwrap().to_string();
        assert!(en.contains("Peak viewers: 350.") && en.contains("Recorded: 3 min 0 s.") && !en.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)), "{en}");
        crate::store::set_setting(&db, "ui_lang", "zh").unwrap();
        b["confirmed"]=json!(true);
        assert!(live_report(&db,&app.exports,&ns,&b).is_err());
        b["key"]=report["key"].clone();
        let saved=live_report(&db,&app.exports,&ns,&b).unwrap();
        let exported=std::fs::read_to_string(string(&saved,"path")).unwrap();
        assert!(exported.contains("350")&&!exported.contains("PRIVATE"));
        db.execute("UPDATE entities SET data=json_set(data,'$.online_max',800) WHERE id='10086'",[]).unwrap();
        assert!(live_report(&db,&app.exports,&ns,&b).is_err());
    }

    #[test]
    fn local_exports_are_new_files_and_never_use_arbitrary_paths() {
        let (_g, app, ns, mut b) = fixture();
        b["ids"] = json!([0]);
        b["path"] = json!(1);
        for ext in ["PDF", "Markdown", "TXT"] {
            b["format"] = json!(ext);
            let p = {
                let db = app.db();
                preview(&db, &ns, &settings(&db, &ns).unwrap(), &b, now()).unwrap()
            };
            let path = export(&app.exports, &p).unwrap();
            assert_eq!(
                path.parent().unwrap(),
                app.exports.join("Archive").canonicalize().unwrap()
            );
            assert_ne!(path, export(&app.exports, &p).unwrap());
            let bytes = std::fs::read(path).unwrap();
            if ext == "PDF" {
                assert!(bytes.starts_with(b"%PDF-1.4") && bytes.ends_with(b"%%EOF\n"))
            } else {
                assert!(String::from_utf8(bytes).unwrap().contains("今日工作简报"))
            }
        }
        b["path"] = json!("../");
        assert!(preview(&app.db(), &ns, &Value::Null, &b, now()).is_err());
    }
}
