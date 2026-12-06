//! Bounded transport shared by private identity and team operations. Never follows redirects.
use serde_json::Value;

#[derive(Debug)]
pub(crate) struct Failure {pub status:u16,pub message:String}
pub(crate) type Result<T>=std::result::Result<T,Failure>;
impl Failure {
    pub(crate) fn at(status:u16,message:impl Into<String>)->Self {Self{status,message:message.into()}}
}
pub(crate) async fn request(base:&str,method:reqwest::Method,path:&str,token:Option<&str>,body:Option<Value>,limit:usize)->Result<(u16,Value)> {
    request_query(base,method,path,token,body,limit,&[]).await
}
pub(super) async fn request_query(base:&str,method:reqwest::Method,path:&str,token:Option<&str>,body:Option<Value>,limit:usize,query:&[(String,String)])->Result<(u16,Value)> {
    if !path.starts_with('/')||path.starts_with("//")||path.contains(['#','?'])||limit>32*1024*1024 {
        return Err(Failure::at(400,"企业请求路径或响应上限不正确"))
    }
    if query.len()>8||query.iter().any(|(k,v)|k.len()>64||v.len()>1024||k=="token"){return Err(Failure::at(400,"企业查询参数不正确"))}
    let (base,client)=client(base,Some(std::time::Duration::from_secs(20)))?;
    let context=super::lifecycle::request_context(&base,token.or_else(||body.as_ref().and_then(|b|b["token"].as_str())));
    let mut url=reqwest::Url::parse(&format!("{base}{path}")).map_err(|_|Failure::at(400,"企业请求地址不正确"))?;
    if !query.is_empty(){url.query_pairs_mut().extend_pairs(query.iter().map(|(k,v)|(k.as_str(),v.as_str())));}
    let mut request=client.request(method,url);
    if let Some(token)=token {request=request.bearer_auth(token);}
    if let Some(body)=body {request=request.header("content-type","application/json").body(body.to_string());}
    let mut response=request.send().await.map_err(|_|Failure::at(502,"无法连接企业服务，已保留本机数据"))?;
    let status=response.status().as_u16();
    if status==401 {if let Some(context)=context {super::lifecycle::notify_invalid(context);}}
    if (300..400).contains(&status){return Err(Failure::at(502,"企业服务重定向已拒绝，请核对服务根地址"))}
    if response.content_length().is_some_and(|n|n>limit as u64){return Err(Failure::at(413,"企业服务响应超过上限"))}
    let mut bytes=Vec::new();
    while let Some(chunk)=response.chunk().await.map_err(|_|Failure::at(502,"企业服务响应中断"))? {
        if chunk.len()>limit.saturating_sub(bytes.len()){return Err(Failure::at(413,"企业服务响应超过上限"))}
        bytes.extend_from_slice(&chunk);
    }
    let value=serde_json::from_slice(&bytes).map_err(|_|Failure::at(if status==404{503}else{502},"企业服务返回的JSON不正确，请核对服务版本"))?;
    Ok((status,value))
}
pub(super) fn client(base:&str,total:Option<std::time::Duration>)->Result<(String,reqwest::Client)> {
    let base=super::identity::endpoint(base).map_err(|e|Failure::at(400,e))?;
    let url=reqwest::Url::parse(&base).map_err(|_|Failure::at(400,"企业服务地址不正确"))?;
    let host=url.host_str().unwrap_or("");
    let local=host=="localhost"||host.trim_matches(['[',']']).parse::<std::net::IpAddr>().is_ok_and(|ip|ip.is_loopback());
    let mut builder=reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(std::time::Duration::from_secs(10));
    if let Some(total)=total{builder=builder.timeout(total);}
    if local{builder=builder.no_proxy();}
    let client=builder.build().map_err(|_|Failure::at(502,"无法建立企业服务连接"))?;Ok((base,client))
}
pub(crate) fn success(status:u16,value:Value)->Result<Value> {
    if status==200{return Ok(value)}
    let message=value["error"].as_str().unwrap_or("企业服务请求未完成").chars().take(300).collect::<String>();
    Err(Failure::at(if matches!(status,400|401|403|404|405|409|413|429|503){status}else{502},message))
}
pub(crate) async fn post(base:&str,path:&str,body:Value)->Result<(u16,Value)> {
    request(base,reqwest::Method::POST,path,None,Some(body),32*1024*1024).await
}
