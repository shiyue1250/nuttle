//! Locked Pi SDK + managed Node, with one observable installation job.
use std::{path::{Path,PathBuf},sync::{Mutex,OnceLock},collections::HashMap};
use serde_json::{json,Value};
use crate::store::Shared;
pub const VERSION:&str="1.12.0";
static INSTALL:tokio::sync::Mutex<()>=tokio::sync::Mutex::const_new(());
static VERIFIED:OnceLock<Mutex<HashMap<PathBuf,String>>>=OnceLock::new();
fn verified()->&'static Mutex<HashMap<PathBuf,String>>{VERIFIED.get_or_init(Default::default)}
/// 模型自己的上下文长度：读 Pi 自带的模型目录
/// （pi-ai providers/data/*.json，如 deepseek-flash / deepseek-v4-pro = 1000000），按模型名取最大的 contextWindow；目录里没有的用 fallback
pub fn context_window(app:&Shared,model:&str,fallback:usize)->usize{
    static CACHE:OnceLock<Mutex<HashMap<String,usize>>>=OnceLock::new();
    let key=model.rsplit('/').next().unwrap_or(model).to_owned();if key.is_empty(){return fallback}
    if let Some(v)=CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e|e.into_inner()).get(&key){return *v}
    fn walk(v:&Value,id:&str,best:&mut usize){match v{Value::Object(m)=>{if m.get("id").and_then(Value::as_str)==Some(id){if let Some(n)=m.get("contextWindow").and_then(Value::as_u64){*best=(*best).max(n as usize)}}for x in m.values(){walk(x,id,best)}},Value::Array(a)=>for x in a{walk(x,id,best)},_=>{}}}
    let mut best=0;
    if let Ok(entries)=std::fs::read_dir(directory(app).join("node_modules/@earendil-works/pi-ai/dist/providers/data")){
        for e in entries.flatten(){if e.path().extension().is_some_and(|x|x=="json"){if let Ok(v)=std::fs::read(e.path()).map_err(|_|()).and_then(|b|serde_json::from_slice::<Value>(&b).map_err(|_|())){walk(&v,&key,&mut best)}}}
    }
    let n=if best>0{best}else{fallback};
    // ponytail: 目录读不到时（SDK 未装好）不缓存，装好后下次再查
    if best>0{CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e|e.into_inner()).insert(key,n);}
    n
}
fn marker(root:&Path)->Result<String,String>{let bytes=super::files::secure_read(&root.join("installed.json"),8*1024*1024)?;let adapter=super::files::secure_read(&root.join("adapter.mjs"),1024*1024)?;if super::files::digest(&adapter)!=super::files::digest(include_bytes!("../../../pi-runtime/adapter.mjs")){return Err("Pi适配器已改变".into())}Ok(super::files::digest(&bytes))}
static STATES:OnceLock<Mutex<HashMap<PathBuf,Value>>>=OnceLock::new();
fn states()->&'static Mutex<HashMap<PathBuf,Value>>{STATES.get_or_init(Default::default)}
pub fn platform()->Result<&'static str,String>{match (std::env::consts::OS,std::env::consts::ARCH){("windows","x86_64")=>Ok("win-x64"),("macos","aarch64")=>Ok("darwin-arm64"),("macos","x86_64")=>Ok("darwin-x64"),("linux","aarch64")=>Ok("linux-arm64"),("linux","x86_64")=>Ok("linux-x64"),_=>Err("当前平台尚无已验证Pi运行组件".into())}}
pub fn work_root(app:&Shared)->Result<PathBuf,String>{
    work_root_at(&app.data)
}
pub fn work_root_at(data:&Path)->Result<PathBuf,String>{
    #[cfg(windows)]{
        let base=PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("未找到本机应用数据目录")?).join("Nuttle/pi");
        // 目录名取自数据目录的路径，并记在数据目录里（pi/work-root）：数据目录换了位置（挪盘、重装到别处）仍用原来那份，
        // 否则 node、Pi 的会话与凭据都留在旧名字下，Pi 变成「未准备」
        let tag=data.join("pi/work-root");
        if let Ok(s)=std::fs::read_to_string(&tag){let s=s.trim();if s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit())&&base.join(s).is_dir(){return Ok(base.join(s))}}
        let name=super::files::digest(data.to_string_lossy().as_bytes());
        if !tag.exists()&&data.join("pi").is_dir(){let _=std::fs::write(&tag,&name);}
        return Ok(base.join(name))
    }
    #[cfg(not(windows))]Ok(data.join("pi"))
}
pub fn installed_at(data:&Path)->bool{
    data.join("pi/runtime").join(VERSION).join("installed.json").is_file()
        && work_root_at(data).and_then(|p|Ok(super::node_toolchain::bin(&p.join("toolchains/node-v22.23.2").join(platform()?)).join(if cfg!(windows){"node.exe"}else{"node"}))).is_ok_and(|p|p.is_file())
}
pub fn directory(app:&Shared)->PathBuf{app.data.join("pi/runtime").join(VERSION)}
/// Pi 自带的模型目录（各服务商的模型条目），按数据目录找
pub fn catalog_at(data:&Path)->PathBuf{data.join("pi/runtime").join(VERSION).join("node_modules/@earendil-works/pi-ai/dist/providers/data")}
pub fn node(app:&Shared)->Result<PathBuf,String>{Ok(super::node_toolchain::bin(&super::node_toolchain::root(app)?).join(if cfg!(windows){"node.exe"}else{"node"}))}
pub fn enabled(_app:&Shared)->bool{true}
pub(super) fn safe_relative(s:&str)->bool{!s.is_empty()&&!s.contains(['\\',':','\0'])&&!s.starts_with('/')&&s.split('/').all(|s|!s.is_empty()&&s!="."&&s!="..")}
fn update(app:&Shared,state:&str,error:&str,received:u64,total:u64){states().lock().unwrap_or_else(|e|e.into_inner()).insert(app.data.clone(),json!({"state":state,"error":error,"received":received,"total":total,"updated":crate::store::now()}));}
pub fn status(app:&Shared)->Value{
    let sdk_installed=directory(app).join("installed.json").is_file();
    let node_installed=node(app).is_ok_and(|p|p.is_file());let installed=sdk_installed&&node_installed;
    let p=states().lock().unwrap_or_else(|e|e.into_inner()).get(&app.data).cloned().unwrap_or_else(||json!({"state":if installed{"ready"}else{"idle"},"error":"","received":0,"total":0}));
    let node_version=super::node_toolchain::root(app).ok().and_then(|p|p.parent().and_then(|p|p.file_name()).map(|v|v.to_string_lossy().trim_start_matches("node-v").to_string()));
    json!({"engine":"pi","version":VERSION,"installed":installed,"installation":p,"scope":"main-and-tasks","components":[{"id":"pi-sdk","name":"Pi coding-agent SDK","version":VERSION,"installed":sdk_installed},{"id":"node","name":"Node.js","version":node_version,"installed":node_installed}]})
}
pub async fn select(app:&Shared,engine:&str)->Result<Value,String>{
    if engine!="pi"{return Err("Bot仅使用Pi，请刷新页面后重试".into())}
    if !matches!(status(app)["installation"]["state"].as_str(),Some("checking"|"downloading"|"retrying"|"installing"|"verifying")){
        update(app,"checking","",0,0);let a=app.clone();tokio::spawn(async move{let _=ensure(&a).await;});
    }Ok(status(app))
}
fn verify(root:&Path)->Result<(),String>{
    let v:Value=serde_json::from_slice(&std::fs::read(root.join("installed.json")).map_err(|_|"Pi尚未准备")?).map_err(|e|e.to_string())?;
    if v["version"]!=VERSION||v["lock"]!=super::files::digest(include_bytes!("../../../pi-runtime/package-lock.json")){return Err("Pi版本登记不匹配".into())}
    let rows=v["files"].as_object().filter(|x|x.len()>100).ok_or("Pi运行包清单不完整")?;
    if rows.get("adapter.mjs").and_then(Value::as_str)!=Some(super::files::digest(include_bytes!("../../../pi-runtime/adapter.mjs")).as_str()){return Err("Pi适配器已更新，需要重新准备组件".into())}
    for (rel,hash) in rows{
        if !safe_relative(rel){return Err("Pi清单路径无效".into())}
        let data=super::files::secure_read(&root.join(rel),160*1024*1024)?;
        if super::files::digest(&data)!=hash.as_str().unwrap_or(""){return Err(format!("Pi组件校验失败：{rel}"))}
    }Ok(())
}
fn hashes(root:&Path,dir:&Path,map:&mut serde_json::Map<String,Value>)->Result<(),String>{
    for e in std::fs::read_dir(dir).map_err(|e|e.to_string())?{
        let e=e.map_err(|e|e.to_string())?;let t=e.file_type().map_err(|e|e.to_string())?;
        if t.is_symlink(){return Err("Pi运行包不能包含链接".into())}
        if t.is_dir(){hashes(root,&e.path(),map)?}else{
            let rel=e.path().strip_prefix(root).map_err(|e|e.to_string())?.to_string_lossy().replace('\\',"/");
            // npm .bin uses executable shims/symlinks on Unix, never used by the SDK.
            if rel.contains("/.bin/"){continue}
            map.insert(rel,json!(super::files::digest(&std::fs::read(e.path()).map_err(|e|e.to_string())?)));
        }
    }Ok(())
}
// The SDK can follow the data directory to a new Windows profile without
// the separately installed toolchain. A cached SDK alone cannot run a chat.
fn runtime_ready(app: &Shared, root: &Path) -> bool {
    if !node(app).is_ok_and(|path| path.is_file()) {
        return false;
    }
    let Ok(signature) = marker(root) else { return false };
    verified().lock().unwrap_or_else(|e| e.into_inner()).get(root) == Some(&signature)
}

