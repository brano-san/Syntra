use super::*;
use preferences::Page;
use syntra_core::event::AcpAgent;
use syntra_core::maintenance::{Issue, Method, Report, Ticket};
use syntra_core::target::TargetFacts;
use syntra_core::update::{Phase, Release, Status};
use update_notice::{Op, Subject};
use notification::{Level, Progress, Source};

fn first_offer(a: &App) -> Option<(ProviderKind, Target)> {
    a.provider_templates().into_iter().find_map(|template| match template.source {
        Source::Provider(provider, target) => Some((provider, target)),
        _ => None,
    })
}

fn ready() -> HostStatus {
    HostStatus::Ready(TargetFacts { os: "linux".into(), registration: Some("guid".into()), distro: Some("Ubuntu".into()), user: "dev".into(), uid: Some(1000), home: "/home/dev".into(), helper_version: "1".into() })
}

fn configured(provider: ProviderKind, target: &Target) -> App {
    let mut a = scene(0);
    a.settings.claude = false;
    a.settings.codex = false;
    a.settings.zcode = false;
    a.settings.acp.clear();
    a.settings.toggle_provider(provider);
    a.settings.reduce_motion = true;
    a.update(Update::Host { target: target.clone(), status: ready() });
    a.update(Update::Setup { provider, target: target.clone(), login: None, setup: model_setup("model") });
    apply_all(&mut a);
    a.take_effects();
    a
}

fn check(a: &mut App, provider: ProviderKind, target: &Target, now: Instant) -> u64 {
    a.provider_update_tick(now);
    let effects = a.take_effects();
    let [Effect::Maintain { request, target: actual, provider: p, install: None }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!((*p, actual), (provider, target));
    *request
}

fn respond(a: &mut App, request: u64, latest: &str, managed: Option<ProviderKind>) {
    respond_version(a, request, "1.2.3", latest, managed);
}

fn respond_version(a: &mut App, request: u64, installed: &str, latest: &str, managed: Option<ProviderKind>) {
    let installed = installed.to_owned();
    let executable = "demo".to_owned();
    let ticket = managed.map(|provider| Ticket { provider, installed: installed.clone(), latest: latest.into(), executable: executable.clone(), method: Method::Npm, channel: "latest".into() });
    let report = Report { executable, installed: Some(installed), latest: Some(latest.into()), method: if ticket.is_some() { Method::Npm } else { Method::Other }, channel: Some("latest".into()), issue: ticket.is_none().then_some(Issue::Manual), ticket };
    a.update(Update::Maintenance { request, result: Ok(Box::new(report)) });
    apply_all(a);
}

#[test]
fn each_provider_can_offer_a_release_without_starting_an_install() {
    for provider in ProviderKind::all_providers() {
        let mut a = configured(provider, &Target::Local);
        let now = Instant::now() + Duration::from_secs(8);
        let request = check(&mut a, provider, &Target::Local, now);
        respond_version(&mut a, request, "3001.2.3", "3001.10.0", None);
        frame(&mut a, 1140.);
        assert_eq!(first_offer(&a).unwrap().0, provider);
        let action = Action::UpdateNotice(Subject::Provider(request), Op::Review);
        let rect = button(&a, &action);
        a.run(action, rect, &mut Window::default());
        frame(&mut a, 1140.);
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.kind, Panel::Settings);
        assert!(popup.entries.iter().any(|row| row.action == Action::Setting(Setting::CheckVersion(provider)) && row.detail.contains("3001.10.0")), "{provider:?}");
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Maintain { .. } | Effect::DownloadNpm { .. } | Effect::Update(_))));
    }
}

