//! 本机语音转写（sherpa-onnx；默认 SenseVoice-Small，可选 Qwen3-ASR 0.6B 精准模式）。
//! 模型不进安装包：第一次用时按文件下载到 `<数据目录>/asr/<模型>/`，先走 hf-mirror（国内可达），失败退 huggingface.co；
//! 每个文件下完核对 SHA-256（哈希取自 huggingface.co 原仓库，镜像被篡改也不会加载），全部核对过才写 `.done`。识别器加载一次常驻（SenseVoice 约 1 秒、Qwen3 更久），换模型才重建。
//! 选型依据：用户给的 10 款本地 ASR 跑分（Qwen3-ASR 0.6B 字错率 0%、SenseVoice-Small 2% 且能标笑声掌声）与 sherpa-onnx 官方模型包体积。

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sherpa_onnx::{
    OfflineQwen3ASRModelConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, OnlineRecognizer, OnlineRecognizerConfig, OnlineStream, OnlineTransducerModelConfig,
};

pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub mb: u32,
    /// huggingface 仓库名（走 HOSTS）；或 https:// 开头的完整目录地址（官网 R2）
    repo: &'static str,
    /// (文件, SHA-256)
    files: &'static [(&'static str, &'static str)],
}

pub const MODELS: &[Model] = &[
    // 用 原版：那个是粤语微调版（README：converted from ASLP-lab/WSYue-ASR sensevoice_small_yue），
    // 实测普通话测试音频丢了句首的「开」、数字不规整
    Model { id: "sensevoice", name: "SenseVoice-Small", mb: 228, repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17", files: &[
        ("model.int8.onnx", "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51"),
        ("tokens.txt", "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc"),
    ] },
    Model {
        id: "qwen3",
        name: "Qwen3-ASR 0.6B",
        mb: 937,
        repo: "csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25",
        files: &[
            ("conv_frontend.onnx", "d22dc4423e0940e49884e903d2ea2f7e5567c14fc1aed97e4e26d6b8f208ef9e"),
            ("encoder.int8.onnx", "60748d3e6744a57c9c91e1b17424a6c2990567e8adceb0783940c03ed98fa9d9"),
            ("decoder.int8.onnx", "4f6885be5959ae26af3089d38ee7972c5fafbeeb1cf8d5e76eab6d8b61ca5771"),
            ("tokenizer/merges.txt", "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5"),
            ("tokenizer/tokenizer_config.json", "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c"),
            ("tokenizer/vocab.json", "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910"),
        ],
    },
    // X-ASR 160ms 带标点：流式 Zipformer 转写，160 ms 一块、边收音频边出字，自带标点。上游 github.com/Gilgamesh-J/X-ASR（Apache-2.0），
    // 文件取自 sherpa-onnx 官方 Release asr-models 的 sherpa-onnx-x-asr-160ms-streaming-zipformer-transducer-zh-en-punct-int8-2026-06-05（只有压缩包），
    // 解出来放官网 R2 下发。用户的技术伙伴给的「本地x-asr」是同一系列不带标点的那版（逐字节相同）
    Model {
        id: "xasr",
        name: "X-ASR 160ms",
        mb: 162,
        repo: "/models/xasr", // 本包的服务器（service::base）下发：国内包从 tuntunshu.cn 取，海外包从 nuttle.dev 取
        files: &[
            ("encoder.int8.onnx", "68633dced8b8891be5b9309496cd939bbeba9188f1c1774957196f11a491aa25"),
            ("decoder.onnx", "a1cbc9eac2d5e3fb6617a218c67ad6daaa7f4e0fd225f08b2c22ab0413c8c257"),
            ("joiner.int8.onnx", "aedb7fa697b2ab43f20499826fff7c997eea7d67db77be97769aeeeb726e63b3"),
            ("tokens.txt", "b818a60878b9aae978cbb8ad594acbd403d76d1af2e31ef4197c84e2dbdba27c"),
        ],
    },
];
const HOSTS: &[&str] = &["https://hf-mirror.com", "https://huggingface.co"];

fn model(id: &str) -> Result<&'static Model, String> {
    MODELS.iter().find(|m| m.id == id).ok_or_else(|| format!("没有模型 {id}"))
}

pub fn dir(data: &Path, id: &str) -> PathBuf {
    data.join("asr").join(id)
}

