//! Test-only native-format inputs. Never reads or changes the real WeChat keyring.
use super::*;
use aes::cipher::{BlockEncrypt, BlockEncryptMut};
use base64::Engine;
use std::{collections::HashMap, ffi::c_void, sync::OnceLock};

struct Fixture { keys: WxKeys, account: PathBuf, image: [u8; 16] }
static FIXTURE: OnceLock<Fixture> = OnceLock::new();

pub(super) fn keys() -> Option<WxKeys> { FIXTURE.get().map(|f| f.keys.clone()) }
pub(super) fn image_key(path: &Path) -> Option<([u8; 16], u8)> {
    FIXTURE.get().filter(|f| f.account == path).map(|f| (f.image, 0x20))
}
fn err(e: impl std::fmt::Display) -> String { e.to_string() }
fn file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().ok_or("fixture parent missing")?).map_err(err)?;
    std::fs::write(path, bytes).map_err(err)
}
pub(super) fn plain(path: &Path) -> Result<Connection, String> {
    let db = Connection::open(path).map_err(err)?;
    db.execute_batch("PRAGMA page_size=4096; PRAGMA journal_mode=DELETE;").map_err(err)?;
    let mut reserve = RESERVE_SZ as i32;
    let status = unsafe { rusqlite::ffi::sqlite3_file_control(db.handle(), c"main".as_ptr(), rusqlite::ffi::SQLITE_FCNTL_RESERVE_BYTES, (&mut reserve as *mut i32).cast()) };
    if status != rusqlite::ffi::SQLITE_OK { return Err(format!("fixture reserve control failed: {status}")); }
    Ok(db)
}
fn encrypt(input: &Path, output: &Path, keys: &mut HashMap<[u8; 16], [u8; 32]>) -> Result<Value, String> {
    let bytes = std::fs::read(input).map_err(err)?;
    if bytes.len() % PAGE_SZ != 0 || bytes.get(20) != Some(&(RESERVE_SZ as u8)) { return Err("fixture SQLite reserve/page format mismatch".into()); }
    let salt = crate::carry::random::<16>();
    let key = crate::carry::random::<32>();
    let mut encrypted = Vec::with_capacity(bytes.len());
    for (index, page) in bytes.chunks_exact(PAGE_SZ).enumerate() {
        let iv = crate::carry::random::<16>();
        let start = if index == 0 { SALT_SZ } else { 0 };
        let end = PAGE_SZ - RESERVE_SZ;
        let mut blocks: Vec<aes::cipher::Block<aes::Aes256>> = page[start..end].chunks_exact(16).map(aes::cipher::Block::<aes::Aes256>::clone_from_slice).collect();
        cbc::Encryptor::<aes::Aes256>::new((&key).into(), (&iv).into()).encrypt_blocks_mut(&mut blocks);
        let mut out = vec![0u8; PAGE_SZ];
        if index == 0 { out[..SALT_SZ].copy_from_slice(&salt); }
        for (n, block) in blocks.iter().enumerate() { out[start + n * 16..start + (n + 1) * 16].copy_from_slice(block); }
        out[end..end + 16].copy_from_slice(&iv);
        encrypted.extend(out);
    }
    file(output, &encrypted)?;
    keys.insert(salt, key);
    Ok(json!({"plain":input,"encrypted":output,"salt":hex::encode(salt),"key":hex::encode(key)}))
}
fn asset(kind: &str, text: &str, path: &Path, bytes: &[u8]) -> Value {
    use sha2::{Digest, Sha256};
    json!({"kind":kind,"text":text,"path":path,"bytes":bytes.len(),"sha256":hex::encode(Sha256::digest(bytes))})
}
fn atom(tag: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let mut out = ((bytes.len() + 8) as u32).to_be_bytes().to_vec();out.extend(tag);out.extend(bytes);out
}
#[repr(C)]
struct EncControl { rate: i32, internal: i32, packet: i32, bitrate: i32, loss: i32, complexity: i32, fec: i32, dtx: i32 }
extern "C" {
    fn SKP_Silk_SDK_Get_Encoder_Size(size: *mut i32) -> i32;
    fn SKP_Silk_SDK_InitEncoder(state: *mut c_void, ctl: *mut EncControl) -> i32;
    fn SKP_Silk_SDK_Encode(state: *mut c_void, ctl: *const EncControl, input: *const i16, count: i32, output: *mut u8, size: *mut i16) -> i32;
}
fn voice() -> Result<Vec<u8>, String> {
    let mut size = 0i32;
    if unsafe { SKP_Silk_SDK_Get_Encoder_Size(&mut size) } != 0 || !(1..=1_000_000).contains(&size) { return Err("fixture SILK encoder size failed".into()); }
    let mut state = vec![0u64; (size as usize).div_ceil(8)];
    let mut ctl = EncControl { rate: 0, internal: 0, packet: 0, bitrate: 0, loss: 0, complexity: 0, fec: 0, dtx: 0 };
    if unsafe { SKP_Silk_SDK_InitEncoder(state.as_mut_ptr().cast(), &mut ctl) } != 0 { return Err("fixture SILK encoder init failed".into()); }
    ctl = EncControl { rate: 16000, internal: 16000, packet: 320, bitrate: 16000, loss: 0, complexity: 1, fec: 0, dtx: 0 };
    let mut out = b"\x02#!SILK_V3".to_vec();
    for frame in 0..5 {
        let pcm: Vec<i16> = (0..320).map(|n| (((frame * 320 + n) as f64 * 440.0 * std::f64::consts::TAU / 16000.0).sin() * 8000.0) as i16).collect();
        let mut packet = [0u8; 1024];let mut count = packet.len() as i16;
        if unsafe { SKP_Silk_SDK_Encode(state.as_mut_ptr().cast(), &ctl, pcm.as_ptr(), 320, packet.as_mut_ptr(), &mut count) } != 0 || count <= 0 || count as usize > packet.len() { return Err("fixture SILK packet encode failed".into()); }
        out.extend(count.to_le_bytes());out.extend(&packet[..count as usize]);
    }
    Ok(out)
}