#[test]
fn each_provider_warns_below_its_minimum_even_with_no_release_metadata() {
    for provider in ProviderKind::all_providers() {
        let mut a = configured(provider, &Target::Local);
        let now = Instant::now() + Duration::from_secs(8);
        let request = check(&mut a, provider, &Target::Local, now);
        let report = Report { executable: "cli".into(), installed: Some("0.0.1".into()), latest: None, method: Method::Other, channel: None, issue: Some(Issue::Network), ticket: None };
        a.update(Update::Maintenance { request, result: Ok(Box::new(report)) });
        apply_all(&mut a);
        a.settings.language = Language::Russian;
        frame(&mut a, 1140.);
        let minimum = provider.cli_support().minimum;
        let card = &a.update_cards()[0];
        let meta = card.metadata.as_ref().unwrap();
        assert_eq!(meta.current.as_deref(), Some("0.0.1"));
        assert!(meta.latest.is_none());
        assert!(card.body.as_ref().is_some_and(|s| s.contains(minimum)));
        assert_eq!(card.severity, Level::Warning);
        assert!(card.body.as_ref().is_some_and(|s| s.contains("Часть функций")), "{provider:?}");
        a.resolve_provider_offer(request, Op::Later);
        assert!(first_offer(&a).is_none());
        assert!(matches!(a.setup.get(&(provider, Target::Local, None)), Some(ProviderSetup::Ready { .. })));
    }
}

#[test]
fn installed_cli_and_protocol_must_be_assessed_separately() {
    let provider = ProviderKind::ZCode;
    let mut a = configured(provider, &Target::Local);
    a.update(Update::Setup { provider, target: Target::Local, login: None, setup: ProviderSetup::Incompatible { reason: "protocol".into() } });
    apply_all(&mut a);
    a.take_effects();
    let request = check(&mut a, provider, &Target::Local, Instant::now() + Duration::from_secs(8));
    respond_version(&mut a, request, "0.18.0", "0.18.0", None);
    a.settings.language = Language::English;
    frame(&mut a, 1120.);
    assert!(a.update_cards()[0].body.as_ref().is_some_and(|s| s.contains("0.18.4") && s.contains("Connection is blocked")));
    a.resolve_provider_offer(request, Op::Review);
    frame(&mut a, 1120.);
    let rows = &a.popup.as_ref().unwrap().entries;
    assert!(rows.iter().any(|row| row.action == Action::Setting(Setting::CheckVersion(provider)) && row.detail.contains("0.18.4") && !row.detail.contains("Up to date")));
    assert!(!provider.cli_below_minimum("ZCode Protocol 1"));
}

#[test]
fn provider_offer_respects_syntra_priority_target_keyboard_and_version_dismissal() {
    let provider = ProviderKind::Codex;
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let mut a = configured(provider, &target);
    let mut cx = Window::default();
    let now = Instant::now() + Duration::from_secs(10);
    let day = Duration::from_secs(86401);
    let request = check(&mut a, provider, &target, now);
    respond(&mut a, request, "2.0.0", None);
    a.update_status(Status { phase: Phase::Available, release: Some(Release { version: "2.0.0".into(), notes: String::new() }), ..Status::default() });
    frame(&mut a, 1200.);
    assert_eq!(a.update_cards().len(), 2);
    a.run(Action::UpdateNotice(Subject::Syntra("2.0.0".into()), Op::Later), Rect::default(), &mut cx);
    let review = Action::UpdateNotice(Subject::Provider(request), Op::Review);
    for (language, scale, width) in [(Language::Russian, 1.5, 400.), (Language::English, 1., 1200.)] {
        a.settings.language = language;
        a.frame(&mut Gfx::new(TestText, 1024), FrameInfo { scale, ..info(width * scale, 720. * scale) });
        let card = a.notification_host.bounds().unwrap();
        let button = button(&a, &review);
        assert!(card.x >= 0. && card.right() < width * scale && button.x >= card.x && button.right() <= card.right());
        let cards = a.update_cards();
        let meta = cards[0].metadata.as_ref().unwrap();
        assert_eq!(meta.current.as_deref(), Some("1.2.3"));
        assert_eq!(meta.latest.as_deref(), Some("2.0.0"));
        assert_eq!(meta.environment.as_deref(), Some("WSL · Ubuntu"));
    }
    a.focused = Some(review.clone());
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(first_offer(&a).is_none());
    a.take_effects();
    a.provider_update_tick(now + Duration::from_secs(300));
    assert!(a.take_effects().is_empty());
    let again = check(&mut a, provider, &target, now + day);
    respond(&mut a, again, "2.0.0", None);
    assert_eq!(first_offer(&a), Some((provider, target.clone())));
    let newer = check(&mut a, provider, &target, now + day * 2);
    respond(&mut a, newer, "2.0.1", None);
    frame(&mut a, 1200.);
    a.run(review, Rect::default(), &mut cx);
    assert!(a.popup.is_none());
    let action = Action::UpdateNotice(Subject::Provider(newer), Op::Review);
    let b = button(&a, &action);
    drag(&mut a, &mut cx, action, b.x + 5., b.y + 5., None);
    frame(&mut a, 1200.);
    let rows = &a.popup.as_ref().unwrap().entries;
    assert!(rows.iter().any(|row| row.name.contains("CLI") && row.detail.contains("Ubuntu") && row.detail.contains("2.0.1")));
}

