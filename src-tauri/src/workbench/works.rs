//! 作品档案：成品里的「视频」多一份来龙去脉，存在 `pieces.work`：
//! `{bench: {platform, kind, id, ref, title}, folder, shots: [{n, bench_shot, t0, t1, size, role, line, visual, must, clips: [{file, used}]}], final}`。
//! 从分镜页「做同款」新建：镜头表初稿抄对标的（切好的镜头 + 模型 / 你的 AI 填过的列）；你的 AI 经 write_piece 改镜头；
//! 绑定本机文件夹后，片段按文件名里的序号挂到镜头（`03.mp4`、`镜3-b.mov`、`S03_2.mp4`），人标「采用」；
//! 文件名带「成片 / final」的是成片，有成片就从草稿改成待发。只读文件夹，不改、不动文件。

use std::path::Path;

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use crate::insights::cut;
use crate::store::now;

const VIDEO: &[&str] = &["mp4", "mov", "m4v", "mkv", "webm", "avi"];
const COLS: &[&str] = &["size", "role", "line", "visual", "must"];

fn ie(e: impl ToString) -> String {
    e.to_string()
}

fn load(db: &Connection, id: i64) -> Result<Value, String> {
    let w: Option<String> = db.query_row("SELECT work FROM pieces WHERE id=?1", [id], |r| r.get(0)).map_err(|_| "没有该成品".to_string())?;
    Ok(w.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({ "shots": [] })))
}

fn store(db: &Connection, id: i64, w: &Value) -> Result<(), String> {
    db.execute("UPDATE pieces SET work=?1, updated=?2 WHERE id=?3", params![w.to_string(), now(), id]).map(|_| ()).map_err(ie)
}

