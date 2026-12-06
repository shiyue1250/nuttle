//! Bounded, read-only artifact viewing. No scripts, macros, formulas or external links run here.
use std::io::{Cursor,Read};
use quick_xml::{Reader,events::Event};
use serde_json::{json,Value};
use crate::{store::Shared,enterprise::namespace::Stamp};

pub fn artifact(app:&Shared,stamp:&Stamp,id:&str,sheet:usize)->Result<Value,String>{
    let(meta,bytes)=super::files::get(app,stamp,"artifacts",id)?;
    let name=meta["name"].as_str().unwrap_or("");let ext=name.rsplit('.').next().unwrap_or("").to_lowercase();
    let mut out=json!({"id":id,"name":name,"bytes":bytes.len(),"namespace":stamp.namespace,"epoch":stamp.epoch,"truncated":false});
    if ext=="xlsx"{
        match xlsx(&bytes,sheet){Ok(v)=>{for(k,v)in v.as_object().unwrap(){out[k]=v.clone();}},Err(e)=>{out["kind"]=json!("unavailable");out["error"]=json!(e);}}
    }else if ["html","htm","json","csv","tsv","txt","md"].contains(&ext.as_str()){
        let text=std::str::from_utf8(&bytes).map(str::to_owned).unwrap_or_else(|_|encoding_rs::GB18030.decode(&bytes).0.into_owned());
        out["kind"]=json!(if ext=="htm"{"html"}else{ext.as_str()});out["text"]=json!(text.trim_start_matches('\u{feff}').chars().take(1_000_000).collect::<String>());out["truncated"]=json!(text.chars().count()>1_000_000);
    }else{out["kind"]=json!("unavailable");out["error"]=json!("此文件可下载后查看");}
    stamp.check(&app.db())?;Ok(out)
}
fn entry(z:&mut zip::ZipArchive<Cursor<&[u8]>>,name:&str,cap:u64)->Result<Vec<u8>,String>{
    let f=z.by_name(name).map_err(|_|format!("缺少Excel内容：{name}"))?;if f.size()>cap{return Err("Excel内容超过查看限制".into())}
    let mut bytes=vec![];f.take(cap+1).read_to_end(&mut bytes).map_err(|e|e.to_string())?;if bytes.len()as u64>cap{return Err("Excel内容超过查看限制".into())}Ok(bytes)
}
fn attrs(e:&quick_xml::events::BytesStart<'_>,key:&str)->String{
    e.attributes().flatten().find(|a|a.key.local_name().as_ref()==key).and_then(|a|a.unescape_value().ok().map(|v|v.into_owned())).unwrap_or_default()
}
fn reference(g:&quick_xml::events::BytesRef<'_>)->String{
    if let Ok(Some(c))=g.resolve_char_ref(){return c.to_string()}
    match g.as_ref(){"amp"=>"&","lt"=>"<","gt"=>">","quot"=>"\"","apos"=>"'",_=>""}.into()
}
fn xlsx(bytes:&[u8],selected:usize)->Result<Value,String>{
    let mut zip=zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_|"无法读取Excel文件")?;
    if zip.len()>512{return Err("Excel条目超过查看限制".into())}
    let mut total=0u64;for i in 0..zip.len(){total=total.checked_add(zip.by_index(i).map_err(|e|e.to_string())?.size()).ok_or("Excel内容过大")?;if total>64*1024*1024{return Err("Excel展开大小超过查看限制".into())}}
    let workbook=entry(&mut zip,"xl/workbook.xml",1024*1024)?;let mut r=Reader::from_reader(workbook.as_slice());let mut sheets=vec![];
    loop{match r.read_event().map_err(|e|e.to_string())?{Event::Start(e)|Event::Empty(e)if e.local_name().as_ref()=="sheet"=>{if sheets.len()>=32{return Err("Excel工作表超过32个，请下载后查看".into())}sheets.push((attrs(&e,"name"),attrs(&e,"id")));},Event::DocType(_)=>return Err("不支持带DTD的Excel".into()),Event::Eof=>break,_=>{}}}
    let(name,rid)=sheets.get(selected).ok_or("工作表不存在")?;
    let rels=entry(&mut zip,"xl/_rels/workbook.xml.rels",1024*1024)?;let mut r=Reader::from_reader(rels.as_slice());let mut target=None;
    loop{match r.read_event().map_err(|e|e.to_string())?{Event::Start(e)|Event::Empty(e)if e.local_name().as_ref()=="Relationship"&&attrs(&e,"Id")==*rid=>{if attrs(&e,"TargetMode")=="External"||!attrs(&e,"Type").ends_with("/worksheet"){return Err("不读取外部工作表".into())}target=Some(attrs(&e,"Target"));},Event::DocType(_)=>return Err("不支持带DTD的Excel".into()),Event::Eof=>break,_=>{}}}
    let target=target.ok_or("工作表引用不存在")?;let path=if target.starts_with('/') {target.trim_start_matches('/').to_string()}else{format!("xl/{target}")};
    if !path.starts_with("xl/worksheets/")||!path.ends_with(".xml")||!super::runtime::safe_relative(&path){return Err("工作表引用无效".into())}
    let mut shared=vec![];
    if zip.file_names().any(|n|n=="xl/sharedStrings.xml"){
        let data=entry(&mut zip,"xl/sharedStrings.xml",8*1024*1024)?;let mut r=Reader::from_reader(data.as_slice());let mut current=String::new();let mut text=false;
        loop{match r.read_event().map_err(|e|e.to_string())?{Event::Empty(e)if e.local_name().as_ref()=="si"=>{if shared.len()>=50_000{return Err("Excel共享文本超过查看限制".into())}shared.push(String::new());},Event::Start(e)if e.local_name().as_ref()=="si"=>current.clear(),Event::Start(e)if e.local_name().as_ref()=="t"=>text=true,Event::End(e)if e.local_name().as_ref()=="t"=>text=false,Event::Text(t)if text=>current.push_str(&t.xml10_content()),Event::GeneralRef(g)if text=>current.push_str(&reference(&g)),Event::End(e)if e.local_name().as_ref()=="si"=>{if shared.len()>=50_000{return Err("Excel共享文本超过查看限制".into())}shared.push(current.clone());},Event::DocType(_)=>return Err("不支持带DTD的Excel".into()),Event::Eof=>break,_=>{}}}
    }
    let data=entry(&mut zip,&path,16*1024*1024)?;let mut r=Reader::from_reader(data.as_slice());let mut rows:Vec<Vec<String>>=vec![];let mut row=vec![];let mut row_index=0usize;let mut col=0usize;let mut kind=String::new();let mut value=String::new();let mut formula=String::new();let mut capture=0;let mut truncated=false;let mut shown=0usize;
    loop{match r.read_event().map_err(|e|e.to_string())?{
        Event::Start(e)if e.local_name().as_ref()=="row"=>{row_index=attrs(&e,"r").parse().unwrap_or(rows.len()+1);if row_index==0||row_index<=rows.len(){return Err("Excel行号无效".into())}if row_index>200{truncated=true;break}row.clear();col=0;},
        Event::Start(e)if e.local_name().as_ref()=="c"=>{let at=attrs(&e,"r");if !at.is_empty(){let mut n=0usize;for c in at.bytes().take_while(u8::is_ascii_alphabetic){n=n.checked_mul(26).and_then(|n|n.checked_add((c.to_ascii_uppercase()-b'A'+1)as usize)).ok_or("Excel列号无效")?;}if n==0||n>16384{return Err("Excel列号无效".into())}col=n-1;}kind=attrs(&e,"t");value.clear();formula.clear();},
        Event::Start(e)if matches!(e.local_name().as_ref(),"v"|"t"|"f")=>capture=if e.local_name().as_ref()=="f"{2}else{1},
        Event::End(e)if matches!(e.local_name().as_ref(),"v"|"t"|"f")=>capture=0,
        Event::Text(t)if capture!=0=>{let text=t.xml10_content();let dest=if capture==2{&mut formula}else{&mut value};let left=2000usize.saturating_sub(dest.chars().count());if text.chars().count()>left{truncated=true}dest.extend(text.chars().take(left));},
        Event::GeneralRef(g)if capture!=0=>{if capture==2{formula.push_str(&reference(&g))}else{value.push_str(&reference(&g))}},
        Event::End(e)if e.local_name().as_ref()=="c"=>{if col<30{let text=if kind=="s"{shared.get(value.trim().parse::<usize>().map_err(|_|"共享文本编号无效")?).ok_or("共享文本编号越界")?.clone()}else if value.is_empty()&&!formula.is_empty(){format!("={formula}")}else{value.clone()};if text.chars().count()>2000{truncated=true}let text:String=text.chars().take(2000).collect();shown+=text.len();if shown>500_000{truncated=true;break}while row.len()<=col{row.push(String::new())}row[col]=text;}else{truncated=true}col+=1;},
        Event::End(e)if e.local_name().as_ref()=="row"=>{while rows.len()<row_index{rows.push(vec![])}if row_index>0{rows[row_index-1]=std::mem::take(&mut row);}},
        Event::DocType(_)=>return Err("不支持带DTD的Excel".into()),Event::Eof=>break,_=>{}
    }}
    Ok(json!({"kind":"xlsx","sheet":selected,"sheet_name":name,"sheets":sheets.iter().map(|s|&s.0).collect::<Vec<_>>(),"rows":rows,"truncated":truncated}))
}

