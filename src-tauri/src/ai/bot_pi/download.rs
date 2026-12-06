//! Pinned component transfer: idle timeout, durable partial file, strict HTTP ranges.
use std::{fs::{self,File,OpenOptions},io::{Read,Write,Seek,SeekFrom},path::{Path,PathBuf},time::Duration};
use serde_json::Value;
use sha2::{Digest,Sha256};

const MAX_ARCHIVE:u64=110*1024*1024;
#[derive(Clone,Copy)]
pub(super) struct Update {pub state:&'static str,pub received:u64,pub total:u64,pub retry:u32}
#[derive(Clone,Copy)]
pub(super) struct Policy {pub idle:Duration,pub connect:Duration,pub attempts:u32,pub backoff:Duration}
impl Default for Policy {
    fn default()->Self{Self{idle:Duration::from_secs(60),connect:Duration::from_secs(20),attempts:20,backoff:Duration::from_secs(1)}}
}
#[cfg(test)]
impl Policy {pub fn fast()->Self{Self{idle:Duration::from_secs(2),connect:Duration::from_millis(100),attempts:2,backoff:Duration::from_millis(1)}}}
fn digest(b:&[u8])->String{hex::encode(Sha256::digest(b))}
pub(super) fn cache_path(root:&Path,pkg:&Value)->PathBuf{
    // Never use a URL, platform string, or remote filename as a filesystem path.
    root.join(format!("{}.part",digest(pkg.to_string().as_bytes())))
}
fn open_cache(path:&Path)->Result<File,String>{
    let mut opts=OpenOptions::new();opts.read(true).write(true);
    if !path.exists(){opts.create_new(true);}
    #[cfg(windows)] {use std::os::windows::fs::OpenOptionsExt;opts.custom_flags(0x00200000);}
    let f=opts.open(path).map_err(|e|format!("无法打开组件下载缓存：{e}"))?;
    let before=fs::symlink_metadata(path).map_err(|e|e.to_string())?;
    let actual=f.metadata().map_err(|e|e.to_string())?;
    if !before.is_file()||before.file_type().is_symlink()||!actual.is_file(){return Err("下载缓存只允许普通独立文件".into())}
    #[cfg(unix)] {
        use std::os::unix::fs::MetadataExt;
        if actual.nlink()!=1||actual.ino()!=before.ino()||actual.dev()!=before.dev(){return Err("下载缓存不能使用链接或替换文件".into())}
    }
    #[cfg(windows)] {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle,BY_HANDLE_FILE_INFORMATION,GetFinalPathNameByHandleW};
        let mut info:BY_HANDLE_FILE_INFORMATION=unsafe{std::mem::zeroed()};
        // Owned open handle and writable buffers remain valid for both calls.
        if unsafe{GetFileInformationByHandle(f.as_raw_handle(),&mut info)}==0{return Err(std::io::Error::last_os_error().to_string())}
        if info.nNumberOfLinks!=1||info.dwFileAttributes&(0x400|0x10)!=0{return Err("下载缓存不能使用硬链接、重解析点或目录".into())}
        let mut buf=vec![0u16;32768];let n=unsafe{GetFinalPathNameByHandleW(f.as_raw_handle(),buf.as_mut_ptr(),buf.len()as u32,0)}as usize;
        if n==0||n>=buf.len()||PathBuf::from(String::from_utf16_lossy(&buf[..n]))!=path{return Err("下载缓存文件路径已改变".into())}
    }
    Ok(f)
}
fn range(value:&str,start:u64,total:u64)->Result<u64,String>{
    let (span,n)=value.strip_prefix("bytes ").and_then(|v|v.split_once('/')).ok_or("下载源的续传范围格式错误")?;
    let(a,b)=span.split_once('-').ok_or("下载源的续传范围格式错误")?;
    let(a,b,n)=(a.parse::<u64>().map_err(|_|"续传起点错误")?,b.parse::<u64>().map_err(|_|"续传终点错误")?,n.parse::<u64>().map_err(|_|"续传总长度错误")?);
    if a!=start||n!=total||b<a||b>=total{return Err("下载源返回了不匹配的续传范围，已保存内容未改动".into())}
    Ok(b+1)
}
pub(super) async fn fetch<F>(root:&Path,pkg:&Value,policy:Policy,report:F)->Result<Vec<u8>,String>
where F:Fn(Update)->Result<(),String>+Send+Sync {
    let expected=pkg["size"].as_u64().filter(|n|*n>0&&*n<=MAX_ARCHIVE).ok_or("运行包下载大小超过限制或缺失")?;
    let url=pkg["url"].as_str().ok_or("运行包下载地址缺失")?;
    let hash=pkg["sha256"].as_str().ok_or("运行包SHA256缺失")?.to_owned();
    fs::create_dir_all(root).map_err(|e|e.to_string())?;
    let root=root.canonicalize().map_err(|e|e.to_string())?;
    let path=cache_path(&root,pkg);let mut file=open_cache(&path)?;
    let mut have=file.metadata().map_err(|e|e.to_string())?.len();
    if have>expected{file.set_len(0).map_err(|e|e.to_string())?;have=0;}
    file.seek(SeekFrom::Start(have)).map_err(|e|e.to_string())?;
    report(Update{state:"downloading",received:have,total:expected,retry:0})?;
    // No whole-transfer timeout: a healthy slow transfer can take as long as needed.
    let client=reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
        .connect_timeout(policy.connect).read_timeout(policy.idle).build().map_err(|e|e.to_string())?;
    let mut failures=0u32;
    while have<expected {
        let mut request=client.get(url).header("accept-encoding","identity");
        if have>0 {request=request.header("range",format!("bytes={have}-"));}
        let mut reason="下载连接中断".to_owned();
        match request.send().await {
            Ok(mut res) if matches!(res.status().as_u16(),200|206)=>{
                if res.headers().get("content-encoding").is_some_and(|v|v.as_bytes()!=b"identity") {
                    return Err("下载源返回压缩编码，不能安全续传；已保存内容保留".into());
                }
                let end=if res.status().as_u16()==206 {
                    range(res.headers().get("content-range").and_then(|v|v.to_str().ok()).ok_or("下载源未提供续传范围")?,have,expected)?
                }else{
                    if res.content_length().is_some_and(|n|n!=expected){return Err("运行包下载长度与固定清单不符".into())}
                    // A server ignoring Range sent a whole file. Never append it to a prefix.
                    if have>0{file.set_len(0).map_err(|e|e.to_string())?;file.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;have=0;}
                    expected
                };
                if res.content_length().is_some_and(|n|n!=end-have){return Err("下载源的续传长度不匹配，已保存内容保留".into())}
                report(Update{state:"downloading",received:have,total:expected,retry:0})?;
                loop {
                    match res.chunk().await {
                        Ok(Some(chunk))=>{
                            if have.saturating_add(chunk.len()as u64)>end{return Err("运行包下载超过声明范围，未启用".into())}
                            file.write_all(&chunk).map_err(|e|format!("组件下载缓存写入失败：{e}"))?;
                            have+=chunk.len()as u64;
                            if !chunk.is_empty(){failures=0;}
                            report(Update{state:"downloading",received:have,total:expected,retry:0})?;
                        }
                        Ok(None)=>{reason="下载连接提前结束".into();break;}
                        Err(e)=>{reason=if e.is_timeout(){"长时间未收到新数据，重新连接"}else{"下载连接中断，重新连接"}.into();break;}
                    }
                }
                file.flush().map_err(|e|e.to_string())?;
                if have==expected{break;}
            }
            Ok(res)=>{
                let code=res.status().as_u16();
                if !matches!(code,408|429|500..=599){return Err(format!("运行包下载失败：HTTP {code}；已下载内容保留"))}
                reason=format!("下载源暂不可用（HTTP {code}）");
            }
            Err(e)=>{reason=if e.is_timeout(){"下载连接超时"}else{"无法连接组件下载源"}.into();}
        }
        failures=failures.saturating_add(1);
        if failures>=policy.attempts{return Err(format!("{reason}；多次重连未恢复，已保存 {:.1} MB，重试将继续下载",have as f64/1_000_000.0))}
        report(Update{state:"retrying",received:have,total:expected,retry:failures})?;
        let multiplier=1u32<<failures.saturating_sub(1).min(5);
        tokio::time::sleep((policy.backoff*multiplier).min(Duration::from_secs(30))).await;
    }
    file.flush().map_err(|e|e.to_string())?;
    report(Update{state:"verifying",received:have,total:expected,retry:0})?;
    let result=tokio::task::spawn_blocking(move||{
        file.seek(SeekFrom::Start(0)).map_err(|e|e.to_string())?;
        let mut data=Vec::with_capacity(expected as usize);
        (&mut file).take(expected+1).read_to_end(&mut data).map_err(|e|e.to_string())?;
        if data.len()as u64!=expected||digest(&data)!=hash {
            file.set_len(0).map_err(|e|e.to_string())?;
            return Err("运行包SHA256或大小校验失败，损坏缓存已清除，未启用".to_owned());
        }
        Ok(data)
    }).await.map_err(|e|e.to_string())?;
    if result.is_err(){report(Update{state:"verifying",received:0,total:expected,retry:0})?;}
    result
}

