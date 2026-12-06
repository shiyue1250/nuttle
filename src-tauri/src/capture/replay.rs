//! 企微回放：一场一次任务，视频/回放声音独立保存，口播与评论按原视频位置归属。
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use serde_json::{json, Value};
use crate::store::{now, Shared};

#[derive(Clone, Default)]
struct Room { id:String, title:String, anchor:String, cover:String, start:i64, end:i64, duration:f64, media:Vec<String>, expected_comments:Option<usize>, saved:Value, available:bool }
struct Job { id:String, model:String, stop:Arc<AtomicBool>, state:String, done:f64, total:f64, error:Option<String>, running:bool, complete:bool, comments:usize, comments_complete:bool, keep_video:bool, video_finalized:bool }
static ROOM: LazyLock<Mutex<Option<Room>>> = LazyLock::new(Default::default);
static JOB: LazyLock<Mutex<Option<Job>>> = LazyLock::new(Default::default);

pub(crate) fn path(data:&Path,id:&str,kind:&str)->Option<PathBuf> {
    crate::live::audio_path(data,id).filter(|_|id.starts_with("wecom-")).map(|p|p.with_extension(format!("replay.{kind}")))
}
pub(crate) fn media_url(s:&str)->bool {
    let Ok(u)=reqwest::Url::parse(s) else{return false};
    let h=u.host_str().unwrap_or("");
    u.scheme()=="https" && u.username().is_empty() && u.password().is_none() && u.port().is_none()
        && [".myqcloud.com",".qcloud.com",".rtxapp.com",".video.qq.com",".tc.qq.com",".vod-qcloud.com"].iter().any(|x|h.ends_with(x))
}
fn sid(v:&Value)->Option<String>{v.as_str().map(str::to_string).or_else(||v.as_u64().map(|n|n.to_string()))}
fn num(v:&Value)->f64{v.as_f64().or_else(||v.as_str().and_then(|s|s.parse().ok())).unwrap_or(0.0)}

fn saved_room(app:&Shared,id:&str)->Option<Room>{
    path(&app.data,id,"mp4")?;
    let v:Value=app.db().query_row("SELECT data FROM entities WHERE platform='wechat-miniapp' AND kind='live' AND id=?1",[id],|r|r.get::<_,String>(0)).ok().and_then(|s|serde_json::from_str(&s).ok())?;
    if !v["replay"].is_object(){return None}
    if v["replay"]["complete"]!=true && !["mp4","aac"].iter().any(|ext|path(&app.data,id,ext).is_some_and(|p|p.is_file())){return None}
    Some(Room{id:id.into(),title:v["title"].as_str().unwrap_or("").into(),anchor:v["author"].as_str().unwrap_or("").into(),cover:v["cover"].as_str().unwrap_or("").into(),start:num(&v["start"]) as i64,end:num(&v["end"]) as i64,duration:num(&v["replay"]["duration"]),saved:v["replay"].clone(),available:true,..Default::default()})
}
pub(crate) fn has_saved(app:&Shared,id:&str)->bool{saved_room(app,id).is_some()}
fn cached_comments(app:&Shared,r:&Room)->Option<usize>{
    if r.saved["comments_complete"]!=true{return None}
    let expected=r.saved["comments"].as_u64()? as usize;
    let count=app.db().query_row("SELECT count(*) FROM entities WHERE platform='wechat-miniapp' AND kind='live_comment' AND json_extract(data,'$.live_id')=?1",[&r.id],|row|row.get::<_,i64>(0)).ok()?.max(0) as usize;
    (count>=expected).then_some(count)
}
async fn save_session(app:&Shared,r:&Room)->Result<(),String>{let a=app.clone();let r=r.clone();tokio::task::spawn_blocking(move||session(&a,&r)).await.map_err(|e|e.to_string())?}

