use base64::Engine;
use serde_json::{json,Value};
use sha2::{Digest,Sha256};

const LAST_DATE:i64=253402300799;
const DEVICE_FORMAT:&str="nuttle-enterprise-device/v1";
const LICENSE_FORMAT:&str="nuttle-enterprise-license/v1";
const FEATURES:[&str;6]=["team","enterprise","models","audit","backup","hosted_ai"];

#[derive(Clone)]
pub(crate) struct VerifiedIdentity {
    pub endpoint:String,
    pub instance_id:String,
    pub user_id:i64,
    pub email:String,
    pub role:String,
    pub install:String,
    pub server_pub:String,
    pub namespace:String,
    pub credential:Value,
    pub license:Value,
    pub license_status:&'static str,
    pub entitled_until:i64,
}
impl VerifiedIdentity {
    /// 能不能申请访问。访客不占名额，entitled_until 恒为 0，但服务端允许访客申请，所以只看许可证是否有效
    pub(crate) fn may_request(&self,at:i64)->bool {
        self.license_status=="valid"&&(self.role=="guest"||self.entitled_until>at)
    }
}

pub(crate) fn endpoint(value:&str)->Result<String,String> {
    let raw=value.trim();
    if raw.is_empty()||raw.len()>2048{return Err("企业服务地址不正确".into())}
    let url=reqwest::Url::parse(raw).map_err(|_|"企业服务地址不正确")?;
    let host=url.host_str().unwrap_or("");
    let local=host=="localhost"||host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>().is_ok_and(|ip|ip.is_loopback());
    let authority=raw.split_once("://").map(|(_,s)|s.split('/').next().unwrap_or("")).unwrap_or("");
    if url.host_str().is_none()||!(url.scheme()=="https"||url.scheme()=="http"&&local)
        ||!url.username().is_empty()||url.password().is_some()||authority.contains('@')
        ||url.query().is_some()||url.fragment().is_some()||url.path()!="/"{
        return Err("企业服务需使用HTTPS根地址，或本机HTTP根地址".into())
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}
pub(crate) fn namespace(endpoint:&str,instance:&str,user:i64)->String {
    hex::encode(Sha256::digest(json!(["nuttle-team-namespace/v1",endpoint,instance,user]).to_string().as_bytes()))
}
fn signed(envelope:&Value,key:&[u8],limit:usize)->Result<Value,String> {
    let payload=envelope["payload"].as_str().filter(|s|!s.is_empty()&&s.len()<=limit).ok_or("签名信封不正确")?;
    let sig=base64::engine::general_purpose::STANDARD.decode(envelope["sig"].as_str().ok_or("签名信封不正确")?).map_err(|_|"签名信封不正确")?;
    if key.len()!=32||sig.len()!=64{return Err("签名信封不正确".into())}
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519,key).verify(payload.as_bytes(),&sig).map_err(|_|"签名验证失败")?;
    let value:Value=serde_json::from_str(payload).map_err(|_|"签名内容不正确")?;
    if !value.is_object(){return Err("签名内容不正确".into())}Ok(value)
}
fn integer(value:&Value)->Option<i64> {value.as_i64().filter(|n|*n>=0)}
pub(super) fn uuid(value:&str)->bool {
    value.len()==36&&value.bytes().enumerate().all(|(i,b)|if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_digit()||(b'a'..=b'f').contains(&b)})
}
fn license(envelope:&Value,instance:&str,at:i64,key:&[u8])->Result<(Value,&'static str),String> {
    let p=signed(envelope,key,8192)?;
    if p["format"]!=LICENSE_FORMAT||p["instance_id"]!=instance{return Err("企业许可用途或实例不匹配".into())}
    let before=integer(&p["not_before"]).filter(|n|*n<=LAST_DATE).ok_or("企业许可时间不正确")?;
    if p.get("expires").is_none(){return Err("企业许可时间不正确".into())}
    let expiry=if p["expires"].is_null(){None}else{Some(integer(&p["expires"]).filter(|n|*n>before&&*n<=LAST_DATE).ok_or("企业许可时间不正确")?)};
    let features=p["features"].as_array().ok_or("企业许可功能不正确")?;
    if p["customer"].as_str().is_none_or(|s|s.trim().is_empty()||s.chars().count()>200)
        ||integer(&p["revision"]).is_none_or(|n|n<1)||integer(&p["seats"]).is_none_or(|n|!(1..=100000).contains(&n))
        ||features.is_empty()||features.len()>FEATURES.len()
        ||features.iter().enumerate().any(|(i,f)|f.as_str().is_none_or(|f|!FEATURES.contains(&f))||features[..i].contains(f))
        ||integer(&p["limits"]["project_bytes"]).is_none_or(|n|!(65536..=16*1024*1024).contains(&n))
        ||integer(&p["limits"]["team_bytes"]).is_none_or(|n|n<p["limits"]["project_bytes"].as_i64().unwrap_or(i64::MAX)||n>100*1024*1024*1024){
        return Err("企业许可字段或容量不正确".into())
    }
    let status=if at<before{"not_yet_valid"}else if expiry.is_some_and(|exp|at>=exp){"expired"}else{"valid"};
    Ok((p,status))
}

