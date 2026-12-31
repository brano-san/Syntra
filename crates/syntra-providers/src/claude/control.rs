use super::*;

impl ClaudeAdapter {
    pub(super) fn discard_context(&mut self) {
        self.context_deadline = None;
        self.requests.retain(|_, r| !matches!(r, Control::Context));
    }

    pub(super) fn read_context(&mut self, retry: bool, out: &mut Outbox) {
        self.context_deadline = Some((std::time::Instant::now() + std::time::Duration::from_secs(2), retry));
        self.control(out, Control::Context, json!({"subtype":"get_context_usage"}));
    }

    pub(super) fn control(&mut self, out: &mut Outbox, control: Control, request: Value) {
        self.serial += 1;
        let id = if matches!(control, Control::Init) { "init".to_owned() } else { format!("r{}", self.serial) };
        let bytes = encode(json!({"type":"control_request","request_id":id,"request":request}));
        match &control {
            Control::Interrupt(turn) => out.write_urgent(self.session, Some(turn.clone()), bytes),
            Control::Stop(run) => out.write_stop(self.session, run.clone(), bytes),
            _ => out.write(Some(self.session), bytes),
        }
        if matches!(control, Control::Mode(_) | Control::LiveMode(..)) {
            self.mode_deadline = Some((std::time::Instant::now() + std::time::Duration::from_secs(10), id.clone()));
        }
        self.requests.insert(id, control);
    }

    pub(super) fn advance(&mut self, out: &mut Outbox) {
        if !self.initialized {
            return;
        }
        let Some(mut pending) = self.pending.take() else { return };
        let slash = if pending.slash {
            let Some(name) = claude_slash_invocation(&pending.text).filter(|name| self.supports_slash(name)) else {
                self.reject(out, Some(pending.key), RejectReason::Unsupported, Some(SLASH_EXPIRED));
                return;
            };
            Some(name)
        } else {
            None
        };
        if self.turn(&Scope::Foreground).is_some() {
            self.reject(out, Some(pending.key), RejectReason::Busy, None);
            return;
        }
        let desired = &mut pending.settings;
        if desired.effort.is_none() {
            desired.effort = self.default_efforts.get(desired.model.as_deref().unwrap_or("default")).cloned();
        }
        if desired.model != self.applied.model {
            self.control(out, Control::Model(desired.model.clone()), json!({"subtype":"set_model","model":desired.model.as_deref().unwrap_or("default")}));
        } else if desired.effort != self.applied.effort {
            self.control(out, Control::Effort(desired.effort.clone()), json!({"subtype":"apply_flag_settings","settings":{"effortLevel":desired.effort}}));
        } else if self.mode_unconfirmed || desired.permissions != self.applied.permissions {
            self.control(out, Control::Mode(desired.permissions), json!({"subtype":"set_permission_mode","mode":mode(desired.permissions)}));
        } else {
            let uuid = NativeId::unique();
            let line = user_line(&pending.text, &uuid);
            if let Some(name) = slash {
                if self.slash_messages.len() >= 256 {
                    self.slash_messages.pop_front();
                }
                self.slash_messages.push_back(pending.key.clone());
                out.write_slash(self.session, Some(pending.key.clone()), name, line);
            } else {
                out.write_message(self.session, pending.key.clone(), None, line);
            }
            self.sent = Some(Sent { key: pending.key, uuid, written: false });
            return;
        }
        self.pending = Some(pending);
    }

