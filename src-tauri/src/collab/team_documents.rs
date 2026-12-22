//! Hand-written team documents use the encrypted topic wire format. There is
//! deliberately no local knowledge topic or entry in the projection queue.
use super::*;

fn field<'a>(r: &'a Value, k: &str, limit: usize) -> Result<&'a str, String> {
    r[k].as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= limit)
        .ok_or_else(|| format!("资料字段 {k} 为空或超过 {limit} 字"))
}
fn optional_id(r: &Value, k: &str) -> Result<Option<String>, String> {
    match &r[k] {
        Value::Null => Ok(None),
        Value::String(s) if material_id(s) => Ok(Some(s.clone())),
        _ => Err("资料或项目编号不正确".into()),
    }
}

#[derive(Debug)]
struct Edit {
    team: String,
    project: Option<String>,
    object: Option<String>,
    base: i64,
    title: String,
    body: String,
    request: String,
    people: Vec<i64>,
}
impl Edit {
    fn parse(r: &Value) -> Result<Self, String> {
        let team = optional_id(r, "team")?.ok_or("请选择团队")?;
        let object = optional_id(r, "object")?;
        let project = optional_id(r, "project")?;
        let base = r["base"]
            .as_i64()
            .filter(|n| *n >= 0 && *n < 9_007_199_254_740_991)
            .ok_or("资料原版本有误")?;
        if object.is_some() != (base > 0) {
            return Err("编辑资料需要原版本".into());
        }
        let title = field(r, "title", 80)?.to_owned();
        let body = field(r, "body", 10000)?.to_owned();
        let request = field(r, "request_id", 64)?.to_owned();
        if request.len() != 64
            || !request
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("请重新核对本次保存".into());
        }
        let mut people = r["people"]
            .as_array()
            .ok_or("请先确认可见成员")?
            .iter()
            .map(|p| p.as_i64().filter(|v| *v > 0).ok_or("成员编号有误"))
            .collect::<Result<Vec<_>, _>>()?;
        people.sort_unstable();
        if people.is_empty() || people.windows(2).any(|p| p[0] == p[1]) {
            return Err("请核对可见成员名单".into());
        }
        Ok(Self {
            team,
            project,
            object,
            base,
            title,
            body,
            request,
            people,
        })
    }

    // Compare the user's preview against the current roster. A missing
    // project must never turn a scoped document into a team-wide one.
    fn audience(&self, team: &Value, state: &Value, user: i64) -> Result<Vec<i64>, String> {
        if team["id"] != self.team || state["me"]["user"] != user || user <= 0 {
            return Err("团队身份已变化".into());
        }
        let members = team["members"].as_array().ok_or("团队成员名单缺失")?;
        let active: HashSet<i64> = members
            .iter()
            .filter(|m| m["left"].is_null())
            .map(|m| m["user"].as_i64().filter(|u| *u > 0).ok_or("成员编号无效"))
            .collect::<Result<_, _>>()?;
        if !active.contains(&user) {
            return Err("已不在团队中".into());
        }
        let mut allowed: Vec<i64> = if let Some(scope) = &self.project {
            let p = state["objects"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| {
                    p["id"] == scope.as_str()
                        && p["kind"] == "project"
                        && p["parent"].is_null()
                        && p["readable"] == true
                        && p["authority"] != "enterprise"
                })
                .ok_or("没有可见的归属项目，请重新选择")?;
            p["members"]
                .as_array()
                .ok_or("项目成员名单缺失")?
                .iter()
                .map(|m| {
                    m["user"]
                        .as_i64()
                        .filter(|id| active.contains(id))
                        .ok_or("项目成员已变更，请刷新")
                })
                .collect::<Result<_, _>>()?
        } else {
            active.into_iter().collect()
        };
        allowed.sort_unstable();
        if !allowed.contains(&user) || allowed != self.people {
            return Err("可见成员已改变，请先刷新并重新核对".into());
        }
        Ok(allowed)
    }

    fn previous(&self, object: &Value, old: &Value, user: i64) -> Result<(), String> {
        if object["kind"] != "topic"
            || object["readable"] != true
            || object["owner"] != user
            || object["sharer"] != user
            || object["authority"] == "enterprise"
            || !object["parent"].is_null()
            || object["scope_project"] != json!(self.project)
            || object["visibility"]
                != if self.project.is_some() {
                    "participants"
                } else {
                    "team"
                }
            || old["document_schema"] != 1
            || old["author"] != user
        {
            return Err("资料已撤销、归属改变或不是自己的独立资料".into());
        }
        Ok(())
    }

    fn next(&self, old: Option<&Value>, user: i64) -> Result<Value, String> {
        let mut history = Vec::new();
        if let Some(old) = old {
            if old["document_schema"] != 1 || old["author"] != user || old["version"] != self.base {
                return Err("版本已变化，请先核对新版".into());
            }
            let list = old["history"].as_array().ok_or("无法核对历史版本")?;
            if list.len() as i64 + 1 != self.base {
                return Err("资料版本不连续".into());
            }
            history.push(json!({"version":self.base,"name":old["name"],"summary":old["summary"],"summary_at":old["summary_at"],"request_id":old["request_id"]}));
            history.extend(list.iter().cloned());
        } else if self.base != 0 {
            return Err("没有可供编辑的原件".into());
        }
        Ok(
            json!({"document_schema":1,"version":self.base+1,"request_id":self.request,"author":user,
            "name":self.title,"need":"","summary":self.body,"summary_at":now(),"claims":[],"history":history}),
        )
    }

    fn replay(&self, data: &Value) -> Result<bool, String> {
        let prior = std::iter::once(data)
            .chain(data["history"].as_array().into_iter().flatten())
            .find(|e| e["request_id"] == self.request);
        let Some(edition) = prior else {
            return Ok(false);
        };
        if edition["version"] != self.base + 1
            || edition["name"] != self.title
            || edition["summary"] != self.body
        {
            return Err("保存请求已经用于其他内容，请重新核对".into());
        }
        Ok(true)
    }
}