pub(crate) fn refresh(app:&Shared) {
    if !crate::wecom_live::has_window(){
        let pending_job={let job=JOB.lock().unwrap_or_else(|p|p.into_inner());job.as_ref().filter(|j|!j.complete).map(|j|j.id.clone())};
        let pending=pending_job.or_else(||app.db().query_row("SELECT id FROM entities WHERE platform='wechat-miniapp' AND kind='live' AND json_extract(data,'$.replay.complete')=0 ORDER BY last_seen DESC LIMIT 1",[],|r|r.get::<_,String>(0)).ok());
        let old=ROOM.lock().unwrap_or_else(|p|p.into_inner()).clone();
        let room=pending.and_then(|id|saved_room(app,&id).or_else(||old.filter(|r|r.id==id)));
        *ROOM.lock().unwrap_or_else(|p|p.into_inner())=room;return
    }
    let events:Vec<Value>={let db=app.db();let Ok(mut s)=db.prepare("SELECT body FROM raw WHERE host='live.work.weixin.qq.com' AND path IN ('/nuttle/wecomlive/Observed/new_get_liveinfo','/nuttle/wecomlive/Observed/xcx_get_living_detail') AND ts>?1 ORDER BY ts DESC LIMIT 20")else{return};
        s.query_map([now()-21600],|r|r.get::<_,String>(0)).map(|rows|rows.flatten().filter_map(|s|serde_json::from_str(&s).ok()).collect()).unwrap_or_default()};
    let mut current:Option<Room>=None;
    for v in events.iter().rev().filter(|v| v["path"] != "/live_hiweb/xcx_get_replay_commentlist") {
        let Some(raw)=sid(&v["living_id"]).or_else(||sid(&v["info"]["livingid"]))else{continue};
        let id=format!("wecom-{raw}");if path(&app.data,&id,"mp4").is_none(){continue}
        let ended=v["isend"]==true || num(&v["end"])>0.0 || v["summary"]["has_replay"]==true;
        if !ended {current=None;continue}
        let mut r=current.take().filter(|r|r.id==id).unwrap_or_else(||Room{id,..Default::default()});
        for (target,value) in [(&mut r.title,v["title"].as_str().or(v["info"]["theme"].as_str())),(&mut r.anchor,v["anchor"].as_str()),(&mut r.cover,v["cover"].as_str())] {
            if let Some(s)=value.filter(|s|!s.is_empty()){*target=s.into()}
        }
        r.start=r.start.max(num(&v["start"]) as i64).max(num(&v["summary"]["start"]) as i64);
        r.end=r.end.max(num(&v["end"]) as i64).max(num(&v["summary"]["end"]) as i64);
        r.duration=r.duration.max(num(&v["duration"])).max((r.end-r.start).max(0) as f64);
        if let Some(n)=v["comment_count"].as_u64(){r.expected_comments=Some(n as usize)}
        if v["comments_disabled"]==true{r.expected_comments=Some(0)}
        for u in v["media"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|u|media_url(u)) {if !r.media.iter().any(|x|x==u){r.media.push(u.into())}}
        r.available |= v["summary"]["has_replay"]==true || !r.media.is_empty();
        current=Some(r);
    }
    current=current.filter(|r|r.available);
    if let Some(r)=current.as_mut(){r.saved=app.db().query_row("SELECT data FROM entities WHERE platform='wechat-miniapp' AND kind='live' AND id=?1",[&r.id],|row|row.get::<_,String>(0)).ok().and_then(|s|serde_json::from_str::<Value>(&s).ok()).map(|v|v["replay"].clone()).unwrap_or(Value::Null)}
    *ROOM.lock().unwrap_or_else(|p|p.into_inner())=current;
}
pub(crate) fn status()->Value {
    let room=ROOM.lock().unwrap_or_else(|p|p.into_inner()).clone();
    let job=JOB.lock().unwrap_or_else(|p|p.into_inner());
    if let Some(j)=job.as_ref().filter(|j|j.running) {
        return json!({"id":j.id,"platform":"wechat-miniapp","mode":"replay","model":j.model,"recording":true,"resume":true,"stage":j.state,"done":j.done,"total":j.total,"error":j.error});
    }
    room.map_or(Value::Null,|r|{let j=job.as_ref().filter(|j|j.id==r.id);json!({"id":r.id,"platform":"wechat-miniapp","mode":"replay","anchor":r.anchor,"title":r.title,"recording":false,"resume":j.is_some()||!r.saved.is_null(),"complete":j.is_some_and(|j|j.complete)||r.saved["complete"]==true,"stage":j.map(|j|j.state.as_str()).or(r.saved["state"].as_str()),"error":j.map(|j|j.error.as_deref()).unwrap_or_else(||r.saved["error"].as_str()),"has_media":!r.media.is_empty()})})
}
pub(crate) fn files(data:&Path,id:&str)->Value{
    let size=|kind:&str|path(data,id,kind).and_then(|p|std::fs::metadata(p).ok()).map_or(0,|m|m.len());
    let video=size("mp4");let processing=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_ref().is_some_and(|j|j.id==id&&j.running);
    json!({"audio":size("aac"),"video":if video>0{vec![json!({"n":0,"offset":0,"bytes":video})]}else{vec![]},"recording":false,"processing":processing})
}
pub(crate) fn delete_files(data:&Path,id:&str,kind:Option<&Value>)->Result<(),String>{
    let (audio,video)=crate::live::media_selection(kind)?;
    if path(data,id,"mp4").is_none(){return Err("回放编号不合法".into())}
    if JOB.lock().unwrap_or_else(|p|p.into_inner()).as_ref().is_some_and(|j|j.id==id&&j.running){return Err("回放正在处理，请先暂停".into())}
    for (ext,selected) in [("mp4",video),("aac",audio)]{if selected{crate::live::remove_media(&path(data,id,ext).ok_or("回放编号不合法")?)?}}
    Ok(())
}
// 与直播共用画面偏好；只影响尚未冻结保留选择的本次任务。
pub(crate) fn set_video(on:bool){
    if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_mut().filter(|j|j.running&&!j.video_finalized){j.keep_video=on;}
}
fn finish_video(data:&Path,id:&str)->Result<(),String>{
    let keep={let mut job=JOB.lock().unwrap_or_else(|p|p.into_inner());
        let j=job.as_mut().filter(|j|j.id==id).ok_or("回放任务不存在")?;
        j.video_finalized=true;j.keep_video};
    retain_video(data,id,keep)
}
fn retain_video(data:&Path,id:&str,keep:bool)->Result<(),String>{
    if !keep{crate::live::remove_media(&path(data,id,"mp4").ok_or("回放编号不合法")?).map_err(|e|format!("音频和文字已保存，画面清理失败：{e}"))?;}Ok(())
}
pub(crate) fn is_current(id:&str)->bool{ROOM.lock().unwrap_or_else(|p|p.into_inner()).as_ref().is_some_and(|r|r.id==id)}
pub(crate) fn pause(id:Option<&str>){if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_ref().filter(|j|id.is_none_or(|id|id==j.id)){j.stop.store(true,Ordering::Relaxed)}}
fn update(id:&str,state:&str,done:f64){if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_mut().filter(|j|j.id==id){j.state=state.into();j.done=done}}
fn snapshot(id:&str)->Value{JOB.lock().unwrap_or_else(|p|p.into_inner()).as_ref().filter(|j|j.id==id).map_or(Value::Null,|j|json!({"model":j.model,"state":j.state,"done":j.done,"duration":j.total,"error":j.error,"complete":j.complete,"comments":j.comments,"comments_complete":j.comments_complete,"keep_video":j.keep_video}))}
fn session(app:&Shared,r:&Room)->Result<(),String>{
    let old:Value=app.db().query_row("SELECT data FROM entities WHERE platform='wechat-miniapp' AND kind='live' AND id=?1",[&r.id],|x|x.get::<_,String>(0)).ok().and_then(|s|serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    let v=json!({"liveId":r.id,"title":r.title,"anchor":r.anchor,"cover":r.cover,"start":old["start"].as_i64().unwrap_or(r.start),"end":r.end,"audio_secs":old["audio_secs"],"recording":false,"replay":snapshot(&r.id)});
    crate::store::ingest_batch(&app.db(),&[json!({"url":"https://live.work.weixin.qq.com/nuttle/wecomlive/Session","body":v.to_string(),"ts":now(),"source":"replay"})]).map(|_|()).map_err(|e|e.to_string())
}

pub(crate) fn begin(app:&Shared,id:&str)->Result<(),String>{
    if crate::live::status()["recording"]==true{return Err("请先暂停正在记录的直播或正在处理的回放".into())}
    {let db=app.db();if !crate::live::wecom_enabled(&db)||crate::store::setting(&db,"paused","0")=="1"{return Err("请先开启企业微信直播功能".into())}}
    let current={ROOM.lock().unwrap_or_else(|p|p.into_inner()).clone()};
    let room=current.filter(|r|r.id==id).or_else(||saved_room(app,id)).ok_or("未识别到这场回放，请重新打开回放")?;
    if room.saved["complete"]==true{return Ok(())}
    if room.media.is_empty() && !["mp4","aac"].iter().any(|ext|path(&app.data,id,ext).is_some_and(|p|p.is_file())){return Err("已识别到直播回放，正在等待平台返回视频地址；请在微信里重新打开回放".into())}
    if room.expected_comments!=Some(0) && cached_comments(app,&room).is_none() && crate::wecom_live::context().is_none(){return Err("请在微信里重新打开这场回放，获取有效的评论会话".into())}
    let asr=crate::llm::asr_config(&app.db(),&app.data).ok_or("请先在设置中配置语音转写")?;
    let keep_video=crate::live::video_enabled(&app.db());
    let stop=Arc::new(AtomicBool::new(false));
    {let mut job=JOB.lock().unwrap_or_else(|p|p.into_inner());if job.as_ref().is_some_and(|j|j.running){return Err("已有回放正在处理，请先暂停".into())}
        if job.as_ref().is_some_and(|j|j.id==id && j.complete){return Ok(())}
        *job=Some(Job{id:id.into(),model:asr.model.clone(),stop:stop.clone(),state:"准备处理回放".into(),done:0.0,total:room.duration,error:None,running:true,complete:false,comments:0,comments_complete:false,keep_video,video_finalized:false});}
    if let Err(e)=session(app,&room){*JOB.lock().unwrap_or_else(|p|p.into_inner())=None;return Err(e)}
    let a=app.clone();tokio::spawn(async move{
        // 中断了自己接着来：不是人点的暂停，就每 5 分钟再试一次、最多 12 次（约 1 小时）。
        // 每次用最新识别到的回放信息——用户把回放往后拖一下，新的视频地址和评论位置进来后下一次就能过
        let mut room=room;let mut tries=0u32;
        let result=loop{
            let result=process(&a,&room,&asr,&stop).await;
            let Err(e)=&result else{break result};
            if stop.load(Ordering::Relaxed)||tries>=12{break result}
            tries+=1;crate::elog!("[nuttle] 企业微信回放处理中断，5 分钟后自动继续（第 {tries} 次）：{e}");
            if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_mut().filter(|j|j.id==room.id){j.state=format!("中断了，5 分钟后自动继续（第 {tries} 次）");j.error=Some(e.clone())}
            for _ in 0..300{if stop.load(Ordering::Relaxed){break}tokio::time::sleep(std::time::Duration::from_secs(1)).await}
            if stop.load(Ordering::Relaxed){break result}
            if let Some(r)=ROOM.lock().unwrap_or_else(|p|p.into_inner()).clone().filter(|r|r.id==room.id){room=r}
            if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_mut().filter(|j|j.id==room.id){j.error=None}
        };
        {let mut j=JOB.lock().unwrap_or_else(|p|p.into_inner());if let Some(j)=j.as_mut().filter(|j|j.id==room.id){j.running=false;match &result{Ok(())=>{j.state="回放处理完成".into();j.complete=true},Err(e)=>{j.state=if stop.load(Ordering::Relaxed){"已暂停"}else{"处理失败"}.into();j.error=Some(e.clone())}}}}
        if let Err(e)=save_session(&a,&room).await{crate::elog!("[nuttle] 回放状态保存失败：{e}")}
        if let Err(e)=result{crate::elog!("[nuttle] 企业微信回放处理未完成：{e}")}
    });Ok(())
}
/// 囤囤鼠重启后：上次处理到一半、且不是人点暂停的回放，自动接着处理（启动后只试一次）
pub(crate) fn auto_resume(app:&Shared){
    let room=ROOM.lock().unwrap_or_else(|p|p.into_inner()).clone();
    let Some(r)=room.filter(|r|!r.saved.is_null()&&r.saved["complete"]!=true&&r.saved["state"]!="已暂停")else{return};
    if JOB.lock().unwrap_or_else(|p|p.into_inner()).is_some()||crate::live::status()["recording"]==true{return}
    match begin(app,&r.id){Ok(())=>crate::slog!("[nuttle] 回放 {}：上次没处理完，自动接着处理",r.id),Err(e)=>crate::elog!("[nuttle] 回放 {}：自动接着处理没成：{e}",r.id)}
}
fn cancelled(stop:&AtomicBool)->Result<(),String>{if stop.load(Ordering::Relaxed){Err("已暂停处理回放".into())}else{Ok(())}}

async fn download(app:&Shared,r:&Room,stop:&AtomicBool)->Result<PathBuf,String>{
    use std::io::Write;
    let dest=path(&app.data,&r.id,"mp4").ok_or("回放编号不合法")?;
    if dest.is_file(){return Ok(dest)}
    std::fs::create_dir_all(dest.parent().ok_or("回放目录不存在")?).map_err(|e|e.to_string())?;
    update(&r.id,"下载回放",0.0);
    let ends=|u:&&String,ext:&str|u.split('?').next().is_some_and(|s|s.ends_with(ext));
    let mp4=r.media.iter().find(|u|ends(u,".mp4"));
    let url=mp4.or(r.media.first()).ok_or("未取得回放视频地址")?;
    if !media_url(url){return Err("回放视频域名不受支持".into())}
    let client=reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::custom(|a|if a.previous().len()>5 || !media_url(a.url().as_str()){a.stop()}else{a.follow()})).connect_timeout(std::time::Duration::from_secs(15)).build().map_err(|e|e.to_string())?;
    // 直播刚结束的那一阵平台只给分段播放清单、完整 mp4 还没生成：按清单取分段，只留声音
    if mp4.is_none(){if let Some(list)=r.media.iter().find(|u|ends(u,".m3u8")){return download_hls(&client,list,&dest,r,stop).await}}
    let mut response=client.get(url).header("Referer","https://live.work.weixin.qq.com/").send().await.map_err(|e|e.without_url().to_string())?;
    if !response.status().is_success(){return Err(format!("回放视频返回{}，请重新打开回放更新地址",response.status().as_u16()))}
    let temp=dest.with_extension("mp4.part");
    let result=async{
        let mut file=std::fs::File::create(&temp).map_err(|e|e.to_string())?;let mut n=0usize;let mut first=true;let(len,mut shown)=(response.content_length().filter(|n|*n>0),0u64);
        loop {cancelled(stop)?;let chunk=tokio::time::timeout(std::time::Duration::from_secs(30),response.chunk()).await.map_err(|_|"回放下载30秒未收到数据")?.map_err(|e|e.without_url().to_string())?;let Some(b)=chunk else{break};
            if first {first=false;if b.starts_with(b"#EXTM3U") || b.starts_with(b"<"){return Err("平台还在生成完整的回放视频（直播刚结束时只有分段播放）。过几分钟在微信里重新打开回放，再点「继续处理」".into())}}
            n=n.checked_add(b.len()).ok_or("回放大小溢出")?;if n>4*1024*1024*1024usize{return Err("回放视频超过4GB，请分段处理".into())}file.write_all(&b).map_err(|e|e.to_string())?;
            if let Some(t)=len{let pct=(n as u64*100/t).min(100);if pct!=shown{shown=pct;update(&r.id,&format!("下载回放 {pct}%"),0.0)}}
        }file.flush().map_err(|e|e.to_string())?;if n<16{return Err("回放视频为空".into())}drop(file);std::fs::rename(&temp,&dest).map_err(|e|e.to_string())?;Ok(dest.clone())
    }.await;
    if result.is_err(){let _=std::fs::remove_file(temp);}result
}

