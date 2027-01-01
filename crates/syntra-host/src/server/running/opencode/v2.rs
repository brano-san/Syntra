use super::*;
use http::Method;
use serde_json::Map;

pub(super) mod messages;
mod stream;
pub(super) use stream::Events;

type ResultBody = Result<Value, u16>;

fn rows(value: &Value) -> Result<&Vec<Value>, u16> {
    value["data"].as_array().ok_or(0)
}
fn session(mut info: Value) -> ResultBody {
    let directory = info["location"]["directory"].as_str().ok_or(0u16)?.to_owned();
    info["directory"] = json!(directory);
    info["workspaceID"] = info["location"]["workspaceID"].take();
    if info["permissions"] == rules() {
        info["permission"] = json!([{"permission":"*","pattern":"*","action":"ask"}]);
    }
    Ok(info)
}
pub(super) fn rules() -> Value {
    json!([{"action":"*","resource":"*","effect":"ask"}])
}
fn location(directory: &str) -> Vec<(&str, &str)> {
    if directory.is_empty() {
        vec![]
    } else {
        vec![("location[directory]", directory)]
    }
}
fn requested_model(body: &Value) -> ResultBody {
    let model = &body["model"];
    let (provider, id) = if let Some(name) = model.as_str() {
        name.split_once('/').ok_or(400u16)?
    } else {
        let m = if model.is_object() { model } else { body };
        (m["providerID"].as_str().ok_or(400u16)?, m["modelID"].as_str().ok_or(400u16)?)
    };
    let mut m = json!({"providerID":provider,"id":id});
    if let Some(v) = body["variant"].as_str() {
        m["variant"] = json!(v)
    }
    Ok(m)
}
fn valid_segment(id: &str) -> bool {
    !id.is_empty() && id.len() <= 160 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
impl Client {
    fn select(&self, base: &str, body: &Value, directory: &str) -> Result<(), u16> {
        let target = requested_model(body)?;
        let mut current = self.get(base, &[])?["data"].take();
        let same = |s: &Value| s["location"]["directory"] == directory && s["location"]["workspaceID"].is_null() && s["permissions"] == rules() && s["id"].as_str() == base.strip_prefix("/session/") && s["revert"].is_null() && s["time"]["archived"].is_null();
        if !same(&current) {
            return Err(409);
        }
        let agent = body["agent"].as_str();
        let selected = |s: &Value| s["model"]["id"] == target["id"] && s["model"]["providerID"] == target["providerID"] && s["model"]["variant"].as_str().unwrap_or("default") == target["variant"].as_str().unwrap_or("default");
        if let Some(name) = agent.filter(|a| current["agent"] != *a) {
            self.call(Method::Post, &format!("{base}/agent"), &[], Some(&json!({"agent":name})))?;
            current = self.get(base, &[])?["data"].take();
        }
        if !selected(&current) {
            self.call(Method::Post, &format!("{base}/model"), &[], Some(&json!({"model":target})))?;
            current = self.get(base, &[])?["data"].take();
        }
        if !same(&current) || !selected(&current) || agent.is_some_and(|a| current["agent"] != a) {
            return Err(409);
        }
        Ok(())
    }

    fn catalog(&self, loc: &[(&str, &str)]) -> ResultBody {
        let mut models = self.get("/model", loc)?;
        for attempt in 0..10 {
            if attempt >= 2 && !rows(&models)?.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(180));
            models = self.get("/model", loc)?;
        }
        let mut providers = Map::new();
        for m in rows(&models)?.iter().take(16384) {
            if m["enabled"] != true {
                continue;
            }
            let Some(provider) = m["providerID"].as_str() else { continue };
            let Some(id) = m["id"].as_str() else { continue };
            let entry = providers.entry(provider).or_insert_with(|| json!({"id":provider,"name":provider,"models":{}}));
            let mut input = Map::new();
            for v in m["capabilities"]["input"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                input.insert(v.to_owned(), Value::Bool(true));
            }
            let mut variants = Map::new();
            for v in m["variants"].as_array().into_iter().flatten().filter_map(|v| v["id"].as_str()) {
                variants.insert(v.to_owned(), Value::Null);
            }
            entry["models"][id] = json!({"id":id,"providerID":provider,"name":m["name"],"limit":{"context":m["limit"]["context"]},"capabilities":{"input":input},"status":m["status"],"variants":variants});
        }
        let mut defaults = Map::new();
        if let Ok(value) = self.get("/model/default", loc) {
            let m = &value["data"];
            if let (Some(p), Some(id)) = (m["providerID"].as_str(), m["id"].as_str()) {
                defaults.insert(p.into(), json!(id));
            }
        }
        Ok(json!({"all":providers.values().collect::<Vec<_>>(),"connected":providers.keys().collect::<Vec<_>>(),"default":defaults}))
    }
    fn listing(&self, dir: &str, parent: Option<&str>, limit: &str, all: bool) -> ResultBody {
        let mut list = Vec::new();
        let mut next = None::<String>;
        let mut size = 0;
        for _ in 0..20 {
            let mut query = vec![("limit", limit)];
            if !dir.is_empty() {
                query.push(("directory", dir))
            }
            if let Some(id) = parent {
                query.push(("parentID", id))
            }
            if let Some(cursor) = &next {
                query.push(("cursor", cursor))
            }
            let page = self.get("/session", &query)?;
            size += page.to_string().len();
            if size > MAX_BODY {
                return Err(0);
            }
            for row in rows(&page)? {
                list.push(session(row.clone())?)
            }
            next = page["cursor"]["next"].as_str().map(String::from);
            if !all || next.is_none() {
                return Ok(Value::Array(list));
            }
        }
        Err(0)
    }
    pub(super) fn operation(&self, req: &Request) -> ResultBody {
        let loc = location(&req.directory);
        let path = req.route();
        let body = req.body.as_ref().unwrap_or(&Value::Null);
        match path {
            "/control" => {
                use syntra_core::opencode::{Control, Server};
                let action = serde_json::from_value::<Control>(body.clone()).map_err(|_| 400u16)?;
                let mut mcp = self.get("/mcp", &loc)?;
                if let Control::Mcp { server, connect } = action {
                    if server.len() > 128
                        || server.is_empty()
                        || matches!(server.as_str(), "." | "..")
                        || !server.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
                        || !rows(&mcp)?.iter().any(|m| m["name"] == server && m["status"]["status"].as_str().is_some_and(|s| if connect { matches!(s, "failed" | "disabled" | "needs_auth") } else { s == "connected" }))
                    {
                        return Err(409);
                    }
                    let operation = if connect { "connect" } else { "disconnect" };
                    self.call(Method::Post, &format!("/experimental/mcp/{server}/{operation}"), &loc, None)?;
                    mcp = self.get("/mcp", &loc)?;
                }
                let clean = |v: &Value| v.as_str().filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control)).map(str::to_owned);
                let version = self.get("/info", &[])?["version"].as_str().filter(|s| syntra_core::maintenance::supported_opencode_version(s)).ok_or(409u16)?.to_owned();
                let agents = rows(&self.get("/agent", &loc)?)?.iter().filter(|a| a["hidden"] != true && a["mode"] != "subagent").filter_map(|a| clean(&a["id"])).take(128).collect();
                let mcp = rows(&mcp)?.iter().filter_map(|m| Some((clean(&m["name"])?, clean(&m["status"]["status"])?))).take(128).collect();
                let models = rows(&self.get("/model", &loc)?)?.iter().filter(|m| m["enabled"] == true).count();
                let integrations = rows(&self.get("/integration", &loc)?)?.len();
                Ok(json!(Server { version, agents, mcp, models, integrations }))
            }
            "/global/health" => {
                let info = self.get("/info", &[])?;
                Ok(json!({"version":info["version"],"healthy":true}))
            }
            "/provider" => self.catalog(&loc),
            "/provider/auth" => {
                let integrations = self.get("/integration", &loc)?;
                let mut out = Map::new();
                for item in rows(&integrations)? {
                    if let Some(id) = item["id"].as_str() {
                        let methods = item["methods"].as_array().into_iter().flatten().map(|m| json!({"type":m["type"],"label":m["label"].as_str().or(m["type"].as_str())})).collect();
                        out.insert(id.into(), Value::Array(methods));
                    }
                }
                Ok(Value::Object(out))
            }
            "/agent" | "/command" | "/skill" | "/mcp" => {
                let result = self.get(path, &loc)?;
                let list = rows(&result)?;
                if path == "/mcp" {
                    return Ok(Value::Object(list.iter().filter_map(|m| Some((m["name"].as_str()?.into(), json!({"status":m["status"]["status"]})))).collect()));
                }
                Ok(Value::Array(list.iter().map(|v| json!({"name":if path=="/agent"{&v["id"]}else{&v["name"]},"mode":v["mode"],"hidden":v["hidden"]})).collect()))
            }
            "/experimental/session" => Ok(json!({"complete":true,"rows":self.listing("",None,"200",true)?})),
            "/session/status" => {
                let mut active = self.get("/session/active", &[])?;
                if !active["data"].is_object() {
                    return Err(0);
                }
                Ok(active["data"].take())
            }
            "/session" if req.method == Method::Post => {
                let payload = json!({"location":{"directory":req.directory},"permissions":rules()});
                session(self.call(Method::Post, path, &[], Some(&payload))?["data"].take())
            }
            "/session" => self.listing(&req.directory, None, if req.path.ends_with("?limit=1") { "1" } else { "200" }, false),
            "/permission" | "/question" => {
                let form = path == "/question";
                let v = self.get(if form { "/form" } else { "/permission/request" }, &loc)?;
                Ok(Value::Array(rows(&v)?.iter().map(|item| request(item, form)).collect()))
            }
            _ => self.scoped(req, body),
        }
    }

    fn scoped(&self, req: &Request, body: &Value) -> ResultBody {
        let path = req.route();
        let mut parts = path.trim_start_matches('/').split('/');
        let kind = parts.next().ok_or(400u16)?;
        let id = parts.next().ok_or(400u16)?;
        let action = parts.next().unwrap_or_default();
        if kind == "question" || kind == "permission" {
            let sid = body["sessionID"].as_str().filter(|s| valid_segment(s) && s.starts_with("ses_")).ok_or(400u16)?;
            if kind == "permission" {
                if !matches!(body["reply"].as_str(), Some("once" | "reject")) {
                    return Err(400);
                }
                self.call(Method::Post, &format!("/session/{sid}/permission/{id}/reply"), &[], Some(&json!({"decision":body["reply"]})))?;
            } else {
                let base = format!("/session/{sid}/form/{id}");
                if action == "reject" {
                    self.call(Method::Delete, &base, &[], None)?;
                } else {
                    let data = self.get(&base, &[])?;
                    let form = &data["data"];
                    if form["id"] != id || form["sessionID"] != sid {
                        return Err(409);
                    }
                    let answer = answer(form, body).ok_or(400u16)?;
                    self.call(Method::Post, &format!("{base}/reply"), &[], Some(&answer))?;
                }
            }
            return Ok(json!(true));
        }
        if kind != "session" || !id.starts_with("ses_") {
            return Err(404);
        }
        let base = format!("/session/{id}");
        match action {
            "" => {
                if req.method == Method::Patch {
                    self.call(Method::Patch, &base, &[], Some(&json!({"permissions":rules()})))?;
                }
                session(self.get(&base, &[])?["data"].take())
            }
            "children" => self.listing("", Some(id), "100", true),
            "message" => self.messages(id, &req.directory, req.path.contains('?')),
            "fork" => {
                let mut opts = json!({});
                if let Some(key) = body["messageID"].as_str() {
                    opts["before"] = json!(key)
                }
                session(self.call(Method::Post, path, &[], Some(&opts))?["data"].take())
            }
            "abort" => Ok(self.call(Method::Post, &format!("{base}/interrupt"), &[], None)?["interrupted"].take()),
            "prompt_async" | "command" | "summarize" => {
                self.select(&base, body, &req.directory)?;
                if action == "summarize" {
                    let result = self.call(Method::Post, &format!("{base}/compact"), &[], Some(&json!({})))?;
                    if result["data"]["sessionID"] != id {
                        return Err(0);
                    }
                    let key = result["data"]["id"].as_str().filter(|k| valid_segment(k) && k.starts_with("msg_")).ok_or(0u16)?;
                    let route = format!("{base}/message/{key}");
                    let until = Instant::now() + Duration::from_secs(180);
                    while Instant::now() < until {
                        thread::sleep(Duration::from_millis(500));
                        match self.get(&route, &[]) {
                            Ok(v) if v["data"]["id"] == key && v["data"]["type"] == "compaction" => match v["data"]["status"].as_str() {
                                Some("completed") => return Ok(json!(true)),
                                Some("running") => {}
                                _ => return Err(0),
                            },
                            Err(404) => {}
                            _ => return Err(0),
                        }
                    }
                    return Err(0);
                }
                if action == "command" {
                    let cmd = json!({"name":body["command"],"text":body["arguments"],"delivery":"queue"});
                    let messages = format!("{base}/message");
                    let query = [("limit", "2"), ("order", "desc"), ("type", "user")];
                    let before = self.get(&messages, &query)?;
                    let prior = rows(&before)?.first().and_then(|item| item["id"].as_str());
                    self.call(Method::Post, path, &[], Some(&cmd))?;
                    for _ in 0..15 {
                        let after = self.get(&messages, &query).map_err(|_| 0u16)?;
                        let latest = rows(&after)?;
                        if let Some(key) = latest.first().and_then(|item| item["id"].as_str()).filter(|k| Some(*k) != prior) {
                            if latest.get(1).and_then(|v| v["id"].as_str()) != prior || !valid_segment(key) || !key.starts_with("msg_") {
                                return Err(0);
                            }
                            return Ok(json!({"commandMessage":key}));
                        }
                        thread::sleep(Duration::from_millis(150));
                    }
                    return Err(0);
                }
                let mut files = vec![];
                let mut text = "";
                for part in body["parts"].as_array().ok_or(400u16)? {
                    match part["type"].as_str() {
                        Some("text") => text = part["text"].as_str().ok_or(400u16)?,
                        Some("file") => files.push(json!({"uri":part["url"],"name":part["filename"]})),
                        _ => return Err(400),
                    }
                }
                let prompt = json!({"id":body["messageID"],"text":text,"files":files,"delivery":"queue"});
                let submitted = self.call(Method::Post, &format!("{base}/prompt"), &[], Some(&prompt))?;
                if submitted["data"]["id"] != body["messageID"] || submitted["data"]["sessionID"] != id {
                    return Err(0);
                }
                Ok(Value::Null)
            }
            _ => Err(404),
        }
    }
}