/// `.done` 里写这个 = 全部文件核对过 SHA-256；以前版本写的空 `.done` 不算，启动时补核（verify_old）
const VERIFIED: &str = "sha256";

pub fn ready(data: &Path, id: &str) -> bool {
    std::fs::read_to_string(dir(data, id).join(".done")).is_ok_and(|s| s == VERIFIED)
}

fn sha256(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    std::io::copy(&mut std::fs::File::open(path)?, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

/// 核对一个文件；不对就删掉（不留给原生库加载）
fn check(path: &Path, want: &str) -> Result<(), String> {
    if sha256(path).is_ok_and(|h| h == want) {
        return Ok(());
    }
    let _ = std::fs::remove_file(path);
    Err("模型文件校验失败，已删除，请重试".into())
}

/// 启动时：以前版本下好、没核对过的模型补核一次（大文件要几秒，放阻塞线程）；全对补上标记，有不对的删掉那个文件后重新下载
pub async fn verify_old(data: PathBuf) {
    for m in MODELS {
        let done = dir(&data, m.id).join(".done");
        if !done.exists() || ready(&data, m.id) {
            continue;
        }
        let (d, files) = (dir(&data, m.id), m.files);
        let bad = tokio::task::spawn_blocking(move || files.iter().filter(|(f, h)| check(&d.join(f), h).is_err()).count()).await.unwrap_or(1);
        if bad == 0 {
            let _ = std::fs::write(&done, VERIFIED);
            continue;
        }
        crate::elog!("[nuttle] 本机转写模型 {} 有 {bad} 个文件校验不对，已删除，重新下载", m.id);
        let _ = std::fs::remove_file(&done);
        if let Err(e) = download(data.clone(), m.id.to_string()).await {
            crate::elog!("[nuttle] 本机转写模型 {} 重新下载失败：{e}", m.id);
        }
    }
}

/// 下载进度：模型 → (已下字节, 总字节, 出错信息)
fn progress() -> std::sync::MutexGuard<'static, HashMap<String, (u64, u64, String)>> {
    static P: std::sync::LazyLock<Mutex<HashMap<String, (u64, u64, String)>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    P.lock().unwrap_or_else(|e| e.into_inner())
}

/// 界面：每个模型的名字、大小、下好没有、正在下的进度或出错原因
pub fn status(data: &Path) -> Value {
    let p = progress();
    let one = |m: &Model| {
        let pr = p.get(m.id);
        json!({ "id": m.id, "name": m.name, "mb": m.mb, "ready": ready(data, m.id),
                "downloading": pr.is_some_and(|x| x.2.is_empty() && x.0 < x.1.max(1)), "done": pr.map(|x| x.0), "total": pr.map(|x| x.1), "error": pr.map(|x| x.2.clone()).filter(|e| !e.is_empty()) })
    };
    json!({ "models": MODELS.iter().map(one).collect::<Vec<_>>() })
}

/// 下载一个模型的全部文件（已存在且大小对的跳过）；进度写进 progress()
pub async fn download(data: PathBuf, id: String) -> Result<(), String> {
    let m = model(&id)?;
    if progress().get(&id).is_some_and(|x| x.2.is_empty() && x.0 < x.1.max(1)) {
        return Err("正在下载".into());
    }
    progress().insert(id.clone(), (0, (m.mb as u64) << 20, String::new()));
    let r = fetch_all(&data, m).await;
    match &r {
        Ok(()) => {
            let _ = std::fs::write(dir(&data, &id).join(".done"), VERIFIED);
            progress().remove(&id);
        }
        Err(e) => {
            if let Some(x) = progress().get_mut(&id) {
                x.2 = e.clone();
            }
        }
    }
    r
}

async fn fetch_all(data: &Path, m: &Model) -> Result<(), String> {
    let d = dir(data, m.id);
    let c = reqwest::Client::builder().connect_timeout(Duration::from_secs(20)).read_timeout(Duration::from_secs(60)).build().map_err(|e| e.to_string())?;
    let mut done_before = 0u64;
    for &(f, want) in m.files {
        let out = d.join(f);
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut last = String::new();
        let mut ok = false;
        let urls: Vec<String> = if m.repo.starts_with('/') { vec![format!("{}{}/{f}", crate::service::base(), m.repo)] } else { HOSTS.iter().map(|h| format!("{h}/{}/resolve/main/{f}", m.repo)).collect() };
        for url in urls {
            // 镜像给的内容核对不过，换下一个地址再下
            match fetch_one(&c, &url, &out, m.id, done_before).await.and_then(|n| check(&out, want).map(|_| n)) {
                Ok(n) => {
                    done_before += n;
                    ok = true;
                    break;
                }
                Err(e) => last = e,
            }
        }
        if !ok {
            return Err(format!("{f} 下载失败：{last}"));
        }
    }
    Ok(())
}

async fn fetch_one(c: &reqwest::Client, url: &str, out: &Path, id: &str, base: u64) -> Result<u64, String> {
    let mut r = c.get(url).send().await.map_err(|e| e.without_url().to_string())?;
    if !r.status().is_success() {
        return Err(format!("返回 {}", r.status().as_u16()));
    }
    let len = r.content_length();
    // 已下完且大小一致：跳过（重下时不必从头来）
    if let (Some(l), Ok(meta)) = (len, std::fs::metadata(out)) {
        if meta.len() == l {
            return Ok(l);
        }
    }
    let part = out.with_extension("part");
    let mut fh = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut n = 0u64;
    while let Some(chunk) = r.chunk().await.map_err(|e| e.without_url().to_string())? {
        fh.write_all(&chunk).map_err(|e| e.to_string())?;
        n += chunk.len() as u64;
        if let Some(x) = progress().get_mut(id) {
            x.0 = base + n;
        }
    }
    fh.flush().map_err(|e| e.to_string())?;
    drop(fh);
    if len.is_some_and(|l| l != n) {
        return Err("下载不完整".into());
    }
    std::fs::rename(&part, out).map_err(|e| e.to_string())?;
    Ok(n)
}

pub fn remove(data: &Path, id: &str) -> Result<(), String> {
    model(id)?;
    let mut g = recognizer();
    if g.as_ref().is_some_and(|(m, _)| m.split('|').next() == Some(id)) {
        *g = None;
    }
    let d = dir(data, id);
    if d.exists() {
        std::fs::remove_dir_all(&d).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 当前常驻的识别器，键是「模型|热词」：热词变了要重建（Qwen3-ASR 的热词写在配置里）
fn recognizer() -> std::sync::MutexGuard<'static, Option<(String, OfflineRecognizer)>> {
    static R: Mutex<Option<(String, OfflineRecognizer)>> = Mutex::new(None);
    R.lock().unwrap_or_else(|e| e.into_inner())
}

fn build(data: &Path, id: &str, hotwords: &str) -> Result<OfflineRecognizer, String> {
    let d = dir(data, id);
    let p = |f: &str| Some(d.join(f).to_string_lossy().into_owned());
    let mut cfg = OfflineRecognizerConfig::default();
    cfg.model_config.num_threads = std::thread::available_parallelism().map_or(2, |n| (n.get() as i32 / 2).clamp(1, 4));
    match id {
        "sensevoice" => {
            cfg.model_config.sense_voice = OfflineSenseVoiceModelConfig { model: p("model.int8.onnx"), language: Some("auto".into()), use_itn: true };
            cfg.model_config.tokens = p("tokens.txt");
        }
        "qwen3" => {
            cfg.model_config.qwen3_asr = OfflineQwen3ASRModelConfig {
                conv_frontend: p("conv_frontend.onnx"),
                encoder: p("encoder.int8.onnx"),
                decoder: p("decoder.int8.onnx"),
                tokenizer: p("tokenizer"),
                // 常用语：英文逗号分隔；会写进模型的系统提示、占识别长度，调用方已限 60 个
                hotwords: (!hotwords.is_empty()).then(|| hotwords.to_string()),
                ..Default::default()
            };
        }
        _ => return Err(format!("没有模型 {id}")),
    }
    OfflineRecognizer::create(&cfg).ok_or_else(|| "本机转写模型加载失败（文件可能不完整，可在设置中删除后重新下载）".to_string())
}

/// 长音频切窗：约每 WIN 秒一刀，刀落在刀前 4 秒里最安静的 20 毫秒处（不切在字中间）。
/// SenseVoice 适合几十秒以内的段：158 秒一段要 35 秒，30 秒一段 5 秒（实测，i5-8350U）
const WIN: f64 = 25.0;

fn windows(rate: u32, pcm: &[i16]) -> Vec<(usize, usize)> {
    let r = rate as usize;
    let (win, look, frame) = ((WIN * r as f64) as usize, 4 * r, (r / 50).max(1));
    let mut out = vec![];
    let mut a = 0;
    while pcm.len() - a > win + 2 * r {
        let (lo, hi) = (a + win - look, a + win);
        let cut = (lo..hi).step_by(frame).min_by_key(|&i| pcm[i..(i + frame).min(pcm.len())].iter().map(|&x| (x as i64).abs()).sum::<i64>()).unwrap_or(hi);
        out.push((a, cut));
        a = cut;
    }
    out.push((a, pcm.len()));
    out
}

/// 16k 单声道 16 位 PCM → (全文, [(起, 止, 句子)])；长的按窗切开转。hotwords 只对 Qwen3-ASR 有效（SenseVoice 不支持热词）。阻塞活：在阻塞线程里调。
///分句按识别器给的逐字时间与句末标点；没给时间的整窗算一句。
/// 拆镜头拿到分句时间就按句子中点落到镜头，不用再按镜头分段重转一遍（以前本机模型整段转一次、再分段转一次，287 秒的视频要 4 分半）
pub fn transcribe_segments(data: &Path, id: &str, hotwords: &str, rate: u32, pcm: &[i16]) -> Result<(String, Vec<(f64, f64, String)>), String> {
    GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);   // 正在转：之前排着的放模型作废
    let r = segments(data, id, hotwords, rate, pcm);
    release_idle();
    r
}

static GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 整段转完 2 分钟没再转就放掉模型（用完也释放；X-ASR 约 250 MB）。连着转一批语音不会每条重载。
/// 每次转完起一个睡 2 分钟的线程、醒来看这期间有没有新的一次，不是轮询
fn release_idle() {
    let n = GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(120));
        if GEN.load(std::sync::atomic::Ordering::Relaxed) != n {
            return;
        }
        *recognizer() = None;
        // 直播实时那一路还拿着（Arc 不止缓存这一份）就不放：放了别的转写会再载一份，录完那边自己放
        let mut g = ONLINE.lock().unwrap_or_else(|e| e.into_inner());
        if g.as_ref().is_some_and(|r| Arc::strong_count(r) == 1) {
            *g = None;
        }
    });
}