#[test]
fn background_network_failure_drops_the_old_offer_and_allows_the_next_check() {
    let target = Target::Local;
    let mut a = configured(ProviderKind::Claude, &target);
    let now = Instant::now() + Duration::from_secs(8);
    let first = check(&mut a, ProviderKind::Claude, &target, now);
    respond_version(&mut a, first, "2.1.347", "2.1.358", Some(ProviderKind::Claude));
    assert!(first_offer(&a).is_some());
    a.settings.acp.insert(AcpAgent::Kimi);
    let tomorrow = now + Duration::from_secs(86401);
    let next = check(&mut a, ProviderKind::Claude, &target, tomorrow);
    let report = Report { executable: "claude".into(), installed: Some("2.1.347".into()), latest: None, method: Method::Npm, channel: Some("latest".into()), issue: Some(Issue::Network), ticket: None };
    a.update(Update::Maintenance { request: next, result: Ok(Box::new(report)) });
    apply_all(&mut a);
    assert!(first_offer(&a).is_none());
    let provider = ProviderKind::Acp(AcpAgent::Kimi);
    let pending = check(&mut a, provider, &target, tomorrow);
    a.update(Update::Setup { provider, target, login: None, setup: ProviderSetup::Missing { searched: "kimi".into(), tools: None } });
    respond(&mut a, pending, "2.0.0", None);
    assert!(first_offer(&a).is_none());
}

#[test]
fn identical_updates_are_dismissed_independently_per_environment() {
    let provider = ProviderKind::Codex;
    let remote = Target::wsl("guid", "Ubuntu", "dev");
    let mut a = configured(provider, &Target::Local);
    a.update(Update::Targets(vec![Target::Local, remote.clone()]));
    a.update(Update::Host { target: remote.clone(), status: ready() });
    a.update(Update::Setup { provider, target: remote.clone(), login: None, setup: model_setup("model") });
    apply_all(&mut a);
    a.take_effects();
    let now = Instant::now() + Duration::from_secs(8);
    let first = check(&mut a, provider, &Target::Local, now);
    respond(&mut a, first, "2.0.0", Some(provider));
    let second = check(&mut a, provider, &remote, now);
    respond(&mut a, second, "2.0.0", None);
    assert_eq!(first_offer(&a).unwrap().1, Target::Local);
    a.resolve_provider_offer(first, Op::Later);
    assert_eq!(first_offer(&a).unwrap().1, remote);
    a.update(Update::Targets(vec![Target::Local]));
    apply_all(&mut a);
    assert!(first_offer(&a).is_none());
}

#[test]
fn passive_checks_are_serial_and_ignore_disabled_offline_stale_or_older_results() {
    let mut a = configured(ProviderKind::Claude, &Target::Local);
    a.settings.codex = true;
    a.update(Update::Setup { provider: ProviderKind::Codex, target: Target::Local, login: None, setup: ProviderSetup::SignedOut { executable: "codex".into(), command: "login".into(), version: None } });
    apply_all(&mut a);
    a.take_effects();
    let now = Instant::now() + Duration::from_secs(8);
    a.settings.auto_updates = false;
    a.provider_update_tick(now);
    let effects = a.take_effects();
    let [Effect::Maintain { request, install: Some(syntra_core::maintenance::Operation::Version), .. }] = effects.as_slice() else { panic!("{effects:?}") };
    a.update(Update::Maintenance { request: *request, result: Err(crate::effect::MaintenanceFailure::Missing) });
    apply_all(&mut a);
    a.setting(Setting::ProviderUpdates);
    assert!(a.settings.check_provider_updates());
    a.take_effects();
    let first = check(&mut a, ProviderKind::Claude, &Target::Local, now);
    a.provider_update_tick(now);
    assert!(a.take_effects().is_empty());
    respond_version(&mut a, first, "2.1.358", "2.1.347", None);
    assert!(first_offer(&a).is_none());
    let second = check(&mut a, ProviderKind::Codex, &Target::Local, now);
    a.update(Update::Host { target: Target::Local, status: HostStatus::Lost { reason: "offline".into() } });
    respond(&mut a, second, "2.0.0", Some(ProviderKind::Codex));
    assert!(first_offer(&a).is_none());
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    frame(&mut a, 1000.);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|row| row.action == Action::Setting(Setting::ProviderUpdates) && row.checked == Some(true)));
}

