use super::*;
use std::fmt::Write;

const MISMATCH: &str = phrase!("The agent did not confirm the selected model or settings. No prompt was sent.", "Агент не подтвердил выбранную модель или параметры. Сообщение не отправлено.");
const MODEL_CHANGED: &str = phrase!("The agent changed the active model. The connection was closed. Check the inference endpoint.", "Агент сменил модель во время ответа. Соединение закрыто. Проверьте адрес сервера модели.");

#[derive(Default)]
pub(super) struct Catalog {
    pub settings: ProviderSettings,
    pub models: Vec<ModelInfo>,
    model: Option<String>,
    effort: Option<String>,
    speed: Option<String>,
    legacy: bool,
}

pub(super) struct Prompt {
    pub message: NativeId,
    settings: ProviderSettings,
    content: Vec<Value>,
    slash: Option<(String, u64)>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Step {
    Model,
    Effort,
    Speed,
}

fn options(value: &Value) -> impl Iterator<Item = &Value> {
    items(&value["options"]).iter().flat_map(|group| if group["group"].is_string() { items(&group["options"]) } else { std::slice::from_ref(group) })
}

pub(super) fn unsafe_mode(s: &str) -> bool {
    let mode = s.to_ascii_lowercase().replace(['-', '_', ' '], "");
    matches!(
        mode.as_str(),
        "auto"
            | "full"
            | "danger"
            | "dangerous"
            | "bypass"
            | "yolo"
            | "bypasspermissions"
            | "autoapprove"
            | "autoaccept"
            | "fullauto"
            | "fullaccess"
            | "autoeverything"
            | "acceptedits"
            | "autoedit"
            | "dangerfullaccess"
            | "dangerousfullaccess"
            | "trustall"
            | "allowall"
            | "dangerouslyskippermissions"
    )
}

fn label(agent: AcpAgent, id: &str, name: &str) -> String {
    if agent == AcpAgent::OpenCode {
        if let Some((source, model)) = id.split_once('/') {
            let route = match source.to_ascii_lowercase().as_str() {
                "ollama" => "Ollama",
                "lmstudio" | "lm-studio" => "LM Studio",
                "vllm" => "vLLM",
                _ => source,
            };
            return format!("OpenCode · {route} · {model}");
        }
    }
    identifier(name).unwrap_or(id).to_string()
}

impl Catalog {
    fn parse(agent: AcpAgent, v: &Value) -> Result<Self, &'static str> {
        let find = |category: &str| items(&v["configOptions"]).iter().find(|c| c["category"] == category || c["category"].is_null() && c["id"] == category);
        let unsafe_option = items(&v["configOptions"]).iter().any(|c| {
            let access = |s: &str| matches!(s, "mode" | "permission" | "permissions" | "permissionMode" | "permission_mode" | "approval_mode" | "sandbox");
            (access(field(c, "category")) || access(field(c, "id"))) && unsafe_mode(field(c, "currentValue"))
        });
        if unsafe_option || unsafe_mode(field(&v["modes"], "currentModeId")) {
            return Err(ACCESS);
        }
        let mut catalog = Self::default();
        let mut efforts = vec![];
        if let Some(c) = find("thought_level").filter(|c| c["type"] == "select") {
            catalog.effort = identifier(field(c, "id")).map(str::to_owned);
            catalog.settings.effort = identifier(field(c, "currentValue")).map(str::to_owned);
            efforts = options(c).take(32).filter_map(|o| identifier(field(o, "value")).map(str::to_owned)).collect();
        }
        if let Some(c) = find("speed").filter(|c| c["type"] == "boolean" && c["currentValue"].is_boolean()) {
            catalog.speed = identifier(field(c, "id")).map(str::to_owned);
            catalog.settings.fast = c["currentValue"] == true;
        }
        let mut seen = HashSet::new();
        let (current, choices, key) = if let Some(c) = find("model").filter(|c| c["type"] == "select") {
            catalog.model = identifier(field(c, "id")).map(str::to_owned);
            (field(c, "currentValue"), options(c).take(2049).collect::<Vec<_>>(), "value")
        } else {
            catalog.legacy = v["models"]["availableModels"].is_array();
            (field(&v["models"], "currentModelId"), items(&v["models"]["availableModels"]).iter().take(2049).collect(), "modelId")
        };
        if choices.len() > 2048 {
            return Err(LIMIT);
        }
        catalog.settings.model = identifier(current).map(str::to_owned);
        for choice in choices {
            let Some(id) = identifier(field(choice, key)) else { continue };
            if !seen.insert(id) {
                return Err(PROTOCOL);
            }
            let active = id == current;
            catalog.models.push(ModelInfo {
                id: id.to_string(),
                label: label(agent, id, field(choice, "name")),
                aliases: vec![],
                unavailable: false,
                description: identifier(field(choice, "description")).unwrap_or_default().into(),
                efforts: if active { efforts.clone() } else { vec![] },
                default_effort: if active { catalog.settings.effort.clone() } else { None },
                supports_fast: active && catalog.speed.is_some(),
                is_default: active,
            });
        }
        Ok(catalog)
    }

