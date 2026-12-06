//! Pinned official Node + bundled npm. pnpm view delegates to npm; never pick a user's global npm.
use std::{path::{Path,PathBuf},io::Read};
use serde_json::{json,Value};
use crate::store::Shared;
use super::{files,runtime,download};
pub fn root(app:&Shared)->Result<PathBuf,String>{Ok(runtime::work_root(app)?.join("toolchains/node-v22.23.2").join(runtime::platform()?))}
pub fn bin(root:&Path)->PathBuf{if cfg!(windows){root.to_path_buf()}else{root.join("bin")}}
pub fn package()->Result<Value,String>{let all:Value=serde_json::from_str(include_str!("node-lock.json")).map_err(|e|e.to_string())?;all.get(runtime::platform()?).cloned().ok_or("没有当前平台的固定Node/npm组件".into())}
fn node()->&'static str{if cfg!(windows){"node.exe"}else{"bin/node"}}
fn cli()->&'static str{if cfg!(windows){"node_modules/npm/bin/npm-cli.js"}else{"lib/node_modules/npm/bin/npm-cli.js"}}
fn ready(root:&Path,pkg:&Value)->bool{
    let Ok(bytes)=std::fs::read(root.join("installed.json"))else{return false};let Ok(v)=serde_json::from_slice::<Value>(&bytes)else{return false};
    if v["archive_sha256"]!=pkg["sha256"]{return false}
    for rel in [node(),cli()]{let Ok(b)=files::secure_read(&root.join(rel),160*1024*1024)else{return false};if v["files"][rel]!=files::digest(&b){return false}}
    true
}
pub async fn ensure<F>(app:&Shared,report:F)->Result<PathBuf,String> where F:Fn(download::Update)->Result<(),String>+Send+Sync {
    let pkg=package()?;let root=root(app)?;let p=root.clone();let q=pkg.clone();if tokio::task::spawn_blocking(move||ready(&p,&q)).await.map_err(|e|e.to_string())?{return Ok(root)}
    let bytes=download::fetch(&app.data.join("pi/downloads"),&pkg,Default::default(),report).await?;
    let p=root.clone();tokio::task::spawn_blocking(move||unpack(&bytes,&pkg,&p)).await.map_err(|e|e.to_string())??;Ok(root)
}
fn selected(rel:&str)->bool{
    if cfg!(windows){rel=="node.exe"||rel=="npm.cmd"||rel=="LICENSE"||rel.starts_with("node_modules/npm/")}
    else{rel=="bin/node"||rel=="LICENSE"||rel.starts_with("lib/node_modules/npm/")}
}
fn put(stage:&Path,rel:&str,reader:&mut dyn Read,size:u64,total:&mut u64)->Result<(),String>{
    if !runtime::safe_relative(rel)||size>160*1024*1024||*total+size>256*1024*1024{return Err("Node/npm组件路径或大小无效".into())}
    let mut b=vec![];reader.take(size+1).read_to_end(&mut b).map_err(|e|e.to_string())?;if b.len()as u64!=size{return Err("Node/npm组件成员长度不匹配".into())}
    let path=stage.join(rel);std::fs::create_dir_all(path.parent().ok_or("组件目录无效")?).map_err(|e|e.to_string())?;super::private_write(&path,&b)?;*total+=size;Ok(())
}
fn unpack(bytes:&[u8],pkg:&Value,root:&Path)->Result<(),String>{
    let stage=root.with_extension(format!("staging-{}",hex::encode(crate::carry::random::<8>())));std::fs::create_dir_all(&stage).map_err(|e|e.to_string())?;
    let result=(||{
        let prefix=pkg["prefix"].as_str().ok_or("Node包前缀缺失")?;let mut total=0;
        if pkg["format"]=="zip"{
            let mut archive=zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e|e.to_string())?;
            for i in 0..archive.len(){let mut e=archive.by_index(i).map_err(|e|e.to_string())?;let Some(rel)=e.name().strip_prefix(prefix).map(str::to_owned)else{continue};if e.is_dir()||!selected(&rel){continue}
                if e.unix_mode().is_some_and(|m|m&0o170000==0o120000){return Err("Node组件不能包含文件链接".into())}let size=e.size();put(&stage,&rel,&mut e,size,&mut total)?;
            }
        }else{
            let mut archive=tar::Archive::new(flate2::read::GzDecoder::new(bytes));
            for e in archive.entries().map_err(|e|e.to_string())?{let mut e=e.map_err(|e|e.to_string())?;let name=e.path().map_err(|e|e.to_string())?.to_string_lossy().to_string();let Some(rel)=name.strip_prefix(prefix)else{continue};if !e.header().entry_type().is_file()||!selected(rel){continue}let size=e.size();put(&stage,rel,&mut e,size,&mut total)?;}
        }
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;std::fs::set_permissions(stage.join(node()),std::fs::Permissions::from_mode(0o700)).map_err(|e|e.to_string())?;
            let quote=|s:&str|format!("'{}'",s.replace('\'',"'\"'\"'"));
            let wrapper=format!("#!/bin/sh\nexec {} {} \"$@\"\n",quote(&root.join(node()).to_string_lossy()),quote(&root.join(cli()).to_string_lossy()));
            super::private_write(&stage.join("bin/npm"),wrapper.as_bytes())?;std::fs::set_permissions(stage.join("bin/npm"),std::fs::Permissions::from_mode(0o700)).map_err(|e|e.to_string())?;
        }
        let mut hashes=serde_json::Map::new();for rel in [node(),cli()]{hashes.insert(rel.into(),json!(files::digest(&std::fs::read(stage.join(rel)).map_err(|e|e.to_string())?)));}
        super::private_write(&stage.join("installed.json"),json!({"archive_sha256":pkg["sha256"],"files":hashes,"npm_version":pkg["npm_version"]}).to_string().as_bytes())?;
        if root.exists(){if ready(root,pkg){return Ok(())}return Err("现有Node/npm组件损坏，未覆盖正在使用的目录".into())}
        std::fs::rename(&stage,root).map_err(|e|e.to_string())?;Ok(())
    })();
    // stage is an owned random sibling, never derived from an archive path.
    if stage.exists(){let _=std::fs::remove_dir_all(stage);}result
}