pub async fn ensure(app: &Shared) -> Result<(), String> {
    let root = directory(app);
    if runtime_ready(app, &root) {
        update(app, "ready", "", 0, 0);
        return Ok(());
    }
    let _slot = INSTALL.lock().await;
    // Record cancellation while we still own the slot. A dropped HTTP request
    // must not leave later callers polling a job that no longer exists.
    track_setup(app, prepare(app, root)).await
}

async fn track_setup(
    app: &Shared,
    task: impl std::future::Future<Output = Result<(), String>>,
) -> Result<(), String> {
    struct Setup<'a>(Option<&'a Shared>);
    impl Drop for Setup<'_> {
        fn drop(&mut self) {
            if let Some(app) = self.0.take() {
                update(app, "failed", "Pi 组件准备已中断，请重试", 0, 0);
            }
        }
    }
    let mut guard = Setup(Some(app));
    update(app, "checking", "", 0, 0);
    let result = task.await;
    match &result {
        Ok(()) => update(app, "ready", "", 0, 0),
        Err(error) => update(app, "failed", error, 0, 0),
    }
    guard.0 = None;
    result
}

async fn prepare(app: &Shared, root: PathBuf) -> Result<(), String> {
    let check = root.clone();
    let mut logical=app.data.clone();let mut resolved=app.data.canonicalize().map_err(|e|e.to_string())?;
    for part in ["pi","runtime",VERSION]{logical.push(part);resolved.push(part);if let Ok(meta)=std::fs::symlink_metadata(&logical){
        #[cfg(windows)]{use std::os::windows::fs::MetadataExt;if meta.file_attributes()&0x400!=0{return Err("Pi运行目录不能是重解析点".into())}}
        if !meta.is_dir()||meta.file_type().is_symlink()||logical.canonicalize().map_err(|e|e.to_string())?!=resolved{return Err("Pi运行目录已改变".into())}
    }}
    // Another caller might have finished while this one waited for the lock.
    if runtime_ready(app, &root) {
        return Ok(());
    }
    let verified_on_disk = tokio::task::spawn_blocking(move || {
        refresh_adapter(&check)?;
        verify(&check)
    }).await.map_err(|e| e.to_string())?;
    if verified_on_disk.is_err() {
        install(app, &root).await?;
    } else if !node(app)?.is_file() {
        // Keep the verified package, settings and drafts. Only repair the missing component.
        ensure_node(app).await?;
    }
    if !node(app)?.is_file() {
        return Err("Node 运行组件尚未就绪，请重试".into());
    }
    if let Ok(signature) = marker(&root) {
        verified().lock().unwrap_or_else(|e| e.into_inner()).insert(root, signature);
    }
    Ok(())
}
pub fn prewarm(app: &Shared) {
    if installed_at(&app.data) {
        update(app, "checking", "", 0, 0);
        let a = app.clone();
        tokio::spawn(async move { let _ = ensure(&a).await; });
    }
}
/// 换下来的引擎目录：比现在低的版本，还有没装完的、校验不过换下来的（名字是 1.12.stage-…、1.9.invalid-…）。
/// 比现在高的不算，可能是更新的囤囤鼠装的
fn retired(name: &str) -> bool {
    let part = name.split_once(".stage-").or_else(|| name.split_once(".invalid-")).map(|(v, _)| format!("{v}.0"));
    let semver = crate::registry::semver;
    semver(part.as_deref().unwrap_or(name)).zip(semver(VERSION)).is_some_and(|(v, now)| v < now || (part.is_some() && v == now))
}
/// 新引擎做成一件事以后，后台删掉换下来的。每次运行只做一遍；没删掉的（Windows 上文件还被占着）下次启动再删
pub fn remove_retired(app: &Shared) {
    static DONE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    // 正在装就先不动
    let Ok(slot) = INSTALL.try_lock() else { return };
    {
        let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
        if done.contains(&app.data) { return }
        done.push(app.data.clone());
    }
    let dir = app.data.join("pi/runtime");
    tokio::task::spawn_blocking(move || { let _slot = slot; sweep(&dir) });
}
fn sweep(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // 链接不算目录，不会跟进去删
        if !retired(&name) || !e.file_type().is_ok_and(|t| t.is_dir()) { continue }
        match std::fs::remove_dir_all(e.path()) {
            Ok(()) => crate::slog!("[nuttle] 旧版 Pi 已删：{name}"),
            Err(error) => crate::elog!("[nuttle] 旧版 Pi 没删掉，下次启动再删：{name}：{error}"),
        }
    }
}
fn refresh_adapter(root:&Path)->Result<(),String>{
    let marker=root.join("installed.json");let mut value:Value=serde_json::from_slice(&super::files::secure_read(&marker,8*1024*1024)?).map_err(|e|e.to_string())?;
    if value["version"]!=VERSION||value["lock"]!=super::files::digest(include_bytes!("../../../pi-runtime/package-lock.json")){return Err("SDK锁文件不匹配".into())}
    let next=super::files::digest(include_bytes!("../../../pi-runtime/adapter.mjs"));if value["files"]["adapter.mjs"]==next{return Ok(())}
    let rows=value["files"].as_object().filter(|m|m.len()>100).ok_or("SDK清单不完整")?;
    // The bundled host adapter changed, not the SDK. Verify every existing file
    // before replacing only this trusted bundled file; no npm install/download.
    for(rel,hash)in rows{if !safe_relative(rel){return Err("SDK路径无效".into())}let actual=super::files::digest(&super::files::secure_read(&root.join(rel),160*1024*1024)?);if actual!=hash.as_str().unwrap_or("")&&!(rel=="adapter.mjs"&&actual==next){return Err("现有SDK校验失败，未进行适配器更新".into())}}
    let suffix=hex::encode(crate::carry::random::<8>());let adapter_tmp=root.join(format!("adapter-{suffix}.tmp"));let marker_tmp=root.join(format!("marker-{suffix}.tmp"));
    let result=(||{super::private_write(&adapter_tmp,include_bytes!("../../../pi-runtime/adapter.mjs"))?;std::fs::rename(&adapter_tmp,root.join("adapter.mjs")).map_err(|e|e.to_string())?;value["files"]["adapter.mjs"]=json!(next);super::private_write(&marker_tmp,value.to_string().as_bytes())?;std::fs::rename(&marker_tmp,&marker).map_err(|e|e.to_string())?;Ok(())})();
    if adapter_tmp.exists(){let _=std::fs::remove_file(adapter_tmp);}if marker_tmp.exists(){let _=std::fs::remove_file(marker_tmp);}result
}
async fn ensure_node(app: &Shared) -> Result<PathBuf, String> {
    let owner = app.clone();
    super::node_toolchain::ensure(app, move |p| {
        update(&owner, p.state, "", p.received, p.total);
        Ok(())
    }).await
}

