use super::*;

pub(super) struct Model {
    pub info: ModelInfo,
    pub context: Option<u64>,
    pub images: bool,
    pub pdf: bool,
}

pub(super) fn clean(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.contains(char::is_control) && !crate::credential(id)
}

pub(super) fn models(body: &Value) -> Option<Vec<Model>> {
    let connected = body["connected"].as_array()?;
    let mut list = Vec::new();
    for backend in body["all"].as_array()? {
        let Some(id) = backend["id"].as_str().filter(|s| clean(s) && !s.contains('/')) else { continue };
        if !connected.iter().any(|v| v == id) {
            continue;
        }
        let Some(catalog) = backend["models"].as_object() else { continue };
        for (key, m) in catalog {
            if !clean(key) || m["id"] != key.as_str() || (!m["providerID"].is_null() && m["providerID"] != id) || m["status"] == "deprecated" || m["capabilities"]["input"]["text"] == false {
                continue;
            }
            let input = &m["capabilities"]["input"];
            let efforts = m["variants"].as_object().into_iter().flat_map(|v| v.keys()).filter(|k| clean(k)).take(32).cloned().collect();
            let info = ModelInfo {
                id: format!("{id}/{key}"),
                label: format!("OpenCode · {id} · {key}"),
                description: m["name"].as_str().filter(|s| clean(s)).unwrap_or_default().into(),
                aliases: vec![],
                unavailable: false,
                efforts,
                default_effort: None,
                supports_fast: false,
                is_default: connected.len() == 1 && body["default"][id] == key.as_str(),
            };
            list.push(Model { info, context: m["limit"]["context"].as_u64().filter(|n| *n > 0), images: input["image"] == true, pdf: input["pdf"] == true });
            if list.len() >= 4096 {
                return Some(list);
            }
        }
    }
    Some(list)
}

pub(super) fn names(body: &Value, agent: bool) -> Vec<String> {
    body.as_array()
        .into_iter()
        .flatten()
        .filter(|v| !agent || v["hidden"] != true && matches!(v["mode"].as_str(), Some("primary" | "all")))
        .filter_map(|v| v["name"].as_str())
        .filter(|s| clean(s) && (agent || syntra_core::command::opencode_command_name(s)))
        .take(128)
        .map(String::from)
        .collect()
}

pub(super) fn methods(body: &Value) -> Vec<(String, String)> {
    body.as_object()
        .into_iter()
        .flat_map(|o| o.iter())
        .filter(|(k, _)| clean(k))
        .flat_map(|(k, v)| {
            v.as_array().into_iter().flatten().filter_map(move |item| {
                let label = item["label"].as_str().filter(|s| clean(s))?;
                Some((k.clone(), format!("{k} · {label}")))
            })
        })
        .take(128)
        .collect()
}

impl Chat {
    pub(super) fn prompt(&self, key: &NativeId, text: &str, attachments: &[Attachment], settings: &ProviderSettings, command: bool) -> Option<Value> {
        let id = settings.model.as_deref()?;
        let (backend, model) = id.split_once('/')?;
        let selected = self.models.iter().find(|m| m.info.id == id)?;
        if settings.awaiting_catalog || settings.fast || settings.permissions != PermissionMode::Ask || settings.effort.as_ref().is_some_and(|e| !selected.info.efforts.contains(e)) || settings.opencode_agent.as_ref().is_some_and(|a| !self.agents.contains(a)) {
            return None;
        }
        let mut body = if command {
            let name = syntra_core::command::confirmed_slash_invocation(PROVIDER, text)?;
            if !self.commands.iter().any(|c| c == name) {
                return None;
            }
            json!({"command":name,"arguments":text[1+name.len()..].trim_start(),"model":id})
        } else {
            if text.trim_start().starts_with('/') {
                return None;
            }
            let mut parts = vec![];
            if !text.is_empty() {
                parts.push(json!({"type":"text","text":text}))
            }
            for a in attachments {
                let mime = a.media_type.as_str();
                if !(mime.starts_with("text/") || mime == "application/pdf" && selected.pdf || a.image && mime.starts_with("image/") && selected.images) {
                    return None;
                }
                let file = crate::acp::resource(a, &self.spec)?;
                parts.push(json!({"type":"file","url":file["uri"],"filename":file["name"],"mime":mime}));
            }
            if parts.is_empty() {
                return None;
            }
            json!({"parts":parts,"model":{"providerID":backend,"modelID":model}})
        };
        body["messageID"] = json!(key.as_str());
        if let Some(agent) = &settings.opencode_agent {
            body["agent"] = json!(agent)
        }
        if let Some(variant) = &settings.effort {
            body["variant"] = json!(variant)
        }
        Some(body)
    }
}
