use super::*;

pub(super) fn model_fields(info: &mut Value, model: &Value) {
    info["modelID"] = model["id"].clone();
    info["providerID"] = model["providerID"].clone();
}

fn content(item: &Value, sid: &str, mid: &str, index: usize) -> Option<Value> {
    let mut part = json!({"id":format!("prt_{index}"),"sessionID":sid,"messageID":mid,"type":item["type"]});
    match item["type"].as_str()? {
        "text" => part["text"] = item["text"].clone(),
        "tool" => {
            let state = &item["state"];
            let output = state["content"].as_array().into_iter().flatten().filter_map(|v| v["text"].as_str()).collect::<Vec<_>>().join("\n");
            part["callID"] = item["id"].clone();
            part["tool"] = item["name"].clone();
            part["state"] = json!({"input":state["input"],"status":state["status"],"output":output,"error":state["error"]["message"],"metadata":state["metadata"],"time":{"start":item["time"]["created"],"end":item["time"]["completed"]}});
        }
        _ => return None,
    }
    Some(part)
}

pub(in crate::server::running::opencode) fn normalize(sid: &str, dir: &str, rows: Vec<Value>) -> ResultBody {
    let mut result = Vec::<Value>::new();
    let mut parent = None::<String>;
    for row in rows {
        let id = row["id"].as_str().filter(|s| valid_segment(s)).ok_or(0u16)?;
        let mut info = json!({"role":row["type"],"id":id,"sessionID":sid,"time":row["time"]});
        let mut parts = vec![];
        match row["type"].as_str() {
            Some("user") => {
                parent = Some(id.into());
                parts.push(json!({"type":"text","sessionID":sid,"messageID":id,"id":"prt_0","text":row["text"]}));
                for (i, file) in row["files"].as_array().into_iter().flatten().enumerate() {
                    parts.push(json!({"type":"file","sessionID":sid,"messageID":id,"id":format!("prt_file_{i}"),"url":file["uri"],"filename":file["name"],"mime":file["mime"]}));
                }
            }
            Some("assistant") => {
                info["parentID"] = json!(parent);
                info["path"] = json!({"cwd":dir});
                model_fields(&mut info, &row["model"]);
                for k in ["cost", "tokens", "finish"] {
                    info[k] = row[k].clone()
                }
                if info["tokens"].is_object() && info["tokens"]["reasoning"].is_null() {
                    info["tokens"]["reasoning"] = json!(0)
                }
                if !row["error"].is_null() || row["finish"] == "error" {
                    info["error"] = json!({"name":"APIError","data":{"statusCode":row["error"]["status"]}})
                }
                parts = row["content"].as_array().into_iter().flatten().enumerate().filter_map(|(i, c)| content(c, sid, id, i)).collect();
            }
            Some("idle") => {
                if let Some(last) = result.last_mut().filter(|v| v["info"]["role"] == "assistant" && v["info"]["parentID"] == json!(parent)) {
                    if row["outcome"] == "interrupted" {
                        last["info"]["error"] = json!({"name":"MessageAbortedError"})
                    }
                    if row["outcome"] == "failed" {
                        last["info"]["error"] = json!({"name":"APIError"})
                    }
                }
                parent = None;
                continue;
            }
            Some("compaction") => {
                info["role"] = json!("assistant");
                info["summary"] = json!(true);
                model_fields(&mut info, &row["model"]);
                if row["status"] == "completed" {
                    parts.push(json!({"id":"prt_0","sessionID":sid,"messageID":id,"type":"text","text":row["summary"]}))
                }
            }
            _ => continue,
        }
        result.push(json!({"info":info,"parts":parts}));
    }
    Ok(Value::Array(result))
}

impl Client {
    pub(super) fn messages(&self, id: &str, dir: &str, recent: bool) -> ResultBody {
        let mut messages = Vec::new();
        let mut cursor = None::<String>;
        let mut size = 0;
        for _ in 0..128 {
            let mut query = vec![("limit", if recent { "100" } else { "200" })];
            if let Some(c) = &cursor {
                query.push(("cursor", c))
            } else {
                query.push(("order", if recent { "desc" } else { "asc" }))
            }
            let mut page = self.get(&format!("/session/{id}/message"), &query)?;
            size += page.to_string().len();
            if size > MAX_BODY {
                return Err(0);
            }
            messages.append(page["data"].as_array_mut().ok_or(0u16)?);
            if recent {
                messages.reverse();
                return normalize(id, dir, messages);
            }
            cursor = page["cursor"]["next"].as_str().map(String::from);
            if cursor.is_none() {
                return normalize(id, dir, messages);
            }
        }
        Err(0)
    }
}