async fn install(app:&Shared,root:&Path)->Result<(),String>{
    let node_root = ensure_node(app).await?;
    let stage=root.with_extension(format!("stage-{}",hex::encode(crate::carry::random::<8>())));std::fs::create_dir_all(&stage).map_err(|e|e.to_string())?;
    for (name,bytes) in [("package.json",include_bytes!("../../../pi-runtime/package.json").as_slice()),("package-lock.json",include_bytes!("../../../pi-runtime/package-lock.json").as_slice()),("adapter.mjs",include_bytes!("../../../pi-runtime/adapter.mjs").as_slice())]{super::private_write(&stage.join(name),bytes)?;}
    update(app,"installing","",0,0);
    let executable=super::node_toolchain::bin(&node_root).join(if cfg!(windows){"node.exe"}else{"node"});
    let cli=node_root.join(if cfg!(windows){"node_modules/npm/bin/npm-cli.js"}else{"lib/node_modules/npm/bin/npm-cli.js"});
    let mut c=tokio::process::Command::new(executable);c.env_clear();
    for k in ["SystemRoot","WINDIR","TEMP","TMP","PATH","ProgramFiles","LANG"]{if let Some(v)=std::env::var_os(k){c.env(k,v);}}
    for n in ["empty.npmrc","empty-global.npmrc"]{super::private_write(&stage.join(n),b"")?;}
    c.arg(cli).args(["ci","--ignore-scripts","--omit=dev","--no-audit","--no-fund","--bin-links=false","--registry=https://registry.npmjs.org"])
        .current_dir(&stage).env("NPM_CONFIG_USERCONFIG",stage.join("empty.npmrc")).env("NPM_CONFIG_GLOBALCONFIG",stage.join("empty-global.npmrc"))
        .env("NPM_CONFIG_CACHE",work_root(app)?.join("npm-cache")).env("HOME",&stage).env("USERPROFILE",&stage)
        .stdin(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]c.creation_flags(0x08000000);
    let output = tokio::time::timeout(std::time::Duration::from_secs(600), c.output())
        .await.map_err(|_| "Pi 依赖安装超时，请检查网络后重试")?
        .map_err(|e| format!("Pi依赖准备失败：{e}"))?;
    if !output.status.success(){return Err(format!("Pi依赖安装失败：{}",String::from_utf8_lossy(&output.stderr).chars().take(1200).collect::<String>()))}
    update(app,"verifying","",0,0);let st=stage.clone();
    tokio::task::spawn_blocking(move||{let mut map=serde_json::Map::new();hashes(&st,&st,&mut map)?;super::private_write(&st.join("installed.json"),json!({"version":VERSION,"lock":super::files::digest(include_bytes!("../../../pi-runtime/package-lock.json")),"files":map}).to_string().as_bytes())}).await.map_err(|e|e.to_string())??;
    if root.exists(){let retired=root.with_extension(format!("invalid-{}",hex::encode(crate::carry::random::<8>())));std::fs::rename(root,retired).map_err(|e|e.to_string())?;}
    std::fs::rename(&stage,root).map_err(|e|e.to_string())?;Ok(())
}

