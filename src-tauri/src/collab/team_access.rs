//! Access requests record intent; existing project authority grants actual membership.
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use crate::{store::Shared,enterprise::{session::Auth,transport::{self,Failure,Result}}};

fn id(v:&Value,n:usize)->bool {v.as_str().is_some_and(|s|s.len()==n&&s.bytes().all(|c|c.is_ascii_digit()||(b'a'..=b'f').contains(&c)))}
fn bad()->Failure {Failure::at(502,"访问申请响应不正确，请重新读取")}
fn validate(v:&Value,list:bool)->Result<()> {
    if v["access_requests_version"]!=1{return Err(Failure::at(503,"请升级团队服务以支持访问申请"))}
    let valid=|r:&Value|id(&r["project"],24)&&r["user"].as_i64().is_some_and(|n|n>0)&&r["owner"].as_i64().is_some_and(|n|n>0)&&r["revision"].as_i64().is_some_and(|n|n>0&&n<=9_007_199_254_740_991)&&matches!(r["state"].as_str(),Some("pending"|"approved"|"rejected"|"cancelled"))&&r["membership_joined"].as_i64().is_some_and(|n|n>=0)&&r["has_access"].is_boolean()&&r["membership_current"].is_boolean()&&matches!(r["authority"].as_str(),Some("personal"|"enterprise"));
    if list {if v["list"].as_array().is_none_or(|rows|rows.len()>200||!rows.iter().all(valid))||v["total"].as_i64().is_none_or(|n|n<0)||v["page"].as_i64().is_none_or(|n|n<1)||v["size"].as_i64().is_none_or(|n|n<1||n>200){return Err(bad())}}
    else if v["ok"]!=true||!valid(v){return Err(bad())}
    Ok(())
}
async fn remote(auth:&Auth,action:&str,mut b:Value)->Result<Value> {
    b["token"]=json!(auth.token);
    let (status,v)=transport::request(&auth.base,reqwest::Method::POST,&format!("/api/v1/team/access/{action}"),None,Some(b),1024*1024).await?;
    let v=transport::success(status,v)?;validate(&v,action=="list")?;Ok(v)
}
pub(super) async fn act(app:&Shared,auth:&Auth,b:&Value)->Result<Value> {
    let action=b["action"].as_str().unwrap_or("");
    if !matches!(action,"list"|"request"|"cancel"|"approve"|"reject")||!id(&b["team"],24){return Err(Failure::at(400,"访问申请参数不正确"))}
    if b.as_object().is_none_or(|o|o.keys().any(|k|!["action","team","project","user","page","size","base","confirm","request_id"].contains(&k.as_str()))){return Err(Failure::at(400,"访问申请含有不适用字段"))}
    if action!="list"&&(!id(&b["project"],24)||!id(&b["request_id"],64)||b["base"].as_i64().is_none_or(|n|n<0||n>=9_007_199_254_740_991)||b["confirm"]!=true){return Err(Failure::at(400,"请确认访问申请并保留版本和操作编号"))}
    if let Some(identity)=tokio::task::block_in_place(||crate::enterprise::session::private_identity(&app.db()))? {
        if identity.namespace!=auth.namespace||identity.endpoint!=auth.base{return Err(Failure::at(409,"企业身份已改变，请重新打开申请"))}
        let deployment=crate::enterprise::session::probe(&auth.base).await?;
        if deployment["instance_id"]!=identity.instance_id||deployment["server_public_key"]!=identity.server_pub{return Err(Failure::at(409,"企业实例或公钥已改变，未发送访问申请"))}
    }
    if !matches!(action,"approve"|"reject"){return remote(auth,action,b.clone()).await}
    let user=b["user"].as_i64().filter(|n|*n>0&&*n<=9_007_199_254_740_991).ok_or_else(||Failure::at(400,"申请成员编号不正确"))?;
    let current=remote(auth,"list",json!({"team":b["team"],"project":b["project"],"user":user,"page":1,"size":1})).await?;
    let row=current["list"].as_array().and_then(|rows|rows.first()).ok_or_else(||Failure::at(409,"申请已不可处理，请刷新"))?;
    if row["owner"]!=auth.user||row["membership_current"]!=true{return Err(Failure::at(403,"仅当前负责人可以处理当前成员的申请"))}
    if row["state"]=="pending"&&row["revision"]!=b["base"]{return Err(Failure::at(409,"申请已变化，请刷新后重新确认"))}
    if action=="approve"&&row["state"]=="pending"&&row["has_access"]!=true {
        if row["authority"]=="enterprise" {
            let grant=hex::encode(Sha256::digest(format!("nuttle-access-grant/v1:{}",b["request_id"].as_str().unwrap()).as_bytes()));
            let inspect=crate::enterprise::project_commands::act(app,auth,&json!({"action":"inspect","request_id":grant})).await?;
            let command=if inspect["corporate_inspection"]["found"]==true {json!({"action":"retry","request_id":grant,"confirm":true})}else{
                let (status,head)=transport::request(&auth.base,reqwest::Method::POST,"/enterprise/v1/projects",Some(&auth.token),Some(json!({"action":"get","team":b["team"],"id":b["project"]})),32*1024*1024).await?;
                let head=transport::success(status,head)?;if head["meta"]["owner"]!=auth.user{return Err(Failure::at(409,"项目负责人已改变"))}
                let mut members:Vec<i64>=head["meta"]["members"].as_array().into_iter().flatten().filter_map(|m|m["user"].as_i64()).collect();members.push(user);members.sort_unstable();members.dedup();
                json!({"action":"members","team":b["team"],"id":b["project"],"base":head["meta"]["ver"],"members":members,"request_id":grant,"confirm":true,"access_request_guard":{"user":user,"revision":row["revision"],"membership_joined":row["membership_joined"]}})
            };
            crate::enterprise::project_commands::act(app,auth,&command).await?;
        }else{
            let mapping=super::shares(&app.db());
            let (source,_)=mapping.iter().find(|(source,s)|source.starts_with("project:")&&!source.contains('@')&&s["team"]==b["team"]&&s["obj"]==b["project"]&&s["mode"]!="enterprise").ok_or_else(||Failure::at(409,"请在拥有个人项目原件的来源电脑批准申请"))?;
            let local=source.strip_prefix("project:").and_then(|id|id.parse::<i64>().ok()).filter(|id|*id>0).ok_or_else(bad)?;
            // Refresh the remote participant set before modifying the owner's projection.
            let device=crate::enterprise::session::device(app).map_err(|e|Failure::at(500,e))?;
            use base64::Engine;
            let state=super::call(&auth.base,&auth.token,"state",json!({"team":b["team"],"pub":base64::engine::general_purpose::STANDARD.encode(x25519_dalek::PublicKey::from(&device).as_bytes())})).await.map_err(|e|Failure::at(409,e))?;
            if state["access_requests_version"]!=1{return Err(Failure::at(503,"请升级团队服务以安全批准访问申请"))}
            let project=state["objects"].as_array().into_iter().flatten().find(|o|o["id"]==b["project"]&&o["owner"]==auth.user&&o["readable"]==true).ok_or_else(||Failure::at(409,"项目负责人或访问范围已变化"))?;
            let mut members:Vec<i64>=project["members"].as_array().into_iter().flatten().filter_map(|m|m["user"].as_i64()).collect();members.push(user);members.sort_unstable();members.dedup();
            Box::pin(super::act_with(app,&auth.base,&auth.token,&json!({"share":{"team":b["team"],"kind":"project","id":local,"members":members,"access_request_guard":{"user":user,"revision":row["revision"],"membership_joined":row["membership_joined"]}}}))).await.map_err(|e|Failure::at(409,format!("授权同步未完成，请刷新查看实际参与人：{e}")))?;
        }
    }
    let mut command=b.clone();command.as_object_mut().unwrap().remove("action");command["state"]=json!(if action=="approve"{"approved"}else{"rejected"});
    let result=remote(auth,"decide",command).await?;
    if action=="approve" {tokio::task::block_in_place(||{let db=app.db();let mut mapping=super::shares(&db);for share in mapping.values_mut(){if share["team"]==b["team"]&&share["obj"]==b["project"]&&share["access_request_guard"]["user"]==user&&share["access_request_guard"]["revision"]==row["revision"]{if let Some(value)=share.as_object_mut(){value.remove("access_request_guard");}}}super::save_shares(&db,&mapping);});}
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_receipts_require_current_authority_and_explicit_permission_state(){
        let row=json!({"project":"a".repeat(24),"user":2,"owner":1,"revision":1,"state":"pending","membership_joined":1,"has_access":false,"membership_current":true,"authority":"enterprise","ok":true,"access_requests_version":1});
        assert!(validate(&row,false).is_ok());let mut bad=row.clone();bad["has_access"]=json!("yes");assert!(validate(&bad,false).is_err());
        let list=json!({"access_requests_version":1,"list":[row],"total":1,"page":1,"size":20});assert!(validate(&list,true).is_ok());
        assert!(validate(&json!({"list":[],"total":0,"page":1,"size":20}),true).is_err());
    }
}
