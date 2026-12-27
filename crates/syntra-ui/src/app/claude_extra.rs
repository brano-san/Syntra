use super::*;
mod remote;
pub(super) use remote::{Remote, RemoteResult};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum View {
    Access,
    Auto,
    Passes,
    Limits,
    Remote,
    ConfirmRemote(Remote),
    Sandbox,
    ConfirmSandbox(ConnectionId, bool),
    Schedule,
    Ship,
    Upgrade,
    Credits,
}

impl View {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "access" => Self::Access,
            "auto-mode-setup" => Self::Auto,
            "passes" => Self::Passes,
            "rate-limit-options" => Self::Limits,
            "rc" | "remote-control" => Self::Remote,
            "sandbox" => Self::Sandbox,
            "schedule" | "routines" => Self::Schedule,
            "ship" => Self::Ship,
            "upgrade" => Self::Upgrade,
            "usage-credits" => Self::Credits,
            _ => return None,
        })
    }

    pub(super) fn label(self) -> L {
        match self {
            Self::Access => L::ClaudeAccess,
            Self::Auto => L::ClaudeAuto,
            Self::Passes => L::ClaudePasses,
            Self::Limits => L::ClaudeLimits,
            Self::Remote | Self::ConfirmRemote(_) => L::ClaudeRemote,
            Self::Sandbox | Self::ConfirmSandbox(..) => L::ClaudeSandbox,
            Self::Schedule => L::ClaudeSchedule,
            Self::Ship => L::ClaudeShip,
            Self::Upgrade => L::ClaudeUpgrade,
            Self::Credits => L::ClaudeCredits,
        }
    }
}

pub(in crate::app) fn label(name: &str) -> L {
    View::parse(name).map_or(L::SlashDenied, View::label)
}

fn advertised(chat: &Chat, name: &str) -> Option<ConnectionId> {
    let (connection, names) = chat.commands.as_ref()?;
    (chat.status.link == Link::Ready && chat.status.connection == Some(*connection) && names.iter().any(|n| n == name)).then_some(*connection)
}

impl App {
    pub(in crate::app) fn run_claude_extra(&mut self, id: SessionId, name: &str, args: &str, cx: &mut dyn WindowCx) {
        let l = self.lang();
        let Some(view) = View::parse(name) else {
            self.error(l.t(L::SlashDenied));
            return;
        };
        let Some(c) = self.chats.get(&id).filter(|c| c.meta.provider == ProviderKind::Claude && c.scope == Scope::Foreground && self.current() == Some(id) && self.settings.enabled(c.meta.provider)) else {
            self.error(l.t(L::SlashExpired));
            return;
        };
        let skill = matches!(view, View::Auto | View::Schedule | View::Ship);
        let wizard = view == View::Auto && args.trim().is_empty();
        if !skill && !args.trim().is_empty() {
            self.error(l.t(L::SlashNoArgs));
            return;
        }
        if skill && (!c.editor.draft.attachments.is_empty() || c.attaching > 0) {
            self.error(l.t(if c.attaching > 0 { L::WaitAttachments } else { L::SlashAttachments }));
            return;
        }
        let mut clear = !skill;
        if skill {
            let resolved = if name == "routines" && advertised(c, name).is_none() { "schedule" } else { name };
            if let Some(connection) = advertised(c, resolved) {
                if !wizard {
                    if view == View::Auto && claude_slash_invocation(&c.editor.draft.text).is_none() {
                        self.error(if l.0 {
                            "Доступен только запрос проекта правил. Откройте /auto-mode-setup без параметров."
                        } else {
                            "Only rule proposals are supported. Open /auto-mode-setup without arguments."
                        });
                        return;
                    }
                    self.confirm_claude_slash(id, connection, resolved, cx);
                    return;
                }
                clear = true;
            }
        }
        if clear {
            if let Some(c) = self.chats.get_mut(&id) {
                c.editor.select_all();
                c.editor.insert("", false);
            }
        }
        self.suggestions = None;
        self.show(Panel::ClaudeExtra(id, view), Rect::default());
        cx.announce(l.t(view.label()), false);
    }

