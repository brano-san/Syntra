use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

const MODEL: &str =
    phrase!("Qwen Code could not confirm these model settings. Choose an available model or its default. Your prompt was not sent.", "Qwen Code не подтвердил настройки модели. Выберите доступную модель или вариант по умолчанию. Сообщение не отправлено.");
const FILE: &str = phrase!("Check the attachment path, size and model capabilities. Your prompt was not sent.", "Проверьте путь, размер вложения и возможности модели. Сообщение не отправлено.");

#[derive(Default)]
pub(super) struct Catalog {
    pub accepted: ProviderSettings,
    pub models: Vec<ModelInfo>,
    guard: Option<String>,
    mode: Option<String>,
    images: bool,
    plan: bool,
}

fn name(mode: PermissionMode) -> Option<&'static str> {
    match mode {
        PermissionMode::Ask => Some("default"),
        PermissionMode::Plan => Some("plan"),
        _ => None,
    }
}

fn value(v: &Value, k: &str) -> Option<String> {
    v[k].as_str().filter(|s| safe(s)).map(str::to_owned)
}

impl Catalog {
    pub(super) fn mode_changed(&mut self, mode: &str, out: &mut Outbox, session: SessionId) {
        self.mode = Some(mode.to_owned());
        match mode {
            "default" => self.accepted.permissions = PermissionMode::Ask,
            "plan" => self.accepted.permissions = PermissionMode::Plan,
            _ => {
                out.emit(session, Scope::Foreground, AgentEvent::Notice { severity: Severity::Warning, text: ACCESS.into(), detail: None });
                return;
            }
        }
        out.emit(session, Scope::Foreground, AgentEvent::SettingsApplied(self.accepted.clone()));
    }
    fn parse(body: &Value) -> Option<Self> {
        let state = body.get("state").unwrap_or(body);
        let mode = value(&state["modes"], "currentModeId");
        let plan = list(&state["modes"]["availableModes"]).iter().any(|m| m["id"] == "plan");
        let choices = &state["models"];
        let current = value(choices, "currentModelId");
        let effort = list(&state["configOptions"]).iter().find(|c| c["id"] == "reasoning_effort" && c["type"] == "select");
        let selected = effort.and_then(|v| value(v, "currentValue"));
        let efforts = effort.map(|v| list(&v["options"]).iter().filter_map(|o| value(o, "value")).take(16).collect::<Vec<_>>()).unwrap_or_default();
        let guard = body["modelSwitchGuard"]["token"].as_str().filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()) && body["modelSwitchGuard"]["workspaceCwd"] == body["workspaceCwd"] && body["workspaceCwd"].is_string()).map(str::to_owned);
        let mut models = Vec::new();
        let mut seen = HashSet::new();
        let mut images = false;
        for row in list(&choices["availableModels"]) {
            let Some(id) = value(row, "modelId") else { continue };
            if !seen.insert(id.clone()) || seen.len() > 1024 {
                return None;
            }
            let active = current.as_ref() == Some(&id);
            if active {
                images = row["_meta"]["modalities"]["image"] == true;
            }
            let backend = value(&row["_meta"], "authType");
            let title = value(row, "name").unwrap_or_else(|| id.clone());
            let label = if let Some(provider) = backend { format!("{provider} · {title}") } else { title };
            models.push(ModelInfo {
                id,
                aliases: vec![],
                label,
                description: value(row, "description").unwrap_or_default(),
                unavailable: row["unavailable"] == true,
                efforts: if active { efforts.clone() } else { vec![] },
                default_effort: if active { selected.clone() } else { None },
                supports_fast: false,
                is_default: active,
            });
        }
        let permissions = if mode.as_deref() == Some("plan") { PermissionMode::Plan } else { PermissionMode::Ask };
        Some(Self { accepted: ProviderSettings { model: current, effort: selected, permissions, ..Default::default() }, models, guard, mode, images, plan })
    }
}