fn segments(data: &Path, id: &str, hotwords: &str, rate: u32, pcm: &[i16]) -> Result<(String, Vec<(f64, f64, String)>), String> {
    let mut segs = vec![];
    for (a, b) in windows(rate, pcm) {
        let off = a as f64 / rate as f64;
        let (text, tokens, ts) = decode(data, id, hotwords, rate, &pcm[a..b])?;
        match ts.filter(|t| t.len() == tokens.len() && !t.is_empty()) {
            Some(ts) => segs.extend(clauses(&tokens, &ts, off, b as f64 / rate as f64)),
            None if !text.is_empty() => segs.push((off, b as f64 / rate as f64, text)),
            None => {}
        }
    }
    // 流式模型没有热词：按常用语纠同音字（分句文字由逐字词元拼成，不经 decode 里的全文）
    if id == "xasr" {
        segs.iter_mut().for_each(|s| s.2 = fix_homophones(&s.2, hotwords));
    }
    let all: Vec<&str> = segs.iter().map(|s| s.2.as_str()).collect();
    Ok((all.join(""), segs))
}

/// 逐字 token + 时间 → 短句：逗号、句号等标点处断，字与字之间停顿超过 GAP 秒也断。
/// 拆镜头按每句中点落到镜头上，句子越短落得越准（台词与镜头对不上——SenseVoice 多用逗号，
/// 原来只在句号处断，一句七八秒到二十秒，整句落进中点所在的那一镜，前后几镜就空了）
const GAP: f64 = 0.5;
fn clauses(tokens: &[String], ts: &[f32], off: f64, end: f64) -> Vec<(f64, f64, String)> {
    let mut out = vec![];
    let (mut cur, mut start, mut last) = (String::new(), None::<f64>, off);
    let flush = |out: &mut Vec<(f64, f64, String)>, cur: &mut String, start: Option<f64>, until: f64| {
        let c = clean(cur);
        if !c.is_empty() {
            out.push((start.unwrap_or(until), until, c));
        }
        cur.clear();
    };
    for (tok, t) in tokens.iter().zip(ts) {
        let t = off + *t as f64;
        if start.is_some() && t - last > GAP {
            flush(&mut out, &mut cur, start, last + 0.2);
            start = None;
        }
        start.get_or_insert(t);
        cur.push_str(tok);
        last = t;
        if tok.ends_with(['。', '！', '？', '!', '?', '.', '，', ',', '、', '；', ';', '：', ':']) {
            flush(&mut out, &mut cur, start, t + 0.2);
            start = None;
        }
    }
    flush(&mut out, &mut cur, start, end.max(last + 0.2));
    out
}