#[cfg(test)] pub(crate) fn seed_test_runtime(app:&Shared,sdk:&Path,node_source:&Path)->Result<(),String>{
    fn copy(src:&Path,dst:&Path)->Result<(),String>{std::fs::create_dir_all(dst).map_err(|e|e.to_string())?;for e in std::fs::read_dir(src).map_err(|e|e.to_string())?{let e=e.map_err(|e|e.to_string())?;if e.file_name()==".bin"{continue}let p=dst.join(e.file_name());if e.file_type().map_err(|e|e.to_string())?.is_dir(){copy(&e.path(),&p)?}else{std::fs::copy(e.path(),p).map_err(|e|e.to_string())?;}}Ok(())}
    let root=directory(app);std::fs::create_dir_all(&root).map_err(|e|e.to_string())?;
    copy(&sdk.join("node_modules"),&root.join("node_modules"))?;
    super::private_write(&root.join("adapter.mjs"),include_bytes!("../../../pi-runtime/adapter.mjs"))?;
    let mut map=serde_json::Map::new();hashes(&root,&root,&mut map)?;
    super::private_write(&root.join("installed.json"),json!({"version":VERSION,"lock":super::files::digest(include_bytes!("../../../pi-runtime/package-lock.json")),"files":map}).to_string().as_bytes())?;
    let node=node(app)?;std::fs::create_dir_all(node.parent().ok_or("node parent")?).map_err(|e|e.to_string())?;std::fs::copy(node_source,node).map_err(|e|e.to_string())?;Ok(())
}