impl QwenAdapter {
    pub(super) fn open(&mut self, session: Value, caps: Value, version: Option<String>, out: &mut Outbox) {
        self.features = list(&caps["features"]).iter().filter_map(Value::as_str).filter(|s| safe(s)).take(1024).map(str::to_owned).collect();
        if ["non_blocking_prompt", "session_events", "session_prompt", "caller_prompt_id", "session_permission_vote"].iter().any(|f| !self.has(f)) {
            self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
            return;
        }
        self.version = version.filter(|s| safe(s)).or_else(|| value(&caps, "version"));
        out.version = self.version.clone();
        let id = field(&session, "sessionId");
        if !self.probe
            && (!route_id(id)
                || match &self.spec.open {
                    Open::New { .. } => session["attached"] == true,
                    Open::Resume(key) => id != key.as_str(),
                    Open::Fork { source, .. } => id == source.as_str() || session["forkedFrom"] != source.as_str(),
                })
        {
            self.disconnect(DisconnectReason::MissingHistory, HISTORY, out);
            return;
        }
        use syntra_core::records::QwenInventory;
        let inventory = serde_json::from_value::<QwenInventory>(session["qwenInventory"].clone()).ok().filter(|inventory| inventory.names().all(|names| names.len() <= 128 && names.iter().all(|name| QwenInventory::valid_name(name))));
        if self.probe {
            out.qwen_inventory = inventory;
        } else {
            out.qwen_workspace = inventory.map(|data| (self.session, data));
        }
        self.client = value(&session, "clientId");
        self.external = Some(if self.probe { NativeId::unique() } else { id.into() });
        if !self.probe && self.has("session_context") && session["models"].is_null() && session["state"]["models"].is_null() {
            self.request(Request::Context, "/context", Value::Null, out)
        } else {
            self.configured(Request::Context, true, &session, out)
        }
    }

    fn announce(&mut self, out: &mut Outbox) {
        let Some(external_id) = self.external.clone() else { return };
        if !self.probe {
            let mode = self.settings.mode.as_deref();
            if !matches!(mode, Some("default" | "plan")) {
                if self.has("session_approval_mode_control") {
                    self.request(Request::Mode(PermissionMode::Ask), "/approval-mode", json!({"mode":"default","persist":false}), out);
                } else {
                    self.disconnect(DisconnectReason::PermissionDenied, ACCESS, out)
                }
                return;
            }
        }
        self.opening = None;
        self.ready = true;
        let capabilities = Capabilities {
            interrupt: self.has("session_cancel") && self.has("session_turn_status"),
            steer: self.has("session_mid_turn_send_now"),
            approvals: self.has("session_permission_vote"),
            stop_worker: self.has("session_tasks"),
            resume: self.has("session_resume") && self.has("workspace_persisted_transcript"),
            fork_at_turn: ["session_branch", "session_transcript_pagination", "workspace_persisted_transcript", "session_load", "session_resume"].iter().all(|feature| self.has(feature)),
            images: self.settings.images,
            ..Default::default()
        };
        self.emit(out, AgentEvent::Ready(SessionReady { external_id, settings: self.settings.accepted.clone(), cwd: self.spec.cwd.path.to_string(), executable: None, provider_version: self.version.clone(), capabilities }));
        if self.probe {
            return;
        }
        if self.has("session_approval_mode_control") && self.settings.plan {
            self.emit(out, AgentEvent::AcpModes(vec![PermissionMode::Ask, PermissionMode::Plan]));
        }
        if self.has("session_supported_commands") {
            self.request(Request::Commands, "/supported-commands", Value::Null, out)
        }
        if self.has("session_context_usage") {
            self.refresh_context(self.session, out);
        }
        if self.has("session_tasks") {
            self.tasks(out);
        }
    }