/// 一窗：(去标签的全文, 逐字 token, 逐字时间)
fn decode(data: &Path, id: &str, hotwords: &str, rate: u32, pcm: &[i16]) -> Result<(String, Vec<String>, Option<Vec<f32>>), String> {
    if !ready(data, id) {
        return Err(format!("本机转写模型「{}」尚未下载：在「设置 → AI 与用量 → 配置模型 → 语音转写」中下载", model(id)?.name));
    }
    if id == "xasr" {
        return decode_online(data, id, hotwords, rate, pcm);
    }
    let hw = if id == "qwen3" { hotwords } else { "" };
    let key = format!("{id}|{hw}");
    let mut g = recognizer();
    if g.as_ref().is_none_or(|(m, _)| *m != key) {
        *g = Some((key, build(data, id, hw)?));
    }
    let (_, rec) = g.as_ref().ok_or("识别器未就绪")?;
    let samples: Vec<f32> = pcm.iter().map(|&s| s as f32 / 32768.0).collect();
    let stream = rec.create_stream();
    stream.accept_waveform(rate as i32, &samples);
    rec.decode(&stream);
    let r = stream.get_result();
    let (text, tokens, ts) = r.map(|r| (r.text, r.tokens, r.timestamps)).unwrap_or_default();
    Ok((clean(&text), tokens, ts))
}

