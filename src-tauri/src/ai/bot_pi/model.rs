//! 囤囤鼠所有大模型调用与「配置模型」都经 Pi（adapter.mjs 的 modelOp）：每次起一个进程，做完一件就退；不建会话、不加载插件。
//! 模型与登录只有 Pi 这一份（当前身份的 Pi 目录里 auth.json / models.json），用户 2026-12-11 定。
use std::{path::Path, sync::OnceLock, time::Duration};
use serde_json::{json, Value};
use tokio::io::AsyncReadExt;
use crate::enterprise::namespace::{self, ReadLease, Stamp};
use crate::store::Shared;

static APP: OnceLock<Shared> = OnceLock::new();
/// 启动时交进来：llm::chat 手里只有模型配置，没有 app
pub fn init(app: &Shared) { let _ = APP.set(app.clone()); }
pub fn app() -> Option<&'static Shared> { APP.get() }

// ponytail: 同时最多 2 个 Pi 进程（每个约 115MB），其余排队；后台并发多了再看要不要按机器内存调
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// 做一件模型操作（complete / catalog / set_key / logout / custom_save / custom_del），返回 adapter 交回的 data。
/// providers = 这一次临时注册的服务商（企业下发的模型）
pub async fn call(app: &Shared, op: &str, args: Value, providers: Value) -> Result<Value, String> {
    let r = one(app, op, args, providers, None).await?;
    // 已接好的模型记下来，选模型的列表（llm::more_view）不用每次起 Pi 去读；改了 Key / 服务商就重读一次
    let models = if op == "catalog" { Some(r["models"].clone()) }
        else if matches!(op, "set_key" | "logout" | "custom_save" | "custom_del") { one(app, "catalog", json!({}), json!({}), None).await.ok().map(|c| c["models"].clone()) }
        else { None };
    if let Some(m) = models.filter(Value::is_array) { crate::llm::set_pi_models(&app.db(), &m); }
    // 整份目录也记一份：打开「配置模型」先画上次的，不等 Pi 起来
    // stamp 自己要锁库：先算好键再拿库（拿着库再调 stamp 会重入同一把锁）
    if op == "catalog" { let k = format!("pi_catalog:{}", super::files::stamp(app).map(|s| s.namespace).unwrap_or_default()); let _ = crate::store::set_setting(&app.db(), &k, &r.to_string()); }
    Ok(r)
}

/// Own only the fresh directory created for one invocation. This also runs
/// when the caller cancels while the SDK is still awaiting a response.
struct RunDirectory(std::path::PathBuf);
impl Drop for RunDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Approved text calls keep the requesting profile, including across the SDK queue.
pub(crate) async fn complete_for(app: &Shared, sender: &Stamp, args: Value, providers: Value) -> Result<Value, String> {
    one(app, "complete", args, providers, Some(sender)).await
}

async fn one(app: &Shared, op: &str, args: Value, providers: Value, sender: Option<&Stamp>) -> Result<Value, String> {
    let _slot = SLOTS.acquire().await.map_err(|e| e.to_string())?;
    if let Some(saved) = sender.cloned() {
        crate::store::with_db(app, move |db| saved.check(db)).await?;
    }
    super::runtime::ensure(app).await?;
    // profile() checks the epoch again under the lease. The child receives a fixed
    // directory and does not need the active identity while waiting for a reply.
    let (stamp, lease) = match sender {
        Some(s) => (s.clone(), Some(namespace::read_lease().await)),
        None => (super::files::stamp(app)?, None),
    };
    let profile = super::host::profile(app, &stamp)?;
    let dir = super::runtime::work_root(app)?.join("runs").join(hex::encode(crate::carry::random::<16>()));
    std::fs::create_dir_all(dir.parent().ok_or("运行目录不可用")?).map_err(|e| e.to_string())?;
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let _cleanup = RunDirectory(dir.clone());
    let config = dir.join("config.json");
    // 配置里可能有 Key（set_key）：只给自己看，用完连目录一起删
    match super::private_write(&config, json!({ "modelOp": op, "args": args, "providers": providers, "agentDir": profile, "runDir": dir }).to_string().as_bytes()) {
        Ok(()) => run(app, &profile, &dir, &config, lease).await.inspect(|_| super::runtime::remove_retired(app)),
        Err(e) => Err(e),
    }
}

