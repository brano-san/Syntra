use super::*;

#[derive(PartialEq)]
pub(super) enum Command {
    Local(&'static str, L, Action),
    Claude(&'static str, L),
    Provider(ConnectionId, String),
}

impl Command {
    pub fn name(&self) -> &str {
        match self {
            Self::Local(name, ..) | Self::Claude(name, _) => name,
            Self::Provider(_, name) => name,
        }
    }

    pub fn trigger(&self) -> String {
        let name = self.name();
        if name.starts_with('$') {
            name.to_owned()
        } else {
            format!("/{name}")
        }
    }
    pub fn help<'a>(&self, chat: &'a Chat) -> Option<&'a CommandHelp> {
        let Self::Provider(_, name) = self else { return None };
        chat.command_help.iter().find(|help| help.name == *name && !(help.description.trim().is_empty() && help.hint.trim().is_empty()))
    }

    pub fn detail(&self, l: Lang, provider: ProviderKind) -> &'static str {
        match self {
            Self::Local(_, label, _) | Self::Claude(_, label) => l.t(*label),
            Self::Provider(..) => provider.label(),
        }
    }
}

pub(super) fn choices(chat: &Chat, pane: PaneId, l: Lang, query: &str) -> Vec<Command> {
    let session = chat.meta.id;
    let mut list = Vec::new();
    let mut add = |name: &'static str, label: L, action: Action| {
        if name.starts_with(query) || l.t(label).to_lowercase().contains(query) {
            list.push(Command::Local(name, label, action));
        }
    };
    let acp = chat.meta.provider.uses_acp();
    let opencode = chat.meta.provider.is_opencode();
    let antigravity = chat.meta.provider == ProviderKind::Antigravity;
    if antigravity {
        if chat.status.ready.as_ref().is_some_and(|r| r.capabilities.fork) && chat.status.link == Link::Ready {
            add("fork", L::ForkChat, Action::Disabled);
        }
        add("context", L::SlashContext, Report::Context.open(session));
        add("tasks", L::Background, Action::Open(Panel::Workers(session, None)));
        add("mention", L::MentionFiles, Action::Prefill(session, "@".into()));
        add("pwd", L::SlashPath, Action::Open(Panel::Commands(session, Listing::Path)));
        add("import", L::Import, Action::OpenImport(Some(chat.meta.project)));
        if chat.applied().effort.is_some() {
            add("effort", L::Effort, Action::Open(Panel::Select(session, Selector::Effort)));
        }
    }
    let codex = chat.meta.provider == ProviderKind::Codex;
    let zcode = chat.meta.provider == ProviderKind::ZCode;
    let qwen = chat.meta.provider == ProviderKind::Qwen;
    let kimi = chat.meta.provider == ProviderKind::Kimi;
    let full = codex || chat.meta.provider == ProviderKind::Claude;
    if qwen && chat.status.link == Link::Ready && chat.status.ready.as_ref().is_some_and(|r| r.capabilities.fork_at_turn) && chat.status.turn.is_none() && chat.blocks > 0 {
        add("branch", L::ForkAt, Action::Disabled);
        add("rewind", L::RewindAt, Action::Disabled);
    }
    add("new", L::New, Action::New(pane));
    add("model", L::Model, Action::Open(Panel::Select(session, Selector::Effort)));
    if !acp && (!(qwen || kimi) || chat.applied().effort.is_some()) {
        add("effort", L::Effort, Action::Open(Panel::Select(session, Selector::Effort)));
    }
    add("permissions", L::Permissions, Action::Open(Panel::Select(session, Selector::Permission)));
    if full {
        add("btw", L::SideQuestion, Action::Side(session, side::Op::Open));
        add("usage", L::Quota, Action::Open(Panel::Quota));
    }
    add("config", L::Settings, Action::Open(Panel::Settings));
    if full {
        add("fast", L::FastUsage, Action::Open(Panel::Select(session, Selector::Effort)));
    }
    add("theme", L::Theme, Action::OpenSettings(preferences::Page::Appearance));
    if chat.persisted {
        add("copy", L::Copy, Action::Disabled);
    }
    add("help", L::SlashCommands, Action::Open(Panel::Commands(session, Listing::Help)));
    add("resume", L::Search, Action::Open(Panel::Palette));
    add("status", L::SessionInfo, Action::Open(Panel::Commands(session, Listing::Status)));
    if chat.meta.provider.supports_permission(PermissionMode::Plan) && (!(antigravity || qwen) || chat.status.acp_modes.contains(&PermissionMode::Plan)) {
        add("plan", L::Permissions, Action::Open(Panel::Select(session, Selector::Permission)));
    }
    add("clear", L::ClearChat, Action::Open(Panel::Clear(session)));
    if !acp {
        add("import", L::Import, Action::OpenImport(Some(chat.meta.project)));
    }
    if !chat.meta.root.path.is_empty() {
        add("diff", L::GitChanges, Action::Open(Panel::Changes(chat.meta.root.clone())));
    }
    if codex {
        add("skills", L::AvailableSkills, Action::Open(Panel::Commands(session, Listing::Skills)));
        add("mention", L::MentionFiles, Action::Prefill(session, "@".into()));
        add("side", L::SideQuestion, Action::Side(session, side::Op::Open));
        add("reasoning", L::Effort, Action::Open(Panel::Select(session, Selector::Effort)));
        if !chat.started {
            add("project", L::Project, Action::Open(Panel::Select(session, Selector::Project)));
        }
        add("keymap", L::Shortcuts, Action::Open(Panel::Shortcuts));
        add("subagents", L::Agents, Action::Open(Panel::Workers(session, None)));
        add("ps", L::Background, Action::Open(Panel::Workers(session, None)));
        if !chat.meta.root.path.is_empty() {
            for name in ["pwd", "cwd"] {
                add(name, L::SlashPath, Action::Open(Panel::Commands(session, Listing::Path)));
            }
        }
    } else if !acp {
        add("reset", L::New, Action::New(pane));
        add("notifications", L::Notifications, Action::OpenSettings(preferences::Page::Alerts));
        add("doctor", L::Setup, Action::OpenSettings(preferences::Page::Hosts));
        add("checkup", L::Setup, Action::OpenSettings(preferences::Page::Hosts));
        add("keybindings", L::Shortcuts, Action::Open(Panel::Shortcuts));
        add("tasks", L::Background, Action::Open(Panel::Workers(session, None)));
        add("settings", L::Settings, Action::Open(Panel::Settings));
        add("continue", L::Search, Action::Open(Panel::Palette));
        add("allowed-tools", L::Permissions, Action::Open(Panel::Select(session, Selector::Permission)));
        if opencode {
            add("agents", L::SlashAgents, Action::Open(Panel::Select(session, Selector::Permission)));
            if chat.status.opencode_agents.iter().any(|agent| agent == "plan") {
                add("plan", L::SlashAgents, Action::Open(Panel::Select(session, Selector::Permission)));
            }
            if chat.status.ready.as_ref().is_some_and(|r| r.capabilities.fork) && chat.status.link == Link::Ready {
                add("fork", L::ForkChat, Action::Disabled);
            }
            add("mention", L::MentionFiles, Action::Prefill(session, "@".into()));
            add("pwd", L::SlashPath, Action::Open(Panel::Commands(session, Listing::Path)));
        } else if zcode || qwen || kimi {
            add("agents", L::SlashAgents, super::native::Report::Agents.open(session));
            if chat.meta.root.target.is_local() {
                add("logout", L::UtilityLogout, Action::Disabled);
            }
            add("mention", L::MentionFiles, Action::Prefill(session, "@".into()));
        } else {
            for name in ["cost", "stats"] {
                add(name, L::Quota, Action::Open(Panel::Quota));
            }
        }
    }
    if chat.persisted {
        if codex {
            add("pin", if chat.meta.pinned { L::Unpin } else { L::Pin }, Action::Pin(session, !chat.meta.pinned));
            add("delete", L::Delete, Action::Open(Panel::Delete(session)));
        }
        add("find", L::Find, Action::Open(Panel::Find(session)));
        add("rename", L::Rename, Action::Open(Panel::Rename(session)));
        if !chat.meta.archived {
            add("archive", L::ToArchive, Action::ArchiveChat(session, true));
        } else {
            add("unarchive", L::Unarchive, Action::ArchiveChat(session, false));
        }
    }
    if codex {
        for &(name, label, _) in super::codex::COMMANDS {
            if name != "setup-default-sandbox" || (cfg!(windows) && chat.meta.root.target.is_local()) {
                add(name, label, Action::Disabled);
            }
        }
    }
    if !acp {
        super::native::extend(chat, pane, l, query, &mut list);
        if full {
            super::external::extend(chat, l, query, &mut list);
        }
    }
    if let Some(conn) = chat.status.connection.filter(|_| codex && chat.status.link == Link::Ready && "compact".starts_with(query)) {
        list.push(Command::Provider(conn, "compact".into()));
    }
    if let Some((conn, names)) = chat.commands.as_ref().filter(|(conn, _)| chat.status.connection == Some(*conn) && chat.status.link == Link::Ready) {
        let described = |name: &str| !query.is_empty() && chat.command_help.iter().any(|help| help.name == name && help.description.to_lowercase().contains(query));
        for name in names.iter().filter(|name| name.to_lowercase().starts_with(query) || name.split([':', '.']).skip(1).any(|part| part.to_lowercase().starts_with(query)) || described(name)) {
            if !list.iter().any(|cmd| cmd.name() == name)
                && (if codex {
                    name.starts_with('$')
                } else if qwen {
                    matches!(name.as_str(), "compact" | "review")
                } else if zcode {
                    name == "compact"
                } else if opencode {
                    name == "compact" || syntra_core::command::opencode_command_name(name)
                } else if kimi {
                    syntra_core::command::kimi_command_name(name)
                } else if acp {
                    syntra_core::command::acp_slash_allowed(name)
                } else {
                    syntra_core::command::claude_slash_allowed(name)
                })
            {
                list.push(Command::Provider(*conn, name.clone()));
            }
        }
    }
    list.sort_by_key(|cmd| (cmd.name() != query, !cmd.name().starts_with(query)));
    list
}

pub(super) fn parse(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('/')?;
    let (word, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let name = word.strip_prefix('/').unwrap_or(word);
    if name.contains(['/', '\\']) || rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some((word, args))
}