/// The caller supplies the instance and public key it explicitly confirmed before sending
/// credentials. A service response cannot replace either pin or choose a different user.
pub(crate) fn verify_session(reply:&Value,address:&str,instance:&str,pin:&str,install:&str,email:Option<&str>,at:i64)->Result<VerifiedIdentity,String> {
    let vendor=hex::decode(crate::account::PUBLIC_KEY).map_err(|_|"发行公钥不正确")?;
    verify_with_vendor(reply,address,instance,pin,install,email,at,&vendor)
}
fn verify_with_vendor(reply:&Value,address:&str,instance:&str,pin:&str,install:&str,email:Option<&str>,at:i64,vendor:&[u8])->Result<VerifiedIdentity,String> {
    let endpoint=endpoint(address)?;
    if !uuid(instance)||pin.len()!=64||!pin.bytes().all(|b|b.is_ascii_hexdigit())||at<0{
        return Err("企业实例或已确认公钥不正确".into())
    }
    let pin=pin.to_ascii_lowercase();
    if reply["server_public_key"]!=pin{return Err("企业服务公钥已改变，需重新核对".into())}
    let key=hex::decode(&pin).map_err(|_|"企业服务公钥不正确")?;
    let p=signed(&reply["credential"],&key,16384)?;
    if p["format"]!=DEVICE_FORMAT||p["realm"]!=instance||p["install"]!=install{return Err("企业设备凭据用途、实例或安装不匹配".into())}
    let user=integer(&p["uid"]).filter(|n|*n>0&&*n<=9007199254740991).ok_or("企业身份编号不正确")?;
    let role=p["role"].as_str().filter(|s|["admin","member","guest"].contains(s)).ok_or("企业身份角色不正确")?;
    let mail=p["email"].as_str().filter(|s|!s.is_empty()&&s.len()<=254&&!s.chars().any(char::is_whitespace)&&s.contains('@')).ok_or("企业身份邮箱不正确")?;
    if email.is_some_and(|expected|expected.trim().to_lowercase()!=mail){return Err("企业登录返回了另一身份".into())}
    let iat=integer(&p["iat"]).filter(|n|*n<=at.saturating_add(300)).ok_or("企业身份签发时间不正确")?;
    let exp=integer(&p["exp"]).filter(|n|*n>iat&&*n>at&&*n<=LAST_DATE).ok_or("企业设备凭据已过期或时间不正确")?;
    let revision=integer(&p["license_revision"]).ok_or("企业许可修订不正确")?;
    let read_only=p["read_only"].as_bool().ok_or("企业身份权限标记不正确")?;
    for k in ["realm","uid","email","role","install"]{if reply["identity"][k]!=p[k]{return Err("企业身份与签名内容不一致".into())}}
    let (lic,status)=if reply["license"].is_null(){
        if revision!=0||!read_only{return Err("缺少当前企业许可证".into())}(Value::Null,"missing")
    }else{license(&reply["license"],instance,at,vendor)?};
    if !lic.is_null()&&lic["revision"].as_i64()!=Some(revision){return Err("企业许可与设备凭据版本不一致".into())}
    let entitled_until=if status=="valid"&&!read_only&&role!="guest"&&lic["features"].as_array().is_some_and(|a|a.iter().any(|v|v=="team")){
        exp.min(lic["expires"].as_i64().unwrap_or(LAST_DATE))
    }else{0};
    Ok(VerifiedIdentity{endpoint:endpoint.clone(),instance_id:instance.into(),user_id:user,email:mail.into(),role:role.into(),install:install.into(),server_pub:pin,
        namespace:namespace(&endpoint,instance,user),credential:reply["credential"].clone(),license:reply["license"].clone(),license_status:status,entitled_until})
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair,KeyPair};
    const INSTANCE:&str="770816ec-a88c-4b9e-9c5c-5ab48ce94191";
    fn keys()->Ed25519KeyPair {let p=Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();Ed25519KeyPair::from_pkcs8(p.as_ref()).unwrap()}
    fn envelope(pair:&Ed25519KeyPair,payload:Value)->Value {let p=payload.to_string();json!({"payload":p,"sig":base64::engine::general_purpose::STANDARD.encode(pair.sign(p.as_bytes()).as_ref())})}
    fn response(service:&Ed25519KeyPair,vendor:&Ed25519KeyPair)->Value {
        let identity=json!({"realm":INSTANCE,"uid":1,"email":"member@example.test","role":"member","install":"fixture-install"});
        let mut credential=identity.clone();for (k,v) in json!({"format":DEVICE_FORMAT,"iat":100,"exp":1000,"license_revision":1,"read_only":false}).as_object().unwrap(){credential[k]=v.clone();}
        json!({"identity":identity,"server_public_key":hex::encode(service.public_key().as_ref()),"credential":envelope(service,credential),
            "license":envelope(vendor,json!({"format":LICENSE_FORMAT,"instance_id":INSTANCE,"customer":"Fixture","revision":1,"not_before":0,"expires":2000,"seats":5,"features":["team"],"limits":{"project_bytes":1048576,"team_bytes":20971520}}))})
    }
    #[test]
    fn canonical_endpoint_and_namespace_cover_instance_and_user(){
        assert_eq!(endpoint(" https://TEAMS.example:443/ ").unwrap(),"https://teams.example");
        for good in ["http://127.0.0.1:8790","http://[::1]:8790/","http://localhost:8790"]{assert!(endpoint(good).is_ok(),"{good}");}
        for bad in ["http://teams.example","https://user:secret@teams.example","https://@teams.example","https://teams.example/x","https://teams.example/?","https://teams.example/#x","file:///tmp","ftp://teams.example"]{assert!(endpoint(bad).is_err(),"{bad}");}
        assert_ne!(namespace("https://a",INSTANCE,1),namespace("https://b",INSTANCE,1));
        assert_ne!(namespace("https://a",INSTANCE,1),namespace("https://a",INSTANCE,2));
        assert_ne!(namespace("https://a",INSTANCE,1),namespace("https://a","another",1));
    }
    #[test]
    fn separate_vendor_and_device_signatures_pin_identity_and_install(){
        let (service,vendor)=(keys(),keys());let pin=hex::encode(service.public_key().as_ref());let reply=response(&service,&vendor);
        let check=|r:&Value,install:&str,mail:Option<&str>,at|verify_with_vendor(r,"https://teams.example",INSTANCE,&pin,install,mail,at,vendor.public_key().as_ref());
        let good=check(&reply,"fixture-install",Some("MEMBER@example.test"),200).unwrap();assert_eq!(good.user_id,1);assert_eq!(good.entitled_until,1000);assert!(good.may_request(200));
        let mut guest=reply.clone();guest["identity"]["role"]=json!("guest");let mut p:Value=serde_json::from_str(guest["credential"]["payload"].as_str().unwrap()).unwrap();p["role"]=json!("guest");guest["credential"]=envelope(&service,p);
        let guest=check(&guest,"fixture-install",None,200).unwrap();assert_eq!(guest.entitled_until,0);assert!(guest.may_request(200));
        assert!(verify_session(&reply,"https://teams.example",INSTANCE,&pin,"fixture-install",None,200).is_err(),"temporary vendor is not production issuer");
        assert!(check(&reply,"another-install",None,200).is_err());assert!(check(&reply,"fixture-install",Some("other@example.test"),200).is_err());assert!(check(&reply,"fixture-install",None,1000).is_err());
        let mut wrong=reply.clone();wrong["identity"]["uid"]=json!(2);assert!(check(&wrong,"fixture-install",None,200).is_err());
        wrong=reply.clone();wrong["server_public_key"]=json!("a".repeat(64));assert!(check(&wrong,"fixture-install",None,200).is_err());
        wrong=reply.clone();wrong["credential"]=reply["license"].clone();assert!(check(&wrong,"fixture-install",None,200).is_err());
        wrong=reply.clone();wrong["license"]=reply["credential"].clone();assert!(check(&wrong,"fixture-install",None,200).is_err());
        wrong=reply.clone();let mut p:Value=serde_json::from_str(wrong["license"]["payload"].as_str().unwrap()).unwrap();p["seats"]=json!(999);wrong["license"]["payload"]=json!(p.to_string());assert!(check(&wrong,"fixture-install",None,200).is_err());
    }
    #[test]
    fn signed_license_must_explicitly_bound_its_validity(){
        let (service,vendor)=(keys(),keys());let pin=hex::encode(service.public_key().as_ref());let mut reply=response(&service,&vendor);
        let original:Value=serde_json::from_str(reply["license"]["payload"].as_str().unwrap()).unwrap();
        let check=|r:&Value|verify_with_vendor(r,"https://teams.example",INSTANCE,&pin,"fixture-install",None,200,vendor.public_key().as_ref());
        let mut p=original.clone();p.as_object_mut().unwrap().remove("expires");reply["license"]=envelope(&vendor,p);assert!(check(&reply).is_err());
        let mut p=original.clone();p["expires"]=Value::Null;reply["license"]=envelope(&vendor,p);assert_eq!(check(&reply).unwrap().entitled_until,1000);
        let mut p=original;p["not_before"]=json!(LAST_DATE+1);p["expires"]=Value::Null;reply["license"]=envelope(&vendor,p);assert!(check(&reply).is_err());
    }
    #[test]
    fn signed_expired_or_missing_license_never_grants_paid_entitlement(){
        let (service,vendor)=(keys(),keys());let pin=hex::encode(service.public_key().as_ref());let mut reply=response(&service,&vendor);
        let mut p:Value=serde_json::from_str(reply["license"]["payload"].as_str().unwrap()).unwrap();p["expires"]=json!(150);reply["license"]=envelope(&vendor,p);
        let check=|r:&Value|verify_with_vendor(r,"https://teams.example",INSTANCE,&pin,"fixture-install",None,200,vendor.public_key().as_ref());
        let expired=check(&reply).unwrap();assert_eq!(expired.license_status,"expired");assert_eq!(expired.entitled_until,0);assert!(!expired.may_request(200));
        reply["license"]=Value::Null;let mut p:Value=serde_json::from_str(reply["credential"]["payload"].as_str().unwrap()).unwrap();p["license_revision"]=json!(0);p["read_only"]=json!(true);reply["credential"]=envelope(&service,p);
        let missing=check(&reply).unwrap();assert_eq!(missing.license_status,"missing");assert_eq!(missing.entitled_until,0);
    }
}
