#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
#[test]
fn resume_and_continue_describe_global_search() {
    for ru in [true, false] {
        let mut app = App::new(ru);
        let id = app.current().unwrap();
        app.chats.get_mut(&id).unwrap().meta.provider = ProviderKind::Claude;
        for name in ["resume", "continue"] {
            let commands = slash::choices(&app.chats[&id], app.layout.focused(), Lang(ru), name);
            assert!(commands.contains(&slash::Command::Local(name, L::Search, Action::Open(Panel::Palette))));
        }
    }
}

#[test]
fn mention_uses_chat_target_and_rejects_stale_results() {
    let mut app = App::new(false);
    let session = app.current().unwrap();
    let root = TargetPath { target: Target::wsl("guid", "Ubuntu", "dev"), path: "/home/dev/Проект".into() };
    app.chats.get_mut(&session).unwrap().meta.root = root.clone();
    app.chats.get_mut(&session).unwrap().editor.insert("@", true);
    app.suggest(session, 1);
    let Some(Effect::FileSuggestions { request, root: found, refresh: true, .. }) = app.take_effects().pop() else { panic!() };
    assert_eq!(found, root);
    app.chats.get_mut(&session).unwrap().editor.insert("ma", true);
    app.suggest(session, 2);
    assert!(app.take_effects().is_empty());
    app.file_results(request, Some(vec!["old".into()]), false);
    let Some(Effect::FileSuggestions { request: next, root: found, refresh: false, query }) = app.take_effects().pop() else { panic!() };
    assert_eq!(found, root);
    assert_eq!(query, "ma");
    app.file_results(request, Some(vec!["late".into()]), false);
    assert!(app.suggestions.as_ref().unwrap().rows.is_empty());
    app.chats.get_mut(&session).unwrap().meta.root.target = Target::wsl("different", "Ubuntu", "dev");
    app.file_results(next, Some(vec!["wrong".into()]), false);
    assert!(app.suggestions.is_none());
    assert_eq!(app.chats[&session].editor.draft.text, "@ma");
}
#[test]
fn registry_covers_published_actions_and_rejects_inventory_drift() {
    let table = include_str!("../../../../../docs/providers/slash-commands.tsv");
    let rows = table
        .lines()
        .skip(1)
        .map(|row| {
            let fields = row.split('\t').collect::<Vec<_>>();
            assert_eq!(fields.len(), 13, "{row}");
            assert!(fields.iter().all(|s| !s.is_empty()));
            fields
        })
        .collect::<Vec<_>>();
    for (provider, label, n) in [(ProviderKind::Claude, "claude", 160), (ProviderKind::Codex, "codex", 87)] {
        let mut a = App::new(false);
        let id = a.current().unwrap();
        let c = a.chats.get_mut(&id).unwrap();
        c.persisted = true;
        c.meta.provider = provider;
        c.meta.root.path = "/fixture".into();
        c.status.connection = Some(ConnectionId(391));
        c.status.link = Link::Ready;
        c.commands = Some((ConnectionId(391), vec!["compact".into()]));
        let listed = rows.iter().filter(|r| r[0] == label).map(|r| (r[3], r[7])).collect::<HashMap<_, _>>();
        assert_eq!(listed.len(), n);
        for lang in [Lang(true), Lang(false)] {
            let mut exposed = HashSet::new();
            for archived in [true, false] {
                c.meta.archived = archived;
                for command in slash::choices(c, a.layout.focused(), lang, "") {
                    assert!(listed.contains_key(command.name()), "{}", command.name());
                    assert!(!command.detail(lang, provider).is_empty());
                    assert!(!matches!(listed[command.name()], "retired" | "private" | "unavailable"));
                    exposed.insert(command.name().to_owned());
                }
            }
            for (name, route) in &listed {
                assert_ne!(*route, "handoff");
                if *route == "syntra-command" {
                    let commands = slash::choices(c, a.layout.focused(), lang, name);
                    assert!(super::super::utility::label(provider, name).is_some(), "{label} {name}");
                    assert!(commands.iter().any(|cmd| matches!(cmd,slash::Command::Local(n,l,_) if n==name && *l!=L::ExternalCommand && *l!=L::SlashDenied)), "{label} {name}");
                }
                if matches!(*route, "syntra-ui" | "AgentCommand::Compact" | "SideAsk" | "thread/sample" | "syntra-command" | "codex-rpc" if *name != "setup-default-sandbox" || cfg!(windows)) {
                    assert!(exposed.contains(*name), "{label} {name}");
                }
            }
        }
    }
}
#[test]
fn arguments_and_namespaces_round_trip() {
    assert_eq!(slash::parse("/vendor:build.release \"two words\"\nПроект"), Some(("vendor:build.release", "\"two words\"\nПроект")));
    for literal in ["/tmp/config.json", "https://example.org/a", "value /model", "/home/a/b", "\x60\x60\x60\n/model"] {
        assert_eq!(slash::parse(literal), None);
    }
}