#[cfg(test)]
mod transfer_tests {
    use super::*;
    use std::sync::{Arc,Mutex,atomic::{AtomicUsize,Ordering}};
    use axum::{Router,routing::get,body::Body,http::{HeaderMap,Response,StatusCode}};
    struct Temp(PathBuf);
    impl Drop for Temp{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
    fn temp()->Temp{let p=std::env::temp_dir().join(format!("nuttle-transfer-{}-{}",std::process::id(),hex::encode(crate_random())));fs::create_dir(&p).unwrap();Temp(p)}
    fn crate_random()->[u8;16]{use std::time::{SystemTime,UNIX_EPOCH};SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos().to_le_bytes()}
    fn policy()->Policy{Policy{idle:Duration::from_millis(100),connect:Duration::from_secs(1),attempts:3,backoff:Duration::from_millis(1)}}
    struct Source{pkg:Value,hits:Arc<AtomicUsize>,ranges:Arc<Mutex<Vec<u64>>>,mode:Arc<AtomicUsize>,task:tokio::task::JoinHandle<()>}
    impl Drop for Source{fn drop(&mut self){self.task.abort();}}
    // Modes: 0 range source; 1 first body interrupted; 2 first body stalls;
    // 3 ignore Range; 4 wrong range; 5 always 503; 6 slow healthy;
    // 7 compressed; 8 416; 9 wrong total; 10 short body once.
    async fn source(bytes:Vec<u8>,mode:usize)->Source{
        let hits=Arc::new(AtomicUsize::new(0));let ranges=Arc::new(Mutex::new(vec![]));let flag=Arc::new(AtomicUsize::new(mode));
        let(h,r,m)=(hits.clone(),ranges.clone(),flag.clone());let data=bytes.clone();
        let app=Router::new().route("/file",get(move|headers:HeaderMap|{
            let(h,r,m,data)=(h.clone(),r.clone(),m.clone(),data.clone());
            async move {
                let index=h.fetch_add(1,Ordering::SeqCst);let mode=m.load(Ordering::SeqCst);
                let offset=headers.get("range").and_then(|x|x.to_str().ok()).and_then(|s|s.strip_prefix("bytes=")).and_then(|s|s.strip_suffix('-')).and_then(|s|s.parse::<u64>().ok()).unwrap_or(0);
                r.lock().unwrap().push(offset);
                if mode==5{return Response::builder().status(503).body(Body::empty()).unwrap()}
                if mode==8{return Response::builder().status(416).body(Body::empty()).unwrap()}
                let start=if mode==3{0}else{offset as usize};let start=start.min(data.len());let body=data[start..].to_vec();
                let mut response=Response::builder().status(if start>0||mode==4||mode==9{StatusCode::PARTIAL_CONTENT}else{StatusCode::OK});
                if start>0||mode==4||mode==9 {
                    response=response.header("content-range",format!("bytes {}-{}/{}",if mode==4{start+1}else{start},data.len()-1,if mode==9{data.len()+1}else{data.len()}));
                }
                if mode==7{response=response.header("content-encoding","gzip");}
                response=response.header("content-length",body.len());
                let b=if index==0&&matches!(mode,1|2|10){
                    let prefix=body[..512.min(body.len())].to_vec();
                    Body::from_stream(futures_util::stream::unfold((prefix,0),move|(prefix,n)|async move{
                        if n==0{Some((Ok::<_,std::io::Error>(prefix.clone()),(prefix,1)))}
                        else if n==1{
                            tokio::time::sleep(Duration::from_millis(if mode==2{400}else{25})).await;
                            if mode==10{None}else{Some((Err(std::io::Error::other("fixture interruption")),(prefix,2)))}
                        }else{None}
                    }))
                }else if mode==6{
                    let chunks=body.chunks(128).map(|b|b.to_vec()).collect::<Vec<_>>();
                    Body::from_stream(futures_util::stream::unfold((chunks,0),|(chunks,n)|async move{
                        if n>=chunks.len(){None}else{tokio::time::sleep(Duration::from_millis(30)).await;Some((Ok::<_,std::io::Error>(chunks[n].clone()),(chunks,n+1)))}
                    }))
                }else{Body::from(body)};
                response.body(b).unwrap()
            }
        }));
        let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let addr=listener.local_addr().unwrap();
        let task=tokio::spawn(async move{axum::serve(listener,app).await.unwrap()});
        Source{pkg:serde_json::json!({"url":format!("http://{addr}/file"),"size":bytes.len(),"sha256":digest(&bytes)}),hits,ranges,mode:flag,task}
    }
    fn seed(root:&Path,pkg:&Value,bytes:&[u8]){fs::write(cache_path(root,pkg),bytes).unwrap();}
    #[tokio::test]
    async fn healthy_slow_stream_outlives_idle_window_without_total_timeout(){
        let t=temp();let bytes=vec![9;2048];let s=source(bytes.clone(),6).await;let started=std::time::Instant::now();
        assert_eq!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.unwrap(),bytes);
        assert!(started.elapsed()>policy().idle*3);assert_eq!(s.hits.load(Ordering::SeqCst),1);
    }
    async fn recovery(mode:usize){
        let t=temp();let bytes=vec![4;4096];let s=source(bytes.clone(),mode).await;let events=Mutex::new(vec![]);
        let got=fetch(&t.0,&s.pkg,policy(),|e|{events.lock().unwrap().push(e);Ok(())}).await.unwrap();
        assert_eq!(got,bytes);assert_eq!(s.ranges.lock().unwrap().as_slice(),&[0,512]);
        assert!(events.lock().unwrap().iter().any(|e|e.state=="retrying"&&e.received==512));
    }
    #[tokio::test]async fn connection_interruption_resumes_exact_saved_offset(){recovery(1).await}
    #[tokio::test]async fn idle_timeout_resumes_exact_saved_offset(){recovery(2).await}
    #[tokio::test]async fn premature_end_resumes_exact_saved_offset(){recovery(10).await}
    #[tokio::test]
    async fn persisted_partial_file_resumes_on_a_new_invocation(){
        let t=temp();let bytes=vec![8;4096];let s=source(bytes.clone(),0).await;seed(&t.0,&s.pkg,&bytes[..768]);
        assert_eq!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.unwrap(),bytes);
        assert_eq!(s.ranges.lock().unwrap().as_slice(),&[768]);
    }
    #[tokio::test]
    async fn complete_verified_cache_needs_no_network_request(){
        let t=temp();let bytes=vec![8;1024];let s=source(bytes.clone(),5).await;seed(&t.0,&s.pkg,&bytes);
        assert_eq!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.unwrap(),bytes);assert_eq!(s.hits.load(Ordering::SeqCst),0);
    }
    #[tokio::test]
    async fn ignored_range_replaces_prefix_instead_of_appending_duplicate_bytes(){
        let t=temp();let bytes=vec![3;4096];let s=source(bytes.clone(),3).await;seed(&t.0,&s.pkg,&bytes[..512]);
        assert_eq!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.unwrap(),bytes);assert_eq!(fs::metadata(cache_path(&t.0,&s.pkg)).unwrap().len(),4096);
    }
    #[tokio::test]
    async fn wrong_ranges_and_encoding_are_rejected_without_touching_saved_bytes(){
        for mode in [4,7,8,9]{let t=temp();let bytes=vec![2;2048];let s=source(bytes.clone(),mode).await;seed(&t.0,&s.pkg,&bytes[..512]);
            assert!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.is_err());assert_eq!(fs::read(cache_path(&t.0,&s.pkg)).unwrap(),bytes[..512]);}
    }
    #[tokio::test]
    async fn retry_limit_preserves_prefix_and_later_retry_continues(){
        let t=temp();let bytes=vec![1;2048];let s=source(bytes.clone(),5).await;seed(&t.0,&s.pkg,&bytes[..512]);
        assert!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.unwrap_err().contains("已保存"));assert_eq!(s.hits.load(Ordering::SeqCst),3);
        assert_eq!(fs::metadata(cache_path(&t.0,&s.pkg)).unwrap().len(),512);s.mode.store(0,Ordering::SeqCst);
        assert_eq!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.unwrap(),bytes);assert_eq!(s.ranges.lock().unwrap().last(),Some(&512));
    }
    #[tokio::test]
    async fn corrupted_complete_cache_is_cleared_and_never_accepted(){
        let t=temp();let s=source(vec![1;1024],0).await;seed(&t.0,&s.pkg,&vec![2;1024]);
        assert!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.unwrap_err().contains("SHA256"));assert_eq!(fs::metadata(cache_path(&t.0,&s.pkg)).unwrap().len(),0);
    }
    #[tokio::test]
    async fn hard_link_cache_is_rejected_without_writing_the_other_name(){
        let t=temp();let s=source(vec![1;1024],0).await;let original=t.0.join("original");fs::write(&original,b"keep").unwrap();fs::hard_link(&original,cache_path(&t.0,&s.pkg)).unwrap();
        assert!(fetch(&t.0,&s.pkg,policy(),|_|Ok(())).await.is_err());assert_eq!(fs::read(original).unwrap(),b"keep");
    }
    #[test]
    fn content_range_parser_rejects_wrong_offsets_totals_and_overflows(){
        assert_eq!(range("bytes 20-99/100",20,100).unwrap(),100);
        for s in ["bytes 0-99/100","bytes 20-100/100","bytes 20-99/101","bytes */100","bytes 30-20/100","bytes 20-18446744073709551615/100"]{assert!(range(s,20,100).is_err());}
    }
    #[tokio::test]
    #[ignore="explicit full official transfer; writes only the configured pinned public component cache"]
    async fn official_whole_package_real_network_and_hash(){
        let root=PathBuf::from(std::env::var("NUTTLE_PI_NODE_CACHE").expect("explicit cache path required"));
        let packages:Value=serde_json::from_str(include_str!("node-lock.json")).unwrap();let pkg=&packages["win-x64"];
        let last=Mutex::new((String::new(),0u64));let started=std::time::Instant::now();
        let data=fetch(&root,pkg,Policy::default(),|u|{
            let mut prev=last.lock().unwrap();let bucket=u.received/2_000_000;
            if prev.0!=u.state||prev.1!=bucket{println!("TRANSFER {} {}/{} retry={} elapsed={:.1}s",u.state,u.received,u.total,u.retry,started.elapsed().as_secs_f64());*prev=(u.state.into(),bucket);}
            Ok(())
        }).await.unwrap();
        assert_eq!(data.len()as u64,pkg["size"].as_u64().unwrap());assert_eq!(digest(&data),pkg["sha256"].as_str().unwrap());
        println!("OFFICIAL COMPLETE sha256={} bytes={} elapsed={:.1}s",digest(&data),data.len(),started.elapsed().as_secs_f64());
    }
}