static ONLINE: Mutex<Option<Arc<OnlineRecognizer>>> = Mutex::new(None);

/// 放掉常驻的流式识别器（直播录完调；录完内存不释放）。正在用的那一份等用完才真正释放（Arc）
pub fn release_online() {
    *ONLINE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// 流式识别器（常驻，整段转与直播实时共用一个）。断句：已出字后停 0.8 秒、没出字停 1.5 秒算一句（照伙伴 x-asr 包的 start_server.bat），一句最长 20 秒
fn online(data: &Path, id: &str) -> Result<Arc<OnlineRecognizer>, String> {
    let mut g = ONLINE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = g.as_ref() {
        return Ok(r.clone());
    }
    if !ready(data, id) {
        return Err(format!("本机转写模型「{}」尚未下载：在「设置 → AI 与用量 → 配置模型 → 语音转写」中下载", model(id)?.name));
    }
    let d = dir(data, id);
    let p = |f: &str| Some(d.join(f).to_string_lossy().into_owned());
    let mut cfg = OnlineRecognizerConfig::default();
    cfg.model_config.transducer = OnlineTransducerModelConfig { encoder: p("encoder.int8.onnx"), decoder: p("decoder.onnx"), joiner: p("joiner.int8.onnx") };
    cfg.model_config.tokens = p("tokens.txt");
    // 单线程（实测）：160 ms 一块、块很小，多线程只是在等活时空转——4 线程按直播节奏转 2 分钟耗 CPU 120 秒（真机直播整机 110%~135%），
    // 1 线程 18 秒、转完用时一样
    cfg.model_config.num_threads = 1;
    cfg.enable_endpoint = true;
    (cfg.rule1_min_trailing_silence, cfg.rule2_min_trailing_silence, cfg.rule3_min_utterance_length) = (1.5, 0.8, MAX_SENT as f32);
    let r = Arc::new(OnlineRecognizer::create(&cfg).ok_or("本机转写模型加载失败（文件可能不完整）")?);
    *g = Some(r.clone());
    Ok(r)
}

/// 流式模型一窗：整段喂进去、补一点静音收尾，解到底（不按断句重置，时间从窗头算）
fn decode_online(data: &Path, id: &str, hotwords: &str, rate: u32, pcm: &[i16]) -> Result<(String, Vec<String>, Option<Vec<f32>>), String> {
    let rec = online(data, id)?;
    let stream = rec.create_stream();
    let samples: Vec<f32> = pcm.iter().map(|&s| s as f32 / 32768.0).collect();
    stream.accept_waveform(rate as i32, &samples);
    stream.accept_waveform(rate as i32, &vec![0.0; rate as usize * 3 / 10]);
    stream.input_finished();
    while rec.is_ready(&stream) {
        rec.decode(&stream);
    }
    let (tokens, ts) = rec.get_result(&stream).map(|r| (r.tokens, r.timestamps)).unwrap_or_default();
    let tokens = words(&tokens);
    Ok((fix_homophones(&tokens.concat(), hotwords), tokens, ts))
}

/// 词元前的「▁」/ 空格是词首记号，去掉（中文字之间不留空格）
fn words(tokens: &[String]) -> Vec<String> {
    tokens.iter().map(|t| t.replace('▁', "").trim().to_string()).collect()
}

/// 直播实时转写：边收边喂，一句说完（断句规则见 online）交出这一句。
/// 时间都按喂进来的样本数算，从 0 开始
pub struct Streaming {
    rec: Arc<OnlineRecognizer>,
    stream: OnlineStream,
    hotwords: String,
    /// 已喂的样本数 / 当前这句从哪个样本开始
    fed: usize,
    begin: usize,
}

const LIVE_RATE: usize = 16000;
/// 一句最长几秒：带货主播常常几分钟不停顿，到这么长就强行断开（断点可能在词中间，见 cut）
const MAX_SENT: usize = 20;

impl Streaming {
    pub fn new(data: &Path, id: &str, hotwords: &str) -> Result<Self, String> {
        let rec = online(data, id)?;
        let stream = rec.create_stream();
        Ok(Self { rec, stream, hotwords: hotwords.to_string(), fed: 0, begin: 0 })
    }

    /// 喂 16k 单声道；返回这次说完的句子 (起秒, 止秒, 文字)
    pub fn feed(&mut self, pcm: &[i16]) -> Vec<(f64, f64, String)> {
        let samples: Vec<f32> = pcm.iter().map(|&s| s as f32 / 32768.0).collect();
        self.stream.accept_waveform(LIVE_RATE as i32, &samples);
        self.fed += pcm.len();
        let mut out = vec![];
        while self.rec.is_ready(&self.stream) {
            self.rec.decode(&self.stream);
            if self.rec.is_endpoint(&self.stream) {
                out.extend(self.cut());
            }
        }
        out
    }

    /// 当前这句从第几秒开始
    pub fn at(&self) -> f64 {
        self.begin as f64 / LIVE_RATE as f64
    }

    /// 还没说完的半句
    pub fn partial(&self) -> String {
        self.rec.get_result(&self.stream).map(|r| fix_homophones(&words(&r.tokens).concat(), &self.hotwords)).unwrap_or_default()
    }

    /// 收尾：补一点静音，剩下的半句也交出来
    pub fn finish(mut self) -> Vec<(f64, f64, String)> {
        self.stream.accept_waveform(LIVE_RATE as i32, &vec![0.0; LIVE_RATE * 3 / 10]);
        self.stream.input_finished();
        while self.rec.is_ready(&self.stream) {
            self.rec.decode(&self.stream);
        }
        self.cut().into_iter().collect()
    }

    /// 交出当前这句并重置：纠同音字；句末没标点的补逗号，前后句不粘在一起。
    /// 到 MAX_SENT 被强行断开的（没停顿）：不补标点、去掉句末标点，和下一句直接接上——断点常在词中间（实测「感觉会到。一些化学物理析出」）。
    /// 句首按第一个字的时间（相对这句开头）算，没有就用这句开头
    fn cut(&mut self) -> Option<(f64, f64, String)> {
        let r = self.rec.get_result(&self.stream);
        self.rec.reset(&self.stream);
        let (begin, end) = (self.begin as f64 / LIVE_RATE as f64, self.fed as f64 / LIVE_RATE as f64);
        self.begin = self.fed;
        let r = r?;
        const ENDS: [char; 11] = ['。', '，', '？', '！', '、', '；', '：', '.', ',', '?', '!'];
        // 句首的标点是上一句强行断开时留下的（实测一分钟以「，上线就爆单了」开头），去掉
        let mut text = fix_homophones(&words(&r.tokens).concat(), &self.hotwords).trim_start_matches(ENDS).to_string();
        if end - begin >= (MAX_SENT - 1) as f64 {
            text = text.trim_end_matches(ENDS).to_string();
        } else if !text.is_empty() && !text.ends_with(ENDS) {
            text.push('，');
        }
        let first = r.timestamps.as_ref().and_then(|t| t.first()).map_or(0.0, |&t| t as f64);
        (!text.is_empty()).then(|| (begin + first, end, text))
    }
}

/// 按常用语纠同音错字（用户同意用设置里的「常用语」）：识别结果里连续几个字和某个常用语读音（不带声调）一样、字不同，换成常用语。
/// 只认两个字以上、全是汉字的词，长的先换
fn fix_homophones(text: &str, hotwords: &str) -> String {
    use pinyin::ToPinyin;
    let py = |s: &str| -> Option<Vec<&'static str>> { s.to_pinyin().map(|p| p.map(|p| p.plain())).collect() };
    let mut terms: Vec<(Vec<char>, Vec<&str>)> =
        hotwords.split(',').map(str::trim).filter(|w| w.chars().count() >= 2).filter_map(|w| py(w).map(|p| (w.chars().collect(), p))).collect();
    terms.sort_by_key(|t| std::cmp::Reverse(t.0.len()));
    let mut chars: Vec<char> = text.chars().collect();
    for (term, tp) in &terms {
        let n = term.len();
        let mut i = 0;
        while i + n <= chars.len() {
            let win: String = chars[i..i + n].iter().collect();
            if chars[i..i + n] != term[..] && py(&win).is_some_and(|p| p == *tp) {
                chars.splice(i..i + n, term.iter().copied());
                i += n;
            } else {
                i += 1;
            }
        }
    }
    chars.into_iter().collect()
}

/// SenseVoice 偶尔带 <|zh|><|NEUTRAL|> 这类标签，去掉
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut skip = false;
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<' && chars.get(i + 1) == Some(&'|') {
            skip = true;
        } else if skip && chars[i] == '>' && i > 0 && chars[i - 1] == '|' {
            skip = false;
            i += 1;
            continue;
        }
        if !skip {
            out.push(chars[i]);
        }
        i += 1;
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clauses_break_at_commas_and_pauses() {
        let tok = |s: &str| s.chars().map(String::from).collect::<Vec<_>>();
        // 「我觉得，就这一个。你想」：逗号、句号处断；「你想」前停了 1 秒也断
        let t = tok("我觉得，就这一个。你想啊");
        let ts = [0.0, 0.2, 0.4, 0.5, 0.7, 0.9, 1.0, 1.2, 1.3, 2.4, 2.5, 2.7];
        let c = clauses(&t, &ts, 10.0, 15.0);
        assert_eq!(c.iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["我觉得，", "就这一个。", "你想啊"]);
        let r = |x: f64| (x * 10.0).round() / 10.0;
        assert_eq!((r(c[0].0), r(c[1].0), r(c[2].0)), (10.0, 10.7, 12.4), "起点是这句第一个字的时间（加上窗口偏移）");
        let p = clauses(&tok("一二三四"), &[0.0, 0.1, 1.0, 1.1], 0.0, 3.0);
        assert_eq!(p.iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["一二", "三四"], "没标点但停顿超过 0.5 秒");
        assert_eq!(p[1].1, 3.0, "最后一句到窗口末尾");
    }

    /// 内容改了一个字节的模型文件核对不过、被删掉；以前版本写的空 .done 不算下好
    #[test]
    fn tampered_file_is_rejected() {
        let d = std::env::temp_dir().join(format!("nuttle-asr-sha-{}", std::process::id()));
        let _rm = crate::store::TempDir(d.clone());
        let f = d.join("x.txt");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&f, b"abc").unwrap();
        let ok = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(check(&f, ok).is_ok() && f.exists());
        std::fs::write(&f, b"abd").unwrap();
        assert_eq!(check(&f, ok).unwrap_err(), "模型文件校验失败，已删除，请重试");
        assert!(!f.exists(), "核对不过的删掉，不留给原生库加载");
        let m = dir(&d, "sensevoice");
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(m.join(".done"), "").unwrap();
        assert!(!ready(&d, "sensevoice"), "旧版本的空 .done 要先补核");
        std::fs::write(m.join(".done"), VERIFIED).unwrap();
        assert!(ready(&d, "sensevoice"));
    }

    #[test]
    fn catalog_and_status() {
        assert!(MODELS.iter().any(|m| m.id == "sensevoice") && MODELS.iter().any(|m| m.id == "qwen3"));
        let d = std::env::temp_dir().join(format!("nuttle-asr-{}", std::process::id()));
        let _rm = crate::store::TempDir(d.clone());
        assert!(!ready(&d, "sensevoice"));
        assert!(transcribe_segments(&d, "sensevoice", "", 16000, &[0; 1600]).unwrap_err().contains("尚未下载"));
        let s = status(&d);
        assert_eq!(s["models"][0]["mb"], 228);
        assert!(model("nope").is_err());
        // 70 秒：前 22 秒有声、22.5~23 秒静音、之后有声 → 第一刀落在静音里
        let mut pcm = vec![3000i16; 16000 * 70];
        for x in &mut pcm[16000 * 45 / 2..16000 * 23] {
            *x = 0;
        }
        let w = windows(16000, &pcm);
        assert!(w.len() >= 2 && w[0].1 >= 16000 * 45 / 2 && w[0].1 < 16000 * 23, "{w:?}");
        assert_eq!(w.last().unwrap().1, pcm.len());
        assert_eq!(windows(16000, &[1; 16000 * 10]), [(0, 16000 * 10)], "短的不切");
    }

    #[test]
    fn homophones_follow_vocab() {
        assert_eq!(fix_homophones("北定的泰国，纯泰板", "北鼎,钛锅"), "北鼎的钛锅，纯泰板");
        assert_eq!(fix_homophones("北鼎北定", "北鼎,钛"), "北鼎北鼎", "单字词不换、对的不动");
        assert_eq!(fix_homophones("任何", ""), "任何");
    }

    /// 真模型（手动跑）：先在应用里下好 SenseVoice，NUTTLE_TEST_DATA 指向数据目录，NUTTLE_TEST_WAV 给一段 16k 单声道 WAV
    #[test]
    #[ignore]
    fn live_transcribe() {
        let (Ok(data), Ok(wav)) = (std::env::var("NUTTLE_TEST_DATA"), std::env::var("NUTTLE_TEST_WAV")) else { return };
        let (rate, samples) = crate::parts::pcm(&std::fs::read(wav).unwrap()).unwrap();
        let t0 = std::time::Instant::now();
        let (_, segs) = transcribe_segments(Path::new(&data), &std::env::var("NUTTLE_TEST_MODEL").unwrap_or("sensevoice".into()), "", rate, &samples).unwrap();
        println!("{:.1}s 分句 {} 条，前 3 条：{:?}", t0.elapsed().as_secs_f64(), segs.len(), segs.iter().take(3).collect::<Vec<_>>());
    }

    /// 流式模型实时（手动跑）：同上，按 0.2 秒一块喂 Streaming，打出每句的时间和文字；NUTTLE_TEST_VOCAB 给常用语（逗号分隔）
    #[test]
    #[ignore]
    fn live_streaming() {
        let (Ok(data), Ok(wav)) = (std::env::var("NUTTLE_TEST_DATA"), std::env::var("NUTTLE_TEST_WAV")) else { return };
        let (_, samples) = crate::parts::pcm(&std::fs::read(wav).unwrap()).unwrap();
        let mut st = Streaming::new(Path::new(&data), "xasr", &std::env::var("NUTTLE_TEST_VOCAB").unwrap_or_default()).unwrap();
        let t0 = std::time::Instant::now();
        let mut out = vec![];
        for c in samples.chunks(LIVE_RATE / 5) {
            out.extend(st.feed(c));
        }
        println!("半句：{}", st.partial());
        out.extend(st.finish());
        println!("{:.1}s 转完 {:.0} 秒音频，{} 句", t0.elapsed().as_secs_f64(), samples.len() as f64 / LIVE_RATE as f64, out.len());
        for (a, b, t) in &out {
            println!("[{a:6.1} ~ {b:6.1}] {t}");
        }
    }
}
