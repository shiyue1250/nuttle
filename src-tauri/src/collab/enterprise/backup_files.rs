//! Encrypted backup export. Browser input never selects a URL or filesystem path.
use std::{io::Write,path::PathBuf};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use crate::store::Shared;
use super::{session::Auth,transport::{self,Failure,Result}};

struct Partial {path:PathBuf,file:Option<std::fs::File>,complete:bool}
impl Drop for Partial {fn drop(&mut self){drop(self.file.take());if !self.complete{let _=std::fs::remove_file(&self.path);}}}

fn valid_id(value:&Value)->Result<&str>{value.as_str().filter(|s|s.len()==24&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))).ok_or_else(||Failure::at(400,"备份编号不正确"))}
fn ordinary_dir(path:&std::path::Path)->Result<()> {
    let meta=std::fs::symlink_metadata(path).map_err(|_|Failure::at(500,"无法读取备份下载目录"))?;
    #[cfg(windows)] {use std::os::windows::fs::MetadataExt;if meta.file_attributes()&0x400!=0{return Err(Failure::at(403,"备份下载目录不能是重解析链接"))}}
    if !meta.is_dir()||meta.file_type().is_symlink(){return Err(Failure::at(403,"备份下载目录不能是链接或文件"))}Ok(())
}
fn target(app:&Shared,auth:&Auth,id:&str,create:bool)->Result<PathBuf>{
    let base=tokio::task::block_in_place(||crate::downloads::dir(&app.data,&app.db()));
    if create{std::fs::create_dir_all(&base).map_err(|_|Failure::at(500,"无法创建下载目录"))?;}
    let mut path=base;
    for child in ["enterprise-backups".to_owned(),hex::encode(Sha256::digest(auth.namespace.as_bytes()))[..24].to_owned()] {
        path.push(child);if create&&!path.exists(){std::fs::create_dir(&path).map_err(|_|Failure::at(500,"无法创建企业备份目录"))?;}ordinary_dir(&path)?;
    }
    Ok(path.join(format!("nuttle-enterprise-{id}.nbk")))
}
fn current(app:&Shared,auth:&Auth)->Result<()>{if !tokio::task::block_in_place(||auth.scope.as_ref().is_some_and(|s|s.current(&app.db()))){return Err(Failure::at(409,"企业身份已变化，备份下载已停止"))}Ok(())}
pub(crate) fn reveal(app:&Shared,auth:&Auth,b:&Value)->Result<Value>{
    let id=valid_id(&b["id"])?;current(app,auth)?;let path=target(app,auth,id,false)?;
    let meta=std::fs::symlink_metadata(&path).map_err(|_|Failure::at(404,"本机尚未下载此备份"))?;
    if !meta.is_file()||meta.file_type().is_symlink(){return Err(Failure::at(403,"备份必须是本机普通文件"))}
    crate::api::open_path(&path,true).map_err(|_|Failure::at(500,"无法打开备份所在位置"))?;Ok(json!({"ok":true}))
}
pub(crate) async fn download(app:&Shared,auth:&Auth,meta:&Value)->Result<Value>{
    let id=valid_id(&meta["id"])?;let expected=meta["bytes"].as_u64().filter(|n|*n>0&&*n<=1024u64.pow(4)+32768).ok_or_else(||Failure::at(502,"备份文件长度不正确"))?;
    let expected_hash=meta["sha256"].as_str().filter(|s|s.len()==64&&s.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))).ok_or_else(||Failure::at(502,"备份校验值不正确"))?;current(app,auth)?;
    let path=target(app,auth,id,true)?;let partial=path.with_extension("nbk.part");if std::fs::symlink_metadata(&path).is_ok(){return Err(Failure::at(409,"此备份已下载，请使用显示位置查看"))}
    let file=std::fs::OpenOptions::new().write(true).create_new(true).open(&partial).map_err(|_|Failure::at(409,"已有下载或同名临时文件，请核对下载目录"))?;
    let mut owned=Partial{path:partial.clone(),file:Some(file),complete:false};
    let result=async {
        let (base,client)=transport::client(&auth.base,Some(std::time::Duration::from_secs(24*3600)))?;
        let mut response=client.get(format!("{base}/enterprise/v1/backups/{id}/download")).bearer_auth(&auth.token).send().await.map_err(|_|Failure::at(502,"无法下载企业备份"))?;
        if response.status().as_u16()==401 {if let Some(scope)=auth.scope.clone(){super::lifecycle::notify_invalid(scope);}}
        if response.status().as_u16()!=200{return Err(Failure::at(if matches!(response.status().as_u16(),401|403|404|409){response.status().as_u16()}else{502},"企业备份下载未获准或服务未完成请求"))}
        if response.content_length()!=Some(expected){return Err(Failure::at(502,"备份下载长度与清单不一致"))}
        let mut total=0u64;let mut hash=Sha256::new();
        while let Some(chunk)=response.chunk().await.map_err(|_|Failure::at(502,"备份下载中断"))? {
            current(app,auth)?;if chunk.len()as u64>expected.saturating_sub(total){return Err(Failure::at(413,"备份下载超出清单长度"))}
            owned.file.as_mut().unwrap().write_all(&chunk).map_err(|_|Failure::at(500,"备份写入失败，请检查磁盘空间"))?;hash.update(&chunk);total+=chunk.len()as u64;
        }
        if total!=expected||hex::encode(hash.finalize())!=expected_hash{return Err(Failure::at(502,"备份SHA256或长度校验未通过"))}current(app,auth)?;owned.file.as_ref().unwrap().sync_all().map_err(|_|Failure::at(500,"备份落盘失败"))?;Ok(())
    }.await;drop(owned.file.take());result?;
    if std::fs::symlink_metadata(&path).is_ok(){return Err(Failure::at(409,"备份目标已存在，未覆盖原文件"))}
    std::fs::rename(&partial,&path).map_err(|_|Failure::at(500,"无法完成备份文件保存"))?;owned.complete=true;Ok(json!({"ok":true,"id":id,"bytes":expected,"sha256":expected_hash,"path":path.to_string_lossy()}))
}
