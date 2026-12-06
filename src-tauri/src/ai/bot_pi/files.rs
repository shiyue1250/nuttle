//! Host-owned opaque file references. Never accept a model-supplied filesystem path.
use std::{fs::{self,File},io::Read,path::{Path,PathBuf}};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use crate::{store::Shared,enterprise::namespace::Stamp};

pub const MAX:usize=10*1024*1024;
pub fn digest(data:&[u8])->String{hex::encode(Sha256::digest(data))}
pub fn valid_id(id:&str)->bool{id.len()==32&&id.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))}
pub fn name(value:&str)->Result<&str,String>{
    if value.is_empty()||value.len()>180||value.starts_with('.')||value.chars().any(|c|c.is_control()||"/\\:<>\"|?*".contains(c))||value.ends_with(['.',' ']) {return Err("文件名不正确".into())}
    let base=value.split('.').next().unwrap_or("").to_uppercase();
    if ["CON","PRN","AUX","NUL","COM1","COM2","COM3","COM4","COM5","COM6","COM7","COM8","COM9","LPT1","LPT2","LPT3","LPT4","LPT5","LPT6","LPT7","LPT8","LPT9"].contains(&base.as_str()){return Err("文件名不正确".into())}
    Ok(value)
}
fn root(app:&Shared,kind:&str)->PathBuf{
    let current=app.data.join("pi/files");let legacy=app.data.join("harness/files");
    if !current.exists()&&legacy.is_dir(){let _=std::fs::create_dir_all(app.data.join("pi"));let _=std::fs::rename(&legacy,&current);}
    current.join(kind)
}
pub fn stamp(app:&Shared)->Result<Stamp,String>{let(namespace,epoch)=crate::enterprise::namespace::active(&app.db())?;Ok(Stamp{namespace,epoch})}

pub fn put(app:&Shared,scope:&Stamp,kind:&str,filename:&str,data:&[u8],run:&str)->Result<Value,String>{
    scope.check(&app.db())?;name(filename)?;
    if data.len()>MAX{return Err("单个文件不能超过10MB".into())}
    let id=hex::encode(crate::carry::random::<16>());let dir=root(app,kind).join(&id);
    fs::create_dir_all(&dir).map_err(|e|e.to_string())?;
    #[cfg(unix)] {use std::os::unix::fs::PermissionsExt;fs::set_permissions(&dir,fs::Permissions::from_mode(0o700)).map_err(|e|e.to_string())?;}
    let v=json!({"id":id,"name":filename,"bytes":data.len(),"sha256":digest(data),"namespace":scope.namespace,"epoch":scope.epoch,"run_id":run,"created":crate::store::now()});
    let result=(||{super::private_write(&dir.join("data"),data)?;super::private_write(&dir.join("meta.json"),v.to_string().as_bytes())?;scope.check(&app.db())?;Ok(v.clone())})();
    if result.is_err(){let _=fs::remove_dir_all(&dir);} result
}
pub fn upload(app:&Shared,filename:&str,data:&[u8])->Result<Value,String>{
    name(filename)?;
    let ext=filename.rsplit('.').next().unwrap_or("").to_lowercase();
    if !["csv","tsv","json","xlsx","txt","md","pdf","docx","pptx"].contains(&ext.as_str()){return Err("支持CSV、TSV、JSON、XLSX、TXT、MD、PDF、DOCX、PPTX文件".into())}
    put(app,&stamp(app)?,"inputs",filename,data,"")
}
pub fn info(app:&Shared,scope:&Stamp,kind:&str,id:&str)->Result<Value,String>{
    if !valid_id(id){return Err("文件编号不正确".into())}
    scope.check(&app.db())?;
    let bytes=secure_read(&root(app,kind).join(id).join("meta.json"),16*1024)?;
    let v:Value=serde_json::from_slice(&bytes).map_err(|_|"文件元信息损坏")?;
    if v["id"]!=id||v["namespace"]!=scope.namespace||v["epoch"]!=scope.epoch{return Err("文件不属于当前身份或已经失效".into())}
    name(v["name"].as_str().ok_or("缺少文件名")?)?;Ok(v)
}
pub fn get(app:&Shared,scope:&Stamp,kind:&str,id:&str)->Result<(Value,Vec<u8>),String>{
    let v=info(app,scope,kind,id)?;let data=secure_read(&root(app,kind).join(id).join("data"),MAX)?;
    if v["sha256"]!=digest(&data)||v["bytes"].as_u64()!=Some(data.len()as u64){return Err("文件已经改变，请重新上传".into())}
    scope.check(&app.db())?;Ok((v,data))
}

