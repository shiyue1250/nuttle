//! Desktop consent previews. Browser requests never supply imported project bodies.
use rusqlite::{params,Connection};
use serde_json::{json,Value};
use crate::store::{self,Shared};
use super::{projects,session::Auth,transport::{Failure,Result}};

pub(super) fn action(value:&str)->bool {matches!(value,"transfer_start"|"transfer_approve"|"transfer_reject"|"transfer_cancel"|"transfer_commit")}
pub(super) fn withdraw(value:&str)->bool {matches!(value,"transfer_reject"|"transfer_cancel")}
fn id(v:&Value,n:usize)->bool {v.as_str().is_some_and(|s|s.len()==n&&s.bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c)))}
fn positive(v:&Value)->bool {v.as_i64().is_some_and(|n|n>0&&n<=9_007_199_254_740_991)}
fn bad()->Failure {Failure::at(502,"企业归属申请响应不正确")}
pub(super) async fn supported(app:&Shared,auth:&Auth)->Result<bool> {
    let identity=tokio::task::block_in_place(||super::session::private_identity(&app.db()))?.ok_or_else(||Failure::at(403,"请先连接企业服务"))?;
    let v=super::session::probe(&auth.base).await?;
    if identity.namespace!=auth.namespace||identity.endpoint!=auth.base||v["instance_id"]!=identity.instance_id||v["server_public_key"]!=identity.server_pub {return Err(Failure::at(409,"企业实例或身份已改变，请刷新"))}
    Ok(v["project_authority"]==true&&v["project_commands_version"]==1&&v["project_transfers_version"]==1&&v["project_hierarchy_version"]==1)
}
fn checked(value:Value,team:&str,user:i64)->Result<Value> {
    if !id(&value["id"],24)||value["team"]!=team||!id(&value["root"],24)||!id(&value["graph_hash"],64)||!positive(&value["initiator"])
        ||!matches!(value["state"].as_str(),Some("collecting"|"ready"|"committed"|"rejected"|"cancelled"|"expired"|"stale"))
        ||["created","expires","updated"].iter().any(|k|value[*k].as_i64().is_none_or(|n|n<0)) {return Err(bad())}
    let parts=value["parts"].as_array().filter(|p|!p.is_empty()&&p.len()<=500).ok_or_else(bad)?;
    let mut ids=std::collections::HashSet::new();let mut safe=Vec::new();
    for p in parts {
        if !id(&p["id"],24)||!ids.insert(p["id"].as_str().unwrap())||!positive(&p["owner"])||!positive(&p["base"])||!matches!(p["decision"].as_str(),Some("pending"|"approved")){return Err(bad())}
        let mut q=json!({"id":p["id"],"owner":p["owner"],"base":p["base"],"decision":p["decision"],"approved_at":p["approved_at"]});
        if p["owner"]==user&&!p["data"].is_null(){q["data"]=p["data"].clone();}
        safe.push(q);
    }
    if !ids.contains(value["root"].as_str().unwrap()){return Err(bad())}
    Ok(json!({"id":value["id"],"team":value["team"],"root":value["root"],"initiator":value["initiator"],"state":value["state"],"graph_hash":value["graph_hash"],"created":value["created"],"expires":value["expires"],"updated":value["updated"],"parts":safe}))
}
async fn get(auth:&Auth,team:&str,oid:&str)->Result<Value> {
    let v=projects::request(&auth.base,&auth.token,json!({"action":"transfer_get","team":team,"id":oid})).await?;
    let v=checked(v,team,auth.user)?;
    if v["id"]!=oid{return Err(bad())}Ok(v)
}
fn local_parts(db:&Connection,row:&Value,user:i64)->Result<Vec<Value>> {
    let mappings:Value=serde_json::from_str(&store::setting(db,"team_shares","{}")).map_err(|_|Failure::at(500,"本机项目来源映射损坏"))?;
    let team=row["team"].as_str().ok_or_else(bad)?;let mut parts=Vec::new();
    for p in row["parts"].as_array().ok_or_else(bad)?.iter().filter(|p|p["owner"]==user) {
        let oid=p["id"].as_str().ok_or_else(bad)?;
        let candidates=mappings.as_object().ok_or_else(||Failure::at(500,"本机来源映射不正确"))?.iter()
            .filter(|(src,s)|src.starts_with("project:")&&s["team"]==team&&s["obj"]==oid&&s["mode"]!="enterprise").collect::<Vec<_>>();
        if candidates.len()!=1{return Err(Failure::at(409,"此来源的个人原件或共享映射已改变，请在原电脑刷新后确认"))}
        let (src,_)=candidates[0];let project=src.trim_start_matches("project:").parse::<i64>().ok().filter(|n|*n>0).ok_or_else(||Failure::at(409,"个人项目来源编号不正确"))?;
        let ver=db.query_row("SELECT ver FROM team_cache WHERE team_id=?1 AND obj_id=?2 AND readable=1",params![team,oid],|r|r.get::<_,i64>(0)).map_err(|_|Failure::at(409,"请先同步此来源项目"))?;
        if Some(ver)!=p["base"].as_i64(){return Err(Failure::at(409,"来源缓存版本已改变，请刷新归属申请"))}
        let data=crate::team::corporate_projection(db,team,oid,project,user).map_err(|e|Failure::at(409,e))?;
        parts.push(json!({"id":oid,"base":p["base"],"data":data,"source_ref":src}));
    }
    if parts.is_empty(){return Err(Failure::at(403,"此申请没有需要你确认的来源部分"))}
    parts.sort_by(|a,b|a["id"].as_str().cmp(&b["id"].as_str()));
    if json!(parts).to_string().len()>16*1024*1024{return Err(Failure::at(413,"本次来源协作内容超过提交上限"))}
    Ok(parts)
}
fn preview_hash(row:&Value,parts:&[Value])->Result<String> {
    super::project_commands::digest(&json!({"id":row["id"],"root":row["root"],"graph_hash":row["graph_hash"],"parts":parts}))
}
pub(super) async fn query(app:&Shared,auth:&Auth,b:&Value)->Result<Value> {
    let team=b["team"].as_str().filter(|_|id(&b["team"],24)).ok_or_else(||Failure::at(400,"团队编号不正确"))?;
    if b["action"]=="transfer_list" {
        if ["page","size"].iter().any(|k|b.get(*k).is_some()&&b[*k].as_u64().is_none()){return Err(Failure::at(400,"分页参数不正确"))}
        let page=b["page"].as_u64().unwrap_or(1);let size=b["size"].as_u64().unwrap_or(20);
        if page==0||page>1_000_000||size==0||size>200{return Err(Failure::at(400,"分页参数不正确"))}
        if b.get("active_only").is_some()&&!b["active_only"].is_boolean(){return Err(Failure::at(400,"申请状态筛选不正确"))}
        let v=projects::request(&auth.base,&auth.token,json!({"action":"transfer_list","team":team,"page":page,"size":size,"active_only":b["active_only"].as_bool().unwrap_or(false)})).await?;
        if v["page"]!=page||v["size"]!=size||v["total"].as_u64().is_none(){return Err(bad())}
        let list=v["list"].as_array().filter(|l|l.len()<=size as usize).ok_or_else(bad)?.iter().map(|r|{
            let mut row=checked(r.clone(),team,auth.user)?;
            for p in row["parts"].as_array_mut().unwrap(){p.as_object_mut().unwrap().remove("data");}Ok(row)
        }).collect::<Result<Vec<_>>>()?;
        return Ok(json!({"list":list,"total":v["total"],"page":page,"size":size}));
    }
    let oid=b["id"].as_str().filter(|_|id(&b["id"],24)).ok_or_else(||Failure::at(400,"申请编号不正确"))?;
    let mut row=get(auth,team,oid).await?;
    if matches!(row["state"].as_str(),Some("collecting"|"ready"))&&row["parts"].as_array().unwrap().iter().any(|p|p["owner"]==auth.user) {
        match tokio::task::block_in_place(||local_parts(&app.db(),&row,auth.user)) {
            Ok(parts)=>{row["preview_hash"]=json!(preview_hash(&row,&parts)?);row["local_preview"]=json!(parts.iter().map(|p|json!({"id":p["id"],"base":p["base"],"data":p["data"]})).collect::<Vec<_>>());},
            Err(e)=>row["preview_error"]=json!(e.message),
        }
    }
    Ok(row)
}
pub(crate) async fn refresh_pending(app:&Shared,auth:&Auth,team:&str)->Result<()> {
    if !supported(app,auth).await? {return Ok(())}
    let value=query(app,auth,&json!({"action":"transfer_list","team":team,"page":1,"size":20,"active_only":true})).await?;
    tokio::task::block_in_place(||{
        let db=app.db();let mut state:Value=serde_json::from_str(&store::setting(&db,"teams","{}")).map_err(|_|Failure::at(500,"团队缓存不正确"))?;
        if let Some(t)=state["teams"].as_array_mut().and_then(|rows|rows.iter_mut().find(|t|t["id"]==team)){
            t["transfers"]=value["list"].clone();store::set_setting(&db,"teams",&state.to_string()).map_err(|e|Failure::at(500,e.to_string()))?;
        }Ok(())
    })
}
pub(super) async fn prepare(app:&Shared,auth:&Auth,b:&Value)->Result<(Value,String)> {
    let allowed=["action","team","id","base","graph_hash","preview_hash","request_id","confirm"];
    if b.as_object().is_none_or(|m|m.keys().any(|k|!allowed.contains(&k.as_str()))){return Err(Failure::at(400,"归属操作包含不适用字段"))}
    let team=b["team"].as_str().filter(|_|id(&b["team"],24)).ok_or_else(||Failure::at(400,"团队编号不正确"))?;
    let oid=b["id"].as_str().filter(|_|id(&b["id"],24)).ok_or_else(||Failure::at(400,"项目或申请编号不正确"))?;
    let mut payload=b.clone();payload.as_object_mut().unwrap().remove("preview_hash");
    if b["action"]=="transfer_start" {
        tokio::task::block_in_place(||{
            let db=app.db();let o=crate::team::object(&db,team,oid).ok_or_else(||Failure::at(404,"个人共享项目不存在"))?;
            if o["meta"]["owner"]!=auth.user||!o["meta"]["parent"].is_null()||o["meta"]["authority"]=="enterprise"||o["meta"]["ver"]!=b["base"]{return Err(Failure::at(409,"项目来源或版本已改变，请刷新"))}Ok(())
        })?;
        return Ok((payload,oid.to_owned()));
    }
    let row=get(auth,team,oid).await?;
    if row["graph_hash"]!=b["graph_hash"]{return Err(Failure::at(409,"归属申请已改变，请重新预览"))}
    if !matches!(row["state"].as_str(),Some("collecting"|"ready")){return Err(Failure::at(409,"归属申请已结束，请重新查看"))}
    if b["action"]=="transfer_approve" {
        let parts=tokio::task::block_in_place(||local_parts(&app.db(),&row,auth.user))?;
        if b["preview_hash"]!=preview_hash(&row,&parts)? {return Err(Failure::at(409,"本人来源内容在预览后已改变，请重新核对"))}
        payload["parts"]=json!(parts);
    }
    if payload.to_string().len()>16*1024*1024{return Err(Failure::at(413,"来源协作内容超过本机提交上限"))}
    Ok((payload,row["root"].as_str().unwrap().to_owned()))
}
pub(super) fn receipt(payload:&Value,root:Option<&str>,value:&Value)->Option<Value> {
    if value["ok"]!=true||value["id"].as_str()!=root||!id(&value["id"],24)||!id(&value["transfer"],24)
        ||payload["action"]!="transfer_start"&&value["transfer"]!=payload["id"]
        ||!matches!(value["state"].as_str(),Some("collecting"|"ready"|"committed"|"rejected"|"cancelled"|"expired"|"stale")){return None}
    Some(json!({"ok":true,"id":value["id"],"transfer":value["transfer"],"state":value["state"],"already_applied":value["already_applied"]==true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_summary_rejects_duplicate_parts_and_never_returns_another_contributors_body(){
        let (team,root,child,transfer)=("a".repeat(24),"b".repeat(24),"c".repeat(24),"d".repeat(24));
        let row=json!({"id":transfer,"team":team,"root":root,"initiator":1,"graph_hash":"e".repeat(64),"state":"collecting","created":1,"updated":1,"expires":100,"parts":[{"id":root,"owner":1,"base":1,"decision":"approved","data":{"name":"Mine"}},{"id":child,"owner":2,"base":1,"decision":"approved","data":{"name":"DO_NOT_RETURN_OTHER_BODY"}}]});
        let safe=checked(row.clone(),&team,1).unwrap();assert_eq!(safe["parts"][0]["data"]["name"],"Mine");assert!(!safe.to_string().contains("DO_NOT_RETURN_OTHER_BODY"));
        let mut duplicate=row;duplicate["parts"][1]["id"]=json!(root);assert_eq!(checked(duplicate,&team,1).unwrap_err().status,502);
    }
    #[test]
    fn consent_hash_changes_with_local_content_and_receipts_keep_distinct_root_and_request_ids(){
        let root="a".repeat(24);let transfer="b".repeat(24);let row=json!({"id":transfer,"root":root,"graph_hash":"c".repeat(64)});
        let parts=vec![json!({"id":root,"base":4,"source_ref":"project:7","data":{"name":"Reviewed","items":[]}})];let first=preview_hash(&row,&parts).unwrap();
        let mut changed=parts;changed[0]["data"]["name"]=json!("Changed after review");assert_ne!(first,preview_hash(&row,&changed).unwrap());
        let payload=json!({"action":"transfer_approve","id":transfer});let reply=json!({"ok":true,"id":root,"transfer":transfer,"state":"ready"});
        assert!(receipt(&payload,Some(&root),&reply).is_some());assert!(receipt(&payload,Some(&transfer),&reply).is_none());
        let mut wrong=reply;wrong["transfer"]=json!("d".repeat(24));assert!(receipt(&payload,Some(&root),&wrong).is_none());
    }
}