async fn run(app: &Shared, profile: &Path, dir: &Path, config: &Path, lease: Option<ReadLease>) -> Result<Value, String> {
    let mut cmd = tokio::process::Command::new(super::runtime::node(app)?);
    cmd.arg(super::runtime::directory(app).join("adapter.mjs")).arg(config).current_dir(dir).env("PI_CODING_AGENT_DIR", profile)
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd.spawn().map_err(|e| format!("Pi 无法启动：{e}"))?;
    #[cfg(windows)]
    let _job = super::process_job::Job::attach(&child)?;
    drop(lease);
    let (mut out, mut err) = (child.stdout.take().ok_or("Pi 输出通道缺失")?.take(16 * 1024 * 1024), child.stderr.take().ok_or("Pi 错误通道缺失")?.take(64 * 1024));
    let (mut o, mut e) = (Vec::new(), Vec::new());
    let read = async { tokio::join!(out.read_to_end(&mut o), err.read_to_end(&mut e)) };
    if tokio::time::timeout(Duration::from_secs(600), read).await.is_err() {
        return Err("Pi 调用模型超过 10 分钟没有结果".into());
    }
    let _ = child.wait().await;
    let line = String::from_utf8_lossy(&o).lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
    let v: Value = serde_json::from_str(&line).map_err(|_| {
        let tail: String = String::from_utf8_lossy(&e).chars().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
        format!("Pi 没有交回结果：{}", tail.trim())
    })?;
    match v["type"].as_str() {
        Some("result") => Ok(v["data"].clone()),
        _ => Err(v["message"].as_str().unwrap_or("Pi 调用失败").to_string()),
    }
}

/// 账号登录（配置模型 → 添加 → 账号登录）：起一个轻量 Pi 进程跑 login，登录网址和要人回答的问题存在这里给界面轮询；
/// 回答 / 取消写进它的标准输入。登录完重读一次模型目录。同一时间只留一个登录
struct Login { id: String, url: String, code: String, ask: Value, done: Option<Result<(), String>>, stdin: Option<tokio::process::ChildStdin>, child: Option<tokio::process::Child> }
static LOGIN: std::sync::Mutex<Option<Login>> = std::sync::Mutex::new(None);
fn login_lock() -> std::sync::MutexGuard<'static, Option<Login>> { LOGIN.lock().unwrap_or_else(|e| e.into_inner()) }

