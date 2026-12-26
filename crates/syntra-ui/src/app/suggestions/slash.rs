use super::*;

#[derive(PartialEq)]
pub(super) enum Command {
    Local(&'static str, L, Action),
    Provider(ConnectionId, String),
}

impl Command {
    pub fn name(&self) -> &str {
        match self {
            Self::Local(name, ..) => name,
            Self::Provider(_, name) => name,
        }
    }

    pub fn detail(&self, l: Lang, provider: ProviderKind) -> &'static str {
        match self {
            Self::Local(_, label, _) => l.t(*label),
            Self::Provider(..) => provider.label(),
        }
    }
}

pub(super) fn choices(chat: &Chat, pane: PaneId, l: Lang, query: &str) -> Vec<Command> {
    let session = chat.meta.id;
    let mut list = Vec::new();
    let mut add = |name: &'static str, label: L, action: Action| {
        if name.starts_with(query) || l.t(label).to_lowercase().starts_with(query) {
            list.push(Command::Local(name, label, action));
        }
    };
    add("new", L::New, Action::New(pane));
    add("model", L::Model, Action::Open(Panel::Select(session, Selector::Model)));
    add("effort", L::Effort, Action::Open(Panel::Select(session, Selector::Effort)));
    add("permissions", L::Permissions, Action::Open(Panel::Select(session, Selector::Permission)));
    if let Some((conn, turn)) = chat.live().filter(|_| chat.interrupt.is_none() && chat.status.ready.as_ref().is_some_and(|r| r.capabilities.interrupt) && chat.status.turn.as_ref().is_some_and(|t| !t.interrupting)) {
        add("stop", L::Stop, Action::Stop(session, conn, turn));
    }
    if chat.persisted {
        add("find", L::Find, Action::Open(Panel::Find(session)));
        add("rename", L::Rename, Action::Open(Panel::Rename(session)));
        if !chat.meta.archived {
            add("archive", L::ToArchive, Action::ArchiveChat(session, true));
        } else {
            add("unarchive", L::Unarchive, Action::ArchiveChat(session, false));
        }
    }
    if let Some((conn, names)) = chat.commands.as_ref().filter(|(conn, _)| chat.status.connection == Some(*conn) && chat.status.link == Link::Ready) {
        for name in names.iter().filter(|name| name.to_lowercase().starts_with(query)) {
            list.push(Command::Provider(*conn, name.clone()));
        }
    }
    list
}