    pub(super) fn commands(&mut self, v: &Value, out: &mut Outbox) {
        let enabled = list(&v["availableCommands"]).iter().any(|c| c["name"] == "compress" && matches!(field(&c["_meta"], "source"), "builtin" | "builtin-command") && c["_meta"]["isSkill"] != true);
        let mut names = if enabled { vec!["compact".to_owned()] } else { vec![] };
        for c in list(&v["availableCommands"]) {
            let meta = &c["_meta"];
            if !list(&meta["supportedModes"]).iter().any(|mode| mode == "acp") {
                continue;
            }
            let name = field(c, "name");
            let supported = name == "review" && meta["source"] == "bundled-skill" && meta["isSkill"] == true && meta["modelInvocable"] == true;
            if supported && !names.iter().any(|n| n == name) {
                names.push(name.into());
            }
        }
        if self.commands != names {
            self.revision += 1;
            self.commands = names.clone();
            self.emit(out, AgentEvent::CommandsListed { names });
        }
    }

    fn failed_setting(&mut self, out: &mut Outbox) {
        if let Some(p) = self.prompt.take() {
            self.emit(out, AgentEvent::TuningRejected { requested: p.settings, accepted: self.settings.accepted.clone() });
            self.reject(out, Some(p.message), RejectReason::Refused, Some(MODEL))
        } else if !self.ready {
            self.disconnect(DisconnectReason::PermissionDenied, ACCESS, out)
        } else {
            self.warn(out, FAILED)
        }
    }

    pub(super) fn configured(&mut self, req: Request, ok: bool, v: &Value, out: &mut Outbox) {
        if !ok {
            self.failed_setting(out);
            return;
        }
        match req {
            Request::Context => {
                let Some(catalog) = Catalog::parse(v) else {
                    self.disconnect(DisconnectReason::ProtocolError, PROTOCOL, out);
                    return;
                };
                self.settings = catalog;
                if !self.probe || !self.settings.models.is_empty() {
                    out.account.push(AgentEvent::ModelsListed { models: self.settings.models.clone() });
                }
                if !self.ready {
                    self.announce(out)
                } else if self.prompt.is_some() {
                    self.advance(out)
                } else if !matches!(self.settings.mode.as_deref(), Some("plan" | "default")) {
                    self.disconnect(DisconnectReason::PermissionDenied, ACCESS, out)
                } else {
                    self.emit(out, AgentEvent::SettingsApplied(self.settings.accepted.clone()));
                }
            }
            Request::Mode(mode) if v["mode"].as_str() == name(mode) && v["persisted"] != true => {
                self.settings.accepted.permissions = mode;
                self.settings.mode = name(mode).map(str::to_owned);
                if self.ready {
                    self.advance(out)
                } else {
                    self.announce(out)
                }
            }
            Request::Model(id) if v["_meta"]["qwenModelSwitch"]["modelId"].as_str().is_none_or(|m| m == id) => {
                self.settings.guard = None;
                self.settings.accepted.model = Some(id);
                self.settings.accepted.effort = None;
                self.request(Request::Context, "/context", Value::Null, out);
            }
            Request::Effort(expected) if list(&v["configOptions"]).iter().any(|c| c["id"] == "reasoning_effort" && c["currentValue"] == expected) => {
                self.settings.accepted.effort = Some(expected);
                self.advance(out);
            }
            _ => self.failed_setting(out),
        }
    }

    fn content(&mut self, message: &NativeId, text: &str, attachments: &[Attachment]) -> Option<Vec<Value>> {
        let media = self.media.take().filter(|(id, _)| id == message).map(|(_, data)| data).unwrap_or_default();
        let mut parts = vec![];
        if !text.is_empty() {
            parts.push(json!({"type":"text","text":text}));
        }
        let mut size = text.len();
        if size > 4 << 20 || attachments.len() > 32 {
            return None;
        }
        for a in attachments {
            let resource = crate::acp::resource(a, &self.spec)?;
            if a.image {
                if !self.settings.images || !matches!(a.media_type.as_str(), "image/png" | "image/jpeg" | "image/webp" | "image/gif") {
                    return None;
                }
                let (_, bytes) = media.iter().find(|(path, b)| path == &a.source && !b.is_empty())?;
                size = size.checked_add(bytes.len())?;
                if size > 6 << 20 {
                    return None;
                }
                parts.push(json!({"type":"image","data":STANDARD.encode(bytes),"mimeType":a.media_type}))
            } else {
                parts.push(resource)
            }
        }
        (!parts.is_empty()).then_some(parts)
    }

