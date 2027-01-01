use super::*;
use syntra_core::command::ProviderSettings;
use syntra_core::phrase;
use syntra_core::transcript::Body;
use syntra_store::{Decision, DecisionStep};

pub(super) const MISSING_SESSION: &str = phrase!("The chat is no longer open. Reopen it before sending.", "Чат уже закрыт. Откройте его заново перед отправкой.");
pub(super) const DISABLED: &str = phrase!("This provider is disabled. Enable it in Settings to continue.", "Провайдер выключен. Включите его в настройках, чтобы продолжить.");
pub(super) const CATALOG: &str = phrase!("The default model is still unknown. Wait for the model list or select a model.", "Модель по умолчанию ещё не определена. Дождитесь загрузки списка или выберите модель.");
pub(super) const SAVE_FAILED: &str = phrase!("Syntra could not save the chat. Resolve the storage error before sending.", "Syntra не смогла сохранить чат. Устраните ошибку сохранения перед отправкой.");
pub(super) const DUPLICATE: &str = phrase!("This message has already been submitted. Check the chat and queue before resending.", "Это сообщение уже отправляли. Проверьте чат и очередь перед повторной отправкой.");
pub(super) const ATTACHMENT: &str = phrase!("An attachment belongs to a different environment. Attach a file from the project environment.", "Вложение находится в другой среде. Прикрепите файл из среды проекта.");
pub(super) const HISTORY: &str = phrase!("Cannot continue without the original chat history. Check access to the history or start a new chat.", "Для продолжения нужна исходная история чата. Проверьте доступ к истории или начните новый чат.");
const CONFLICT: &str = phrase!("The provider returned an ID linked to another chat or history. Reopen the original chat before sending.", "Провайдер вернул идентификатор другого чата или другой истории. Откройте исходный чат перед отправкой.");

pub(super) const SETTINGS_CANCELLED: &str = phrase!("Message not sent because chat settings changed. Review the settings before resending.", "Сообщение не отправлено из-за изменения настроек чата. Проверьте настройки перед повторной отправкой.");

pub(super) fn rejection(reason: RejectReason) -> &'static str {
    match reason {
        RejectReason::StaleConnection => phrase!("The chat connection changed. Wait for reconnection and retry.", "Подключение чата изменилось. Дождитесь восстановления связи и повторите попытку."),
        RejectReason::StaleTurn => phrase!("This turn has finished or is stopping. Check the latest response before continuing.", "Ход уже завершён или останавливается. Проверьте последний ответ перед продолжением."),
        RejectReason::StaleApproval => phrase!("This approval request is no longer valid. Check for a new request in the chat.", "Запрос разрешения больше не действует. Проверьте, есть ли в чате новый запрос."),
        RejectReason::StaleWorker => phrase!("This worker is no longer available for that action. Refresh the list of running tasks.", "Действие больше недоступно для этой задачи. Обновите список запущенных задач."),
        RejectReason::Busy => phrase!("The chat is busy. Wait for the current action to finish or answer the pending request.", "Чат занят. Дождитесь завершения текущего действия или ответьте на ожидающий запрос."),
        RejectReason::Unsupported => phrase!("The current provider session does not support this action. Check the CLI version and chat mode.", "Провайдер не поддерживает это действие в текущей сессии. Проверьте версию CLI и режим чата."),
        RejectReason::Unconfirmed => phrase!("Delivery was not confirmed. Check the conversation before resending.", "Доставка не подтверждена. Перед повторной отправкой проверьте переписку."),
        RejectReason::Refused => phrase!("The command was rejected. Check the chat settings and permissions before retrying.", "Команда отклонена. Проверьте настройки чата и разрешения перед повторной попыткой."),
    }
}

pub(super) const SETTINGS_CHANGED: &str =
    phrase!("Chat settings changed before sending. Review the model, reasoning effort and permissions, then resend.", "Настройки чата изменились до отправки. Проверьте модель, уровень усилия и разрешения, затем отправьте сообщение заново.");

pub(super) fn settings_changed(current: &ProviderSettings, chosen: &ProviderSettings) -> bool {
    current.model.is_some() && chosen.model != current.model
        || current.effort.as_deref().is_some_and(|e| e != "default") && chosen.effort != current.effort
        || current.permissions != chosen.permissions
        || current.fast != chosen.fast
        || current.opencode_agent != chosen.opencode_agent
}