#[cfg(test)]
mod setup_tests {
    use super::*;
    use crate::store;

    #[test]
    fn sdk_cache_does_not_hide_a_missing_runtime() {
        let dir = std::env::temp_dir().join(format!("nuttle-sdk-cache-{}", hex::encode(crate::carry::random::<8>())));
        let _data = store::TempDir(dir.clone());
        let app = std::sync::Arc::new(store::open(dir).unwrap());
        let managed = work_root(&app).unwrap();
        assert!(!managed.exists() || managed == app.data.join("pi"));
        let _work = store::TempDir(managed);
        let root = directory(&app);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("installed.json"), b"{}").unwrap();
        std::fs::write(root.join("adapter.mjs"), include_bytes!("../../../pi-runtime/adapter.mjs")).unwrap();
        verified().lock().unwrap().insert(root.clone(), marker(&root).unwrap());
        assert!(!runtime_ready(&app, &root));
        let executable = node(&app).unwrap();
        std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
        std::fs::write(&executable, b"fixture, never executed").unwrap();
        assert!(runtime_ready(&app, &root));
        std::fs::remove_file(&executable).unwrap();
        assert!(!runtime_ready(&app, &root));
        assert_eq!(status(&app)["installed"], false);
        verified().lock().unwrap().remove(&root);
    }

    #[tokio::test]
    async fn interrupted_setup_can_retry_and_reports_early_failures() {
        let dir = std::env::temp_dir().join(format!("nuttle-setup-{}", hex::encode(crate::carry::random::<8>())));
        let _data = store::TempDir(dir.clone());
        let app = std::sync::Arc::new(store::open(dir).unwrap());
        let progress = || status(&app)["installation"].clone();
        {
            let operation = track_setup(&app, async {
                update(&app, "installing", "", 0, 0);
                std::future::pending().await
            });
            let mut operation = std::pin::pin!(operation);
            std::future::poll_fn(|cx| {
                use std::future::Future;
                assert!(operation.as_mut().poll(cx).is_pending());
                std::task::Poll::Ready(())
            }).await;
            assert_eq!(progress()["state"], "installing");
        }
        assert_eq!(progress()["state"], "failed");
        assert!(progress()["error"].as_str().unwrap().contains("中断"));
        let result = track_setup(&app, async { Err("fixture: preflight failed".into()) }).await;
        assert!(result.is_err());
        assert_eq!(progress()["error"], "fixture: preflight failed");
        track_setup(&app, async {
            assert_eq!(progress()["state"], "checking");
            assert_eq!(progress()["error"], "");
            Ok(())
        }).await.unwrap();
        assert_eq!(progress()["state"], "ready");
        assert_eq!(progress()["error"], "");
        states().lock().unwrap().remove(&app.data);
    }

    #[test]
    fn only_replaced_engine_copies_are_removed() {
        let dir = std::env::temp_dir().join(format!("nuttle-old-pi-{}", hex::encode(crate::carry::random::<8>())));
        let _data = store::TempDir(dir.clone());
        let at = |name: &str| dir.join("runtime").join(name);
        let gone = [at("1.5.2"), at("1.9.1"), at("1.9.1").with_extension("invalid-0a1b"), at(VERSION).with_extension("stage-0a1b"), at(VERSION).with_extension("invalid-0a1b")];
        let kept = [at(VERSION), at("999.0.0"), at("999.0.0").with_extension("stage-0a1b"), at("1.9.1-mine"), at("backup"), dir.join("elsewhere")];
        for p in gone.iter().chain(&kept) {
            std::fs::create_dir_all(p.join("node_modules")).unwrap();
            std::fs::write(p.join("node_modules/file"), b"x").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("elsewhere"), at("1.0.0")).unwrap();
        sweep(&dir.join("runtime"));
        for p in &gone { assert!(!p.exists(), "{}", p.display()); }
        for p in &kept { assert!(p.join("node_modules/file").is_file(), "{}", p.display()); }
    }
}