    fn initialize(&mut self, data: &Value, out: &mut Outbox) {
        self.initialized = true;
        self.remote_available = data["remote_control_available"] == true;
        self.account_tag = init_account_tag(data);
        let account = &data["account"];
        self.account = [&data["stored_login_organization_uuid"], &account["organizationUuid"], &account["organization_uuid"], &account["organization"]["uuid"], &account["accountId"], &account["account_id"], &account["id"], &data["account_id"]]
            .into_iter()
            .filter_map(Value::as_str)
            .find(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
            .map(str::to_owned);
        self.plan = account["subscriptionType"].as_str().map(str::to_owned);
        let org = [&data["stored_login_organization_uuid"], &account["organizationUuid"], &account["organization_uuid"], &account["organization"]["uuid"]].into_iter().find_map(Value::as_str);
        let user = [&account["accountId"], &account["account_id"], &account["id"], &data["account_id"]].into_iter().find_map(Value::as_str);
        if let (Some(user), Some(org), Some(plan)) = (user, org, self.plan.as_deref()) {
            if let Some(identity) = syntra_core::quota::verified_scope(user, org, plan) {
                self.account = Some(identity);
            }
        }
        self.metered_api = account["apiProvider"] == "firstParty" && account["subscriptionType"].is_null() && account["tokenSource"] == "none" && account["apiKeySource"] == "ANTHROPIC_API_KEY";
        self.no_login_source = account["apiProvider"] == "firstParty" && account["tokenSource"] == "none" && account["apiKeySource"].is_null() && account["email"].is_null() && self.account.is_none() && self.plan.is_none();
        self.quota_read = items(&data["capabilities"]).iter().any(|v| v == "get_usage_detached_v1" || v == "get_usage");
        self.renewable = self.quota_read && self.plan.is_some() && self.account_tag.is_some() && account["apiProvider"] == "firstParty" && account["apiKeySource"].is_null() && account["tokenSource"] != "none";
        if self.renewable && self.account.is_none() {
            self.account = self.account_tag.map(|tag| format!("principal:{tag}"));
        }
        if self.applied.permissions == PermissionMode::Full && data["current_permission_mode"] != "bypassPermissions" {
            self.applied.permissions = PermissionMode::Ask;
            self.mode_unconfirmed = true;
        }
        if let Some(mode) = data["current_permission_mode"].as_str() {
            if let Some(p) = permission(mode) {
                if p == PermissionMode::Full && self.spec.settings.permissions != PermissionMode::Full {
                    self.disconnect(out, "", DisconnectReason::ProtocolError, UNEXPECTED_FULL.into());
                    return;
                }
                self.applied.permissions = p;
                self.mode_unconfirmed = false;
            } else {
                self.mode_unconfirmed = true
            }
        }
        let models: Vec<_> = items(&data["models"])
            .iter()
            .take(1024)
            .filter_map(|m| {
                let value = m["value"].as_str()?;
                let id = m["resolvedModel"].as_str().filter(|v| !v.is_empty()).unwrap_or(value);
                Some(ModelInfo {
                    id: id.into(),
                    aliases: vec![value.into()],
                    unavailable: m["available"] == false,
                    label: m["displayName"].as_str().unwrap_or(id).into(),
                    description: string(m, "description").into(),
                    efforts: items(&m["supportedEffortLevels"]).iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
                    default_effort: m["defaultEffortLevel"].as_str().filter(|level| !level.is_empty() && *level != "default").map(str::to_owned),
                    supports_fast: false,
                    is_default: value == "default" || m["isDefault"] == true,
                })
            })
            .collect();
        let models = ModelInfo::normalize(models);
        for model in &models {
            if let Some(level) = &model.default_effort {
                self.default_efforts.insert(model.id.clone(), level.clone());
                if model.is_default || models.len() == 1 {
                    self.default_efforts.insert("default".into(), level.clone());
                }
            }
        }
        out.account.push(AgentEvent::ModelsListed { models });
        self.emit(
            out,
            AgentEvent::Ready(SessionReady {
                external_id: self.external.clone(),
                settings: self.applied.clone(),
                cwd: self.spec.cwd.path.to_string(),
                executable: None,
                provider_version: data["claude_code_version"].as_str().map(str::to_owned),
                capabilities: Capabilities {
                    interrupt: true,
                    steer: !self.asks_only,
                    resume: true,
                    fork: true,
                    approvals: true,
                    stop_worker: true,
                    quota_read: self.quota_read,
                    images: true,
                    sandbox_enabled: data["sandbox_enabled"].as_bool(),
                    remote_control_available: data["remote_control_available"].as_bool(),
                    api_key_billing: account["apiKeySource"] == "ANTHROPIC_API_KEY",
                    remote_control_auto_enable: data["remote_control_auto_enable"].as_bool(),
                    ..Capabilities::default()
                },
            }),
        );
        if data["slash_commands"].is_array() || data["commands"].is_array() {
            self.commands(if data["slash_commands"].is_array() { &data["slash_commands"] } else { &data["commands"] }, out);
        }
        self.advance(out);
    }

    pub(super) fn commands(&mut self, listed: &Value, out: &mut Outbox) {
        let mut names: Vec<String> = items(listed)
            .iter()
            .filter(|command| command["userInvocable"] != false && command["user_invocable"] != false && command["enabled"] != false && command["hidden"] != true)
            .filter_map(|command| {
                let name = command.as_str().or_else(|| command["name"].as_str())?;
                if matches!(name, "ship" | "schedule" | "routines" | "auto-mode-setup" | "autocompact" | "compact") && command["builtin"] == false {
                    return None;
                }
                Some(name)
            })
            .filter(|name| claude_slash_allowed(name))
            .take(256)
            .map(String::from)
            .collect();
        names.sort_unstable();
        names.dedup();
        self.catalogue_revision = Some(self.catalogue_revision.map_or(0, |prior| prior.wrapping_add(u64::from(self.commands != names))));
        self.commands.clone_from(&names);
        self.emit(out, AgentEvent::CommandsListed { names });
    }

    pub(super) fn response(&mut self, r: &Value, out: &mut Outbox) {
        if !matches!(string(r, "subtype"), "error" | "success") || !r["request_id"].is_string() {
            self.invalid_response(out);
            return;
        }
        let Some(control) = self.requests.remove(string(r, "request_id")) else { return };
        if matches!(control, Control::Mode(_) | Control::LiveMode(..)) {
            self.mode_deadline = None;
        }
        let data = &r["response"];
        let consistent = match &control {
            Control::Mode(mode) | Control::LiveMode(mode, _) => ["mode", "current_permission_mode", "permissionMode"].iter().filter_map(|name| data.get(name)).all(|v| v.as_str().and_then(permission) == Some(*mode)),
            Control::Effort(effort) => data.get("effort").or_else(|| data.get("effortLevel")).is_none_or(|v| v == &json!(effort)),
            Control::Model(Some(model)) => data.get("model").is_none_or(|v| v == model),
            _ => true,
        };
        let success = r["subtype"] == "success" && consistent;
        let error = string(r, "error");
        let reason = failure(error, self.secret_sent);
        match control {
            Control::Init if success => self.initialize(data, out),
            Control::Init => {
                if let Some(p) = self.pending.take() {
                    self.reject(out, Some(p.key), RejectReason::Refused, None)
                }
                let detail = reason.unwrap_or(phrase!("Claude Code rejected the connection. Check the CLI version and configuration.", "Claude Code отклонил подключение. Проверьте версию и настройки CLI."));
                self.disconnect(out, error, DisconnectReason::ProtocolError, detail.into());
            }
            Control::Probe => {}
            Control::Context => {
                if success && !self.busy() && !self.closed && !self.signed_out {
                    if let (Some(used_tokens), Some(window)) = (data["totalTokens"].as_u64(), data["maxTokens"].as_u64().filter(|w| *w > 0)) {
                        self.context_deadline = None;
                        if let Some(model) = data["model"].as_str().filter(|m| !m.is_empty() && m.len() <= 256 && !m.contains(char::is_control) && !crate::credential(m)) {
                            self.emit(out, AgentEvent::EffectiveModel(model.to_owned()));
                        }
                        self.emit(out, AgentEvent::Context(ContextUsage { used_tokens, window_tokens: Some(window) }));
                        if std::mem::take(&mut self.check_window) && matches!(&self.spec.open, Open::Resume(id) if self.spec.settings.resume_window.as_ref().is_some_and(|w| &w.external == id && u64::from(w.tokens) != window)) {
                            self.emit(
                                out,
                                AgentEvent::Notice {
                                    severity: Severity::Warning,
                                    text: phrase!(
                                        "Claude reported a different window. Check model limits, inherited settings and policies with /autocompact.",
                                        "Claude сообщил другое окно. Проверьте лимиты модели, унаследованные настройки и политики через /autocompact."
                                    )
                                    .into(),
                                    detail: None,
                                },
                            );
                        }
                        if data.get("autoCompactThreshold").is_some() || data.get("autocompactSource").is_some() {
                            let threshold = data["autoCompactThreshold"].as_u64().filter(|n| *n <= window && data["isAutoCompactEnabled"] != false);
                            self.emit(out, AgentEvent::AutoCompactWindow { window, threshold });
                        }
                    }
                }
            }
            Control::Usage(asked) => self.usage(asked, success, data, error, out),
            Control::Remote(request, enabled) => {
                if success {
                    self.remote_enabled = enabled;
                }
                self.emit(out, AgentEvent::CommandResult { request, rows: success.then(Vec::new) })
            }
            Control::LiveMode(mode, request) => {
                self.mode_unconfirmed = !success;
                if success {
                    self.applied.permissions = mode;
                    self.emit(out, AgentEvent::SettingsApplied(self.applied.clone()));
                }
                self.emit(out, AgentEvent::CommandResult { request, rows: success.then(Vec::new) });
            }
            Control::Model(_) | Control::Effort(_) | Control::Mode(_) if !success => {
                let accepted = self.applied.clone();
                if !consistent {
                    if let Some(model) = data["model"].as_str() {
                        self.applied.model = Some(model.into());
                    }
                    if let Some(effort) = data.get("effort").or_else(|| data.get("effortLevel")) {
                        self.applied.effort = effort.as_str().map(str::to_owned);
                    }
                    self.mode_unconfirmed = true;
                }
                if let Some(p) = self.pending.take() {
                    if matches!(control, Control::Effort(_)) {
                        self.emit(out, AgentEvent::TuningRejected { requested: p.settings, accepted });
                    }
                    let reason = if matches!(control, Control::Effort(_)) {
                        phrase!("Claude Code rejected the reasoning effort. The message was not sent.", "Claude Code отклонил уровень усилия. Сообщение не отправлено.")
                    } else if matches!(control, Control::Mode(PermissionMode::Full)) {
                        phrase!("Claude Code did not allow full access. Choose another permission mode.", "Claude Code не разрешил полный доступ. Выберите другой режим разрешений.")
                    } else if matches!(control, Control::Mode(_)) {
                        reason.unwrap_or(phrase!("Claude Code did not confirm the permission mode. Check permissions before resending.", "Claude Code не подтвердил режим разрешений. Проверьте права перед повторной отправкой."))
                    } else {
                        reason.unwrap_or(phrase!("Claude Code did not confirm the selected model. Choose another model and resend.", "Claude Code не подтвердил выбранную модель. Выберите другую модель и отправьте сообщение заново."))
                    };
                    self.reject(out, Some(p.key), RejectReason::Refused, Some(reason))
                }
            }
            Control::Model(_) | Control::Effort(_) | Control::Mode(_) => {
                match control {
                    Control::Model(model) => self.applied.model = model,
                    Control::Effort(effort) => self.applied.effort = effort,
                    Control::Mode(p) => {
                        self.applied.permissions = p;
                        self.mode_unconfirmed = false;
                    }
                    _ => return,
                }
                self.emit(out, AgentEvent::SettingsApplied(self.applied.clone()));
                self.advance(out)
            }
            Control::Interrupt(turn) => {
                if !success && self.interrupt.as_ref() == Some(&turn) {
                    self.interrupt = None;
                    let detail = reason.unwrap_or(phrase!("Claude Code did not confirm the stop request. Check whether the turn is still running.", "Claude Code не подтвердил остановку. Проверьте, продолжается ли ход."));
                    self.emit(out, AgentEvent::InterruptRejected { turn, detail: detail.into() })
                }
            }
            Control::Stop(_) if !success => self.reject(out, None, RejectReason::Refused, reason.or(Some(phrase!("Claude Code could not stop the agent. Check whether it is still running.", "Claude Code не смог остановить агента. Проверьте, продолжает ли он работу.")))),
            Control::Stop(_) => {}
        }
    }
}
