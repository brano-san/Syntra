use super::*;
use syntra_core::quota::SavedLogin;

#[test]
fn isolated_login_never_reuses_the_default_process_or_another_provider_environment() {
    for provider in ProviderKind::ALL.into_iter().filter(|p| p.supports_profiles()) {
        let (mut e, log) = engine();
        let global = start(&mut e, &log, A, provider);
        let scope = QuotaScope { provider, target: Target::Local, login: Some(73) };
        e.settings.logins.push(SavedLogin { scope: scope.clone(), preferred: true, name: "Work".into() });
        let mut profile = meta(B, provider);
        Arc::make_mut(&mut profile.history).login = scope.login;
        e.effect(Effect::OpenSession { meta: profile, open: Open::New { wanted: "profile".into() } });
        e.effect(Effect::Reconnect { session: B });
        let conn = e.sessions[&B].connection().unwrap();
        assert_ne!(conn, global);
        assert_eq!(e.processes[&conn].scope, scope);
        assert_eq!(e.sessions[&A].scope().login, None);
        let named = e.profile_launch(&e.processes[&conn]).unwrap();
        let main = e.profile_launch(&e.processes[&global]).unwrap();
        assert!(!main.env.iter().any(|(key, _)| key == scope.home_var()));
        assert!(named.env.iter().any(|(key, value)| key == scope.home_var() && value.as_ref().unwrap() == &format!("/home/{}", scope.config_dir().unwrap())));
        assert!(named.env.iter().any(|(key, value)| key == if provider == ProviderKind::Codex { "OPENAI_API_KEY" } else { "ANTHROPIC_API_KEY" } && value.is_none()));
        e.settings.logins.clear();
        assert!(e.profile_launch(&e.processes[&conn]).is_none());
    }
}

#[test]
fn removed_login_never_falls_back_to_cli_default() {
    let (mut e, log) = engine();
    let mut profile = meta(A, ProviderKind::Codex);
    Arc::make_mut(&mut profile.history).login = Some(77);
    e.effect(Effect::OpenSession { meta: profile, open: Open::New { wanted: "removed".into() } });
    e.effect(Effect::Reconnect { session: A });
    assert!(e.sessions[&A].connection().is_none());
    assert!(log.host.lock().unwrap().is_empty());
}
