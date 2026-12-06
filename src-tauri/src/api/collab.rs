//! 团队、团队来源、企业版。
use super::*;

/// 团队：本机存的名单与解开的共享，没登录也回（signed_in: false）
pub(super) async fn api_teams(State(app): State<Shared>) -> R {
    blocking(move || {
        let db=app.db();let mut view=crate::team::view(&db);
        if let Err(error)=crate::enterprise::session::validate_realm(&db){view["teams"]=json!([]);view["invites"]=json!([]);view["shares"]=json!({});view["me"]=json!(0);view["signed_in"]=json!(false);view["err"]=json!("");view["identity_error"]=json!(error.message);}
        Ok(j(view))
    }).await
}

pub(super) fn team_stamp(headers:&HeaderMap)->Result<crate::enterprise::namespace::Stamp,Response>{
    crate::enterprise::namespace::Stamp::parse(headers.get("x-nuttle-team-namespace").and_then(|v|v.to_str().ok()).unwrap_or(""),headers.get("x-nuttle-team-epoch").and_then(|v|v.to_str().ok()).unwrap_or("")).map_err(|e|err(StatusCode::CONFLICT,e))
}

pub(super) fn enterprise_error(e:crate::enterprise::transport::Failure)->Response{err(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),e.message)}

pub(super) async fn api_enterprise(State(app):State<Shared>)->R{
    blocking(move||crate::enterprise::connections::view(&app.db()).map(j).map_err(enterprise_error)).await
}

pub(super) async fn api_enterprise_post(State(app):State<Shared>,headers:HeaderMap,Json(body):Json<Value>)->R{
    let stamp=if body["action"]=="probe"{None}else{Some(team_stamp(&headers)?)};
    crate::enterprise::connections::act(&app,&body,stamp.as_ref()).await.map(j).map_err(enterprise_error)
}

/// {create | invite | respond | revoke | leave | remove | transfer | nick | share | unshare: {…}} | {refresh: true}：做完跑一轮，回同 GET；
/// 失败回官网的话（「名额已满（免费 3 人）」「先转让」等），没登录 401 need_login
pub(super) async fn api_teams_post(State(app): State<Shared>,headers:HeaderMap, Json(b): Json<Value>) -> R {
    let stamp=team_stamp(&headers)?;
    match crate::team::act_scoped(&app,&b,Some(&stamp)).await {
        Ok(value)=>Ok(j(value)),
        Err(e) if e.status==401=>{let private=store::with_db(&app,crate::enterprise::session::is_private).await;Err((StatusCode::UNAUTHORIZED,Json(json!({"error":e.message,"need_login":!private}))).into_response())},
        Err(e)=>Err(enterprise_error(e)),
    }
}

/// ?team=&obj=：解开后的一样共享（团队项目 / 团队资料）
pub(super) async fn api_team_object(State(app): State<Shared>,headers:HeaderMap, Query(q): Q) -> R {
    let stamp=team_stamp(&headers)?;
    let (t, o) = (q.get("team").cloned().unwrap_or_default(), q.get("obj").cloned().unwrap_or_default());
    blocking(move || {let db=app.db();stamp.check(&db).map_err(|e|err(StatusCode::CONFLICT,e))?;crate::enterprise::session::validate_realm(&db).map_err(enterprise_error)?;crate::team::object(&db,&t,&o).map(j).ok_or_else(||err(StatusCode::NOT_FOUND,"没有这个共享，或你不是参与人"))}).await
}

pub(super) fn source_error(e: crate::team_sources::Failure) -> Response {
    err(StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),e.message)
}

pub(super) async fn api_team_sources(State(app): State<Shared>,headers:HeaderMap, Query(q): Q) -> R {
    let stamp=team_stamp(&headers)?;crate::team_sources::directory_scoped(&app,&q,Some(&stamp)).await.map(j).map_err(source_error)
}

pub(super) async fn api_team_sources_post(State(app): State<Shared>,headers:HeaderMap,Json(b):Json<Value>)->R {
    let stamp=team_stamp(&headers)?;crate::team_sources::act_scoped(&app,&b,Some(&stamp)).await.map(j).map_err(source_error)
}

pub(super) async fn api_team_sources_refresh(State(app): State<Shared>,headers:HeaderMap,Json(b):Json<Value>)->R {
    let stamp=team_stamp(&headers)?;crate::team_sources::refresh_scoped(&app,&b,Some(&stamp)).await.map(j).map_err(source_error)
}

pub(super) async fn api_team_messages(State(app): State<Shared>,headers:HeaderMap, Query(q): Q) -> R {
    let stamp=team_stamp(&headers)?;crate::team_sources::messages_scoped(&app,&q,Some(&stamp)).await.map(j).map_err(source_error)
}

pub(super) async fn api_team_media(State(app):State<Shared>,headers:HeaderMap,Query(q):Q)->Response {
    let stamp=match team_stamp(&headers){Ok(stamp)=>stamp,Err(error)=>return error};
    match crate::team_sources::media_get_scoped(&app,&q,Some(&stamp)).await {Ok(reply)=>team_media_reply(reply),Err(error)=>source_error(error)}
}

pub(super) fn team_media_reply(reply:crate::team_sources::MediaReply)->Response {
    match reply {
        crate::team_sources::MediaReply::List(value)=>j(value).into_response(),
        crate::team_sources::MediaReply::File{bytes,name,mime,inline}=>{
            let encoded:String=name.as_bytes().iter().map(|b|if b.is_ascii_alphanumeric()||b"-._".contains(b){(*b as char).to_string()}else{format!("%{b:02X}")}).collect();
            ([(header::CONTENT_TYPE,mime),(header::CACHE_CONTROL,"no-store".into()),(header::X_CONTENT_TYPE_OPTIONS,"nosniff".into()),
                (header::CONTENT_DISPOSITION,format!("{}; filename*=UTF-8''{encoded}",if inline{"inline"}else{"attachment"}))],bytes).into_response()
        }
    }
}

#[cfg(test)]
#[tokio::test]
pub(super) async fn shared_media_response_keeps_binary_and_safe_download_headers() {
    let response=team_media_reply(crate::team_sources::MediaReply::File{bytes:vec![0,1,2,255],name:"报告\r\n.bin".into(),mime:"application/octet-stream".into(),inline:false});
    assert_eq!(response.status(),StatusCode::OK);assert_eq!(response.headers()[header::CACHE_CONTROL],"no-store");
    assert_eq!(response.headers()[header::X_CONTENT_TYPE_OPTIONS],"nosniff");
    let disposition=response.headers()[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(disposition.starts_with("attachment; filename*=UTF-8''"));assert!(!disposition.contains('\r'));assert!(disposition.contains("%0D%0A"));
    assert_eq!(axum::body::to_bytes(response.into_body(),1024).await.unwrap().as_ref(),&[0,1,2,255]);
    let json=team_media_reply(crate::team_sources::MediaReply::List(json!({"list":[]})));
    assert!(json.headers()[header::CONTENT_TYPE].to_str().unwrap().contains("application/json"));
}
