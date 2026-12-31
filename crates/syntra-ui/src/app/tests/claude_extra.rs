use super::*;
use crate::app::claude_extra::View;

fn chat(names: &[&str]) -> (App, SessionId) {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.meta.provider = ProviderKind::Claude;
    c.status.turn = None;
    c.commands = Some((c.status.connection.unwrap(), names.iter().map(|name| (*name).into()).collect()));
    a.take_effects();
    (a, id)
}

fn invoke(a: &mut App, id: SessionId, command: &str) {
    a.popup = None;
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.select_all();
    c.editor.insert(command, false);
    let mut cx = Window::default();
    assert!(a.dispatch_slash(id, &mut cx));
    assert!(cx.copied.is_empty());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_) | Effect::ConfirmedSlash { .. } | Effect::Enqueue { .. } | Effect::OpenUrl { .. })));
}

#[test]
fn scoped_panels_render_both_languages_without_handoff() {
    let (mut a, id) = chat(&[]);
    let caps = &mut a.chats.get_mut(&id).unwrap().status.ready.as_mut().unwrap().capabilities;
    caps.sandbox_enabled = Some(true);
    caps.remote_control_available = Some(false);
    caps.remote_control_auto_enable = Some(true);
    for language in [Language::Russian, Language::English] {
        a.settings.language = language;
        for (command, view) in
            [("/access", View::Access), ("/passes", View::Passes), ("/rate-limit-options", View::Limits), ("/rc", View::Remote), ("/remote-control", View::Remote), ("/sandbox", View::Sandbox), ("/upgrade", View::Upgrade), ("/usage-credits", View::Credits)]
        {
            invoke(&mut a, id, command);
            let p = a.popup.as_ref().unwrap();
            assert_eq!(p.kind, Panel::ClaudeExtra(id, view));
            assert!(a.chats[&id].editor.draft.text.is_empty());
            assert!(p.entries.iter().all(|i| !matches!(i.action, Action::CopyCommand(_) | Action::Visit | Action::RunSlash(_))));
            if matches!(view, View::Sandbox | View::Remote) {
                assert!(p.entries.iter().any(|i| i.value.as_deref() == Some(a.lang().t(L::On))));
            } else {
                assert_eq!(p.entries.iter().filter(|i| matches!(i.decor, Decor::Usage(_, _))).count(), 1);
                assert!(p.entries.iter().any(|i| matches!(&i.decor, Decor::Usage(ProviderKind::Claude, title) if title.contains("Pro"))));
                assert_eq!(p.entries.iter().filter(|i| matches!(i.decor, Decor::Meter { .. })).count(), 2);
            }
            for width in [420., 1200.] {
                frame(&mut a, width);
                assert!(a.surface.tree.nodes.iter().any(|node| node.name == a.lang().t(view.label())), "{command}");
            }
        }
    }
}

#[test]
fn unsupported_skills_and_invalid_arguments_keep_the_original_draft() {
    let (mut a, id) = chat(&[]);
    for text in ["/ship 123", "/schedule list", "/routines daily", "/auto-mode-setup", "/access user", "/passes send", "/sandbox off", "/rc on", "/upgrade max", "/usage-credits buy"] {
        invoke(&mut a, id, text);
        assert_eq!(a.chats[&id].editor.draft.text, text);
        assert!(a.popup.as_ref().is_none_or(|p| matches!(p.kind, Panel::ClaudeExtra(..))));
    }
    a.chats.get_mut(&id).unwrap().commands = Some((ConnectionId::fresh(), vec!["ship".into()]));
    invoke(&mut a, id, "/ship stop");
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::ClaudeExtra(id, View::Ship));
    assert_eq!(a.chats[&id].editor.draft.text, "/ship stop");
}

#[test]
fn published_skill_actions_confirm_the_exact_command_and_alias_once() {
    for (command, outgoing) in [("/ship 123", "/ship 123"), ("/schedule list", "/schedule list"), ("/routines  проект\nв 7", "/schedule  проект\nв 7")] {
        let (mut a, id) = chat(&["schedule", "ship"]);
        invoke(&mut a, id, command);
        let popup = a.popup.as_ref().unwrap();
        assert!(matches!(popup.kind, Panel::ConfirmedSlash(_)));
        assert_eq!(popup.entries[popup.selected].action, Action::Dismiss);
        assert!(popup.entries.iter().any(|i| i.name.contains(if command.starts_with("/ship") { "коммит" } else { "облачную задачу" })));
        assert_eq!(a.chats[&id].editor.draft.text, command);
        let action = popup.entries.last().unwrap().action.clone();
        a.run(action.clone(), Rect::default(), &mut Window::default());
        a.run(action, Rect::default(), &mut Window::default());
        let effects = a.take_effects();
        let [Effect::ConfirmedSlash { submission, connection, .. }] = effects.as_slice() else { panic!() };
        assert_eq!(submission.text.as_ref(), outgoing);
        assert_eq!(Some(*connection), a.chats[&id].status.connection);
    }
}