/// Explicit user export. The opaque artifact chooses the filename; callers never supply a path.
pub fn save_artifact(app:&Shared,scope:&Stamp,id:&str)->Result<Value,String>{
    use std::io::Write;
    static SAVE:std::sync::Mutex<()>=std::sync::Mutex::new(());
    let _save=SAVE.lock().map_err(|_|"文件保存暂不可用")?;
    let(meta,bytes)=get(app,scope,"artifacts",id)?;
    let filename=name(meta["name"].as_str().ok_or("缺少文件名")?)?;
    let data_root=app.data.canonicalize().map_err(|e|e.to_string())?;
    if app.exports.parent().and_then(|p|p.canonicalize().ok()).as_ref()!=Some(&data_root){return Err("导出目录不在数据目录内".into())}
    match fs::create_dir(&app.exports){Ok(())=>{},Err(e)if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>return Err(e.to_string())}
    let mut base=export_directory(&app.exports)?;
    if !base.starts_with(&data_root){return Err("导出目录不在数据目录内".into())}
    for part in ["Bot",id]{let p=base.join(part);match fs::create_dir(&p){Ok(())=>{},Err(e)if e.kind()==std::io::ErrorKind::AlreadyExists=>{},Err(e)=>return Err(e.to_string())};let next=export_directory(&p)?;if next.parent()!=Some(base.as_path()){return Err("导出目录发生改变".into())}base=next;}
    let target=base.join(filename);let reused=target.try_exists().map_err(|e|e.to_string())?;
    if reused{
        if secure_read_at(&target,&target,MAX)?!=bytes{return Err("导出位置已有不同内容的文件，请先移动该文件再重试".into())}
    }else{
        let temp=base.join(format!(".{}.part",hex::encode(crate::carry::random::<16>())));
        let mut temp_created=false;
        let result=(||{
            let mut options=fs::OpenOptions::new();options.read(true).write(true).create_new(true);
            #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;options.mode(0o600);}
            #[cfg(windows)]{use std::os::windows::fs::OpenOptionsExt;options.custom_flags(0x00200000);}
            let mut file=options.open(&temp).map_err(|e|e.to_string())?;temp_created=true;check_handle(&file,&temp)?;
            file.write_all(&bytes).and_then(|_|file.sync_all()).map_err(|e|e.to_string())?;drop(file);
            scope.check(&app.db())?;
            #[cfg(windows)]{
                use std::os::windows::ffi::OsStrExt;
                let from:Vec<u16>=temp.as_os_str().encode_wide().chain(Some(0)).collect();let to:Vec<u16>=target.as_os_str().encode_wide().chain(Some(0)).collect();
                // No REPLACE_EXISTING: even a competing filesystem writer cannot be overwritten.
                // Both NUL-terminated buffers remain alive throughout this synchronous call.
                if unsafe{windows_sys::Win32::Storage::FileSystem::MoveFileExW(from.as_ptr(),to.as_ptr(),windows_sys::Win32::Storage::FileSystem::MOVEFILE_WRITE_THROUGH)}==0{return Err(std::io::Error::last_os_error().to_string())}
            }
            #[cfg(not(windows))]{fs::hard_link(&temp,&target).map_err(|e|e.to_string())?;fs::remove_file(&temp).map_err(|e|e.to_string())?;}
            Ok::<(),String>(())
        })();
        if temp_created{let _=fs::remove_file(&temp);}result?;
        if secure_read_at(&target,&target,MAX)?!=bytes{return Err("保存后的文件校验失败".into())}
    }
    scope.check(&app.db())?;
    Ok(json!({"ok":true,"id":id,"name":filename,"path":app.exports.join("Bot").join(id).join(filename).to_string_lossy(),"bytes":bytes.len(),"sha256":meta["sha256"],"reused":reused,"namespace":scope.namespace,"epoch":scope.epoch}))
}
fn export_directory(path:&Path)->Result<PathBuf,String>{
    let meta=fs::symlink_metadata(path).map_err(|e|e.to_string())?;
    if !meta.is_dir()||meta.file_type().is_symlink(){return Err("导出目录不是普通文件夹".into())}
    #[cfg(windows)]{use std::os::windows::fs::MetadataExt;if meta.file_attributes()&0x400!=0{return Err("导出目录不能是重解析点".into())}}
    path.canonicalize().map_err(|e|e.to_string())
}