fn begin_update(a: &mut App, target: &Target) -> u64 {
    let provider = ProviderKind::Codex;
    let request = check(a, provider, target, Instant::now() + Duration::from_secs(8));
    respond_version(a, request, "0.177.4", "0.180.0", Some(provider));
    frame(a, 1280.);
    let start = Action::UpdateNotice(Subject::Provider(request), Op::Install);
    let at = button(a, &start);
    assert!(a.take_effects().iter().all(|e| matches!(e, Effect::WatchGit { .. })));
    a.run(start.clone(), at, &mut Window::default());
    a.run(start, at, &mut Window::default());
    let effects = a.take_effects();
    let [Effect::DownloadNpm { request, target: actual, ticket }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(actual, target);
    assert_eq!(ticket.provider, provider);
    assert_eq!(ticket.executable, "demo");
    assert_eq!(ticket.latest, "0.180.0");
    *request
}

#[test]
fn managed_update_uses_exact_ticket_and_environment_and_keeps_one_card_through_verification() {
    let provider = ProviderKind::Codex;
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let mut a = configured(provider, &target);
    a.settings.language = Language::Russian;
    let request = begin_update(&mut a, &target);
    let card = &a.update_cards()[0];
    assert_eq!(card.progress, Some(Progress::Indeterminate));
    assert_eq!(card.actions.len(), 1);
    assert_eq!(card.actions[0].action, Action::UpdateNotice(Subject::Provider(request), Op::Cancel(request)));
    a.update(Update::NpmDownloaded { request, prefix: "/secret-prefix".into() });
    apply_all(&mut a);
    let effects = a.take_effects();
    let request = effects
        .iter()
        .find_map(|e| match e {
            Effect::Maintain { request, target: actual, provider: p, install: Some(syntra_core::maintenance::Operation::Update(ticket)) } if *p == provider && *actual == target && ticket.latest == "0.180.0" => Some(*request),
            _ => None,
        })
        .unwrap();
    let installing = &a.update_cards()[0];
    assert_eq!(installing.id, card.id);
    assert!(installing.actions.is_empty());
    assert!(!format!("{installing:?}").contains("/secret-prefix"));
    let report = Report { executable: "demo".into(), installed: Some("0.180.0".into()), latest: Some("0.180.0".into()), method: Method::Npm, channel: Some("latest".into()), issue: None, ticket: None };
    a.update(Update::Maintenance { request, result: Ok(Box::new(report)) });
    apply_all(&mut a);
    let complete = a.update_cards();
    assert_eq!(complete.len(), 1);
    assert_eq!(complete[0].id, card.id);
    assert_eq!(complete[0].severity, Level::Success);
    assert!(complete[0].progress.is_none());
}

#[test]
fn closing_during_download_does_not_cancel_or_hide_settings_status() {
    let provider = ProviderKind::Codex;
    let mut a = configured(provider, &Target::Local);
    let request = begin_update(&mut a, &Target::Local);
    frame(&mut a, 1280.);
    a.notice_action(&Subject::Provider(request), Op::Close);
    assert!(a.update_cards().is_empty());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::CancelNpmDownload(_))));
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Providers);
    a.setting(Setting::Inspect(provider));
    frame(&mut a, 1280.);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|row| row.action == Action::Setting(Setting::CancelDownload(request))));
}