pub async fn login_start(app: &Shared, provider: &str) -> Result<String, String> {
    login_cancel();
    super::runtime::ensure(app).await?;
    let stamp = super::files::stamp(app)?;
    let profile = super::host::profile(app, &stamp)?;
    let dir = super::runtime::work_root(app)?.join("runs").join(hex::encode(crate::carry::random::<16>()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let config = dir.join("config.json");
    super::private_write(&config, json!({ "modelOp": "login", "args": { "provider": provider }, "providers": {}, "agentDir": profile, "runDir": dir }).to_string().as_bytes())?;
    let mut cmd = tokio::process::Command::new(super::runtime::node(app)?);
    cmd.arg(super::runtime::directory(app).join("adapter.mjs")).arg(&config).current_dir(&dir).env("PI_CODING_AGENT_DIR", &profile)
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd.spawn().map_err(|e| format!("Pi 无法启动：{e}"))?;
    let out = child.stdout.take().ok_or("Pi 输出通道缺失")?;
    let id = hex::encode(crate::carry::random::<8>());
    *login_lock() = Some(Login { id: id.clone(), url: String::new(), code: String::new(), ask: Value::Null, done: None, stdin: child.stdin.take(), child: Some(child) });
    let (app2, me) = (app.clone(), id.clone());
    tokio::spawn(async move {
        use tokio::io::AsyncBufReadExt;
        let mut lines = tokio::io::BufReader::new(out).lines();
        let mut done = Err("登录没有完成".to_string());
        while let Ok(Some(l)) = lines.next_line().await {
            let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
            let mut g = login_lock();
            let Some(s) = g.as_mut().filter(|s| s.id == me) else { break };
            match v["type"].as_str() {
                Some("auth") => {
                    let e = &v["event"];
                    if let Some(u) = e["url"].as_str().or(e["verificationUri"].as_str()).filter(|_| s.url.is_empty()) { s.url = u.into(); }
                    if let Some(c) = e["userCode"].as_str() { s.code = c.into(); }
                }
                Some("ask") => s.ask = v,
                Some("result") => done = Ok(()),
                Some("error") => done = Err(v["message"].as_str().unwrap_or("登录失败").to_string()),
                _ => {}
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        if done.is_ok() { let _ = call(&app2, "catalog", json!({}), json!({})).await; }
        if let Some(s) = login_lock().as_mut().filter(|s| s.id == me) { s.done = Some(done); s.stdin = None; s.child = None; }
    });
    Ok(id)
}

/// 界面轮询：{url, code, ask, done, ok, error}
pub fn login_state(id: &str) -> Value {
    let g = login_lock();
    let Some(s) = g.as_ref().filter(|s| s.id == id) else { return json!({ "done": true, "ok": false, "error": "本次登录已结束" }) };
    json!({ "url": s.url, "code": s.code, "ask": s.ask, "done": s.done.is_some(), "ok": matches!(s.done, Some(Ok(()))), "error": s.done.as_ref().and_then(|d| d.as_ref().err()) })
}

pub async fn login_answer(id: &str, ask: &str, value: &str) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let stdin = { let mut g = login_lock(); let s = g.as_mut().filter(|s| s.id == id).ok_or("本次登录已结束")?; s.ask = Value::Null; s.stdin.take() };
    let mut w = stdin.ok_or("本次登录已结束")?;
    let r = w.write_all(format!("{}\n", json!({ "id": ask, "value": value })).as_bytes()).await.map_err(|e| e.to_string());
    if let Some(s) = login_lock().as_mut().filter(|s| s.id == id) { s.stdin = Some(w); }
    r
}

/// 取消：结束进程（kill_on_drop），不等它收尾
pub fn login_cancel() { *login_lock() = None; }

#[cfg(test)]
#[tokio::test]
async fn queued_completion_rejects_an_epoch_change_before_runtime_setup() {
    let dir = std::env::temp_dir().join(format!("pi-queue-{}", hex::encode(crate::carry::random::<12>())));
    let _tmp = crate::store::TempDir(dir.clone());
    let app = std::sync::Arc::new(crate::store::open(dir).unwrap());
    let stamp = super::files::stamp(&app).unwrap();
    let occupied = SLOTS.acquire_many(2).await.unwrap();
    let request = complete_for(&app, &stamp, json!({}), json!({}));
    tokio::pin!(request);
    assert!(tokio::time::timeout(Duration::from_millis(60), &mut request).await.is_err());
    {
        let _write = tokio::time::timeout(Duration::from_secs(3), namespace::write_lease()).await.unwrap();
        app.db().execute("UPDATE team_namespace_active SET epoch=epoch+1 WHERE id=1", []).unwrap();
    }
    let stale = stamp.check(&app.db()).unwrap_err();
    drop(occupied);
    let result = tokio::time::timeout(Duration::from_secs(3), request).await.unwrap();
    assert_eq!(result.unwrap_err(), stale);
}