/// 从一条拆过镜头的对标新建作品：镜头以切好的为准，填过的列抄过来（没填的只有时间和转写台词）
pub fn from_bench(db: &Connection, base: &Path, p: &str, k: &str, id: &str) -> Result<Value, String> {
    from_shots(db, base, p, k, id, None)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    revision: String,
    shots: Vec<SelectedShot>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedShot {
    source: usize,
    visual: Option<String>,
}

/// Validate the complete edit against the snapshot used to create the new video draft.
pub fn from_selection(db: &Connection, base: &Path, p: &str, k: &str, id: &str, value: Value) -> Result<Value, String> {
    let edit = serde_json::from_value(value).map_err(|_| "镜头选择无效，请重新选择")?;
    from_shots(db, base, p, k, id, Some(edit))
}

fn from_shots(db: &Connection, base: &Path, p: &str, k: &str, id: &str, edit: Option<Selection>) -> Result<Value, String> {
    let v = crate::parts::view(db, base, p, k, id)?;
    let filled: Vec<&Value> = v["items"].as_array().into_iter().flatten().filter(|x| x["recipe"] == "shots" && x["type"] == "shot").collect();
    let cutl = v["shots"].as_array().cloned().unwrap_or_default();
    let selection = if let Some(edit) = edit {
        if v["shot_revision"].as_str() != Some(edit.revision.as_str()) {
            return Err("分镜已变化，请刷新后重新选择".into());
        }
        let mut seen = std::collections::HashSet::new();
        if edit.shots.is_empty() || edit.shots.len() > cutl.len() {
            return Err("镜头数量无效，请重新选择".into());
        }
        for shot in &edit.shots {
            if !(1..=cutl.len()).contains(&shot.source) || !seen.insert(shot.source) {
                return Err("镜号重复或已不存在，请重新选择".into());
            }
            if shot.visual.as_ref().is_some_and(|s| s.chars().count() > 1000) {
                return Err("画面说明请控制在 1000 字内".into());
            }
        }
        Some(edit.shots)
    } else {
        None
    };
    let n = selection.as_ref().map_or_else(
        || cutl.len().max(filled.iter().filter_map(|x| x["at"]["shot"].as_u64()).max().unwrap_or(0) as usize),
        Vec::len,
    );
    if n == 0 {
        return Err("该视频尚未拆镜头，请先在分镜页点击「拆镜头」".into());
    }
    let shots: Vec<Value> = (1..=n).map(|position| {
        let choice = selection.as_ref().map(|s| &s[position - 1]);
        let i = choice.map_or(position, |s| s.source);
        let c = cutl.get(i - 1);
        let item = filled.iter().copied().find(|x| {
            x["at"]["shot"].as_u64() == Some(i as u64)
                && (choice.is_none() || x["at"]["t0"].as_f64().zip(c.and_then(|v| v["t0"].as_f64())).is_some_and(|(a, b)| (a - b).abs() < 0.05))
        });
        let f = item.map(|x| &x["fields"]);
        let mut s = json!({ "n": position, "bench_shot": i, "t0": c.map_or(json!(null), |c| c["t0"].clone()), "t1": c.map_or(json!(null), |c| c["t1"].clone()), "clips": [] });
        for col in COLS {
            s[*col] = f.and_then(|f| f[*col].as_str()).map(|x| json!(x)).unwrap_or(json!(""));
        }
        let speech = c.and_then(|c| c["speech"].as_str()).unwrap_or("");
        let newer = choice.is_some() && !speech.is_empty()
            && c.and_then(|v| v["speech_at"].as_i64()).unwrap_or(0) > item.and_then(|v| v["updated"].as_i64()).unwrap_or(0);
        if s["line"] == "" || newer {
            s["line"] = json!(speech);
        }
        if let Some(visual) = choice.and_then(|s| s.visual.as_deref()) {
            s["visual"] = json!(visual);
        }
        s
    }).collect();
    let title = v["video"]["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("对标视频").to_string();
    let rf = format!("nuttle:{p}/{k}/{id}");
    let work = json!({ "bench": { "platform": p, "kind": k, "id": id, "ref": rf, "title": title }, "folder": null, "shots": shots, "final": null });
    let t = now();
    db.execute("INSERT INTO pieces (kind, title, body, status, refs, source, work, created, updated) VALUES ('video', ?1, '', 'draft', ?2, ?3, ?4, ?5, ?5)",
               params![cut(&format!("同款：{title}"), 120), json!([{ "ref": rf, "quote": "", "label": format!("对标 · {}", cut(&title, 40)), "at": t }]).to_string(), rf, work.to_string(), t])
        .map_err(ie)?;
    crate::pieces::get(db, db.last_insert_rowid())
}

/// 你的 AI / 界面改镜头：按 n 合并列（片段与对标镜号不让改）；带新的 n 就加一镜，`drop: true` 删一镜
pub fn set_shots(db: &Connection, id: i64, shots: &[Value]) -> Result<(), String> {
    let mut w = load(db, id)?;
    let mut list = w["shots"].as_array().cloned().unwrap_or_default();
    for s in shots {
        let Some(n) = s["n"].as_u64() else { return Err("每镜要带 n（第几镜）".into()) };
        if s["drop"] == true {
            list.retain(|x| x["n"].as_u64() != Some(n));
            continue;
        }
        let i = match list.iter().position(|x| x["n"].as_u64() == Some(n)) {
            Some(i) => i,
            None => {
                list.push(json!({ "n": n, "bench_shot": null, "clips": [] }));
                list.len() - 1
            }
        };
        for col in COLS {
            if let Some(v) = s[*col].as_str() {
                list[i][*col] = json!(cut(v, 1000));
            }
        }
    }
    list.sort_by_key(|x| x["n"].as_u64().unwrap_or(0));
    w["shots"] = json!(list);
    store(db, id, &w)
}

/// 文件名里认第几镜：去掉扩展名后的第一串数字（`03`、`镜3-b`、`S03_2` → 3）；没有数字的不挂
fn shot_no(name: &str) -> Option<u64> {
    let stem = name.rsplit_once('.').map_or(name, |x| x.0);
    let d: String = stem.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    d.parse().ok().filter(|n| *n > 0)
}

fn is_final(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("成片") || l.contains("final")
}

/// 绑定文件夹（folder 为空 = 解绑），绑上就扫一次
#[cfg(test)]
pub fn bind(db: &Connection, id: i64, folder: &str) -> Result<Value, String> {
    let f = folder.trim();
    check_folder(f)?;
    bind_files(db, id, f, folder_files(f))
}

/// 接口用：文件夹检查与遍历在锁外做完（folder_files），这里只改库
pub fn bind_files(db: &Connection, id: i64, f: &str, files: Vec<String>) -> Result<Value, String> {
    let mut w = load(db, id)?;
    w["folder"] = if f.is_empty() { Value::Null } else { json!(f) };
    store(db, id, &w)?;
    scan_files(db, id, files)
}

pub fn check_folder(f: &str) -> Result<(), String> {
    if !f.is_empty() && !Path::new(f).is_dir() {
        return Err(format!("未找到文件夹：{f}"));
    }
    Ok(())
}

/// 这件成品绑定的文件夹（没绑是 None）
pub fn folder_of(db: &Connection, id: i64) -> Result<Option<String>, String> {
    Ok(load(db, id)?["folder"].as_str().map(String::from))
}

/// 文件夹（含一层子文件夹）里的视频，相对路径、排好序。不碰库：文件夹可能在掉线的 NAS 上，
/// 原来拿着全局库锁遍历，NAS 卡几十秒时采集、按钮、后台全排队
pub fn folder_files(folder: &str) -> Vec<String> {
    if folder.is_empty() {
        return vec![];
    }
    let root = Path::new(folder);
    let mut files: Vec<String> = walkdir::WalkDir::new(root).max_depth(2).into_iter().flatten()
        .filter(|e| e.file_type().is_file() && !e.file_name().to_string_lossy().starts_with('.'))
        .filter(|e| e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| VIDEO.contains(&x.to_lowercase().as_str())))
        .filter_map(|e| e.path().strip_prefix(root).ok().map(|p| p.to_string_lossy().replace('\\', "/")))
        .collect();
    files.sort();
    files
}

/// 扫绑定的文件夹（含一层子文件夹）：视频按序号挂到镜头，已标的「采用」保留；成片记下，草稿改待发。返回 {matched, unmatched, final}
#[cfg(test)]
pub fn scan(db: &Connection, id: i64) -> Result<Value, String> {
    let files = folder_of(db, id)?.map(|f| folder_files(&f)).unwrap_or_default();
    scan_files(db, id, files)
}

/// scan 的改库部分：files 是 folder_files 在锁外列好的
pub fn scan_files(db: &Connection, id: i64, files: Vec<String>) -> Result<Value, String> {
    let mut w = load(db, id)?;
    if w["folder"].as_str().is_none() {
        return Ok(json!({ "matched": 0, "unmatched": [], "final": null }));
    }
    let fin = files.iter().find(|f| is_final(f.rsplit('/').next().unwrap_or(f))).cloned();
    let mut shots = w["shots"].as_array().cloned().unwrap_or_default();
    let (mut matched, mut unmatched) = (0, vec![]);
    for s in shots.iter_mut() {
        let used: Vec<String> = s["clips"].as_array().into_iter().flatten().filter(|c| c["used"] == true).filter_map(|c| c["file"].as_str().map(String::from)).collect();
        // 生成的片段（绝对路径，在 <数据目录>/gen/）不在文件夹里，重扫时保留
        let gen: Vec<Value> = s["clips"].as_array().into_iter().flatten().filter(|c| c["file"].as_str().is_some_and(|f| Path::new(f).is_absolute())).cloned().collect();
        s["clips"] = json!(gen);
        s["_used"] = json!(used);
    }
    for f in files.iter().filter(|f| Some(*f) != fin.as_ref()) {
        let name = f.rsplit('/').next().unwrap_or(f);
        match shot_no(name).and_then(|n| shots.iter_mut().find(|s| s["n"].as_u64() == Some(n))) {
            Some(s) => {
                let used = s["_used"].as_array().is_some_and(|u| u.iter().any(|x| x == f.as_str()));
                s["clips"].as_array_mut().map(|c| c.push(json!({ "file": f, "used": used })));
                matched += 1;
            }
            None => unmatched.push(f.clone()),
        }
    }
    for s in shots.iter_mut() {
        s.as_object_mut().map(|o| o.remove("_used"));
    }
    w["shots"] = json!(shots);
    w["final"] = json!(fin);
    w["unmatched"] = json!(unmatched);
    store(db, id, &w)?;
    if fin.is_some() {
        db.execute("UPDATE pieces SET status='ready' WHERE id=?1 AND status='draft'", [id]).map_err(ie)?;
    }
    Ok(json!({ "matched": matched, "unmatched": unmatched, "final": fin }))
}

/// 标 / 取消「采用」某镜的某个片段
pub fn use_clip(db: &Connection, id: i64, n: u64, file: &str, used: bool) -> Result<(), String> {
    let mut w = load(db, id)?;
    let c = w["shots"].as_array_mut().and_then(|l| l.iter_mut().find(|s| s["n"].as_u64() == Some(n)))
        .and_then(|s| s["clips"].as_array_mut()).and_then(|cs| cs.iter_mut().find(|c| c["file"] == file)).ok_or("该镜头没有此片段")?;
    c["used"] = json!(used);
    store(db, id, &w)
}

/// 片段的绝对路径（界面播放用）：只认这件作品已挂上的片段或成片，防止借它读任意文件
pub fn clip_path(db: &Connection, id: i64, file: &str) -> Result<std::path::PathBuf, String> {
    let w = load(db, id)?;
    let known = w["final"] == file || w["shots"].as_array().into_iter().flatten().any(|s| s["clips"].as_array().is_some_and(|cs| cs.iter().any(|c| c["file"] == file)));
    if !known {
        return Err("不是这件作品的片段".into());
    }
    // 生成的片段是绝对路径
    if Path::new(file).is_absolute() {
        return Ok(Path::new(file).to_path_buf());
    }
    let folder = w["folder"].as_str().ok_or("尚未绑定文件夹")?;
    Ok(Path::new(folder).join(file))
}

/// 商品图（生成质检时比对）：本机一张图片的完整路径，空 = 去掉
pub fn set_product(db: &Connection, id: i64, path: &str) -> Result<(), String> {
    let mut w = load(db, id)?;
    let p = path.trim();
    if !p.is_empty() {
        let ext = Path::new(p).extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
        if !Path::new(p).is_file() || !["jpg", "jpeg", "png", "webp"].contains(&ext.as_str()) {
            return Err(format!("不是图片文件：{p}"));
        }
    }
    w["product"] = if p.is_empty() { Value::Null } else { json!(p) };
    store(db, id, &w)
}

/// 生成好的片段挂到那一镜（绝对路径，未采用）
pub fn add_clip(db: &Connection, id: i64, n: u64, file: &str) -> Result<(), String> {
    let mut w = load(db, id)?;
    let s = w["shots"].as_array_mut().and_then(|l| l.iter_mut().find(|s| s["n"].as_u64() == Some(n))).ok_or("没有该镜头")?;
    if !s["clips"].is_array() {
        s["clips"] = json!([]);
    }
    if let Some(cs) = s["clips"].as_array_mut() {
        if !cs.iter().any(|c| c["file"] == file) {
            cs.push(json!({ "file": file, "used": false }));
        }
    }
    store(db, id, &w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{self, TempDir};

    #[test]
    fn selected_shots_keep_source_order_and_reject_stale_edits_before_insert() {
        let base = std::env::temp_dir().join(format!("nuttle-selected-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let _rm = TempDir(base.clone());
        let d = crate::parts::dir(&base, "weixin", "video", "select");
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("shots.json");
        let mut scan = json!({ "title": "路线", "shots": [
            {"t0":0,"t1":2,"speech":"入口"}, {"t0":2,"t1":4}, {"t0":4,"t1":8,"speech":"下山","speech_at":8}
        ]});
        std::fs::write(&path, scan.to_string()).unwrap();
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        db.execute("INSERT INTO parts (platform, kind, ref_id, recipe, type, seq, at, fields, model, created, updated) VALUES ('weixin','video','select','shots','shot',1,?1,?2,'m',1,1)",
                   params![json!({"shot":3,"t0":4,"t1":8}).to_string(), json!({"line":"旧台词","visual":"原镜","size":"近景"}).to_string()]).unwrap();
        let source = || crate::parts::view(&db, &base, "weixin", "video", "select").unwrap();
        let revision = source()["shot_revision"].clone();
        let create = |v| from_selection(&db, &base, "weixin", "video", "select", v);
        let request = |shots: Value| json!({"revision":revision, "shots":shots});
        let choice = request(json!([{"source":3,"visual":"山路"},{"source":1}]));
        let video = create(choice.clone()).unwrap();
        let rows = video["work"]["shots"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((&rows[0]["n"], &rows[0]["bench_shot"], &rows[0]["t0"]), (&json!(1), &json!(3), &json!(4)));
        assert_eq!((&rows[1]["n"], &rows[1]["bench_shot"]), (&json!(2), &json!(1)));
        assert_eq!(rows[0]["line"], "下山");
        assert_eq!(rows[1]["line"], "入口");
        assert_eq!(rows[0]["size"], "近景");
        assert_eq!(rows[0]["visual"], "山路");
        assert_eq!(source()["items"][0]["fields"]["visual"], "原镜");
        assert_eq!(source()["shot_revision"], revision);
        for bad in [
            json!([]), json!([{"source":0}]), json!([{"source":4}]), json!([{"source":2},{"source":2}]),
            json!([{"source":-1}]), json!([{"source":1,"t1":7}]), json!([{"source":1,"visual":"字".repeat(1001)}]),
        ] {
            assert!(create(request(bad)).is_err());
        }
        assert!(create(Value::Null).is_err());
        scan["shots"][0]["speech"] = json!("新的入口");
        std::fs::write(&path, scan.to_string()).unwrap();
        assert!(create(choice.clone()).is_err());
        scan["shots"][0]["t1"] = json!(1);
        std::fs::write(path, scan.to_string()).unwrap();
        assert!(create(choice).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM pieces", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    }

    #[test]
    fn work_from_bench_binds_clips_by_number_and_final_makes_it_ready() {
        let dir = std::env::temp_dir().join(format!("nuttle-works-{}", std::process::id()));
        let _rm = TempDir(dir.clone());
        std::fs::remove_dir_all(&dir).ok();
        let base = dir.join("shots");
        // 一条切好 3 镜的对标：第 2 镜模型填过列，第 1 镜只有转写台词
        let d = crate::parts::dir(&base, "weixin", "video", "v1");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("shots.json"), json!({ "title": "当了父母才懂", "dur": 9, "shots": [{ "t0": 0, "t1": 3, "speech": "小女孩儿已经死了" }, { "t0": 3, "t1": 6 }, { "t0": 6, "t1": 9 }] }).to_string()).unwrap();
        let db = Connection::open_in_memory().unwrap();
        store::init_schema(&db).unwrap();
        db.execute("INSERT INTO parts (platform, kind, ref_id, recipe, type, seq, at, fields, model, created, updated) VALUES ('weixin','video','v1','shots','shot',1,?1,?2,'m',1,1)",
                   params![json!({ "shot": 2, "t0": 3, "t1": 6 }).to_string(), json!({ "role": "反转", "line": "开机就要 6 万", "size": "近景" }).to_string()]).unwrap();
        let p = from_bench(&db, &base, "weixin", "video", "v1").unwrap();
        let id = p["id"].as_i64().unwrap();
        let w = &p["work"];
        assert_eq!((p["kind"].as_str(), w["shots"].as_array().unwrap().len(), w["bench"]["ref"].as_str()), (Some("video"), 3, Some("nuttle:weixin/video/v1")));
        assert_eq!((w["shots"][0]["line"].as_str(), w["shots"][1]["role"].as_str()), (Some("小女孩儿已经死了"), Some("反转")));
        // 你的 AI 改第 3 镜、加第 4 镜
        set_shots(&db, id, &[json!({ "n": 3, "line": "妈妈冲进病房" }), json!({ "n": 4, "visual": "结尾字幕" })]).unwrap();
        // 片段：03.mp4 → 第 3 镜，镜1-b.mov → 第 1 镜，素材/S01_2.mp4 → 第 1 镜，花絮.mp4 不挂，成片 final.mp4，封面.jpg 不是视频
        let f = dir.join("剪辑");
        std::fs::create_dir_all(f.join("素材")).unwrap();
        for n in ["03.mp4", "镜1-b.mov", "素材/S01_2.mp4", "花絮.mp4", "成片 final.mp4", "封面.jpg"] {
            std::fs::write(f.join(n), b"x").unwrap();
        }
        let r = bind(&db, id, &f.to_string_lossy()).unwrap();
        assert_eq!((r["matched"].as_u64(), r["unmatched"].as_array().unwrap().len(), r["final"].as_str()), (Some(3), 1, Some("成片 final.mp4")));
        use_clip(&db, id, 1, "素材/S01_2.mp4", true).unwrap();
        scan(&db, id).unwrap();
        let p = crate::pieces::get(&db, id).unwrap();
        let s1 = &p["work"]["shots"][0];
        assert_eq!(s1["clips"].as_array().unwrap().iter().filter(|c| c["used"] == true).map(|c| c["file"].as_str().unwrap()).collect::<Vec<_>>(), ["素材/S01_2.mp4"], "重扫保留「采用」");
        assert_eq!((p["work"]["shots"][2]["line"].as_str(), p["work"]["shots"][3]["bench_shot"].is_null()), (Some("妈妈冲进病房"), true));
        assert_eq!(p["status"], "ready", "有成片就待发");
        assert!(clip_path(&db, id, "03.mp4").is_ok() && clip_path(&db, id, "../../etc/passwd").is_err());
        assert!(from_bench(&db, &base, "weixin", "video", "nope").is_err(), "没拆过的不能做同款");
    }
}
