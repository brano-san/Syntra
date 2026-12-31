use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::app) struct Remote {
    connection: ConnectionId,
    profile: QuotaProfile,
    permissions: PermissionMode,
    enabled: bool,
}

pub(in crate::app) struct RemoteResult {
    request: u64,
    op: Remote,
    success: Option<bool>,
}

impl RemoteResult {
    pub(in crate::app) fn waiting(&self, connection: Option<ConnectionId>) -> bool {
        self.success.is_none() && Some(self.op.connection) == connection
    }

    pub(in crate::app) fn connected(&self, connection: Option<ConnectionId>) -> bool {
        self.op.enabled && self.success == Some(true) && Some(self.op.connection) == connection
    }
}

impl App {
    fn remote_op(&self, c: &Chat, enabled: bool) -> Option<Remote> {
        if self.closing || c.scope != Scope::Foreground || c.meta.provider != ProviderKind::Claude || !self.settings.enabled(c.meta.provider) || c.status.link != Link::Ready || c.status.ready.as_ref()?.capabilities.remote_control_available != Some(true) {
            return None;
        }
        let profile = self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() });
        let connection = c.status.connection?;
        if enabled
            && (c.meta.archived
                || c.status.turn.is_some()
                || !c.status.approvals.is_empty()
                || c.pending.is_some()
                || !c.outbox.state.items.is_empty()
                || c.outbox.state.busy
                || c.outbox.adding.is_some()
                || c.outbox.taking.is_some()
                || matches!(
                    self.setup.get(&(c.meta.provider, c.meta.root.target.clone(), c.meta.history.login)),
                    Some(ProviderSetup::SignedOut { .. } | ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Incompatible { .. } | ProviderSetup::Foreign { .. })
                ))
        {
            return None;
        }
        Some(Remote { connection, profile, permissions: c.applied().permissions, enabled })
    }

    pub(super) fn remote_entries(&self, c: &Chat) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let mut rows = vec![];
        let Some(off) = self.remote_op(c, false) else { return rows };
        if let Some(result) = c.remote_command.as_ref().filter(|r| r.op.connection == off.connection && r.op.profile == off.profile) {
            let state = match result.success {
                None => say("Waiting for Claude…", "Ожидание Claude…"),
                Some(false) => say("Claude did not confirm the change.", "Claude не подтвердил изменение."),
                Some(true) if result.op.enabled => say("Claude confirmed enabling Remote Control.", "Claude подтвердил включение управления."),
                Some(true) => say("Claude confirmed disabling Remote Control.", "Claude подтвердил отключение управления."),
            };
            rows.push(Item::new(state, Action::Disabled));
            if result.success.is_none() {
                return rows;
            }
        }
        let review = |op| Action::Open(Panel::ClaudeExtra(c.meta.id, View::ConfirmRemote(op)));
        if let Some(on) = self.remote_op(c, true) {
            rows.push(Item::new(say("Enable for this session…", "Включить для этого сеанса…"), review(on)));
        } else {
            rows.push(Item::new(say("Enabling requires an idle chat.", "Для включения нужен свободный чат."), Action::Disabled));
        }
        rows.push(Item::new(say("Disable for this session…", "Отключить для этого сеанса…"), review(off)));
        rows
    }

    pub(super) fn remote_confirmation(&self, c: &Chat, remote: Remote, field: u64) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        if self.remote_op(c, remote.enabled) != Some(remote) {
            return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)];
        }
        let (warning, action) = if remote.enabled {
            (
                say(
                    "This shares the conversation with claude.ai. Signed-in devices may instruct Claude to run tools, edit files and use quota with the session’s permissions. Access ends when this session disconnects.",
                    "Переписка станет доступна на claude.ai. С устройств, где выполнен вход, можно давать Claude поручения, запускать инструменты, менять файлы и расходовать лимит с правами этого чата. При разрыве подключения доступ прекратится.",
                ),
                say("Enable", "Включить"),
            )
        } else {
            (say("Disconnect remote devices from this chat. The local session stays open.", "Отключить удалённые устройства от чата. Локальный сеанс останется открыт."), say("Disable", "Отключить"))
        };
        vec![
            Item::new(format!("Claude · {} · {}", l.target(&c.meta.root.target), l.permission(remote.permissions)), Action::Disabled),
            Item::new(c.meta.root.path.as_ref(), Action::Disabled),
            Item::new(warning, Action::Disabled),
            Item::new(l.t(L::Cancel), Action::Dismiss),
            Item::new(action, Action::RunRemote(field)),
        ]
    }

    pub(in crate::app) fn run_remote(&mut self, field: u64) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == field && p.entries.last().is_some_and(|i| i.action == Action::RunRemote(field))) else { return };
        let Panel::ClaudeExtra(id, View::ConfirmRemote(op)) = p.kind else { return };
        self.popup = None;
        if self.current() != Some(id) || self.chats.get(&id).filter(|c| c.scope == Scope::Foreground).and_then(|c| self.remote_op(c, op.enabled)) != Some(op) {
            self.error(self.lang().t(L::SlashExpired));
            return;
        }
        let request = token();
        if let Some(c) = self.chats.get_mut(&id) {
            c.remote_command = Some(RemoteResult { request, op, success: None });
        }
        let command = AgentCommand::ClaudeRemote { request, enabled: op.enabled, profile: op.profile };
        self.route(Effect::Agent(CommandEnvelope { session: id, connection: op.connection, command }));
        self.show(Panel::ClaudeExtra(id, View::Remote), Rect::default());
    }

    pub(in crate::app) fn remote_result(&mut self, id: SessionId, connection: ConnectionId, request: u64, success: bool) {
        let Some(c) = self.chats.get_mut(&id).filter(|c| c.status.connection == Some(connection) && c.status.link == Link::Ready) else { return };
        let Some(result) = c.remote_command.as_mut().filter(|r| r.request == request && r.op.connection == connection && r.success.is_none()) else { return };
        result.success = Some(success);
        if self.popup.as_ref().is_some_and(|p| p.kind == Panel::ClaudeExtra(id, View::Remote)) {
            self.refresh_choices();
        }
    }
}