    fn next(&self, want: &ProviderSettings) -> Result<Option<(Step, &'static str, Value)>, &'static str> {
        if let Some(id) = &want.model {
            if !self.models.iter().any(|m| m.id == *id) {
                return Err(crate::diagnostic::MODEL);
            }
            if self.settings.model.as_ref() != Some(id) {
                if self.legacy {
                    return Ok(Some((Step::Model, "session/set_model", json!({"modelId":id}))));
                }
                let config = self.model.as_ref().ok_or(MISMATCH)?;
                return Ok(Some((Step::Model, "session/set_config_option", json!({"configId":config,"value":id}))));
            }
        }
        if let Some(effort) = &want.effort {
            if self.settings.effort.as_ref() != Some(effort) {
                let config = self.effort.as_ref().filter(|_| self.models.iter().any(|m| m.is_default && m.efforts.contains(effort))).ok_or(MISMATCH)?;
                return Ok(Some((Step::Effort, "session/set_config_option", json!({"configId":config,"value":effort}))));
            }
        }
        if self.settings.fast != want.fast {
            let config = self.speed.as_ref().ok_or(MISMATCH)?;
            return Ok(Some((Step::Speed, "session/set_config_option", json!({"configId":config,"type":"boolean","value":want.fast}))));
        }
        Ok(None)
    }
}

fn drive(path: &str) -> bool {
    matches!(path.as_bytes(),[c,b':',b'/'|b'\\',..] if c.is_ascii_alphabetic())
}

pub(super) fn absolute(path: &str) -> bool {
    !path.contains(char::is_control) && (path.starts_with('/') || drive(path) || path.starts_with("\\\\"))
}

fn resource(a: &Attachment, spec: &SessionSpec) -> Option<Value> {
    let path = a.source.path.as_ref();
    if a.source.target != spec.cwd.target || !absolute(path) || drive(path) != drive(&spec.cwd.path) || path.starts_with("//") || path.starts_with("\\\\") {
        return None;
    }
    let mut uri = if drive(path) { String::from("file:///") } else { String::from("file://") };
    for &byte in path.as_bytes() {
        match byte {
            b'\\' if drive(path) => uri.push('/'),
            b'/' | b':' | b'.' | b'_' | b'-' | b'~' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => uri.push(char::from(byte)),
            _ => write!(uri, "%{byte:02X}").ok()?,
        }
    }
    let name = path.rsplit(['/', '\\']).next().filter(|name| !name.is_empty())?;
    Some(json!({"type":"resource_link","name":name,"uri":uri,"mimeType":a.media_type}))
}

impl AcpAdapter {
    pub(super) fn catalog(&mut self, v: &Value, out: &mut Outbox) {
        match Catalog::parse(self.agent, v) {
            Ok(catalog) => {
                self.config = catalog;
                let mode = items(&v["configOptions"]).iter().find(|c| c["category"] == "mode" || c["id"] == "mode").map(|c| &c["currentValue"]).or_else(|| v["modes"].get("currentModeId"));
                if let Some(mode) = mode.filter(|_| !self.probe) {
                    self.emit(out, AgentEvent::AcpMode(mode.as_str().and_then(identifier).map(str::to_owned)));
                }
                self.refresh_models(out)
            }
            Err(detail) => self.disconnect(DisconnectReason::ProtocolError, detail, out),
        }
    }