#[test]
fn cancellation_reenables_the_offer_and_failure_retries_a_fresh_check() {
    let provider = ProviderKind::Codex;
    let mut a = configured(provider, &Target::Local);
    let first = begin_update(&mut a, &Target::Local);
    frame(&mut a, 1280.);
    a.notice_action(&Subject::Provider(first), Op::Cancel(first));
    assert!(matches!(a.take_effects().as_slice(), [Effect::CancelNpmDownload(id)] if *id == first));
    let offer = a.provider_templates().remove(0);
    assert!(a.update_cards()[0].progress.is_none());
    frame(&mut a, 1280.);
    a.notice_action(&offer.subject, Op::Install);
    let effects = a.take_effects();
    let [Effect::DownloadNpm { request, .. }] = effects.as_slice() else { panic!("{effects:?}") };
    a.update(Update::Maintenance { request: *request, result: Err(crate::effect::MaintenanceFailure::Interrupted) });
    apply_all(&mut a);
    let card = &a.update_cards()[0];
    assert_eq!(card.severity, Level::Error);
    assert_eq!(card.actions.len(), 2);
    frame(&mut a, 1280.);
    a.notice_action(&Subject::Provider(*request), Op::Retry);
    let effects = a.take_effects();
    let [Effect::Maintain { request, install: None, .. }] = effects.as_slice() else { panic!("{effects:?}") };
    respond_version(&mut a, *request, "0.177.4", "0.180.0", Some(provider));
    assert_eq!(a.update_cards()[0].severity, Level::Info);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::DownloadNpm { .. })));
}

#[test]
fn a_mismatched_ticket_is_manual_and_cannot_update_another_installation() {
    let mut a = configured(ProviderKind::Codex, &Target::Local);
    let request = check(&mut a, ProviderKind::Codex, &Target::Local, Instant::now() + Duration::from_secs(8));
    respond_version(&mut a, request, "0.177.4", "0.180.0", Some(ProviderKind::Claude));
    let cards = a.update_cards();
    let card = &cards[0];
    assert_eq!(card.actions.last().unwrap().action, Action::UpdateNotice(Subject::Provider(request), Op::Review));
    assert!(card.body.is_none());
    assert!(!card.title.contains("app-server"));
    a.notice_action(&Subject::Provider(request), Op::Install);
    assert!(a.take_effects().is_empty());
}

