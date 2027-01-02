use super::*;
use std::fmt::Write;

const MISMATCH: &str = phrase!("The agent did not confirm the selected model or settings. No prompt was sent.", "Агент не подтвердил выбранную модель или параметры. Сообщение не отправлено.");
const MODE_MISSING: &str = phrase!("The agent does not offer the selected access mode. No message was sent. Choose another mode.", "Агент не предлагает выбранный режим доступа. Сообщение не отправлено. Выберите другой режим.");
const MODEL_CHANGED: &str = phrase!("The agent changed the active model. The connection was closed. Check the inference endpoint.", "Агент сменил модель во время ответа. Соединение закрыто. Проверьте адрес сервера модели.");

#[derive(Default)]
pub(super) struct Catalog {
    pub settings: ProviderSettings,
    pub models: Vec<ModelInfo>,
    model: Option<String>,
    effort: Option<String>,
    speed: Option<String>,
    legacy: bool,
    modes: modes::Modes,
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
    Mode,
}

pub(super) fn options(value: &Value) -> impl Iterator<Item = &Value> {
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

fn label(agent: ProviderKind, id: &str, name: &str) -> String {
    if agent == ProviderKind::Acp(AcpAgent::OpenCode) {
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
    pub(super) fn parse(agent: ProviderKind, dialect: Option<&modes::Dialect>, v: &Value) -> Result<Self, &'static str> {
        let find = |category: &str| items(&v["configOptions"]).iter().find(|c| c["category"] == category || c["category"].is_null() && c["id"] == category);
        let unsafe_option = items(&v["configOptions"]).iter().any(|c| {
            if dialect.is_some() && c["id"] == "mode" && (c["category"].is_null() || c["category"] == "mode") {
                return false;
            }
            let access = |s: &str| matches!(s, "mode" | "permission" | "permissions" | "permissionMode" | "permission_mode" | "approval_mode" | "sandbox");
            (access(field(c, "category")) || access(field(c, "id"))) && unsafe_mode(field(c, "currentValue"))
        });
        if unsafe_option || dialect.is_none() && unsafe_mode(field(&v["modes"], "currentModeId")) {
            return Err(ACCESS);
        }
        let mut catalog = Self::default();
        if let Some(dialect) = dialect {
            catalog.modes = dialect.read(v)?;
            catalog.settings.permissions = catalog.modes.current;
        }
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
            let name = field(choice, "name");
            let missing = name.strip_suffix(" (unavailable)").filter(|_| active);
            catalog.models.push(ModelInfo {
                id: id.to_string(),
                label: label(agent, id, missing.unwrap_or(name)),
                aliases: vec![],
                unavailable: missing.is_some(),
                description: identifier(field(choice, "description")).unwrap_or_default().into(),
                efforts: if active { efforts.clone() } else { vec![] },
                default_effort: if active { catalog.settings.effort.clone() } else { None },
                supports_fast: active && catalog.speed.is_some(),
                is_default: active,
            });
        }
        Ok(catalog)
    }

    fn next(&self, dialect: Option<&modes::Dialect>, want: &ProviderSettings) -> Result<Option<(Step, &'static str, Value)>, &'static str> {
        if let Some(id) = &want.model {
            if !self.models.iter().any(|m| m.id == *id && !m.unavailable) {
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
        if self.settings.permissions != want.permissions {
            if !self.modes.choices.contains(&want.permissions) {
                return Err(MODE_MISSING);
            }
            let value = dialect.ok_or(ACCESS)?.wire(want.permissions)?;
            if let Some(config) = &self.modes.config {
                return Ok(Some((Step::Mode, "session/set_config_option", json!({"configId":config,"value":value}))));
            }
            return Ok(Some((Step::Mode, "session/set_mode", json!({"modeId":value}))));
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

pub(crate) fn resource(a: &Attachment, spec: &SessionSpec) -> Option<Value> {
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
        match Catalog::parse(self.agent, self.dialect, v) {
            Ok(catalog) => {
                if self.dialect.is_some() && !self.config.modes.choices.is_empty() && catalog.modes.choices.is_empty() {
                    self.disconnect(DisconnectReason::PermissionDenied, ACCESS, out);
                    return;
                }
                if self.escalates(catalog.settings.permissions) {
                    self.disconnect(DisconnectReason::PermissionDenied, ACCESS, out);
                    return;
                }
                self.config = catalog;
                if self.dialect.is_some() && !self.probe {
                    self.emit(out, AgentEvent::AcpModes(self.config.modes.choices.clone()));
                }
                let mode = items(&v["configOptions"]).iter().find(|c| c["category"] == "mode" || c["id"] == "mode").map(|c| &c["currentValue"]).or_else(|| v["modes"].get("currentModeId"));
                if let Some(mode) = mode.filter(|_| !self.probe) {
                    self.emit(out, AgentEvent::AcpMode(mode.as_str().and_then(identifier).map(str::to_owned)));
                }
                self.refresh_models(out)
            }
            Err(detail) => self.disconnect(DisconnectReason::ProtocolError, detail, out),
        }
    }

    pub(super) fn changed_mode(&mut self, mode: &str, out: &mut Outbox) {
        if let Some(dialect) = self.dialect {
            let Some(chosen) = dialect.changed(&self.config.modes, mode).filter(|chosen| !self.escalates(*chosen)) else {
                self.disconnect(DisconnectReason::PermissionDenied, ACCESS, out);
                return;
            };
            self.config.settings.permissions = chosen;
            self.config.modes.current = chosen;
            self.emit(out, AgentEvent::SettingsApplied(self.config.settings.clone()));
        } else if unsafe_mode(mode) {
            self.disconnect(DisconnectReason::PermissionDenied, ACCESS, out);
            return;
        }
        self.emit(out, AgentEvent::AcpMode(identifier(mode).map(str::to_owned)));
    }

    pub(super) fn content(&mut self, message: &NativeId, text: Arc<str>, attachments: &[Attachment]) -> Option<Vec<Value>> {
        let mut files = match self.media.take() {
            Some(media) => media.take(message)?,
            None => Vec::new(),
        };
        let mut budget = 30 << 20;
        let mut content = vec![json!({"type":"text","text":text})];
        for a in attachments {
            let supported = self.google.map_or_else(|| (self.kimi.is_some() || self.agent.is_opencode()) && (!a.image || self.capabilities.images), |g| g.accepts(a, self.capabilities.images));
            let link = resource(a, &self.spec).filter(|_| supported)?;
            let staged = self.google.is_some() && (a.media_type.starts_with("audio/") || a.media_type.starts_with("video/") || a.media_type == "application/pdf");
            if staged || a.image && (self.google.is_some() || self.kimi.is_some()) {
                let i = files.iter().position(|(source, _)| source == &a.source)?;
                let (_, bytes) = files.swap_remove(i);
                if bytes.is_empty() || bytes.len() > (20 << 20) || bytes.len() > budget {
                    return None;
                }
                budget -= bytes.len();
                content.push(antigravity::Media::inline(a, &link["uri"], bytes));
            } else {
                content.push(link);
            }
        }
        files.is_empty().then_some(content)
    }

    pub(super) fn config_update(&mut self, update: &Value, out: &mut Outbox) {
        let previous = self.config.settings.clone();
        self.catalog(update, out);
        if self.closed || previous == self.config.settings {
            return;
        }
        if self.turn.is_some() && self.config.settings.model != previous.model && self.kimi.is_none() {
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
        if self.dialect.is_none() && settings.permissions != PermissionMode::Ask {
            self.reject(out, Some(message), RejectReason::Unsupported, Some(ACCESS));
            return;
        }
        if settings.awaiting_catalog || self.agent == ProviderKind::Acp(AcpAgent::OpenCode) && settings.model.is_none() {
            self.reject(out, Some(message), RejectReason::Refused, Some(phrase!("Choose the model and provider before sending.", "Перед отправкой выберите модель и поставщика.")));
            return;
        }
        let slash = confirmed_slash_invocation(self.provider(), &text).map(|name| (name.to_owned(), self.command_revision));
        let Some(content) = self.content(&message, text, &attachments) else {
            self.reject(out, Some(message), RejectReason::Unsupported, Some(phrase!("This attachment is unavailable to the agent in this environment.", "В этой среде агент не может использовать данное вложение.")));
            return;
        };
        self.advance(Prompt { message, settings, content, slash }, None, out)
    }

    pub(super) fn configured(&mut self, step: Step, prompt: Prompt, result: &Value, out: &mut Outbox) {
        if step == Step::Mode && self.config.modes.config.is_none() && result.get("configOptions").is_none() {
            let Some(Ok(value)) = self.dialect.map(|dialect| dialect.wire(prompt.settings.permissions)) else {
                self.reject(out, Some(prompt.message), RejectReason::Refused, Some(ACCESS));
                return;
            };
            if result.get("currentModeId").is_some_and(|id| id != value) {
                self.reject(out, Some(prompt.message), RejectReason::Refused, Some(MISMATCH));
                return;
            }
            self.changed_mode(value, out);
            if self.closed {
                self.reject(out, Some(prompt.message), RejectReason::Refused, Some(MISMATCH));
                return;
            }
        } else if self.config.legacy && step == Step::Model && result.get("configOptions").is_none() {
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
            if step == Step::Mode && !result["configOptions"].is_array() {
                self.reject(out, Some(prompt.message), RejectReason::Refused, Some(MISMATCH));
                return;
            }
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
        match self.config.next(self.dialect, &self.wanted(&prompt.settings)) {
            Ok(Some((step, method, mut params))) if last.is_none_or(|s| step > s) => {
                params["sessionId"] = json!(self.external);
                self.call(Request::Configure(step, prompt), method, params, out)
            }
            Ok(None) => {
                if let Some(kimi) = self.kimi.as_mut() {
                    kimi.prompted(prompt.settings.permissions);
                }
                let mut params = json!({"sessionId":self.external});
                params["prompt"] = Value::Array(prompt.content);
                let mut turn = stream::Turn::new(prompt.message, self.config.settings.permissions);
                turn.slash = prompt.slash;
                self.turn = Some(turn);
                self.prompted = true;
                self.call(Request::Prompt, "session/prompt", params, out)
            }
            other => self.reject(out, Some(prompt.message), RejectReason::Refused, Some(other.err().unwrap_or(MISMATCH))),
        }
    }
}
