use super::*;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq)]
struct External {
    provider: ProviderKind,
    name: &'static str,
}

impl External {
    fn matches(self, name: &str) -> bool {
        name.eq_ignore_ascii_case(self.name) || (self.name == "prompts:<name>" && name.strip_prefix("prompts:").is_some_and(syntra_core::command::valid_claude_name))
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
                if !matches!(route, "syntra-command" | "claude-sdk" | "claude-config") || name.starts_with('<') {
                    return None;
                }
                Some(External { provider: if fields[0] == "codex" { ProviderKind::Codex } else { ProviderKind::Claude }, name })
            })
            .collect()
    });
    for &entry in data.iter().filter(|e| e.provider == chat.meta.provider) {
        let command = super::super::utility::label(entry.provider, entry.name);
        let label = command.unwrap_or_else(|| {
            if entry.name == "autocompact" {
                L::AutoCompact
            } else if entry.provider == ProviderKind::Claude && (claude_terminal_only(entry.name) || chat.status.terminal_commands.iter().any(|name| name == entry.name) && chat.status.link == Link::Ready) {
                L::ClaudeTerminal
            } else {
                L::ExternalCommand
            }
        });
        if command.is_none() && chat.status.link == Link::Ready && chat.commands.as_ref().is_some_and(|(conn, names)| chat.status.connection == Some(*conn) && names.iter().any(|n| n == entry.name) && syntra_core::command::claude_slash_allowed(entry.name)) {
            continue;
        }
        if (entry.name.starts_with(query) || entry.matches(query) || l.t(label).to_lowercase().contains(query)) && !list.iter().any(|c| c.name().eq_ignore_ascii_case(entry.name)) {
            list.push(if command.is_some() { slash::Command::Local(entry.name, label, Action::Disabled) } else { slash::Command::Claude(entry.name, label) });
        }
    }
}