// Read and write under the same team sync lock. Refresh only this team's cache,
// without initiating uploads for unrelated shares.
async fn snapshot(
    app: &Shared,
    base: &str,
    tok: &str,
    device: &StaticSecret,
    edit: &Edit,
    user: i64,
) -> Result<(Value, [u8; 32]), String> {
    let public = B64.encode(x25519_dalek::PublicKey::from(device).as_bytes());
    let state = call(base, tok, "state", json!({"team":edit.team,"pub":public})).await?;
    if state["me"]["user"] != user {
        return Err("团队身份已变化".into());
    }
    prune_revoked_cache(&app.db(), &edit.team, &state)?;
    if state["rekey"] == true {
        return Err("团队正在更新密钥，请刷新后重试".into());
    }
    let key =
        carry::unwrap(device, &state["key"]).map_err(|_| "此设备暂未获得团队密钥，请先刷新团队")?;
    objects(app, base, tok, device, &edit.team, &state, &key, true).await?;
    Ok((state, key))
}

fn acknowledged(object: &str, version: i64, recovered: bool, refreshed: bool) -> Value {
    json!({"document":{"object":object,"version":version,"recovered":recovered,"refreshed":refreshed}})
}

pub(super) async fn save(
    app: &Shared,
    base: &str,
    tok: &str,
    request: &Value,
) -> Result<Value, String> {
    let edit = Edit::parse(request)?;
    let _one = ROUND.lock().await;
    if crate::enterprise::session::is_private(&app.db()) {
        return Err("企业资料请通过企业空间管理".into());
    }
    let device = crate::enterprise::session::device(app)?;
    publish(app, base, tok, &device, &edit).await
}
async fn publish(
    app: &Shared,
    base: &str,
    tok: &str,
    device: &StaticSecret,
    edit: &Edit,
) -> Result<Value, String> {
    let list = call(base, tok, "list", json!({})).await?;
    let user = list["me"]
        .as_i64()
        .filter(|id| *id > 0)
        .ok_or("请先登录团队")?;
    let team = list["teams"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|t| t["id"] == edit.team)
        .ok_or("已不在团队中")?;
    let (state, key) = snapshot(app, base, tok, device, edit, user).await?;
    let people = edit.audience(team, &state, user)?;
    let mut current = None;
    {
        let db = app.db();
        for meta in state["objects"].as_array().into_iter().flatten() {
            let Some(id) = meta["id"].as_str() else {
                continue;
            };
            if edit.object.as_deref().is_some_and(|target| id != target)
                || meta["kind"] != "topic"
                || meta["owner"] != user
                || meta["readable"] != true
            {
                continue;
            }
            let Some(old) = cached(&db, &edit.team, id).0 else {
                continue;
            };
            if edit.previous(meta, &old, user).is_err() {
                continue;
            }
            if edit.replay(&old)? {
                return Ok(acknowledged(id, edit.base + 1, true, true));
            }
            if edit.object.is_some() {
                if meta["ver"] != edit.base {
                    return Err("版本已变化，请先核对新版".into());
                }
                current = Some(old);
                break;
            }
        }
    }
    let body = edit.next(current.as_ref(), user)?;
    let (id, version, recovered) = put(
        base,
        tok,
        device,
        &edit.team,
        &state,
        &key,
        "topic",
        edit.object.as_deref(),
        None,
        edit.project.as_deref(),
        Some(&edit.request),
        edit.base,
        0,
        &edit.title,
        &body,
        user,
        &people,
        None,
    )
    .await?;
    if !material_id(&id) || edit.object.as_ref().is_some_and(|o| *o != id) || version <= 0 {
        return Err("未能核对保存回执，请刷新团队后重试".into());
    }
    let refreshed = match snapshot(app, base, tok, device, edit, user).await {
        Ok((st, _)) => {
            let meta = st["objects"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|o| o["id"] == id);
            let data = cached(&app.db(), &edit.team, &id).0;
            matches!((meta,data),(Some(o),Some(doc)) if edit.previous(o,&doc,user).is_ok()&&edit.replay(&doc)?)
        }
        Err(_) => false,
    };
    if recovered && !refreshed {
        return Err("该请求已有回执，请先核对团队中的原件".into());
    }
    Ok(acknowledged(&id, version, recovered, refreshed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Value {
        json!({"team":"a".repeat(24),"title":"交接清单","body":"核对原稿","request_id":"1".repeat(64),"base":0,"people":[2,1]})
    }
    #[test]
    fn scoped_access_never_falls_back_to_general_materials() {
        let mut r = request();
        r["project"] = json!("b".repeat(24));
        let edit = Edit::parse(&r).unwrap();
        let team = json!({"id":edit.team,"members":[{"user":1},{"user":2},{"user":3}]});
        let mut state = json!({"me":{"user":1},"objects":[{"kind":"project","id":edit.project,"readable":true,"members":[{"user":1},{"user":2}]}]});
        assert_eq!(edit.audience(&team, &state, 1).unwrap(), vec![1, 2]);
        state["objects"][0]["members"][1]["user"] = json!(3);
        assert!(edit.audience(&team, &state, 1).is_err());
        state["objects"][0]["readable"] = json!(false);
        assert!(edit.audience(&team, &state, 1).is_err());
        assert!(edit
            .audience(&team, &json!({"me":{"user":1},"objects":[]}), 1)
            .is_err());
        assert!(Edit::parse(&request())
            .unwrap()
            .audience(&team, &state, 1)
            .is_err());
        let old = edit.next(None, 1).unwrap();
        let mut meta = json!({"kind":"topic","owner":1,"sharer":1,"readable":true,"scope_project":edit.project,"visibility":"participants"});
        assert!(edit.previous(&meta, &old, 1).is_ok());
        assert!(edit.previous(&meta, &old, 2).is_err());
        assert!(edit
            .previous(&meta, &json!({"name":"projected knowledge"}), 1)
            .is_err());
        meta["scope_project"] = Value::Null;
        assert!(edit.previous(&meta, &old, 1).is_err());
        r["body"] = json!("字".repeat(10001));
        assert!(Edit::parse(&r).is_err());
        r["body"] = json!("字".repeat(10000));
        assert!(Edit::parse(&r).is_ok());
        r["base"] = json!(3);
        assert!(Edit::parse(&r).is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn encrypted_doc_retries_edits_history_and_version_check() {
        let dir = std::env::temp_dir().join(format!(
            "nuttle-team-doc-{}",
            hex::encode(carry::random::<8>())
        ));
        let tmp = store::TempDir(dir.clone());
        let app = std::sync::Arc::new(store::open(dir).unwrap());
        let device = StaticSecret::from([7u8; 32]);
        let public = *x25519_dalek::PublicKey::from(&device).as_bytes();
        let team = "a".repeat(24);
        let obj = "d".repeat(24);
        let state = json!({"objects":[],"kv":1,"key":carry::wrap(&device,&public,&[9u8;32]),"rekey":false,"me":{"role":"owner","user":1},"devices":[]});
        let shared = std::sync::Arc::new(std::sync::Mutex::new((state, Value::Null, 0i64)));
        let seen = shared.clone();
        let id = obj.clone();
        let router=axum::Router::new().fallback(move |uri:axum::http::Uri,axum::Json(data):axum::Json<Value>|{
       let seen=seen.clone();let team=team.clone();let id=id.clone();
       async move{
        let mut x=seen.lock().unwrap();
        axum::Json(match uri.path(){
          "/api/v1/team/list"=>json!({"me":1,"teams":[{"id":team,"members":[{"user":1},{"user":2}]}]}),
          "/api/v1/team/state"=>x.0.clone(),
          "/api/v1/team/get"=>json!({"data_ct":x.1,"kv":1}),
          "/api/v1/team/put"=>{
            assert!(!data.to_string().contains("交接清单"));
            assert!(!data.to_string().contains("核对原稿"));
            let o=&data["obj"];assert_eq!(o["kind"],"topic");
            if x.2>0{assert_eq!(o["id"],id);assert_eq!(o["base"],x.2)}
            x.2+=1;let ver=x.2;
            x.0["objects"]=json!([{"id":id,"kind":"topic","kv":1,"title_ct":o["title_ct"],"ver":ver,"owner":1,"sharer":1,"visibility":"team","readable":true,"updated":1698765432}]);
            x.1=o["data_ct"].clone();
            json!({"id":id,"ver":ver})
          }
          _=>panic!("unexpected team operation")
        })
       }
    });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let create = Edit::parse(&request()).unwrap();
        let ack = publish(&app, &base, "test", &device, &create)
            .await
            .unwrap();
        assert_eq!(ack, acknowledged(&obj, 1, false, true));
        assert_eq!(
            publish(&app, &base, "test", &device, &create)
                .await
                .unwrap(),
            acknowledged(&obj, 1, true, true)
        );
        let mut r = request();
        r["base"] = json!(1);
        r["object"] = json!(obj);
        r["request_id"] = json!("2".repeat(64));
        r["body"] = json!("核对新稿");
        r["title"] = json!("交接清单第二版");
        let mut edit = Edit::parse(&r).unwrap();
        assert_eq!(
            publish(&app, &base, "test", &device, &edit).await.unwrap(),
            acknowledged(&obj, 2, false, true)
        );
        let doc = cached(&app.db(), &edit.team, &obj).0.unwrap();
        assert_eq!(doc["summary"], "核对新稿");
        assert_eq!(doc["history"][0]["summary"], "核对原稿");
        assert_eq!(doc["history"][0]["name"], "交接清单");
        assert_eq!(
            publish(&app, &base, "test", &device, &create)
                .await
                .unwrap(),
            acknowledged(&obj, 1, true, true)
        );
        edit.body = "已改动".to_string();
        assert!(publish(&app, &base, "test", &device, &edit).await.is_err());
        edit.request = "3".repeat(64);
        assert!(publish(&app, &base, "test", &device, &edit).await.is_err());
        assert_eq!(shared.lock().unwrap().2, 2);
        server.abort();
        tokio::task::block_in_place(|| drop((app, tmp)));
    }
}