    pub(super) fn send(&mut self, message: NativeId, text: &str, attachments: &[Attachment], settings: ProviderSettings, slash: bool, out: &mut Outbox) {
        if self.turn.is_some() || self.prompt.is_some() {
            self.reject(out, Some(message), RejectReason::Busy, None);
            return;
        }
        if attachments.iter().any(|a| a.image) && settings.model.is_some() && self.settings.accepted.model != settings.model {
            self.reject(out, Some(message), RejectReason::Unsupported, Some(FILE));
            return;
        }
        let compact = slash && text == "/compact";
        let Some(content) = self.content(&message, if compact { "/compress" } else { text }, attachments) else {
            self.reject(out, Some(message), RejectReason::Unsupported, Some(FILE));
            return;
        };
        self.prompt = Some(Prompt { message, settings, content, slash: slash.then_some(self.revision), compact, switched: false });
        self.advance(out)
    }

    fn advance(&mut self, out: &mut Outbox) {
        let can_switch = self.has("session_set_model");
        let Some(p) = &mut self.prompt else { return };
        let want = &p.settings;
        if want.fast || want.awaiting_catalog || p.slash.is_some_and(|r| r != self.revision) {
            self.failed_setting(out);
            return;
        }
        if let Some(id) = want.model.as_ref().filter(|id| *id != "default" && Some(*id) != self.settings.accepted.model.as_ref()) {
            let Some(guard) = &self.settings.guard else {
                self.failed_setting(out);
                return;
            };
            if p.switched || !can_switch || !self.settings.models.iter().any(|m| !m.unavailable && m.id == *id) {
                self.failed_setting(out);
                return;
            }
            p.switched = true;
            let id = id.clone();
            let body = json!({"modelId":id,"_meta":{"qwen.session.modelPersistDefault":false,"qwenModelSwitchGuard":guard}});
            self.request(Request::Model(id), "/model", body, out);
            return;
        }
        if let Some(effort) = want.effort.as_ref().filter(|v| Some(*v) != self.settings.accepted.effort.as_ref()) {
            if !self.settings.models.iter().any(|m| m.is_default && m.efforts.contains(effort)) {
                self.failed_setting(out);
                return;
            }
            let effort = effort.clone();
            self.request(Request::Effort(effort.clone()), "/config-option", json!({"configId":"reasoning_effort","value":effort,"persist":false}), out);
            return;
        }
        let Some(target) = name(want.permissions) else {
            self.failed_setting(out);
            return;
        };
        if Some(target) != self.settings.mode.as_deref() {
            if !self.features.contains("session_approval_mode_control") || target == "plan" && !self.settings.plan {
                self.failed_setting(out);
                return;
            }
            let mode = want.permissions;
            self.request(Request::Mode(mode), "/approval-mode", json!({"mode":target,"persist":false}), out);
            return;
        }
        let Some(p) = self.prompt.take() else {
            return;
        };
        let id = if uuid4(p.message.as_str()) { p.message.clone() } else { NativeId::unique() };
        let mut body = json!({"promptId":id,"_meta":{"qwen.daemon.followupSuggestionCount":0}});
        if p.slash.is_none() && self.has("session_async_user_questions") {
            body["_meta"]["qwen.asyncUserQuestions"] = json!(true);
        }
        body["prompt"] = Value::Array(p.content);
        self.emit(out, AgentEvent::SettingsApplied(self.settings.accepted.clone()));
        self.turn = Some(stream::Turn::new(id.clone(), p.message, p.compact));
        self.request(Request::Prompt(id), "/prompt", body, out);
    }
}