fn request(item: &Value, form: bool) -> Value {
    let mut out = json!({"id":item["id"],"sessionID":item["sessionID"]});
    let source = if form { &item["metadata"]["tool"] } else { &item["source"] };
    if !source.is_null() {
        out["tool"] = json!({"messageID":source["messageID"],"callID":source["id"]});
    }
    if form {
        if let Some(fields) = item["fields"].as_array().filter(|fields| fields.iter().all(|f| matches!(f["type"].as_str(), Some("string" | "multiselect")) && f["hidden"] != true && f["when"].is_null() && f["format"].is_null())) {
            out["questions"]=Value::Array(fields.iter().map(|f|json!({"header":f["title"].as_str().or(item["title"].as_str()),"question":f["description"].as_str().or(f["title"].as_str()),"options":f["options"].as_array().cloned().unwrap_or_default(),"multiple":f["type"]=="multiselect","custom":f["custom"]==true||f["options"].is_null()})).collect());
        }
    } else {
        out["permission"] = item["action"].clone();
        out["patterns"] = item["resources"].clone();
        out["metadata"] = item["metadata"].clone();
    }
    out
}

pub(super) fn answer(form: &Value, body: &Value) -> Option<Value> {
    let fields = form["fields"].as_array()?;
    let answers = body["answers"].as_array()?;
    if fields.len() != answers.len() {
        return None;
    }
    let mut result = Map::new();
    for (field, row) in fields.iter().zip(answers) {
        let key = field["key"].as_str()?;
        let mut values = vec![];
        for value in row.as_array()? {
            let label = value.as_str()?;
            let option = field["options"].as_array().into_iter().flatten().find(|o| o["label"] == label);
            values.push(if let Some(item) = option {
                item["value"].clone()
            } else if field["custom"] == true || field["options"].is_null() {
                value.clone()
            } else {
                return None;
            });
        }
        let v = if field["type"] == "multiselect" {
            Value::Array(values)
        } else if field["type"] == "string" && values.len() == 1 {
            values.pop()?
        } else {
            return None;
        };
        if result.insert(key.into(), v).is_some() {
            return None;
        }
    }
    Some(json!({"answer":result}))
}