impl Engine {
    pub(super) fn apply(&mut self, id: SessionId, scope: Scope, mut event: AgentEvent) {
        let localize = |text: &mut String| {
            if text.contains('\u{1e}') && text != syntra_core::failure::CYBER_WARNING && !text.starts_with(syntra_core::failure::CYBER_BLOCKED) {
                *text = self.local(text);
            }
        };
        match &mut event {
            AgentEvent::Notice { text, detail, .. } => {
                localize(text);
                if let Some(detail) = detail {
                    localize(detail)
                }
            }
            AgentEvent::CommandRejected { reason, detail, .. } => match detail {
                Some(text) => localize(text),
                None => *detail = Some(self.local(rejection(*reason))),
            },
            AgentEvent::InterruptRejected { detail, .. } => localize(detail),
            AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { message }, .. } => localize(message),
            _ => {}
        }
        if scope == Scope::Foreground {
            if let AgentEvent::CommandRejected { message: Some(key), .. } = &event {
                self.continuation_rejected(id, key);
            }
        }
        if scope == Scope::Foreground && matches!(&event, AgentEvent::MessageSent { .. } | AgentEvent::MessageAccepted { .. } | AgentEvent::TurnStarted { .. }) {
            if let Some(slot) = self.sessions.get_mut(&id).filter(|s| s.connection().is_some() && s.meta.history.deferred_creation && (s.meta.provider != ProviderKind::ZCode || !matches!(&event, AgentEvent::MessageSent { key } if s.waiting.as_ref() != Some(key)))) {
                Arc::make_mut(&mut slot.meta.history).deferred_creation = false;
                if let Some(external) = &slot.meta.external_id {
                    slot.open = Open::Resume(external.clone());
                    self.save_history(id);
                }
            }
        }
        self.queue_event(id, &scope, &event);
        self.capture_image(id, &mut event);
        let now = self.now;
        let Some(slot) = self.sessions.get_mut(&id) else { return };
        if let Some(connection) = slot.connection() {
            if scope == Scope::Foreground {
                let key = match &event {
                    AgentEvent::MessageAccepted { key } | AgentEvent::MessageUnconfirmed { key } | AgentEvent::CommandRejected { message: Some(key), .. } | AgentEvent::TurnStarted { origin: TurnOrigin::User { message: key }, .. } => Some(key),
                    _ => None,
                };
                if key.is_some() && key == slot.waiting.as_ref() {
                    slot.waiting = None;
                    slot.permitted = None;
                }
                let settled = match &event {
                    AgentEvent::MessageAccepted { .. } if slot.meta.provider == ProviderKind::Codex => false,
                    AgentEvent::UserTurnConfirmed { message, .. } => slot.unconfirmed.as_ref().is_some_and(|u| u.message == *message),
                    AgentEvent::TurnEnded { turn, outcome } => match slot.state.status().turn.as_ref().filter(|t| t.id == *turn && t.origin == TurnOrigin::Unknown) {
                        Some(active) if slot.meta.provider == ProviderKind::Codex => {
                            if let Some(unconfirmed) = slot.unconfirmed.as_mut() {
                                unconfirmed.ended = Some(queue::Ended::new(turn.clone(), active.interrupting, outcome, now));
                            }
                            false
                        }
                        Some(_) => slot.meta.provider != ProviderKind::Claude || slot.waiting.as_ref() != slot.unconfirmed.as_ref().map(|u| &u.message),
                        None => false,
                    },
                    _ => key.is_some_and(|key| slot.unconfirmed.as_ref().is_some_and(|u| u.message == *key)),
                };
                if settled {
                    slot.unconfirmed = None;
                }
            }
            slot.text_only = matches!(event, AgentEvent::TextDelta { .. }) && (slot.text_only || !slot.state.has_changes());
            let capture = scope == Scope::Foreground && matches!(&event, AgentEvent::TurnStarted { turn, .. } if !slot.state.during(&scope, turn));
            if capture || scope == Scope::Foreground && matches!(&event, AgentEvent::TurnEnded { turn, .. } if slot.during(turn)) {
                self.pool.git_activity(&slot.meta.root);
            }
            let confirm = scope == Scope::Foreground && matches!(&event, AgentEvent::UserTurnConfirmed { turn, .. } if slot.during(turn));
            if scope == Scope::Foreground {
                match &event {
                    AgentEvent::TurnEnded { turn, .. } if slot.during(turn) => {
                        slot.stop = None;
                        slot.refresh_context = slot.meta.provider == ProviderKind::Claude;
                    }
                    AgentEvent::HistoryBoundary { compacted: true, .. } => slot.refresh_context = slot.meta.provider == ProviderKind::Claude,
                    AgentEvent::TurnStarted { .. } => slot.refresh_context = false,
                    _ => {}
                }
            }
            let record_turn = slot.meta.provider == ProviderKind::ZCode
                && slot.bound
                && scope == Scope::Foreground
                && matches!(&event, AgentEvent::TurnStarted { .. } | AgentEvent::TurnEnded { outcome: TurnOutcome::Completed | TurnOutcome::Failed { .. } | TurnOutcome::Interrupted, .. });
            metrics::event(&event);
            slot.state.apply(SessionEvent { connection, session: id, scope, event, at_ms: self.ms });
            if !slot.state.status().turn.as_ref().is_some_and(|t| t.interrupting) {
                slot.stop = None;
            }
            let fresh = if capture || confirm {
                slot.turn_git.take_if(|(conn, message, _)| *conn == connection && slot.state.status().turn.as_ref().is_some_and(|t| matches!(&t.origin, TurnOrigin::User { message: key } if key == message))).map(|(_, _, stats)| stats)
            } else {
                None
            };
            if let Some(base) = fresh.as_ref().filter(|_| self.settings.git_turns) {
                slot.state.remember_turn_git(base);
            }
            if capture && slot.state.status().turn.is_some() {
                if let Some(pending) = slot.pending.as_mut().filter(|p| matches!(p.git, GitPreparation::Reading { .. })) {
                    self.pool.cancel_turn_git(pending);
                    pending.git = GitPreparation::WaitingForTurn;
                }
                slot.edit_preview = None;
                if let Some(base) = self.pool.git_base(&slot.meta.root) {
                    slot.state.capture_git(base);
                }
            }
            if record_turn {
                let active = slot.state.status().turn.as_ref().map(|t| t.id.clone());
                if active != slot.meta.history.zcode_turn {
                    Arc::make_mut(&mut slot.meta.history).zcode_turn = active;
                    self.save_history(id);
                }
            }
        }
        self.show_wait(id);
    }

    pub(super) fn reject(&mut self, id: SessionId, message: Option<NativeId>, reason: RejectReason) {
        self.reject_with(id, message, reason, rejection(reason));
    }

    pub(super) fn reject_with(&mut self, id: SessionId, message: Option<NativeId>, reason: RejectReason, detail: &str) {
        let detail = self.local(detail);
        if self.sessions.get(&id).and_then(Session::connection).is_some() {
            self.apply(id, Scope::Foreground, AgentEvent::CommandRejected { message, reason, detail: Some(detail) });
        } else {
            self.failure(Some(id), detail);
        }
    }

    pub(super) fn submit(&mut self, sub: Submission) {
        self.submit_kind(sub, None);
    }

    pub(super) fn submit_kind(&mut self, sub: Submission, confirmed_slash: Option<(ConnectionId, u64)>) {
        let id = sub.session;
        let Some(s) = self.sessions.get(&id) else {
            self.reject_with(id, None, RejectReason::Refused, MISSING_SESSION);
            return;
        };
        let refusal = if s.meta.provider.is_opencode() && s.connection().and_then(|c| self.processes.get(&c)).is_some_and(|p| p.opencode_path.as_deref() != self.settings.provider_path(p.scope.provider, &p.scope.target)) {
            Some(SETTINGS_CHANGED)
        } else if self.signing_in(&s.scope()) {
            Some(authentication::LOGIN_PENDING)
        } else if self.updating(s.meta.provider, &s.meta.root.target) {
            Some(maintenance_message())
        } else if s.failed {
            Some(SAVE_FAILED)
        } else if !self.settings.enabled(s.meta.provider) {
            Some(DISABLED)
        } else if s.meta.settings.awaiting_catalog || sub.settings.awaiting_catalog {
            Some(CATALOG)
        } else if settings_changed(&s.meta.settings, &sub.settings) {
            Some(SETTINGS_CHANGED)
        } else if sub.attachments.iter().any(|a| a.source.target != s.meta.root.target) {
            Some(ATTACHMENT)
        } else if s.messages.contains(&sub.message) || s.state.transcript().live().any(|b| matches!(&b.body,Body::User{key,..} if key==&sub.message)) {
            Some(DUPLICATE)
        } else {
            None
        };
        if let Some(detail) = refusal {
            self.submitted(id, sub.message, false);
            self.reject_with(id, None, RejectReason::Refused, detail);
            return;
        }
        let reason = if s.pending.is_some() || s.waiting.is_some() || self.reviews.contains_key(&id) {
            Some(RejectReason::Busy)
        } else if let Some((conn, turn)) = &sub.steer {
            if Some(*conn) != s.connection() {
                Some(RejectReason::StaleConnection)
            } else if !s.during(turn) || s.state.status().turn.as_ref().is_some_and(|t| t.interrupting) {
                Some(RejectReason::StaleTurn)
            } else if s.meta.archived || !s.state.status().approvals.is_empty() {
                Some(RejectReason::Busy)
            } else if !s.state.status().ready.as_ref().is_some_and(|r| r.capabilities.steer) {
                Some(RejectReason::Unsupported)
            } else {
                None
            }
        } else if s.state.status().turn.is_some() {
            Some(RejectReason::Busy)
        } else {
            None
        };
        if let Some(reason) = reason {
            self.submitted(id, sub.message, false);
            self.reject(id, None, reason);
            return;
        }
        if s.connection().is_none() {
            self.reconnect(id);
        }
        let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection().is_some()) else { return };
        let target = &s.meta.root.target;
        if (s.meta.facts.is_some() || self.facts.contains_key(target) || !target.is_local()) && !self.hosts.get(target).is_some_and(|h| h.ready) {
            if confirmed_slash.is_some() {
                self.submit_result(id, sub.message, false);
                self.reject(id, None, RejectReason::StaleConnection);
                return;
            }
            if let Some(conn) = s.connection() {
                self.journal_target(sub, conn);
            }
            return;
        }
        if s.messages.len() == 4096 {
            s.messages.pop_front();
        }
        s.messages.push_back(sub.message.clone());
        let through = s.state.queue_message(self.ms, sub.message.clone(), sub.text.clone(), sub.attachments.clone(), sub.steer.is_some());
        if let Some(answers) = &sub.answers {
            s.state.question_message(&sub.message, answers.clone());
        }
        s.pending = Some(Pending { media: MediaPreparation::Initial, submission: sub, confirmed_slash, through, submitted: false, acknowledged: false, git: GitPreparation::Initial });
        self.suspend_check(id);
        self.publish_one(id);
    }

    pub(super) fn cancel_unwritten(&mut self, id: SessionId) {
        self.cancel_unwritten_because(id, rejection(RejectReason::Busy));
    }

    pub(super) fn cancel_unwritten_because(&mut self, id: SessionId, detail: &str) {
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let Some(conn) = s.connection() else { return };
        if let Some(pending) = s.pending.take() {
            self.pool.cancel_turn_git(&pending);
            if let Some(p) = self.processes.get_mut(&conn) {
                p.deferred.retain(|session| *session != id);
            }
            self.reject_with(id, Some(pending.submission.message), RejectReason::Busy, detail);
            return;
        }
        let Some(key) = s.waiting.as_ref() else { return };
        let buffered = self.processes.get(&conn).is_some_and(|p| p.normal.iter().chain(&p.urgent).any(|line| line.session == Some(id) && line.message.as_ref() == Some(key) && line.only_during.is_none()));
        if s.permitted.is_some() || buffered {
            let key = s.waiting.take();
            s.permitted = None;
            self.reject_with(id, key, RejectReason::Busy, detail);
            self.disconnect(id, DisconnectReason::Requested, String::new());
        }
    }

    pub(super) fn dispatch(&mut self, id: SessionId) {
        if self.closing.is_some() {
            return;
        }
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let Some(conn) = s.connection() else { return };
        if !s.bound || s.failed || s.state.status().link != Link::Ready || !s.pending.as_ref().is_some_and(|p| p.acknowledged) {
            return;
        }
        if let Some(reason) = self.processes.get(&conn).and_then(|p| p.account_error(s.meta.history.account)) {
            self.disconnect(id, reason, String::new());
            return;
        }
        if let Some(p) = self.processes.get_mut(&conn).filter(|p| p.writing.is_some()) {
            if !p.deferred.contains(&id) {
                if p.deferred.len() + p.normal.len() + p.urgent.len() >= 1024 {
                    self.cancel_unwritten(id);
                    return;
                }
                p.deferred.push_back(id);
            }
            return;
        }
        if let Some(pending) = s.pending.as_mut().filter(|p| p.submission.steer.is_none()) {
            if self.settings.git_turns && matches!(pending.git, GitPreparation::Initial) {
                if let Some(job) = self.pool.prepare_turn_git(id, conn, &s.meta.root) {
                    pending.git = GitPreparation::Reading { job, deadline: self.now + Duration::from_secs(1) };
                }
            }
            if matches!(pending.git, GitPreparation::Reading { .. }) || matches!(pending.git, GitPreparation::WaitingForTurn) && s.state.status().turn.is_some() {
                return;
            }
        }
        if let Some(pending) = s.pending.as_mut().filter(|p| p.submission.attachments.iter().any(|file| s.meta.provider.inlines_media(&file.media_type))) {
            match pending.media {
                MediaPreparation::Initial => {
                    let files = pending.submission.attachments.iter().filter(|file| s.meta.provider.inlines_media(&file.media_type)).cloned().collect();
                    match self.pool.prepare_media(id, conn, &s.meta.root.target, files) {
                        Ok(job) => pending.media = MediaPreparation::Reading(job),
                        Err(_) => self.cancel_unwritten_because(id, syntra_core::phrase!("Attachment checks are busy. Retry when file operations finish.", "Проверка вложений занята. Повторите после завершения операций с файлами.")),
                    }
                    return;
                }
                MediaPreparation::Reading(_) => return,
                MediaPreparation::Ready(_) => {}
            }
        }
        let Some(Pending { submission: Submission { steer, text, attachments, message, mut settings, .. }, confirmed_slash, git, media, .. }) = s.pending.take() else { return };
        let steering = steer.is_some();
        let command = if let Some((expected, turn)) = steer {
            if expected != conn || !s.during(&turn) || s.state.status().turn.as_ref().is_some_and(|t| t.interrupting) {
                self.reject(id, Some(message), RejectReason::StaleTurn);
                return;
            }
            if s.meta.archived || !s.state.status().approvals.is_empty() || !s.state.status().ready.as_ref().is_some_and(|r| r.capabilities.steer) {
                self.reject(id, Some(message), RejectReason::Busy);
                return;
            }
            AgentCommand::Steer { turn, message: message.clone(), text, attachments }
        } else {
            if s.state.status().turn.is_some() || !s.state.status().approvals.is_empty() || s.meta.archived || self.queues.get(&id).is_some_and(|q| q.blocks(&message, conn)) {
                self.reject(id, Some(message), RejectReason::Busy);
                return;
            }
            if s.meta.provider == ProviderKind::Codex && settings.model.is_none() && s.meta.settings.effort.is_none() {
                settings.effort = None;
            }
            if let Some((connection, revision)) = confirmed_slash {
                if connection != conn || self.processes.get(&conn).is_none_or(|p| p.adapter.session_slash_revision(id) != revision) || s.meta.provider == ProviderKind::Codex || !self.settings.enabled(s.meta.provider) {
                    self.reject(id, Some(message), RejectReason::StaleConnection);
                    return;
                }
                AgentCommand::ConfirmedSlash { message: message.clone(), connection, text, settings }
            } else {
                AgentCommand::Send { message: message.clone(), text, attachments, settings }
            }
        };
        if !matches!(command, AgentCommand::Steer { .. }) {
            s.turn_git = match git {
                GitPreparation::Done(Some(base)) if self.settings.git_turns => Some((conn, message.clone(), base)),
                _ => None,
            };
        }
        s.permitted = Some(message.clone());
        if !steering {
            s.unconfirmed = Some(queue::Unconfirmed::new(message.clone()));
        }
        s.waiting = Some(message.clone());
        let Some(p) = self.processes.get_mut(&conn) else { return };
        let mut out = Outbox::default();
        if let MediaPreparation::Ready(files) = media {
            p.adapter.stage_session_media(id, message.clone(), files);
        }
        let mut command = command;
        if p.scope.provider.is_opencode() {
            if let AgentCommand::Send { text, settings, .. } = &mut command {
                if let Some(instruction) = self.settings.opencode.instruction(&p.scope.target, settings.opencode_agent.as_deref()) {
                    *text = format!("{instruction}\n\n{text}").into();
                }
            }
        }
        p.adapter.command(self.ms, id, command, &mut out);
        if !out.events.iter().any(|r| r.session == id && matches!(&r.event, AgentEvent::CommandRejected { message: Some(key), .. } if *key == message)) {
            self.replace_wait(id);
        }
        self.route(conn, out);
    }

    pub(super) fn command(&mut self, envelope: CommandEnvelope) {
        let CommandEnvelope { session: id, connection, command } = envelope;
        if let AgentCommand::ChangePermission { turn, mode, request } = &command {
            if !self.sessions.get(&id).is_some_and(|s| {
                s.meta.provider == ProviderKind::Claude
                    && !s.meta.archived
                    && s.meta.provider.supports_permission(*mode)
                    && self.settings.enabled(s.meta.provider)
                    && s.connection() == Some(connection)
                    && s.state.status().link == Link::Ready
                    && s.during(turn)
                    && s.state.status().turn.as_ref().is_some_and(|t| !t.interrupting)
            }) {
                self.emit(Update::CommandResult { session: id, connection, request: *request, rows: None });
                return;
            }
        }
        let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(connection) && s.state.status().link == Link::Ready) else {
            self.reject(id, None, RejectReason::StaleConnection);
            return;
        };
        if !self.settings.allows_command(s.meta.provider, &command) {
            self.reject_with(id, None, RejectReason::Refused, DISABLED);
            return;
        }
        if !matches!(command, AgentCommand::Interrupt { .. }) && self.processes.get(&connection).is_some_and(|p| p.agy_changed) {
            self.disconnect(id, DisconnectReason::AccountMismatch, String::new());
            return;
        }
        let reason = match &command {
            AgentCommand::Send { .. } | AgentCommand::Steer { .. } | AgentCommand::ConfirmedSlash { .. } => Some(RejectReason::Refused),
            AgentCommand::ClaudeRemote { request, profile, enabled }
                if s.meta.provider != ProviderKind::Claude
                    || self.quota.profile(&s.scope()) != *profile
                    || *enabled && (s.meta.archived || s.state.status().turn.is_some() || !s.state.status().approvals.is_empty() || s.pending.is_some() || s.waiting.is_some() || self.queues.contains_key(&id)) =>
            {
                self.emit(Update::CommandResult { session: id, connection, request: *request, rows: None });
                return;
            }
            AgentCommand::Codex { request, op, args }
                if s.meta.provider != ProviderKind::Codex
                    || s.meta.archived
                    || (matches!(op, syntra_core::command::CodexOperation::Review) || !args.is_empty()) && (s.state.status().turn.is_some() || !s.state.status().approvals.is_empty() || s.pending.is_some() || s.waiting.is_some() || self.queues.contains_key(&id)) =>
            {
                self.emit(Update::CommandResult { session: id, connection, request: *request, rows: None });
                return;
            }
            AgentCommand::OpenCodeCompact { model }
                if !s.meta.provider.is_opencode()
                    || s.meta.settings.awaiting_catalog
                    || s.meta.settings.model.as_ref() != Some(model)
                    || self.processes.get(&connection).is_none_or(|p| p.opencode_path.as_deref() != self.settings.provider_path(p.scope.provider, &p.scope.target)) =>
            {
                self.reject_with(id, None, RejectReason::Refused, SETTINGS_CHANGED);
                return;
            }
            AgentCommand::Compact | AgentCommand::OpenCodeCompact { .. }
                if s.state.status().compacting || s.state.status().turn.is_some() || !s.state.status().approvals.is_empty() || s.pending.is_some() || s.waiting.is_some() || s.meta.archived || self.queues.contains_key(&id) =>
            {
                Some(RejectReason::Busy)
            }
            AgentCommand::Interrupt { turn } if !s.during(turn) => Some(RejectReason::StaleTurn),
            AgentCommand::Interrupt { .. } if !s.state.status().stop_unconfirmed && s.state.status().turn.as_ref().is_some_and(|t| t.interrupting) => Some(RejectReason::Busy),
            AgentCommand::ResolveApproval { id, option, .. } if id.connection != connection || !s.state.status().approvals.iter().any(|p| p.request.id == *id && !p.answered && p.request.options.iter().any(|o| o.id == *option)) => Some(RejectReason::StaleApproval),
            AgentCommand::StopWorkers { kind, confirmed } if confirmed.is_empty() || confirmed.iter().any(|r| !s.state.workers().is_running(r) || !s.state.workers().get(&r.id).is_some_and(|w| w.kind == *kind && w.can_stop)) => Some(RejectReason::StaleWorker),
            AgentCommand::ReadWorker { worker } if !s.state.workers().get(&worker.id).is_some_and(|w| w.run == worker.run && w.kind == WorkerKind::Agent) => Some(RejectReason::StaleWorker),
            AgentCommand::MessageWorker { worker, .. } if !s.state.workers().get(&worker.id).is_some_and(|w| w.run == worker.run && w.can_message) => Some(RejectReason::StaleWorker),
            _ => None,
        };
        if let Some(reason) = reason {
            self.reject(id, None, reason);
            return;
        }
        let Some(p) = self.processes.get_mut(&connection) else { return };
        let mut out = Outbox::default();
        let reply = match &command {
            AgentCommand::ResolveApproval { id, answers, .. } => Some((*id, answers.clone())),
            _ => None,
        };
        let interrupt = match &command {
            AgentCommand::Interrupt { turn } => Some(turn.clone()),
            _ => None,
        };
        if let Some(turn) = interrupt.as_ref().filter(|_| s.state.status().stop_unconfirmed) {
            if p.urgent.iter().any(|line| line.session == Some(id) && line.scope == Scope::Foreground && line.only_during.as_ref() == Some(turn) && line.message.is_none() && line.approval.is_none() && line.stop.is_none()) {
                s.state.interrupting(turn);
                s.stop = Some(lifecycle::Stop::new(self.now, connection, turn.clone()));
                return;
            }
            p.adapter.retry_interrupt(id, turn);
        }
        let replaces = continuation::replaces_wait(&command);
        p.adapter.command(self.ms, id, command, &mut out);
        if !out.events.iter().any(|r| r.session == id && matches!(r.event, AgentEvent::CommandRejected { .. } | AgentEvent::ApprovalReplyFailed { .. })) {
            if let Some((id, answers)) = reply {
                s.state.question_reply(id, &answers);
                s.state.answered(id);
            }
            if let Some(turn) = interrupt {
                s.state.interrupting(&turn);
                s.stopped_turn = Some((connection, turn.clone()));
                s.stop = Some(lifecycle::Stop::new(self.now, connection, turn));
                self.pause_queue(id, QueuePause::Stop);
            }
            if replaces && !out.events.iter().any(|r| r.session == id && matches!(r.event, AgentEvent::CommandResult { rows: None, .. })) {
                self.replace_wait(id);
            }
        }
        self.route(connection, out);
    }

    fn claim_stop(&mut self, id: SessionId, connection: ConnectionId) -> Option<NativeId> {
        let s = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(connection))?;
        let turn = s.state.status().turn.as_ref()?;
        let TurnOrigin::User { message } = &turn.origin else { return None };
        let index = s.stops.iter().position(|(source, known)| *source == connection && known == message)?;
        let turn = Some(turn).filter(|t| !t.interrupting).map(|t| t.id.clone());
        s.stops.remove(index);
        let turn = turn?;
        s.state.interrupting(&turn);
        s.stopped_turn = Some((connection, turn.clone()));
        s.stop = Some(lifecycle::Stop::new(self.now, connection, turn.clone()));
        self.pause_queue(id, QueuePause::Stop);
        self.replace_wait(id);
        Some(turn)
    }

    pub(super) fn call(&mut self, conn: ConnectionId, f: impl FnOnce(&mut dyn Adapter, &mut Outbox)) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        let mut out = Outbox::default();
        f(p.adapter.as_mut(), &mut out);
        self.route(conn, out);
    }

    fn decision(&mut self, session: SessionId, id: ids::ApprovalId, step: DecisionStep) {
        self.write(Write::Decision(Decision { run: self.run_id.clone(), session, id, step }));
    }

    pub(super) fn route(&mut self, conn: ConnectionId, mut out: Outbox) {
        if let Some(inventory) = out.qwen_inventory {
            if let Some(p) = self.processes.get(&conn).filter(|p| p.scope.provider == ProviderKind::Qwen && p.catalog_owner && !p.retired && p.opencode_path.as_deref() == self.settings.provider_path(p.scope.provider, &p.scope.target)) {
                self.emit(Update::QwenInventory { scope: p.scope.clone(), inventory });
            }
        }
        if let Some((request, report)) = out.opencode_control {
            if let Some(p) = self.processes.get_mut(&conn).filter(|p| p.control.as_ref().is_some_and(|c| c.0 == request)) {
                p.control = None;
                let result = report.filter(|_| !p.retired && p.opencode_path.as_deref() == self.settings.provider_path(p.scope.provider, &p.scope.target)).map(|r| (conn, r));
                self.emit(Update::OpenCodeControl { request, result });
            }
        }
        if let Some(inventory) = out.opencode_inventory {
            if let Some(p) = self.processes.get(&conn).filter(|p| p.scope.provider.is_opencode() && p.catalog_owner && !p.retired && p.opencode_path.as_deref() == self.settings.provider_path(p.scope.provider, &p.scope.target)) {
                self.emit(Update::OpenCodeInventory { scope: p.scope.clone(), tools: inventory.tools, skills: inventory.skills, mcp: inventory.mcp });
            }
        }
        if let Some((request, history)) = out.opencode_history {
            self.finish_opencode_import(conn, request, history);
        }
        let mut journal = Vec::new();
        let mut attached = Vec::new();
        let mut stopping = Vec::new();
        if let Some(required) = out.account_required {
            if let Some(p) = self.processes.get(&conn).filter(|p| p.catalog_owner) {
                self.emit(Update::AccountRequired { scope: p.scope.clone(), required });
            }
        }
        for (summary, detail) in out.codex_deprecations {
            if let Some(p) = self.processes.get(&conn).filter(|p| p.scope.provider == ProviderKind::Codex) {
                self.emit(Update::CodexDeprecation { scope: p.scope.clone(), summary, detail });
            }
        }
        if let Some(methods) = out.auth_methods {
            if let Some(p) = self.processes.get(&conn).filter(|p| p.catalog_owner) {
                self.emit(Update::AuthMethods { scope: p.scope.clone(), executable: p.executable.clone().unwrap_or_default(), methods });
            }
        }
        if out.retrying {
            syntra_gfx::diagnostics::event("provider.retry", conn.0);
        }
        if let Some(value) = out.version {
            if let Some(ProviderSetup::Ready { version, .. }) = self.processes.get_mut(&conn).map(|p| &mut p.setup) {
                *version = Some(value);
            }
        }
        for event in out.account {
            self.account(conn, event);
        }
        if let Some(check) = out.account_check {
            self.account_check(conn, check);
        }
        if let Some(frame) = out.sample {
            self.sample_event(conn, frame);
        }
        if let Some((id, wanted)) = out.unmaterialized_session {
            if let Some(slot) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(conn) && s.meta.provider == ProviderKind::ZCode && s.meta.external_id.as_ref() == Some(&wanted) && !s.meta.history.deferred_creation) {
                Arc::make_mut(&mut slot.meta.history).deferred_creation = true;
                slot.open = Open::New { wanted };
                self.save_history(id);
            }
        }
        for (session, id, ok) in out.opencode_receipts {
            if let Some(slot) = self.sessions.get_mut(&session).filter(|s| s.connection() == Some(conn) && s.meta.provider.is_opencode()) {
                if ok {
                    slot.state.approval_written(id)
                } else {
                    slot.state.approval_withdrawn(id)
                }
            }
        }
        for (session, request) in out.confirmed_input {
            if let Some(slot) = self.sessions.get_mut(&session).filter(|s| s.connection() == Some(conn)) {
                slot.state.confirm_input(request);
            }
        }
        let replies: Vec<_> = out
            .events
            .iter()
            .filter_map(|r| match &r.event {
                AgentEvent::ApprovalResolved { id, resolution } => Some((r.session, *id, *resolution)),
                _ => None,
            })
            .chain(out.qwen_vote)
            .collect();
        for routed in out.events {
            if self.review_event(conn, &routed) {
                continue;
            }
            let id = routed.session;
            if self.sessions.get(&id).and_then(Session::connection) != Some(conn) {
                match routed.event {
                    AgentEvent::Quota(_) | AgentEvent::ModelsListed { .. } => self.account(conn, routed.event),
                    AgentEvent::Ready(ready) => self.describe(conn, &ready),
                    AgentEvent::Disconnected { reason: DisconnectReason::SignedOut, .. } => self.sign_out(conn),
                    _ => {}
                }
                continue;
            }
            if routed.scope == Scope::Foreground {
                match routed.event {
                    AgentEvent::WakeupCancelled => {
                        if self.wakeups {
                            if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.meta.provider == ProviderKind::Claude) {
                                s.wakeup_due = None;
                                s.state.wakeup(None);
                            }
                        }
                        continue;
                    }
                    AgentEvent::WakeupScheduled { at_ms } => {
                        if self.wakeups && at_ms > self.ms && at_ms <= self.ms.saturating_add(3_600_000) {
                            if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.meta.provider == ProviderKind::Claude) {
                                s.wakeup_due = Some(self.now + Duration::from_millis((at_ms - self.ms) as u64));
                                s.state.wakeup(Some(at_ms));
                            }
                        }
                        continue;
                    }
                    AgentEvent::Ready(ready) => {
                        self.attached(conn, id, ready);
                        attached.push(id);
                        continue;
                    }
                    AgentEvent::Disconnected { reason, detail, resumable } => {
                        if reason == DisconnectReason::SignedOut {
                            self.sign_out(conn);
                        }
                        self.provider_disconnected(id, reason, detail, resumable);
                        continue;
                    }
                    AgentEvent::TuningRejected { requested, accepted } => {
                        self.emit(Update::TuningRejected { session: id, connection: conn, requested, accepted });
                        continue;
                    }
                    AgentEvent::CommandResult { request, rows } => {
                        self.emit(Update::CommandResult { session: id, connection: conn, request, rows });
                        continue;
                    }
                    AgentEvent::CommandsListed { names } => {
                        let Some(p) = self.processes.get(&conn) else { continue };
                        let help = out.command_help.take().filter(|(session, _)| *session == id).map(|(_, help)| help).unwrap_or_default();
                        self.emit(Update::ProviderCommands { session: id, connection: conn, revision: p.adapter.session_slash_revision(id), names, help });
                        self.look_for_skills(conn, id);
                        continue;
                    }
                    AgentEvent::ModelsListed { .. } if self.processes.get(&conn).is_some_and(|p| p.scope.provider.is_opencode()) => {}
                    AgentEvent::Quota(_) | AgentEvent::ModelsListed { .. } => {
                        self.account(conn, routed.event);
                        continue;
                    }
                    _ => {}
                }
            }
            if matches!(routed.event, AgentEvent::TurnEnded { .. } | AgentEvent::MessageAccepted { .. }) {
                attached.push(id);
            }
            let names_turn = routed.scope == Scope::Foreground && matches!(routed.event, AgentEvent::TurnStarted { .. } | AgentEvent::UserTurnConfirmed { .. });
            let interrupted = if routed.scope == Scope::Foreground {
                if let AgentEvent::UsageLimit(limit) = routed.event {
                    self.limit_signal(id, conn, limit);
                    continue;
                }
                if self.internal_echo(id, &routed.event) {
                    continue;
                }
                self.limit_event(id, conn, &routed.event)
            } else {
                None
            };
            let refresh = (routed.scope == Scope::Foreground && matches!(&routed.event, AgentEvent::SettingsApplied(_) | AgentEvent::TurnEnded { outcome: TurnOutcome::Failed { .. }, .. }))
                .then(|| self.sessions.get(&id).filter(|s| s.meta.provider == ProviderKind::Antigravity && s.connection() == Some(conn)).map(|s| s.scope()))
                .flatten();
            self.apply(id, routed.scope, routed.event);
            if let Some(scope) = refresh {
                self.read_usage(scope, false);
            }
            if names_turn {
                stopping.extend(self.claim_stop(id, conn).map(|turn| (id, turn)));
            }
            if let Some(wait) = interrupted {
                self.interrupted(wait);
            }
        }
        for (id, turn, number) in out.numbered_turns {
            self.measure(conn, id, turn, number);
        }
        if let Some((id, inventory)) = out.qwen_workspace {
            if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.meta.provider == ProviderKind::Qwen && s.connection() == Some(conn)) {
                s.state.qwen_workspace(conn, inventory);
            }
        }
        if let Some((id, cursor)) = out.qwen_cursor {
            if let Some(s) = self.sessions.get_mut(&id).filter(|s| s.meta.provider == ProviderKind::Qwen && s.connection() == Some(conn)) {
                s.state.qwen_checkpoint(conn, cursor);
                Arc::make_mut(&mut s.meta.history).qwen_cursor = s.state.status().qwen_cursor.clone();
            }
        }
        for &(session, approval, resolution) in &replies {
            if resolution != ApprovalResolution::Withdrawn && out.qwen_vote.is_none() {
                if let Some(slot) = self.sessions.get_mut(&session).filter(|s| s.meta.provider == ProviderKind::Qwen && s.connection() == Some(conn)) {
                    slot.state.approval_written(approval);
                    slot.state.confirm_input(approval);
                }
            }
        }
        if let Some((session, title)) = out.title {
            if self.sessions.get(&session).is_some_and(|s| s.connection() == Some(conn) && !s.meta.titled_by_user) {
                self.emit(Update::SuggestedTitle { session, connection: conn, title });
            }
        }
        if let Some((id, turn, text)) = out.prompt_suggestion {
            if self.sessions.get(&id).is_some_and(|s| s.meta.provider == ProviderKind::Claude) {
                self.offer_prompt(id, conn, turn, text);
            }
        }
        let Some(p) = self.processes.get_mut(&conn) else { return };
        for mut line in out.lines {
            if let Some(key) = &line.message {
                let Some(slot) = line.session.and_then(|id| self.sessions.get_mut(&id)).filter(|s| s.connection() == Some(conn) && s.permitted.as_ref() == Some(key)) else {
                    p.adapter.discard(&line);
                    continue;
                };
                slot.permitted = None;
            }
            if line.session.is_some_and(|s| !p.members.contains(&s)) && !p.members.is_empty() {
                if line.message.is_some() || line.only_during.is_some() || line.stop.is_some() || p.scope.provider != ProviderKind::Codex {
                    p.adapter.discard(&line);
                    continue;
                }
                let cleanup = serde_json::from_slice::<serde_json::Value>(&line.bytes).is_ok_and(|rpc| rpc.get("id").is_some() && rpc.get("result").is_none() && (rpc["method"] == "thread/unsubscribe" || rpc.get("method").is_none() && rpc["error"].is_object()));
                if !cleanup {
                    p.adapter.discard(&line);
                    continue;
                }
                line.session = None;
            }
            if let Some((id, _)) = &line.approval {
                let Some(&(session, _, resolution)) = replies.iter().find(|(session, approval, _)| Some(*session) == line.session && *id == *approval && id.connection == conn) else {
                    self.stop(
                        conn,
                        DisconnectReason::ProtocolError,
                        phrase!(
                            "Approval was not sent because it did not match the pending request. Reconnect and check for a new request.",
                            "Ответ на запрос разрешения не отправлен, поскольку не соответствует ожидающему запросу. Подключитесь заново и проверьте новые запросы."
                        )
                        .into(),
                    );
                    return;
                };
                journal.push((session, *id, DecisionStep::Accepted { action: NativeId::unique(), resolution }));
            }
            p.bytes += line.bytes.len();
            if p.bytes > 64 << 20 || p.normal.len() + p.urgent.len() + p.deferred.len() >= 1024 {
                let detail = if p.bytes > 64 << 20 {
                    phrase!("Pending data for the provider exceeded 64 MiB. Reconnect and reduce the message or attachment size.", "Объём данных для отправки провайдеру превысил 64 МиБ. Подключитесь заново и сократите сообщение или размер вложений.")
                } else {
                    phrase!("The provider queue reached 1,024 requests. Reconnect and check which messages were sent.", "В очереди провайдера накопилось 1024 запроса. Подключитесь заново и проверьте, какие сообщения отправлены.")
                };
                self.stop(conn, DisconnectReason::ProtocolError, detail.into());
                return;
            }
            if line.urgent {
                p.urgent.push_back(line);
            } else {
                p.normal.push_back(line);
            }
        }
        if !out.withdrawn.is_empty() {
            p.urgent.retain(|line| {
                let Some((id, key)) = &line.approval else { return true };
                if !out.withdrawn.contains(key) {
                    return true;
                }
                p.bytes -= line.bytes.len();
                if let Some(session) = line.session.and_then(|id| self.sessions.get_mut(&id)).filter(|s| s.connection() == Some(conn)) {
                    session.state.approval_withdrawn(*id);
                    journal.push((session.meta.id, *id, DecisionStep::Withdrawn));
                }
                false
            });
        }
        for (session, id, step) in journal {
            self.decision(session, id, step);
        }
        self.pump(conn);
        for (id, turn) in stopping {
            if self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.during(&turn)) {
                syntra_gfx::diagnostics::event("stop.after_delivery", conn.0);
                let now = self.ms;
                self.call(conn, |a, out| a.command(now, id, AgentCommand::Interrupt { turn }, out));
            }
        }
        for id in attached {
            self.dispatch(id);
            self.drive_queue(id);
        }
    }

    fn attached(&mut self, conn: ConnectionId, id: SessionId, ready: SessionReady) {
        let Some(slot) = self.sessions.get(&id) else { return };
        if let Some(reason) = self.processes.get(&conn).and_then(|p| p.account_error(slot.meta.history.account)) {
            self.disconnect(id, reason, String::new());
            return;
        }
        let scope = slot.scope();
        let external = ready.external_id.clone();
        if slot.replacing {
            if slot.binding.as_ref() == Some(&external) {
                return;
            }
            if slot.binding.is_some() || self.duplicate(&scope, id, &external) || slot.meta.external_id.as_ref() == Some(&external) || slot.meta.history.previous.iter().any(|(key, _)| key == &external) {
                self.disconnect(id, DisconnectReason::ProtocolError, CONFLICT.into());
                return;
            }
            self.describe(conn, &ready);
            self.meter(conn, id, &external, true);
            self.replace_history(conn, id, ready);
            return;
        }
        if matches!(&slot.open, Open::Fork { source, .. } if *source == external)
            || self.duplicate(&scope, id, &external)
            || slot.meta.external_id.as_ref().or(slot.binding.as_ref()).is_some_and(|k| k != &external)
            || matches!(&slot.open,Open::Resume(key) if *key!=external)
        {
            self.disconnect(id, DisconnectReason::ProtocolError, CONFLICT.into());
            return;
        }
        self.history_ready(conn, id);
        self.describe(conn, &ready);
        let fresh = self.sessions.get(&id).is_some_and(|slot| matches!(slot.open, Open::New { .. }));
        self.meter(conn, id, &external, fresh);
        let saved = self.sessions.get(&id).and_then(|s| s.meta.history.context.clone()).filter(|c| c.external == external && c.model == ready.settings.model);
        self.apply(id, Scope::Foreground, AgentEvent::Ready(ready));
        if let Some(saved) = saved {
            if let Some(model) = saved.effective_model {
                self.apply(id, Scope::Foreground, AgentEvent::EffectiveModel(model));
            }
            self.apply(id, Scope::Foreground, AgentEvent::Context(saved.usage));
        }
        if let Some(slot) = self.sessions.get_mut(&id) {
            if slot.meta.history.opencode_recovery.is_some() {
                Arc::make_mut(&mut slot.meta.history).opencode_recovery = None;
            }
            slot.refresh_context = slot.meta.provider == ProviderKind::Claude && matches!(slot.open, Open::Resume(_));
        }
        self.bind(id, external);
        if let Some(sub) = self.sessions.get_mut(&id).and_then(|s| s.resuming.take()) {
            self.submit(sub);
        }
    }

    fn describe(&mut self, conn: ConnectionId, ready: &SessionReady) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        p.initialized = true;
        if let ProviderSetup::Ready { version, capabilities, .. } = &mut p.setup {
            if ready.provider_version.is_some() {
                version.clone_from(&ready.provider_version);
            }
            *capabilities = ready.capabilities;
        }
        let scope = p.scope.clone();
        if scope.provider == ProviderKind::Antigravity && p.probe_until.is_some() {
            if p.catalog_owner {
                self.refresh_process(conn, scope);
            } else {
                self.finish_probe(conn);
            }
            return;
        }
        if (scope.provider.uses_acp() || matches!(scope.provider, ProviderKind::Qwen | ProviderKind::Kimi)) && p.probe_until.is_some() {
            if p.catalog_owner {
                let setup = p.setup.clone();
                self.emit(Update::Setup { login: None, target: scope.target, provider: scope.provider, setup });
            }
            self.keep_probe(conn);
            return;
        }
        if p.catalog_owner && p.probe_until.is_none() {
            let setup = p.setup_status();
            self.emit(Update::Setup { login: scope.login, target: scope.target.clone(), provider: scope.provider, setup });
        }
        if matches!(scope.provider, ProviderKind::Claude | ProviderKind::Antigravity) {
            self.refresh_process(conn, scope);
        }
    }

    fn reject_unsent(&mut self, line: Line, reason: RejectReason, detail: &str) {
        let Some(id) = line.session else { return };
        if line.slash.as_deref() == Some("compact") && line.message.is_none() {
            self.apply(id, Scope::Foreground, AgentEvent::Compacting(false));
        }
        self.reject_with(id, line.message, reason, detail);
    }

    pub(super) fn pump(&mut self, conn: ConnectionId) {
        if self.closing.is_some() {
            return;
        }
        loop {
            if !self.reviews.is_empty() && self.discard_stale_review(conn) {
                continue;
            }
            let Some(p) = self.processes.get_mut(&conn).filter(|p| p.writing.is_none() && p.launched && p.executable.is_some()) else { return };
            if p.urgent.front().is_some_and(|line| line.session.zip(line.approval.as_ref()).is_some_and(|(session, (id, _))| self.storage.awaiting_decisions.contains(&(session, *id)))) {
                return;
            }
            if let Some(id) = p.urgent.front().or_else(|| p.normal.front()).filter(|line| line.message.is_some() || p.agy_changed && (line.approval.is_some() || line.slash.is_some())).and_then(|line| line.session) {
                if let Some(reason) = self.sessions.get(&id).filter(|s| s.connection() == Some(conn)).and_then(|s| p.account_error(s.meta.history.account)) {
                    self.disconnect(id, reason, String::new());
                    continue;
                }
            }
            let Some(line) = p.next_write() else { return };
            if let Some((session, (approval, _))) = line.session.zip(line.approval.as_ref()) {
                if p.signed_out && !p.scope.provider.device_login() || !self.settings.enabled(p.scope.provider) || !self.sessions.get(&session).is_some_and(|s| !s.failed && !s.meta.archived && s.connection() == Some(conn)) {
                    p.adapter.discard(&line);
                    if let Some(s) = self.sessions.get_mut(&session).filter(|s| s.connection() == Some(conn)) {
                        s.state.approval_withdrawn(*approval);
                    }
                    self.decision(session, *approval, DecisionStep::Withdrawn);
                    continue;
                }
            }
            if line.slash.as_deref().is_some_and(|name| p.signed_out || line.session.is_none_or(|id| !p.adapter.session_supports_slash(id, name))) {
                p.adapter.discard(&line);
                self.reject_unsent(line, RejectReason::Unsupported, phrase!("This agent command is no longer available. Check sign-in and reopen the command list.", "Эта команда агента больше недоступна. Проверьте вход в аккаунт и заново откройте список команд."));
                continue;
            }
            if (line.message.is_some() || line.slash.is_some()) && !self.settings.enabled(p.scope.provider) {
                p.adapter.discard(&line);
                self.reject_unsent(line, RejectReason::Refused, DISABLED);
                continue;
            }
            if (line.message.is_some() || line.slash.is_some()) && line.only_during.is_none() {
                let Some(id) = line.session else {
                    p.adapter.discard(&line);
                    continue;
                };
                if !self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.state.status().turn.is_none() && s.state.status().approvals.is_empty() && !s.meta.archived && self.settings.enabled(s.meta.provider)) {
                    p.adapter.discard(&line);
                    self.reject_unsent(line, RejectReason::Busy, rejection(RejectReason::Busy));
                    continue;
                }
            }
            if let Some(run) = &line.stop {
                let Some(id) = line.session else { continue };
                if !self.sessions.get(&id).is_some_and(|s| s.connection() == Some(conn) && s.state.workers().is_running(run) && s.state.workers().get(&run.id).is_some_and(|w| w.can_stop)) {
                    p.adapter.discard(&line);
                    self.reject(id, None, RejectReason::StaleWorker);
                    continue;
                }
            }
            if let Some(turn) = &line.only_during {
                let Some(id) = line.session else { continue };
                if !self
                    .sessions
                    .get(&id)
                    .is_some_and(|s| s.connection() == Some(conn) && s.state.during(&line.scope, turn) && (line.message.is_none() || !s.meta.archived && s.state.status().approvals.is_empty() && s.state.status().turn.as_ref().is_some_and(|t| !t.interrupting)))
                {
                    p.adapter.discard(&line);
                    if let Some((approval, _)) = line.approval {
                        if let Some(session) = self.sessions.get_mut(&id) {
                            session.state.approval_withdrawn(approval);
                        }
                        self.decision(id, approval, DecisionStep::Withdrawn);
                    }
                    self.reject(id, line.message, RejectReason::StaleTurn);
                    continue;
                }
            }
            if let (Some(id), Some(key)) = (line.session, line.message.as_ref()) {
                if !self.allow_continuation_line(id, conn, key) {
                    if let Some(p) = self.processes.get_mut(&conn) {
                        p.adapter.discard(&line);
                    }
                    self.reject(id, line.message, RejectReason::Refused);
                    continue;
                }
            }
            let Some(p) = self.processes.get_mut(&conn) else { return };
            let approval = line.approval.map(|(id, _)| id);
            let tag = line.message.or_else(|| approval.map(|_| NativeId::unique()));
            p.writing = Some((line.session, tag.clone(), approval));
            if let Err(e) = self.ports.host.send(HostCommand::Write { connection: conn, bytes: line.bytes, urgent: line.urgent, tag }) {
                p.writing = None;
                self.stop(conn, DisconnectReason::ProcessExited, e.context(phrase!("Could not pass the request to the provider.", "Не удалось передать запрос провайдеру.")).to_string());
            }
            return;
        }
    }

    pub(super) fn written(&mut self, conn: ConnectionId, tag: Option<NativeId>) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        if !p.writing.as_ref().is_some_and(|(_, key, _)| *key == tag) {
            return;
        }
        if let Some((Some(id), Some(key), approval)) = p.writing.take() {
            if let Some(session) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(conn)) {
                if let Some(approval) = approval {
                    if !session.meta.provider.is_opencode() && session.meta.provider != ProviderKind::Qwen {
                        session.state.approval_written(approval);
                    }
                    self.decision(id, approval, DecisionStep::Written);
                } else {
                    self.apply(id, Scope::Foreground, AgentEvent::MessageSent { key: key.clone() });
                    self.call(conn, |a, out| a.written(&key, out));
                }
            }
        }
        self.pump(conn);
        while let Some(id) = self.processes.get_mut(&conn).filter(|p| p.writing.is_none()).and_then(|p| p.deferred.pop_front()) {
            self.dispatch(id);
        }
        self.pump_samples(conn);
    }

    pub(super) fn sign_out(&mut self, conn: ConnectionId) {
        if let Some(p) = self.processes.get_mut(&conn).filter(|p| !p.scope.provider.managed_cli()) {
            p.signed_out = true;
            if p.catalog_owner {
                let scope = p.scope.clone();
                let setup = p.setup_status();
                self.emit(Update::Setup { login: None, target: scope.target, provider: scope.provider, setup });
            }
            return;
        }
        self.account(conn, AgentEvent::Quota(QuotaObservation { account: None, plan: None, availability: QuotaAvailability::SignedOut, buckets: Vec::new(), coverage: QuotaCoverage::Patch, blocked: None }));
    }

    fn account(&mut self, conn: ConnectionId, event: AgentEvent) {
        let Some(p) = self.processes.get_mut(&conn) else { return };
        let scope = p.scope.clone();
        match event {
            AgentEvent::OpenCodeAgents(agents) if scope.provider.is_opencode() && p.catalog_owner => {
                let complete = p.probe_until.is_some() && p.opencode_import.is_none();
                self.emit(Update::OpenCodeAgents { scope, agents });
                if complete {
                    self.finish_probe(conn)
                }
            }
            AgentEvent::ModelsListed { models } => {
                if scope.provider == ProviderKind::Codex || scope.provider.is_opencode() {
                    p.initialized = true;
                }
                if let ProviderSetup::Ready { models: known, .. } = &mut p.setup {
                    *known = models;
                }
                let complete = p.probe_until.is_some() && (scope.provider.is_opencode() || p.probe_authenticated && scope.provider == ProviderKind::Codex);
                if p.catalog_owner && p.initialized && (p.probe_until.is_none() || complete) {
                    let setup = if complete { p.setup.clone() } else { p.setup_status() };
                    self.emit(Update::Setup { login: scope.login, provider: scope.provider, target: scope.target, setup });
                }
                if scope.provider.is_opencode() {
                    self.dispatch_opencode_control(conn);
                    self.dispatch_opencode_import(conn);
                } else if complete {
                    self.finish_probe(conn);
                }
            }
            AgentEvent::Ready(ready) if scope.provider == ProviderKind::ZCode && p.probe_until.is_some() => self.describe(conn, &ready),
            AgentEvent::Quota(seen) => self.observe_usage(conn, scope, seen),
            AgentEvent::Disconnected { reason, detail, .. } => {
                if reason == DisconnectReason::SignedOut {
                    self.sign_out(conn);
                }
                self.stop(conn, reason, detail);
            }
            AgentEvent::Notice { text, .. } if scope.provider.is_opencode() && p.catalog_owner => {
                self.emit(Update::Setup { provider: scope.provider, target: scope.target, login: scope.login, setup: ProviderSetup::Failed { reason: text } });
            }
            AgentEvent::Notice { text, .. } => self.failure(None, text),
            _ => {}
        }
    }
}
