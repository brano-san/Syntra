use super::*;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct External {
    provider: ProviderKind,
    name: &'static str,
    surface: &'static str,
    sdk: bool,
}

impl External {
    fn label(self, l: Lang) -> &'static str {
        match (self.provider, self.surface) {
            (ProviderKind::Claude, _) => {
                if l.0 {
                    "Терминал Claude Code"
                } else {
                    "Claude Code terminal"
                }
            }
            (_, "desktop") => "Codex Desktop",
            (_, "desktop+tui") => "Codex Desktop / CLI",
            _ => "Codex CLI",
        }
    }

    pub(super) fn matches(self, name: &str) -> bool {
        name.eq_ignore_ascii_case(self.name) || (self.name == "prompts:<name>" && name.strip_prefix("prompts:").is_some_and(syntra_core::command::valid_claude_name))
    }

    pub(super) fn entries(self, c: &Chat, l: Lang) -> Vec<Item> {
        let text = &c.editor.draft.text;
        if c.meta.provider != self.provider || !slash::parse(text).is_some_and(|(name, _)| self.matches(name)) {
            return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)];
        }
        let hint = if self.sdk {
            if l.0 {
                "Команда не объявлена в этом подключении Claude."
            } else {
                "This Claude connection did not advertise the command."
            }
        } else if l.0 {
            "Команда доступна только во внешнем клиенте, если он её поддерживает."
        } else {
            "Requires an external client that supports this command."
        };
        vec![
            Item::new(self.label(l), Action::Disabled).value(&l.target(&c.meta.root.target)),
            Item::new(hint, Action::Disabled),
            Item::new(if l.0 { "Откройте нужный чат там. Syntra ничего не запускает." } else { "Open the intended chat there. Syntra runs nothing." }, Action::Disabled),
            Item::new(l.t(L::Cancel), Action::Dismiss),
            Item::new(if l.0 { "Скопировать команду" } else { "Copy command" }, Action::CopyCommand(text.clone())).help(text.chars().take(180).collect::<String>()),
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
                if !matches!(route, "handoff" | "claude-sdk") || name.starts_with('<') {
                    return None;
                }
                Some(External { provider: if fields[0] == "codex" { ProviderKind::Codex } else { ProviderKind::Claude }, surface: fields[2], name, sdk: route == "claude-sdk" })
            })
            .collect()
    });
    for &entry in data.iter().filter(|e| e.provider == chat.meta.provider && (e.name.starts_with(query) || e.matches(query) || e.label(l).to_lowercase().contains(query))) {
        if !list.iter().any(|c| c.name().eq_ignore_ascii_case(entry.name)) {
            list.push(slash::Command::Local(entry.name, L::ExternalCommand, Action::Open(Panel::Commands(chat.meta.id, Listing::External(entry)))));
        }
    }
}
