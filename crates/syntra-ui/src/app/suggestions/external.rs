use super::*;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct External {
    provider: ProviderKind,
    name: &'static str,
}

impl External {
    pub(super) fn matches(self, name: &str) -> bool {
        name.eq_ignore_ascii_case(self.name) || (self.name == "prompts:<name>" && name.strip_prefix("prompts:").is_some_and(syntra_core::command::valid_claude_name))
    }

    pub(super) fn entries(self, c: &Chat, l: Lang) -> Vec<Item> {
        let text = &c.editor.draft.text;
        if c.meta.provider != self.provider || !slash::parse(text).is_some_and(|(name, _)| self.matches(name)) {
            return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)];
        }
        vec![
            Item::new(format!("/{}", self.name), Action::Disabled),
            Item::new(if l.0 { "Подключение Claude не объявило эту команду. Черновик сохранён." } else { "This Claude connection did not advertise the command. Draft kept." }, Action::Disabled),
            Item::new(l.t(L::Cancel), Action::Dismiss),
        ]
    }
}

pub(super) fn extend(chat: &Chat, l: Lang, query: &str, list: &mut Vec<slash::Command>) {
    static CATALOG: OnceLock<Vec<External>> = OnceLock::new();
    let data = CATALOG.get_or_init(|| {
        include_str!("../../../../../docs/providers/slash-commands.tsv")
            .lines()
            .skip(1)
            .filter_map(|row| {
                let fields = row.split('\t').collect::<Vec<_>>();
                let name = *fields.get(3)?;
                let route = *fields.get(7)?;
                if !matches!(route, "syntra-command" | "claude-sdk") || name.starts_with('<') {
                    return None;
                }
                Some(External { provider: if fields[0] == "codex" { ProviderKind::Codex } else { ProviderKind::Claude }, name })
            })
            .collect()
    });
    for &entry in data.iter().filter(|e| e.provider == chat.meta.provider) {
        let command = super::super::utility::label(entry.provider, entry.name);
        let label = command.unwrap_or(L::ExternalCommand);
        if command.is_none() && chat.status.link == Link::Ready && chat.commands.as_ref().is_some_and(|(conn, names)| chat.status.connection == Some(*conn) && names.iter().any(|n| n == entry.name) && syntra_core::command::claude_slash_allowed(entry.name)) {
            continue;
        }
        if (entry.name.starts_with(query) || entry.matches(query) || l.t(label).to_lowercase().contains(query)) && !list.iter().any(|c| c.name().eq_ignore_ascii_case(entry.name)) {
            let action = if command.is_some() { Action::Disabled } else { Action::Open(Panel::Commands(chat.meta.id, Listing::External(entry))) };
            list.push(slash::Command::Local(entry.name, label, action));
        }
    }
}