#[cfg(test)]mod artifact_save_tests{
    use super::*;
    fn app()->(crate::store::TempDir,Shared){let dir=std::env::temp_dir().join(format!("nuttle-artifact-save-{}",hex::encode(crate::carry::random::<8>())));let guard=crate::store::TempDir(dir.clone());(guard,std::sync::Arc::new(crate::store::open(dir).unwrap()))}
    #[test]fn artifact_save_is_verified_idempotent_and_preserves_user_edits(){
        let(_guard,app)=app();let scope=stamp(&app).unwrap();let data=b"<html>verified report</html>";let a=put(&app,&scope,"artifacts","月报.html",data,"fixture").unwrap();let id=a["id"].as_str().unwrap();
        let first=save_artifact(&app,&scope,id).unwrap();let path=PathBuf::from(first["path"].as_str().unwrap());assert_eq!(fs::read(&path).unwrap(),data);assert_eq!(first["reused"],false);
        assert_eq!(save_artifact(&app,&scope,id).unwrap()["reused"],true);assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(),1,"no duplicate or partial files");
        fs::write(&path,b"user edited report").unwrap();assert!(save_artifact(&app,&scope,id).is_err());assert_eq!(fs::read(path).unwrap(),b"user edited report");assert_eq!(get(&app,&scope,"artifacts",id).unwrap().1,data);
    }
    #[test]fn artifact_save_rejects_hardlinked_output_and_stale_identity(){
        let(_guard,app)=app();let scope=stamp(&app).unwrap();let a=put(&app,&scope,"artifacts","report.txt",b"source","fixture").unwrap();let id=a["id"].as_str().unwrap();
        let dir=app.exports.join("Bot").join(id);fs::create_dir_all(&dir).unwrap();let original=app.data.join("user.txt");fs::write(&original,b"source").unwrap();fs::hard_link(&original,dir.join("report.txt")).unwrap();
        assert!(save_artifact(&app,&scope,id).is_err());assert_eq!(fs::read(&original).unwrap(),b"source");
        app.db().execute("UPDATE team_namespace_active SET epoch=epoch+1 WHERE id=1",[]).unwrap();assert!(save_artifact(&app,&scope,id).is_err());assert!(save_artifact(&app,&stamp(&app).unwrap(),id).is_err());
    }
    #[test]fn artifact_save_reports_blocked_destination_and_keeps_source(){
        let(_guard,app)=app();let scope=stamp(&app).unwrap();let a=put(&app,&scope,"artifacts","report.json",b"{}","fixture").unwrap();let id=a["id"].as_str().unwrap();fs::write(&app.exports,b"not a directory").unwrap();
        assert!(save_artifact(&app,&scope,id).is_err());assert_eq!(get(&app,&scope,"artifacts",id).unwrap().1,b"{}");assert_eq!(fs::read(&app.exports).unwrap(),b"not a directory");
    }
    #[test]fn component_status_lists_sdk_and_node_without_false_readiness(){
        let(_guard,app)=app();let value=super::super::runtime::status(&app);let list=value["components"].as_array().unwrap();assert_eq!(list.len(),2);assert_eq!(list[0]["name"],"Pi coding-agent SDK");assert_eq!(list[1]["version"],"22.23.2");assert_eq!(value["installed"],false);
    }
}
/// Reject links using the opened handle as well as the pathname. Windows hardlinks
/// are not symlinks; nNumberOfLinks must be checked independently.
pub fn secure_read(path:&Path,max:usize)->Result<Vec<u8>,String>{
    let expected=path.canonicalize().map_err(|e|e.to_string())?;
    secure_read_at(path,&expected,max)
}
pub fn secure_read_at(path:&Path,expected:&Path,max:usize)->Result<Vec<u8>,String>{
    if path.canonicalize().map_err(|e|e.to_string())?!=expected{return Err("文件不在预期目录".into())}
    let before=fs::symlink_metadata(path).map_err(|e|e.to_string())?;
    if !before.is_file()||before.file_type().is_symlink(){return Err("只允许普通独立文件".into())}
    let mut opts=fs::OpenOptions::new();opts.read(true);
    #[cfg(windows)] {use std::os::windows::fs::OpenOptionsExt;opts.custom_flags(0x00200000);}
    let file=opts.open(path).map_err(|e|e.to_string())?;
    check_handle(&file,expected)?;
    if file.metadata().map_err(|e|e.to_string())?.len()>max as u64{return Err("文件超过大小限制".into())}
    let mut bytes=Vec::new();file.take(max as u64+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
    if bytes.len()>max{return Err("文件超过大小限制".into())}Ok(bytes)
}
#[cfg(windows)]
fn check_handle(file:&File,expected:&Path)->Result<(),String>{
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle,BY_HANDLE_FILE_INFORMATION,GetFinalPathNameByHandleW};
    let mut info:BY_HANDLE_FILE_INFORMATION=unsafe{std::mem::zeroed()};
    // Valid, owned file handle and writable buffers live throughout these calls.
    if unsafe{GetFileInformationByHandle(file.as_raw_handle(),&mut info)}==0{return Err(std::io::Error::last_os_error().to_string())}
    if info.nNumberOfLinks!=1||info.dwFileAttributes&(0x400|0x10)!=0{return Err("拒绝硬链接、重解析点或目录".into())}
    let mut buf=vec![0u16;32768];let n=unsafe{GetFinalPathNameByHandleW(file.as_raw_handle(),buf.as_mut_ptr(),buf.len()as u32,0)}as usize;
    if n==0||n>=buf.len(){return Err("无法核对文件最终路径".into())}
    if PathBuf::from(String::from_utf16_lossy(&buf[..n]))!=expected{return Err("文件路径在读取期间发生改变".into())}Ok(())
}
#[cfg(unix)]
fn check_handle(file:&File,expected:&Path)->Result<(),String>{
    use std::os::unix::fs::MetadataExt;
    if file.metadata().map_err(|e|e.to_string())?.nlink()!=1{return Err("拒绝硬链接".into())}
    #[cfg(target_os="linux")] {use std::os::fd::AsRawFd;let final_path=fs::read_link(format!("/proc/self/fd/{}",file.as_raw_fd())).map_err(|e|e.to_string())?;if final_path!=expected{return Err("文件路径已经改变".into())}}
    #[cfg(target_os="macos")] {
        use std::os::fd::AsRawFd;use std::os::unix::ffi::OsStrExt;
        let mut buf=vec![0u8;libc::PATH_MAX as usize];
        // F_GETPATH 写入以 NUL 结尾的路径，缓冲区为 PATH_MAX
        if unsafe{libc::fcntl(file.as_raw_fd(),libc::F_GETPATH,buf.as_mut_ptr())}==-1{return Err(std::io::Error::last_os_error().to_string())}
        let n=buf.iter().position(|&b|b==0).unwrap_or(buf.len());
        if Path::new(std::ffi::OsStr::from_bytes(&buf[..n]))!=expected{return Err("文件路径已经改变".into())}
    }
    #[cfg(not(any(target_os="linux",target_os="macos")))] {let _=expected;return Err("当前平台的安全文件导入尚未验证".into());}
    #[allow(unreachable_code)] Ok(())
}