#[test]
fn native_update_only_reports_success_for_the_verified_target_version() {
    let provider = ProviderKind::Claude;
    let mut a = configured(provider, &Target::Local);
    let initial = check(&mut a, provider, &Target::Local, Instant::now() + Duration::from_secs(8));
    let ticket = Ticket { executable: "demo".into(), provider, installed: "2.1.347".into(), latest: "2.1.352".into(), method: Method::Native, channel: "stable".into() };
    let mut report = Report { executable: ticket.executable.clone(), installed: Some(ticket.installed.clone()), latest: Some(ticket.latest.clone()), method: ticket.method, channel: Some(ticket.channel.clone()), issue: None, ticket: Some(ticket.clone()) };
    a.update(Update::Maintenance { request: initial, result: Ok(Box::new(report.clone())) });
    apply_all(&mut a);
    frame(&mut a, 1280.);
    a.take_effects();
    a.notice_action(&Subject::Provider(initial), Op::Install);
    let effects = a.take_effects();
    let [Effect::Maintain { request, target: Target::Local, install: Some(syntra_core::maintenance::Operation::Update(confirmed)), .. }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!(**confirmed, ticket);
    let progress = &a.update_cards()[0];
    assert!(progress.actions.is_empty());
    assert_eq!(progress.progress, Some(Progress::Indeterminate));
    report.ticket = None;
    a.update(Update::Maintenance { request: *request, result: Ok(Box::new(report)) });
    apply_all(&mut a);
    frame(&mut a, 1280.);
    let failed = &a.update_cards()[0];
    assert_eq!(failed.id, progress.id);
    assert_eq!(failed.severity, Level::Error);
    a.notice_action(&Subject::Provider(*request), Op::Review);
    assert_eq!(a.popup.as_ref().unwrap().kind, Panel::Settings);
}

#[test]
fn multiple_distinct_products_share_one_template_and_keep_independent_actions() {
    let mut a = configured(ProviderKind::Claude, &Target::Local);
    a.settings.codex = true;
    a.update(Update::Setup { provider: ProviderKind::Codex, target: Target::Local, login: None, setup: model_setup("model") });
    apply_all(&mut a);
    a.take_effects();
    let now = Instant::now() + Duration::from_secs(8);
    let claude = check(&mut a, ProviderKind::Claude, &Target::Local, now);
    respond_version(&mut a, claude, "2.1.347", "2.1.355", None);
    let codex = check(&mut a, ProviderKind::Codex, &Target::Local, now);
    respond_version(&mut a, codex, "0.177.4", "0.180.0", None);
    respond_version(&mut a, codex, "0.177.4", "0.180.0", None);
    a.update_status(Status { phase: Phase::Available, release: Some(Release { version: "2.0.0".into(), notes: String::new() }), ..Status::default() });
    let cards = a.update_cards();
    assert_eq!(cards.len(), 3);
    assert!(cards.iter().all(|card| card.category == notification::Category::Update));
    assert_ne!(cards[1].id, cards[2].id);
    a.resolve_provider_offer(codex, Op::Later);
    assert_eq!(a.update_cards().len(), 2);
    assert_eq!(first_offer(&a).unwrap().0, ProviderKind::Claude);
}

#[test]
fn dismissed_failure_and_repeated_incompatibility_respect_the_next_scheduled_check() {
    let provider = ProviderKind::Codex;
    for failed in [false, true] {
        let mut a = configured(provider, &Target::Local);
        let incompatible = || Update::Setup { provider, target: Target::Local, login: None, setup: ProviderSetup::Incompatible { reason: "protocol".into() } };
        if failed {
            let request = begin_update(&mut a, &Target::Local);
            a.update(Update::Maintenance { request, result: Err(crate::effect::MaintenanceFailure::Interrupted) });
            apply_all(&mut a);
            frame(&mut a, 1280.);
            a.notice_action(&Subject::Provider(request), Op::Close);
        } else {
            a.update(incompatible());
            apply_all(&mut a);
            a.take_effects();
            let request = check(&mut a, provider, &Target::Local, Instant::now() + Duration::from_secs(8));
            respond_version(&mut a, request, "0.1.0", "0.180.0", None);
            frame(&mut a, 1280.);
            a.notice_action(&Subject::Provider(request), Op::Later);
            a.update(incompatible());
            apply_all(&mut a);
        }
        assert!(first_offer(&a).is_none());
        a.take_effects();
        a.provider_update_tick(Instant::now() + Duration::from_secs(60));
        assert!(a.take_effects().is_empty());
        let again = check(&mut a, provider, &Target::Local, Instant::now() + Duration::from_secs(86420));
        respond_version(&mut a, again, "0.177.4", "0.180.0", Some(provider));
        assert_eq!(a.update_cards()[0].severity, Level::Info);
    }
}

#[test]
fn losing_a_target_invalidates_pending_downloads_even_after_reconnect() {
    let mut a = configured(ProviderKind::Codex, &Target::Local);
    let request = begin_update(&mut a, &Target::Local);
    a.update(Update::Host { target: Target::Local, status: HostStatus::Lost { reason: "offline".into() } });
    a.update(Update::Host { target: Target::Local, status: ready() });
    a.update(Update::NpmDownloaded { request, prefix: "expired".into() });
    apply_all(&mut a);
    let effects = a.take_effects();
    assert!(effects.iter().any(|e| matches!(e, Effect::CancelNpmDownload(id) if *id == request)));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Maintain { install: Some(_), .. })));
    assert!(a.settings.npm_repairs.is_empty());
}

#[test]
fn re_enabling_a_provider_never_resumes_a_stale_download() {
    let provider = ProviderKind::Codex;
    let mut a = configured(provider, &Target::Local);
    let request = begin_update(&mut a, &Target::Local);
    a.setting(Setting::Provider(provider));
    assert!(!a.settings.enabled(provider));
    a.setting(Setting::Provider(provider));
    assert!(a.settings.enabled(provider));
    a.update(Update::NpmDownloaded { request, prefix: "expired".into() });
    apply_all(&mut a);
    let effects = a.take_effects();
    assert!(effects.contains(&Effect::CancelNpmDownload(request)));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Maintain { install: Some(_), .. })));
    assert!(a.settings.npm_repairs.is_empty());
}
