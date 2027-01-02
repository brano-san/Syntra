use super::*;

#[test]
fn editor_feedback_context_percentage_matches_remaining_tokens_and_is_localized() {
    let id = SessionId(1);
    let usage = Some(ContextUsage { used_tokens: 757, window_tokens: Some(1000) });
    for (russian, value) in [(true, "24,3%"), (false, "24.3%")] {
        let c = Control::context(id, Lang(russian), usage);
        assert_eq!(c.label, value);
        assert!(c.name.contains(value) && c.help.unwrap().contains(value));
        assert!(matches!(c.icon, Some(Icon::Context(Some(v))) if (v - 0.243).abs() < 0.001));
    }
    assert_eq!(Control::context(id, Lang(false), None).label, "—");
    assert_eq!(Control::context(id, Lang(false), Some(ContextUsage { used_tokens: 1000, window_tokens: Some(1000) })).label, "0%");
}

#[test]
fn shortened_permissions_keep_the_cli_policy_apart_from_asking() {
    use syntra_core::event::AcpAgent;
    use syntra_gfx::testing::TestText;
    for (language, asking, policy) in [(Language::English, "Ask", "CLI policy"), (Language::Russian, "Запрос", "По правилам CLI")] {
        for provider in [ProviderKind::Claude, ProviderKind::Antigravity, ProviderKind::Acp(AcpAgent::Vibe), ProviderKind::Kimi] {
            let by_policy = matches!(provider, ProviderKind::Antigravity | ProviderKind::Acp(AcpAgent::Vibe));
            let mut app = crate::app::tests::scene(0);
            app.settings.language = language;
            app.settings.antigravity = true;
            app.settings.acp.extend([AcpAgent::Kimi, AcpAgent::Vibe]);
            let id = app.current().unwrap();
            app.chats.get_mut(&id).unwrap().meta.provider = provider;
            let mut gfx = Gfx::new(TestText, 1024);
            let mut labels = HashSet::new();
            for width in 200..900 {
                let mut ui = Ui {
                    reading_width: 760.,
                    activity_detail: Default::default(),
                    gfx: &mut gfx,
                    palette: crate::theme::DARK,
                    scale: 1.,
                    text_scale: 1.,
                    now: Instant::now(),
                    now_ms: 0,
                    pointer: None,
                    russian: language == Language::Russian,
                    animate: false,
                    next_frame: None,
                };
                let row = Footer::new(&mut ui, &app, &app.chats[&id], "Syntra desktop application", Rect::new(0., 0., width as f32, 40.));
                for control in row.right.iter().filter(|c| matches!(c.icon, Some(Icon::Shield(_)))) {
                    assert!(control.name.contains(if by_policy { policy } else { app.lang().permission(PermissionMode::Ask) }));
                    labels.insert(control.label.to_string());
                }
            }
            assert_eq!(labels.contains(asking), !by_policy, "{provider:?} {labels:?}");
            assert_eq!(labels.contains("CLI"), by_policy, "{provider:?} {labels:?}");
            assert_eq!(labels.contains(policy), by_policy, "{provider:?} {labels:?}");
        }
    }
}