    pub(super) fn config_update(&mut self, update: &Value, out: &mut Outbox) {
        let previous = self.config.settings.clone();
        self.catalog(update, out);
        if self.closed || previous == self.config.settings {
            return;
        }
        if self.turn.is_some() && self.config.settings.model != previous.model {
            self.disconnect(DisconnectReason::ProtocolError, MODEL_CHANGED, out);
            return;
        }
        self.emit(out, AgentEvent::SettingsApplied(self.config.settings.clone()))
    }

    pub(super) fn send(&mut self, message: NativeId, text: Arc<str>, attachments: Vec<Attachment>, settings: ProviderSettings, out: &mut Outbox) {
        if self.request.is_some() || self.turn.is_some() {
            self.reject(out, Some(message), RejectReason::Busy, None);
            return;
        }
        if settings.permissions != PermissionMode::Ask {
            self.reject(out, Some(message), RejectReason::Unsupported, Some(ACCESS));
            return;
        }
        if settings.awaiting_catalog || self.agent == AcpAgent::OpenCode && settings.model.is_none() {
            self.reject(out, Some(message), RejectReason::Refused, Some(phrase!("Choose the model and provider before sending.", "Перед отправкой выберите модель и поставщика.")));
            return;
        }
        let mut content = vec![json!({"type":"text","text":text})];
        for a in &attachments {
            let Some(part) = resource(a, &self.spec).filter(|_| self.agent == AcpAgent::OpenCode && (!a.image || self.capabilities.images)) else {
                self.reject(out, Some(message), RejectReason::Unsupported, Some(phrase!("This attachment is unavailable to the agent in this environment.", "В этой среде агент не может использовать данное вложение.")));
                return;
            };
            content.push(part);
        }
        let slash = confirmed_slash_invocation(self.provider(), &text).map(|name| (name.to_owned(), self.command_revision));
        self.advance(Prompt { message, settings, content, slash }, None, out)
    }

    pub(super) fn configured(&mut self, step: Step, prompt: Prompt, result: &Value, out: &mut Outbox) {
        if self.config.legacy && step == Step::Model && result.get("configOptions").is_none() {
            if result.get("currentModelId").is_some() && result["currentModelId"].as_str() != prompt.settings.model.as_deref() {
                self.reject(out, Some(prompt.message), RejectReason::Refused, Some(MISMATCH));
                return;
            }
            self.config.settings.model.clone_from(&prompt.settings.model);
            for m in &mut self.config.models {
                m.is_default = Some(&m.id) == prompt.settings.model.as_ref()
            }
            self.refresh_models(out);
        } else {
            self.catalog(result, out);
            if self.closed {
                self.reject(out, Some(prompt.message), RejectReason::Refused, Some(MISMATCH));
                return;
            }
        }
        self.emit(out, AgentEvent::SettingsApplied(self.config.settings.clone()));
        self.advance(prompt, Some(step), out)
    }

    fn advance(&mut self, prompt: Prompt, last: Option<Step>, out: &mut Outbox) {
        if prompt.slash.as_ref().is_some_and(|(name, revision)| *revision != self.command_revision || !self.supports_slash(name)) {
            self.reject(out, Some(prompt.message), RejectReason::Unsupported, None);
            return;
        }
        match self.config.next(&prompt.settings) {
            Ok(Some((step, method, mut params))) if last.is_none_or(|s| step > s) => {
                params["sessionId"] = json!(self.external);
                self.call(Request::Configure(step, prompt), method, params, out)
            }
            Ok(None) => {
                let params = json!({"sessionId":self.external,"prompt":prompt.content});
                let mut turn = stream::Turn::new(prompt.message);
                turn.slash = prompt.slash;
                self.turn = Some(turn);
                self.call(Request::Prompt, "session/prompt", params, out)
            }
            other => self.reject(out, Some(prompt.message), RejectReason::Refused, Some(other.err().unwrap_or(MISMATCH))),
        }
    }
}