#[test]
fn auto_mode_wizard_prepares_a_proposal_without_applying_settings() {
    let (mut a, id) = chat(&["auto-mode-setup"]);
    invoke(&mut a, id, "/auto-mode-setup");
    let popup = a.popup.as_ref().unwrap();
    assert_eq!(popup.kind, Panel::ClaudeExtra(id, View::Auto));
    let choice = popup.entries.iter().find(|row| matches!(&row.action, Action::Prefill(_, draft) if draft.contains("posture=personal"))).unwrap().action.clone();
    a.run(choice, Rect::default(), &mut Window::default());
    let proposal = "/auto-mode-setup --wizard posture=personal scope=project depth=here --propose";
    assert_eq!(a.chats[&id].editor.draft.text, proposal);
    invoke(&mut a, id, proposal);
    assert!(matches!(a.popup.as_ref().unwrap().kind, Panel::ConfirmedSlash(_)));
    invoke(&mut a, id, "/auto-mode-setup --apply-file settings.json");
    assert!(a.popup.is_none());
}

#[test]
fn billing_links_require_an_explicit_open_and_never_receive_user_parameters() {
    let (mut a, id) = chat(&[]);
    for (cmd, url) in [("/upgrade", "https://claude.ai/settings/billing"), ("/usage-credits", "https://claude.ai/settings/usage")] {
        invoke(&mut a, id, cmd);
        let link = a.popup.as_ref().unwrap().entries.iter().find(|row| matches!(row.action, Action::Open(Panel::Link(..)))).unwrap().action.clone();
        a.run(link, Rect::default(), &mut Window::default());
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::OpenUrl { .. })));
        assert!(matches!(a.popup.as_ref().unwrap().kind, Panel::Link(_, ResolvedLink::Url(ref u)) if u == url));
        a.run(Action::Visit, Rect::default(), &mut Window::default());
        assert_eq!(a.take_effects().iter().filter(|e| matches!(e, Effect::OpenUrl { url: u } if u == url)).count(), 1);
    }
}

fn remote_review(enabled: bool) -> (App, SessionId, Action) {
    let (mut a, id) = chat(&[]);
    let c = a.chats.get_mut(&id).unwrap();
    c.status.ready.as_mut().unwrap().capabilities.remote_control_available = Some(true);
    invoke(&mut a, id, "/rc");
    let popup = a.popup.as_ref().unwrap();
    let review = popup.entries.iter().find(|i| i.name.starts_with(if enabled { "Включить" } else { "Отключить" })).unwrap().action.clone();
    a.run(review, Rect::default(), &mut Window::default());
    let p = a.popup.as_ref().unwrap();
    assert!(p.confirmation());
    assert_eq!(p.entries[p.selected].action, Action::Dismiss);
    let submit = p.entries.last().unwrap().action.clone();
    assert!(matches!(submit, Action::RunRemote(_)));
    assert!(a.take_effects().is_empty());
    (a, id, submit)
}

#[test]
fn remote_control_is_confirmed_once_and_bound_to_the_current_profile() {
    for stale in 0..4 {
        let (mut a, id, submit) = remote_review(true);
        let c = a.chats.get_mut(&id).unwrap();
        match stale {
            0 => c.status.connection = Some(ConnectionId::fresh()),
            1 => c.status.ready.as_mut().unwrap().capabilities.remote_control_available = Some(false),
            2 => a.quota = QuotaCache::default(),
            _ => c.pending = Some(Submission { answers: None, session: id, message: "prompt".into(), draft_revision: 0, text: "message".into(), attachments: vec![], settings: Default::default(), steer: None }),
        }
        a.run(submit, Rect::default(), &mut Window::default());
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
    }
    for enabled in [true, false] {
        let (mut a, id, submit) = remote_review(enabled);
        frame(&mut a, 420.);
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
        a.run(submit.clone(), Rect::default(), &mut Window::default());
        a.run(submit, Rect::default(), &mut Window::default());
        let effects = a.take_effects();
        let [Effect::Agent(CommandEnvelope { session, connection, command: AgentCommand::ClaudeRemote { request, enabled: value, .. } })] = effects.as_slice() else { panic!() };
        assert_eq!((*session, Some(*connection), *value), (id, a.chats[&id].status.connection, enabled));
        a.update(Update::CommandResult { session: id, connection: ConnectionId::fresh(), request: *request, rows: Some(vec![]) });
        a.drain();
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name == "Ожидание Claude…"));
        a.update(Update::CommandResult { session: id, connection: *connection, request: *request, rows: Some(vec![]) });
        a.drain();
        assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name.starts_with("Claude подтвердил")));
        a.chats.values_mut().for_each(|c| {
            c.status.turn = None;
            c.status.approvals.clear();
            c.workers = Default::default();
        });
        assert_eq!(a.has_managed_work(), enabled);
        a.chats.get_mut(&id).unwrap().status.connection = Some(ConnectionId::fresh());
        assert!(!a.has_managed_work());
    }
}