async fn hls_get(c:&reqwest::Client,u:reqwest::Url)->Result<Vec<u8>,String>{
    let resp=c.get(u).header("Referer","https://live.work.weixin.qq.com/").timeout(std::time::Duration::from_secs(90)).send().await.map_err(|e|e.without_url().to_string())?;
    if !resp.status().is_success(){return Err(format!("回放分段返回{}，请重新打开回放更新地址",resp.status().as_u16()))}
    if resp.content_length().is_some_and(|n|n>128*1024*1024){return Err("回放分段过大".into())}
    resp.bytes().await.map(|b|b.to_vec()).map_err(|e|e.without_url().to_string())
}
fn hls_segments(base:&reqwest::Url,text:&str)->Result<Vec<reqwest::Url>,String>{
    if !text.trim_start().starts_with("#EXTM3U"){return Err("平台返回的不是播放清单，请重新打开回放".into())}
    if text.lines().any(|l|l.starts_with("#EXT-X-KEY")&&!l.contains("METHOD=NONE")){return Err("回放分段加了密，暂不支持".into())}
    if text.contains("#EXT-X-MAP"){return Err("回放分段不是 MPEG-TS，暂不支持这种分段格式".into())}
    let v:Vec<reqwest::Url>=text.lines().map(str::trim).filter(|l|!l.is_empty()&&!l.starts_with('#')).map(|l|base.join(l).map_err(|_|"回放分段地址无效".to_string())).collect::<Result<_,_>>()?;
    if v.is_empty()||v.len()>20000{return Err("回放清单为空或分段过多".into())}
    if v.iter().any(|u|!media_url(u.as_str())){return Err("回放分段域名不受支持".into())}
    Ok(v)
}
/// 分段回放（HLS）：按清单顺序取每一段，只把声音（ADTS）接起来存到回放文件的位置，后面的转写、总结照常；画面不留。
/// 四段同时取、按原顺序写。ponytail: 画面不保留——要「保留画面」得把 TS 重新封装成 MP4，等完整 mp4 生成后再处理就有画面
async fn download_hls(client:&reqwest::Client,list:&str,dest:&Path,r:&Room,stop:&AtomicBool)->Result<PathBuf,String>{
    use std::io::Write;use futures_util::StreamExt;
    update(&r.id,"下载回放 0%",0.0);
    let mut base=reqwest::Url::parse(list).map_err(|_|"回放清单地址无效")?;
    let mut text=String::from_utf8(hls_get(client,base.clone()).await?).map_err(|_|"回放清单不是文本")?;
    if text.contains("#EXT-X-STREAM-INF"){   // 多档清晰度的总清单：只要声音，取第一档
        let first=text.lines().map(str::trim).find(|l|!l.is_empty()&&!l.starts_with('#')).ok_or("回放清单为空")?;
        base=base.join(first).map_err(|_|"回放清单地址无效")?;if !media_url(base.as_str()){return Err("回放清单域名不受支持".into())}
        text=String::from_utf8(hls_get(client,base.clone()).await?).map_err(|_|"回放清单不是文本")?;
    }
    let segs=hls_segments(&base,&text)?;let total=segs.len();
    let temp=dest.with_extension("mp4.part");
    let result=async{
        let mut file=std::io::BufWriter::new(std::fs::File::create(&temp).map_err(|e|e.to_string())?);
        let mut stream=futures_util::stream::iter(segs.into_iter().map(|u|{let c=client.clone();async move{hls_get(&c,u).await}})).buffered(4);
        let(mut i,mut bytes)=(0usize,0usize);
        while let Some(seg)=stream.next().await{cancelled(stop)?;let seg=seg?;
            let mut audio=vec![];crate::replay_audio::ts_audio(&seg,&mut audio)?;file.write_all(&audio).map_err(|e|e.to_string())?;
            bytes+=audio.len();i+=1;update(&r.id,&format!("下载回放 {}%",i*100/total),0.0);
        }
        file.flush().map_err(|e|e.to_string())?;drop(file);
        if bytes<16{return Err("回放分段里没有取到声音".into())}
        std::fs::rename(&temp,dest).map_err(|e|e.to_string())?;Ok(dest.to_path_buf())
    }.await;
    if result.is_err(){let _=std::fs::remove_file(&temp);}result
}