#[cfg(test)]mod artifact_preview_tests{
    use super::*;use std::io::Write;
    fn book(external:bool,xml:&str)->Vec<u8>{
        book_shared(external,xml,"<sst><si/><si><t>名称&amp;单位</t></si></sst>")
    }
    fn book_shared(external:bool,xml:&str,shared:&str)->Vec<u8>{
        let cursor=Cursor::new(Vec::new());let mut z=zip::ZipWriter::new(cursor);let options=zip::write::SimpleFileOptions::default();
        let workbook=r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="第二张在前" r:id="r2"/><sheet name="第一张在后" r:id="r1"/></sheets></workbook>"#;
        let rels=format!(r#"<Relationships><Relationship Id="r2" Type="urn:test/worksheet" Target="worksheets/sheet2.xml" {}/><Relationship Id="r1" Type="urn:test/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,if external{"TargetMode=\"External\""}else{""});
        for(name,body)in[("xl/workbook.xml",workbook),("xl/_rels/workbook.xml.rels",&rels),("xl/sharedStrings.xml",shared),("xl/worksheets/sheet2.xml",xml),("xl/worksheets/sheet1.xml","<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>other</t></is></c></row></sheetData></worksheet>")]{z.start_file(name,options).unwrap();z.write_all(body.as_bytes()).unwrap();}z.finish().unwrap().into_inner()
    }
    #[test]fn artifact_preview_xlsx_preserves_workbook_order_sparse_columns_and_shared_text(){
        let data=book(false,"<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>1</v></c><c r=\"C1\"><v>30</v></c></row><row r=\"3\"><c r=\"B3\"><f>SUM(C1)</f></c></row></sheetData></worksheet>");
        let v=xlsx(&data,0).unwrap();assert_eq!(v["sheet_name"],"第二张在前");assert_eq!(v["rows"][0],json!(["名称&单位","","30"]));assert_eq!(v["rows"][1],json!([]));assert_eq!(v["rows"][2],json!(["","=SUM(C1)"]));assert_eq!(xlsx(&data,1).unwrap()["rows"][0][0],"other");assert!(xlsx(&data,2).is_err());
    }
    #[test]fn artifact_preview_xlsx_rejects_external_references_and_limits_rows(){
        let xml="<worksheet><sheetData><row r=\"201\"><c r=\"A201\"><v>1</v></c></row></sheetData></worksheet>";
        assert!(xlsx(&book(true,xml),0).is_err());let v=xlsx(&book(false,xml),0).unwrap();assert_eq!(v["truncated"],true);assert_eq!(v["rows"],json!([]));assert!(xlsx(b"not a zip",0).is_err());
    }
    #[test]fn artifact_preview_marks_clipped_shared_cells(){
        let shared=format!("<sst><si><t>{}</t></si></sst>","x".repeat(2001));let data=book_shared(false,"<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c></row></sheetData></worksheet>",&shared);
        let v=xlsx(&data,0).unwrap();assert_eq!(v["truncated"],true);assert_eq!(v["rows"][0][0].as_str().unwrap().len(),2000);
    }
    #[test]fn artifact_preview_reads_without_exporting_and_rejects_stale_identity(){
        let dir=std::env::temp_dir().join(format!("artifact-preview-{}",hex::encode(crate::carry::random::<8>())));let _guard=crate::store::TempDir(dir.clone());let app=std::sync::Arc::new(crate::store::open(dir).unwrap());let stamp=super::super::files::stamp(&app).unwrap();
        let m=super::super::files::put(&app,&stamp,"artifacts","report.html",b"<h1>Report</h1>","test").unwrap();let id=m["id"].as_str().unwrap();let v=artifact(&app,&stamp,id,0).unwrap();assert_eq!(v["kind"],"html");assert_eq!(v["text"],"<h1>Report</h1>");assert!(!app.exports.exists(),"opening must not export files");app.db().execute("UPDATE team_namespace_active SET epoch=epoch+1 WHERE id=1",[]).unwrap();assert!(artifact(&app,&stamp,id,0).is_err());
    }
}