pub(crate) fn prepare(data: &Path) -> Result<Value, String> {
    if std::env::var("NUTTLE_ACCEPTANCE_SCENARIO").as_deref() != Ok("native-media") || FIXTURE.get().is_some() { return Err("explicit native-media test scenario required".into()); }
    let allowed = PathBuf::from(std::env::var_os("NUTTLE_ACCEPTANCE_SERVICE").ok_or("isolated fixture root missing")?).canonicalize().map_err(err)?;
    let data = data.canonicalize().map_err(err)?;
    if !data.starts_with(allowed) || data.file_name().is_none_or(|n| n != "admin") { return Err("native fixture must stay in the owned admin profile".into()); }
    let base = data.join("native-wechat-fixture");
    std::fs::create_dir(&base).map_err(err)?;
    let suffix = hex::encode(crate::carry::random::<6>());
    let account = base.join(format!("wxid_c22{suffix}_1111"));
    let other = base.join(format!("wxid_other{suffix}_2222"));
    let directory = account.join("db_storage");
    let chat = "c22-native-group@chatroom";
    let now = crate::store::now();
    for path in [directory.join("contact"), directory.join("message"), other.join("db_storage/message"), other.join("msg/file/2026-11")] { std::fs::create_dir_all(path).map_err(err)?; }
    let mut bytes = b"C22_PRIVATE_ORIGINAL_BYTES\n".to_vec();
    for _ in 0..6250 { bytes.extend(crate::carry::random::<32>()); }
    let file_path = account.join("msg/file/2026-11/report.bin");file(&file_path, &bytes)?;
    let foreign_bytes = b"C22_OTHER_ACCOUNT_ORIGINAL";
    let foreign_path = other.join("msg/file/2026-11/foreign.bin");file(&foreign_path, foreign_bytes)?;
    let video = [atom(b"ftyp", b"isom0000"), atom(b"moov", b""), atom(b"mdat", b"C22 synthetic MP4 payload")].concat();
    let video_hash = md5_hex_bytes(&video);
    let video_path = account.join(format!("msg/video/2026-11/{video_hash}.mp4"));file(&video_path, &video)?;
    let png = base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+j1ioAAAAASUVORK5CYII=").map_err(err)?;
    let image_key = crate::carry::random::<16>();
    let mut padded = png.clone();let pad = 16 - padded.len() % 16;padded.extend(std::iter::repeat_n(pad as u8, pad));
    let cipher = aes128(&image_key);
    for block in padded.chunks_exact_mut(16) { cipher.encrypt_block(aes::cipher::Block::<aes::Aes128>::from_mut_slice(block)); }
    let mut dat = DAT_V2.to_vec();dat.extend((png.len() as u32).to_le_bytes());dat.extend(0u32.to_le_bytes());dat.push(1);dat.extend(padded);
    let image_hash = md5_hex_bytes(&png);
    file(&account.join(format!("msg/attach/{}/2026-11/Img/{image_hash}.dat", md5_hex(chat))), &dat)?;
    let png_path = base.join("expected-image.png");file(&png_path, &png)?;
    let silk = voice()?;let wav = crate::silk::wav(&crate::silk::decode(&silk)?);
    let wav_path = base.join("expected-voice.wav");file(&wav_path, &wav)?;
    let contact_plain = base.join("contact-plain.sqlite");
    let contact = plain(&contact_plain)?;
    contact.execute_batch("CREATE TABLE contact(username TEXT,nick_name TEXT,remark TEXT);CREATE TABLE chat_room(username TEXT,ext_buffer BLOB);").map_err(err)?;
    contact.execute("INSERT INTO contact VALUES (?1,'C22 native fixture group','')", [chat]).map_err(err)?;
    contact.execute("INSERT INTO contact VALUES ('wxid_fixture_sender','Fixture sender','')", []).map_err(err)?;drop(contact);
    let message_plain = base.join("message-plain.sqlite");
    let messages = plain(&message_plain)?;
    let table = format!("Msg_{}", md5_hex(chat));
    messages.execute_batch(&format!("CREATE TABLE Name2Id(user_name TEXT);INSERT INTO Name2Id VALUES ('wxid_fixture_sender');CREATE TABLE [{table}](local_type INTEGER,create_time INTEGER,real_sender_id INTEGER,message_content TEXT,WCDB_CT_message_content INTEGER,packed_info_data BLOB,server_id INTEGER);CREATE TABLE unrelated_private_table(content TEXT);INSERT INTO unrelated_private_table VALUES ('C22_MUST_NOT_COLLECT');")).map_err(err)?;
    let file_xml = |name: &str, digest: &str, size: usize| format!("<msg><appmsg><title>{name}</title><type>6</type><appattach><totallen>{size}</totallen><md5>{digest}</md5></appattach></appmsg></msg>");
    let mut assets = vec![asset("files", "report.bin", &file_path, &bytes),asset("video", "[视频]", &video_path, &video),asset("images", "[图片]", &png_path, &png),asset("audio", "[语音]", &wav_path, &wav)];
    let values = vec![(49,now-30,file_xml("report.bin",&md5_hex_bytes(&bytes),bytes.len()),Vec::new(),9001),(43,now-29,String::new(),video_hash.into_bytes(),9002),(3,now-28,String::new(),image_hash.into_bytes(),9003),(34,now-27,"<msg><voicemsg voicelength=\"100\"/></msg>".into(),Vec::new(),9004),(49,now-26,file_xml("foreign.bin",&md5_hex_bytes(foreign_bytes),foreign_bytes.len()),Vec::new(),9005),(49,now-25,file_xml("missing.bin",&"0".repeat(32),17),Vec::new(),9006),(49,now-200,file_xml("old.bin",&md5_hex_bytes(&bytes),bytes.len()),Vec::new(),9007)];
    for (kind,ts,content,packed,id) in values { messages.execute(&format!("INSERT INTO [{table}] VALUES (?1,?2,1,?3,0,?4,?5)"),rusqlite::params![kind,ts,content,packed,id]).map_err(err)?; }drop(messages);
    let voice_plain = base.join("voice-plain.sqlite");let voices = plain(&voice_plain)?;
    voices.execute_batch("CREATE TABLE VoiceInfo(svr_id INTEGER,voice_data BLOB);").map_err(err)?;
    voices.execute("INSERT INTO VoiceInfo VALUES (9004,?1)", [silk]).map_err(err)?;drop(voices);
    let mut key_map = HashMap::new();
    let contact_crypto = encrypt(&contact_plain,&directory.join("contact/contact.db"),&mut key_map)?;
    let message_crypto = encrypt(&message_plain,&directory.join("message/message_0.db"),&mut key_map)?;
    let voice_crypto = encrypt(&voice_plain,&directory.join("message/media_0.db"),&mut key_map)?;
    let crypto_path = base.join("synthetic-key-input.json");file(&crypto_path,serde_json::to_string(&json!({"contact":contact_crypto,"message":message_crypto,"voice":voice_crypto})).map_err(err)?.as_bytes())?;
    for asset in &mut assets { asset["bytes"]=json!(asset["bytes"].as_u64().unwrap()); }
    let provider = provider_key(account.file_name().unwrap().to_str().unwrap());
    let info = json!({"directory":directory,"account":account,"other":other,"chat":chat,"now":now,"provider":provider,"assets":assets,"foreign_path":foreign_path,"message_table":table,"crypto_input":crypto_path});
    FIXTURE.set(Fixture {keys:WxKeys::PerDb(key_map),account:account.canonicalize().map_err(err)?,image:image_key}).map_err(|_|"fixture already installed")?;
    Ok(info)
}
fn md5_hex_bytes(bytes: &[u8]) -> String { use md5::{Digest,Md5};hex::encode(Md5::digest(bytes)) }