fn cursor(body:&Value)->Result<String,String>{
    let names=["time","start_time","starttime","last_time","lasttime","next_time","nexttime","begin_time","beg_time"];
    let found:Vec<_>=names.into_iter().filter(|k|body.get(*k).is_some()).collect();
    if found.len()!=1{return Err("回放评论分页参数尚未识别，请重新打开回放获取完整请求".into())}Ok(found[0].into())
}
struct RequestBody { form:bool, root:Value, path:Vec<String>, field:String }
impl RequestBody {
    fn new(value:&Value)->Result<Self,String>{
        let form=value.get("_form").is_some();let root=if form{value["_form"].clone()}else{value.clone()};
        fn walk(v:&Value,path:Vec<String>,depth:u8,out:&mut Vec<(Vec<String>,String)>){
            if depth>6{return}let v=if let Some(s)=v.as_str(){let Ok(v)=serde_json::from_str::<Value>(s)else{return};v}else{v.clone()};
            if let Ok(field)=cursor(&v){out.push((path.clone(),field))}
            for(k,x)in v.as_object().into_iter().flatten(){if x.is_object()||x.as_str().is_some_and(|s|s.starts_with('{')){let mut p=path.clone();p.push(k.clone());walk(x,p,depth+1,out)}}
        }
        let mut found=vec![];walk(&root,vec![],0,&mut found);
        if found.len()!=1{return Err("未识别到唯一的回放评论分页字段，请重新打开回放".into())}
        let(path,field)=found.remove(0);Ok(Self{form,root,path,field})
    }
    fn target(&self)->Result<Value,String>{
        let mut v=self.root.clone();for k in &self.path{let x=&v[k];v=if let Some(s)=x.as_str(){serde_json::from_str(s).map_err(|_|"回放评论请求格式错误")?}else{x.clone()};}Ok(v)
    }
    fn set_cursor(&mut self,next:&str)->Result<(),String>{
        fn set(v:&Value,path:&[String],field:&str,next:&str)->Result<Value,String>{
            let encoded=v.is_string();let mut data=if let Some(s)=v.as_str(){serde_json::from_str::<Value>(s).map_err(|_|"回放评论参数JSON无效")?}else{v.clone()};
            if let Some((k,rest))=path.split_first(){data[k]=set(&data[k],rest,field,next)?}else{
                if data.get(field).is_none(){return Err("回放分页字段缺失".into())}
                data[field]=if data[field].is_number(){json!(next.parse::<u64>().map_err(|_|"回放分页时间无效")?)}else{json!(next)};
            }Ok(if encoded{json!(data.to_string())}else{data})
        }
        self.root=set(&self.root,&self.path,&self.field,next)?;Ok(())
    }
    fn query(&self,url:&str)->Result<reqwest::Url,String>{
        let mut u=reqwest::Url::parse(url).map_err(|_|"评论请求地址无效")?;u.set_query(None);
        {let mut q=u.query_pairs_mut();for(k,v)in self.root.as_object().ok_or("评论参数无效")?{q.append_pair(k,&v.as_str().map(str::to_string).unwrap_or_else(||v.to_string()));}}Ok(u)
    }
    fn encoded(&self)->Result<String,String>{if self.form{Ok(self.query("https://local.invalid/")?.query().unwrap_or("").to_string())}else{Ok(self.root.to_string())}}
}
async fn comments(app:&Shared,r:&Room,stop:&AtomicBool)->Result<(),String>{
    let a=app.clone();let room=r.clone();let restored=tokio::task::spawn_blocking(move||cached_comments(&a,&room)).await.map_err(|e|e.to_string())?;
    if let Some(count)=restored{if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_mut().filter(|j|j.id==r.id){j.comments=count;j.comments_complete=true;}return Ok(())}
    if r.expected_comments==Some(0){if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_mut(){j.comments_complete=true;}return Ok(())}
    let ctx=crate::wecom_live::context().ok_or("回放评论会话已过期，请在微信里重新打开回放后继续")?;
    let mut body=RequestBody::new(&ctx.body)?;let values=body.target()?;
    for k in ["livingid","living_id","liveid","live_id"]{if let Some(n)=sid(&values[k]){if format!("wecom-{n}")!=r.id{return Err("评论请求已经切换到另一场回放，请重新打开本场回放".into())}}}
    body.set_cursor("0")?;
    let client=reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(std::time::Duration::from_secs(30)).build().map_err(|e|e.to_string())?;
    let mut seen=HashSet::new();let mut count=0usize;
    loop {cancelled(stop)?;update(&r.id,"整理回放评论",0.0);
        let mut request=if ctx.method=="GET"{
            client.get(body.query(&ctx.url)?)
        }else{client.post(&ctx.url).body(body.encoded()?).header("Content-Type",if body.form{"application/x-www-form-urlencoded"}else{"application/json"})};
        for (k,v) in ctx.headers.as_object().into_iter().flatten(){if !matches!(k.to_ascii_lowercase().as_str(),"host"|"content-length"|"content-type"|"accept-encoding"|"content-encoding"|"connection"|"proxy-connection"|"proxy-authorization"|"transfer-encoding"){
            if let Some(s)=v.as_str().or_else(||v.as_array().and_then(|a|a.first()).and_then(Value::as_str)){request=request.header(k.as_str(),s)}
        }}
        let response=request.send().await.map_err(|e|e.without_url().to_string())?;
        if !response.status().is_success(){return Err(format!("回放评论接口返回{}",response.status().as_u16()))}
        let text=response.text().await.map_err(|_|"回放评论读取失败")?;
        let v:Value=serde_json::from_str(&text).map_err(|_|"回放评论未返回有效JSON")?;
        if v["statusCode"].as_i64().is_some_and(|s|s!=200){return Err("回放评论接口登录已失效或返回错误，请重新打开回放".into())}
        let page=v["comments"].as_array().ok_or("回放评论列表缺失")?;
        let items:Vec<Value>=page.iter().filter_map(|c|{let seq=sid(&c["seq"])?;let text=c["comment"].as_str()?;Some(json!({"id":format!("{}-{seq}",r.id),"liveId":r.id,"seq":seq,"nickname":c["name"],"content":text,"ts":num(&c["time"])/1000.0,"offset":(num(&c["time"])/1000.0-r.start as f64).max(0.0)}))}).collect();
        for chunk in items.chunks(100){let a=app.clone();let b=json!({"comments":chunk}).to_string();tokio::task::spawn_blocking(move||crate::store::ingest_batch(&a.db(),&[json!({"url":"https://live.work.weixin.qq.com/nuttle/wecomlive/Comments","body":b,"ts":now(),"source":"wecom-replay"})]).map_err(|e|e.to_string())).await.map_err(|e|e.to_string())??;}
        count=app.db().query_row("SELECT count(*) FROM entities WHERE platform='wechat-miniapp' AND kind='live_comment' AND json_extract(data,'$.live_id')=?1",[&r.id],|row|row.get::<_,i64>(0)).map(|n|n.max(0) as usize).unwrap_or(count+items.len());
        if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_mut(){j.comments=count;}
        if v["has_more"]==false {if let Some(j)=JOB.lock().unwrap_or_else(|p|p.into_inner()).as_mut(){j.comments_complete=true;}return Ok(())}
        // 返回里没有下一页位置：把返回了哪些字段带进报错（直播刚结束、平台还在生成回放时连续三次失败，只有一句话查不了原因）
        let next=match sid(&v["next_time"]){Some(n)=>n,None=>{
            crate::elog!("[nuttle] 回放评论没有下一页位置：本页 {} 条，has_more={}，返回字段 {}",page.len(),v["has_more"],v.as_object().map(|o|o.keys().cloned().collect::<Vec<_>>().join(",")).unwrap_or_default());
            return Err("回放评论还没取到。请在微信里把回放往后拖一下、让它正常播放起来，再点「继续处理」".into())}};
        if !seen.insert(next.clone()) || seen.len()>1000{return Err("回放评论分页没有继续前进，已保留已取得的部分".into())}
        body.set_cursor(&next)?;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
}

async fn process(app:&Shared,r:&Room,asr:&crate::llm::Asr,stop:&Arc<AtomicBool>)->Result<(),String>{
    comments(app,r,stop).await?;
    save_session(app,r).await?;
    let audio=path(&app.data,&r.id,"aac").ok_or("回放编号无效")?;let temp=audio.with_extension("aac.part");
    if audio.is_file(){update(&r.id,"生成回放总结",num(&r.saved["done"]).max(r.duration));save_session(app,r).await?;crate::live::summarize(app,&r.id).await?;cancelled(stop)?;return finish_video(&app.data,&r.id)}
    let video=download(app,r,stop).await?;
    let name=crate::asr_local::MODELS.iter().find(|m|m.id==asr.model).map(|m|m.name).unwrap_or(&asr.model);
    let speech_stage=format!("转写回放口播 · {name}");
    update(&r.id,&speech_stage,0.0);
    let (tx,mut rx)=tokio::sync::mpsc::channel(2);let flag=stop.clone();let t=temp.clone();
    let decoding=tokio::task::spawn_blocking(move||crate::replay_audio::decode(&video,&t,&flag,|p|tx.blocking_send(p).map_err(|_|"回放转写已停止".into())));
    let mut offset=0.0f64;
    let result=async {
        while let Some(pcm)=rx.recv().await{cancelled(stop)?;let secs=pcm.len() as f64/16000.0;let sid=format!("{}-replay-{}",r.id,offset.round() as i64);
            let exists=app.db().query_row("SELECT EXISTS(SELECT 1 FROM entities WHERE platform='wechat-miniapp' AND kind='live_speech' AND id=?1)",[sid],|row|row.get::<_,bool>(0)).unwrap_or(false);
            if !exists {let wav=crate::silk::wav(&pcm);let (text,_)=crate::llm::transcribe(asr,&wav).await?;if !text.trim().is_empty(){crate::live::replay_speech(app,&r.id,r.start+(offset as i64),secs.ceil() as usize,offset,&text)?;}}
            offset+=secs;update(&r.id,&speech_stage,offset);
        }Ok::<(),String>(())
    }.await;
    drop(rx);let decoded=decoding.await.map_err(|e|e.to_string())?;
    if result.is_err() || decoded.is_err(){let _=std::fs::remove_file(&temp);}
    result?;let seconds=decoded?;cancelled(stop)?;
    std::fs::rename(&temp,&audio).map_err(|e|e.to_string())?;
    update(&r.id,"生成回放总结",seconds);save_session(app,r).await?;
    crate::live::summarize(app,&r.id).await?;
    cancelled(stop)?;finish_video(&app.data,&r.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]fn media_delete_and_retention_keep_other_assets(){
        let dir=std::env::temp_dir().join(format!("nuttle-replay-media-{}",hex::encode(crate::carry::random::<8>())));
        let _rm=crate::store::TempDir(dir.clone());let id="wecom-3141592654";
        let a=path(&dir,id,"aac").unwrap();let v=path(&dir,id,"mp4").unwrap();let summary=a.with_extension("summary.txt");
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        let seed=||{std::fs::write(&a,b"audio").unwrap();std::fs::write(&v,b"video").unwrap();std::fs::write(&summary,b"summary").unwrap();};
        seed();assert!(delete_files(&dir,id,Some(&json!(null))).is_err());assert!(a.exists()&&v.exists());
        delete_files(&dir,id,Some(&json!("video"))).unwrap();assert!(!v.exists()&&a.exists()&&summary.exists());
        seed();delete_files(&dir,id,Some(&json!("audio"))).unwrap();assert!(!a.exists()&&v.exists()&&summary.exists());
        seed();retain_video(&dir,id,true).unwrap();assert!(v.exists()&&a.exists());
        retain_video(&dir,id,false).unwrap();assert!(!v.exists()&&a.exists()&&summary.exists());
        retain_video(&dir,id,false).unwrap();seed();delete_files(&dir,id,None).unwrap();assert!(!a.exists()&&!v.exists()&&summary.exists());
    }
    #[test]fn restores_audio_only_and_completed_media_deleted_replay(){
        let dir=std::env::temp_dir().join(format!("nuttle-replay-audio-only-{}",hex::encode(crate::carry::random::<8>())));
        let _rm=crate::store::TempDir(dir.clone());let app:Shared=Arc::new(crate::store::open(dir).unwrap());let id="wecom-3141592655";
        let value=json!({"title":"audio only","replay":{"complete":false,"duration":60}});
        app.db().execute("INSERT INTO entities(platform,kind,id,source,data) VALUES('wechat-miniapp','live',?1,'test',?2)",rusqlite::params![id,value.to_string()]).unwrap();
        assert!(saved_room(&app,id).is_none());let a=path(&app.data,id,"aac").unwrap();std::fs::create_dir_all(a.parent().unwrap()).unwrap();std::fs::write(&a,b"audio").unwrap();
        assert_eq!(saved_room(&app,id).unwrap().title,"audio only");delete_files(&app.data,id,None).unwrap();assert!(saved_room(&app,id).is_none());
        app.db().execute("UPDATE entities SET data=json_set(data,'$.replay.complete',json('true')) WHERE id=?1",[id]).unwrap();
        assert_eq!(saved_room(&app,id).unwrap().saved["complete"],true);
        crate::store::set_setting(&app.db(),"wecom_live","1").unwrap();
        assert!(!crate::live::video_enabled(&app.db()),"默认不保留画面");
        begin(&app,id).unwrap();assert!(!a.exists()&&!path(&app.data,id,"mp4").unwrap().exists());
    }
    #[test]fn hls_playlist_resolves_segments_and_rejects_unsupported(){
        let base=reqwest::Url::parse("https://a.vod2.myqcloud.com/x/y/playlist_eof.m3u8").unwrap();
        let v=hls_segments(&base,"#EXTM3U
#EXT-X-VERSION:3
#EXTINF:6.0,
seg0.ts?e=mpegts
#EXT-X-DISCONTINUITY
#EXTINF:6.0,
../z/seg1.ts
#EXT-X-ENDLIST
").unwrap();
        assert_eq!(v.iter().map(|u|u.as_str()).collect::<Vec<_>>(),["https://a.vod2.myqcloud.com/x/y/seg0.ts?e=mpegts","https://a.vod2.myqcloud.com/x/z/seg1.ts"]);
        assert!(hls_segments(&base,"<html>").is_err());
        assert!(hls_segments(&base,"#EXTM3U
#EXT-X-KEY:METHOD=AES-128,URI=\"k\"
a.ts
").is_err());
        assert!(hls_segments(&base,"#EXTM3U
https://evil.test/a.ts
").is_err());
        assert!(hls_segments(&base,"#EXTM3U
#EXT-X-ENDLIST
").is_err());
    }
    #[test]fn validates_media_paths_and_observed_cursor(){assert!(media_url("https://a.vod2.myqcloud.com/a.mp4"));for u in ["https://127.0.0.1/a.mp4","https://vod2.myqcloud.com.evil.test/a.mp4","http://a.rtxapp.com/a.mp4"]{assert!(!media_url(u));}assert_eq!(cursor(&json!({"time":0,"livingid":"1"})).unwrap(),"time");assert!(cursor(&json!({"timestamp":1,"signature":"x"})).is_err());assert!(path(Path::new("data"),"wecom-../1","mp4").is_none());}
    #[test]fn nested_json_form_pagination_preserves_auth_and_types(){
        let value=json!({"_form":{"req":json!({"head":{"sig":"unchanged"},"body":{"livingid":"123","time":0}}).to_string(),"token":"a+b="}});
        let mut p=RequestBody::new(&value).unwrap();assert_eq!(p.target().unwrap()["livingid"],"123");p.set_cursor("1795003418894").unwrap();
        assert_eq!(p.target().unwrap()["time"],1795003418894u64);let encoded=p.encoded().unwrap();
        assert!(encoded.contains("token=a%2Bb%3D"));let inner:Value=serde_json::from_str(p.root["req"].as_str().unwrap()).unwrap();assert_eq!(inner["head"]["sig"],"unchanged");
        assert!(RequestBody::new(&json!({"a":{"time":0},"b":{"time":1}})).is_err());
    }
    #[test]fn native_beg_time_form_preserves_auth_and_room(){
        let mut p=RequestBody::new(&json!({"_form":{"auth_gid":"group","auth_sid":"session","auth_type":"2","beg_time":"0","livingid":"6697630460235745570","type":"1"}})).unwrap();
        p.set_cursor("1795003418894").unwrap();
        let v=p.target().unwrap();assert_eq!(v["beg_time"],"1795003418894");assert_eq!(v["auth_sid"],"session");assert_eq!(v["livingid"],"6697630460235745570");
        assert!(p.encoded().unwrap().contains("beg_time=1795003418894"));
        assert!(RequestBody::new(&json!({"beg_time":"0","time":"0"})).is_err());
    }
    #[test]fn restores_downloaded_task_and_requires_all_saved_comments(){
        let dir=std::env::temp_dir().join(format!("nuttle-replay-resume-{}",std::process::id()));
        let _rm=crate::store::TempDir(dir.clone());let app:Shared=std::sync::Arc::new(crate::store::open(dir).unwrap());let id="wecom-314159";
        let v=json!({"title":"saved replay","author":"host","start":1000,"end":1060,"replay":{"duration":60,"complete":false,"state":"已暂停","comments_complete":true,"comments":2}});
        app.db().execute("INSERT INTO entities(platform,kind,id,source,data) VALUES('wechat-miniapp','live',?1,'test',?2)",rusqlite::params![id,v.to_string()]).unwrap();
        assert!(saved_room(&app,id).is_none());let p=path(&app.data,id,"mp4").unwrap();std::fs::create_dir_all(p.parent().unwrap()).unwrap();std::fs::write(p,b"cached-media-fixture").unwrap();
        let r=saved_room(&app,id).unwrap();assert_eq!(r.title,"saved replay");assert_eq!(r.start,1000);assert!(cached_comments(&app,&r).is_none());
        for n in 1..=2{app.db().execute("INSERT INTO entities(platform,kind,id,source,data) VALUES('wechat-miniapp','live_comment',?1,'test',?2)",rusqlite::params![format!("{id}-{n}"),json!({"live_id":id}).to_string()]).unwrap();}
        assert_eq!(cached_comments(&app,&r),Some(2));let mut incomplete=r.clone();incomplete.saved["comments_complete"]=json!(false);assert!(cached_comments(&app,&incomplete).is_none());
    }
}