    pub(super) fn claude_entries(&self, id: SessionId, view: View, field: u64) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let Some(c) = self.chats.get(&id).filter(|c| c.meta.provider == ProviderKind::Claude && c.scope == Scope::Foreground && self.current() == Some(id) && self.settings.enabled(c.meta.provider)) else {
            return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)];
        };
        let target = &c.meta.root.target;
        let scope = QuotaScope { provider: ProviderKind::Claude, target: target.clone() };
        let ready = c.status.ready.as_ref().filter(|_| c.status.connection.is_some() && c.status.link == Link::Ready);
        let caps = ready.map(|r| r.capabilities).unwrap_or_default();
        let status = |flag| match flag {
            Some(true) => l.t(L::On),
            Some(false) => l.t(L::Off),
            None => l.t(L::NoData),
        };
        let local = |v| Action::Open(Panel::ClaudeExtra(id, v));
        let note = |text| Item::new(text, Action::Disabled).help(text);
        let mut rows = vec![];
        match view {
            View::Limits | View::Access | View::Passes | View::Upgrade | View::Credits => rows.extend(self.quota_rows(Some(&scope))),
            _ => {
                let version = ready.and_then(|r| r.provider_version.as_deref()).unwrap_or("Claude Code");
                rows.push(Item::new(l.target(target), Action::Disabled).value(version));
            }
        }
        match view {
            View::Remote => {
                let available = match caps.remote_control_available {
                    Some(true) => say("Available", "Доступно"),
                    Some(false) => say("Unavailable", "Недоступно"),
                    None => l.t(L::NoData),
                };
                rows.push(Item::new("Remote Control", Action::Disabled).value(available));
                rows.push(Item::new(say("Auto-enable at startup", "Автовключение при запуске"), Action::Disabled).value(status(caps.remote_control_auto_enable)));
                if caps.remote_control_available == Some(true) {
                    rows.extend(self.remote_entries(c));
                }
            }
            View::ConfirmRemote(remote) => return self.remote_confirmation(c, remote, field),
            View::ConfirmSandbox(conn, enforce) => {
                if ready.is_none() || c.status.connection != Some(conn) || c.status.turn.is_some() || !c.status.approvals.is_empty() || c.pending.is_some() || c.workers.active() != Default::default() {
                    return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)];
                }
                let msg = if enforce {
                    say("Request sandboxed Bash without automatic approval.", "Запросить песочницу Bash без автоматического разрешения.")
                } else {
                    say("Return to Claude settings. Isolation may be reduced.", "Вернуть настройки Claude. Изоляция может стать слабее.")
                };
                rows.push(note(msg));
                rows.push(note(say("Only for this loaded chat. Verify the status after restarting.", "Только для загруженного чата. После перезапуска проверьте статус.")));
                rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
                rows.push(Item::new(l.t(L::RestartChat), Action::ApplySandbox(id, conn, enforce)));
            }
            View::Sandbox => {
                rows.push(Item::new(say("Sandbox at startup", "Песочница при запуске"), Action::Disabled).value(status(caps.sandbox_enabled)));
                if let Some(conn) = c.status.connection.filter(|_| ready.is_some() && (!cfg!(windows) || !target.is_local())) {
                    rows.push(Item::new(say("Request Bash sandbox…", "Запросить песочницу Bash…"), local(View::ConfirmSandbox(conn, true))));
                    rows.push(Item::new(say("Restore provider defaults…", "Вернуть настройки провайдера…"), local(View::ConfirmSandbox(conn, false))));
                } else if cfg!(windows) && target.is_local() {
                    rows.push(note(say("Bash sandbox requires Claude in WSL.", "Для песочницы Bash нужен Claude в WSL.")));
                }
                rows.push(note(say("Changing permissions does not toggle the sandbox.", "Права чата не переключают песочницу.")));
                rows.push(Item::new(l.t(L::Permissions), Action::Open(Panel::Select(id, Selector::Permission))).value(l.permission(c.meta.settings.permissions)));
            }
            View::Auto if advertised(c, "auto-mode-setup").is_some() && c.editor.draft.text.is_empty() => {
                rows.push(note(say("Draft rules for this project only.", "Предложить правила только для этого проекта.")));
                rows.push(note(say("Select a profile, then review the command in the composer.", "Выберите профиль и проверьте команду в поле ввода.")));
                for (posture, title) in [("personal", say("Personal", "Личный проект")), ("open-source", say("Open source", "Открытый код")), ("enterprise", say("Enterprise", "Корпоративный проект")), ("mixed", say("Mixed", "Смешанный проект"))]
                {
                    let draft = format!("/auto-mode-setup --wizard posture={posture} scope=project depth=here --propose");
                    rows.push(Item::new(title, Action::Prefill(id, draft.clone())).help(draft));
                }
                return rows;
            }
            View::Schedule | View::Ship | View::Auto => {
                rows.push(note(say("This Claude connection did not advertise the skill.", "В этом подключении Claude нет такого навыка.")));
                if view == View::Ship && !c.meta.root.path.is_empty() {
                    rows.push(Item::new(l.t(L::GitChanges), Action::Open(Panel::Changes(c.meta.root.clone()))));
                } else if view == View::Schedule {
                    rows.push(Item::new(l.t(L::Background), Action::Open(Panel::Workers(id, None))));
                }
            }
            View::Access => {
                rows.push(note(say("The SDK does not report verification programs.", "SDK не сообщает об участии в программах верификации.")));
                rows.push(Item::new(l.t(L::ClaudeRemote), local(View::Remote)));
            }
            View::Passes => {
                rows.push(note(say("The SDK does not list or issue invitations.", "SDK не показывает и не выдаёт приглашения.")));
                rows.push(Item::new(l.t(L::ClaudeUpgrade), local(View::Upgrade)));
            }
            View::Limits => {
                rows.push(note(say("After a reset, resume manually. Nothing is retried.", "После сброса продолжите вручную. Автоповтора нет.")));
                rows.push(Item::new(l.t(L::Model), Action::Open(Panel::Select(id, Selector::Effort))));
                rows.push(Item::new(l.t(L::ClaudeCredits), local(View::Credits)));
                rows.push(Item::new(l.t(L::ClaudeUpgrade), local(View::Upgrade)));
            }
            View::Upgrade | View::Credits => {
                let (title, url) = if view == View::Credits {
                    if !self.quota.entry(&scope).is_some_and(|q| q.buckets.iter().any(|m| m.bucket.id == "extra_usage")) {
                        rows.push(note(say("No active credit limit was reported.", "Нет данных об активном лимите кредитов.")));
                    }
                    (say("Usage settings", "Настройки использования"), "https://claude.ai/settings/usage")
                } else {
                    (say("Billing settings", "Настройки подписки"), "https://claude.ai/settings/billing")
                };
                rows.push(note(say("Check which account is signed in to your browser.", "Проверьте, какой аккаунт открыт в браузере.")));
                rows.push(Item::new(title, Action::Open(Panel::Link(target.clone(), ResolvedLink::Url(url.into())))).value("claude.ai ↗").help(url));
            }
        }
        rows.push(Item::new(l.t(L::Setup), Action::Open(Panel::Setup(id))));
        rows
    }
}
