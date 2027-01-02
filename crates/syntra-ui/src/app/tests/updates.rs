use super::*;
use preferences::Page;
use syntra_core::update::{Failure, Obstacle, Phase, Release, Request as UpdateRequest, Status};

fn about(a: &mut App, phase: Phase) {
    a.show(Panel::Settings, Rect::default());
    a.category(Page::About);
    a.update_status(Status { managed: false, obstacle: None, checked: Some(0), phase, release: Some(Release { version: "1.0.0".into(), notes: "Release details".into() }) });
}

fn request(a: &mut App, r: UpdateRequest) -> Vec<Effect> {
    a.setting(Setting::Update(r));
    a.take_effects()
}

#[test]
fn old_preferences_default_to_checks_and_opt_out_round_trips() {
    let v: Settings = serde_json::from_str("{}").unwrap();
    assert!(v.auto_updates);
    let mut a = scene(0);
    about(&mut a, Phase::Idle);
    assert!(a.auto_updates());
    a.setting(Setting::AutoUpdates);
    assert!(!a.auto_updates());
    let saved = a.take_effects();
    let Effect::SaveSettings(saved) = saved.last().unwrap() else { panic!() };
    let restored: Settings = serde_json::from_slice(&serde_json::to_vec(saved).unwrap()).unwrap();
    assert!(!restored.auto_updates);
    assert!(matches!(request(&mut a, UpdateRequest::Check).as_slice(), [Effect::Update(UpdateRequest::Check)]));
}

#[test]
fn managed_checks_show_release_notes_and_forbid_replacement() {
    let mut a = scene(0);
    about(&mut a, Phase::Available);
    a.updates.managed = true;
    frame(&mut a, 1200.);
    assert!(!a.auto_updates());
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Release notes" && n.help.as_deref() == Some("Release details")));
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|i| i.action == Action::Setting(Setting::AutoUpdates)));
    a.take_effects();
    a.setting(Setting::AutoUpdates);
    assert!(request(&mut a, UpdateRequest::Download).is_empty());
    assert!(matches!(request(&mut a, UpdateRequest::Check).as_slice(), [Effect::Update(UpdateRequest::Check)]));
    a.updates.phase = Phase::Ready;
    assert!(request(&mut a, UpdateRequest::Restart).is_empty());
}

#[test]
fn progress_and_dates_render_in_both_languages_and_at_multiple_scales() {
    for (ru, k, w) in [(true, 1., 1200.), (false, 1.25, 1200.), (true, 1.5, 500.), (false, 2., 480.)] {
        let mut a = App::new(ru);
        a.settings.language = Language::System;
        about(&mut a, Phase::Downloading { received: 3_000_000, total: 8_000_000 });
        a.set_zone(crate::zone::Zone::fixed(3 * 60 * 60 * 1000));
        let mut gfx = Gfx::new(TestText, 1024);
        a.frame(&mut gfx, FrameInfo { scale: k, ..info(w * k, 850. * k) });
        let popup = a.popup.as_mut().unwrap();
        popup.selected = popup.entries.iter().position(|row| row.action == Action::Setting(Setting::Update(UpdateRequest::Cancel))).unwrap();
        popup.reveal = true;
        a.frame(&mut gfx, FrameInfo { scale: k, ..info(w * k, 850. * k) });
        let progress = a.surface.tree.nodes.iter().find(|n| n.role == Role::ProgressBar).unwrap();
        assert_eq!(progress.value.as_deref(), Some(if ru { "37% · 3,0 / 8,0 МБ" } else { "37% · 3.0 / 8.0 MB" }));
        assert!(progress.bounds.right() <= w * k);
        assert!(a.surface.tree.nodes.iter().any(|n| n.help.as_deref().is_some_and(|s| s.contains(if ru { "01.01.1970 · 03:00" } else { "1970-01-01 · 03:00" }))));
        button(&a, &Action::Setting(Setting::Update(UpdateRequest::Cancel)));
        a.take_effects();
        assert!(request(&mut a, UpdateRequest::Download).is_empty());
        assert!(matches!(request(&mut a, UpdateRequest::Cancel).as_slice(), [Effect::Update(UpdateRequest::Cancel)]));
    }
}

#[test]
fn long_notes_page_on_character_boundaries_and_reset_for_new_release() {
    let mut a = scene(0);
    about(&mut a, Phase::Available);
    let mut status = a.updates.clone();
    status.release.as_mut().unwrap().notes = format!("{}\n{}", "я".repeat(650), "Заметка\n".repeat(14));
    a.update_status(status);
    frame(&mut a, 1200.);
    let notes = |a: &App| a.popup.as_ref().unwrap().entries.iter().find(|i| i.name == "Release notes").unwrap().clone();
    assert_eq!(notes(&a).detail, "я".repeat(640));
    let mut pages = 0;
    loop {
        let Action::Setting(Setting::Notes(offset)) = notes(&a).action else { panic!() };
        a.setting(Setting::Notes(offset));
        frame(&mut a, 1200.);
        pages += 1;
        if offset == 0 {
            break;
        }
        assert!(pages < 5);
    }
    assert_eq!(pages, 3);
    assert_eq!(notes(&a).detail, "я".repeat(640));
    a.setting(Setting::Notes(1280));
    a.update_status(Status { phase: Phase::Available, release: Some(Release { version: "1.0.1".into(), notes: "New content".into() }), ..Default::default() });
    frame(&mut a, 1200.);
    assert_eq!(notes(&a).detail, "New content");
    assert_eq!(notes(&a).action, Action::Disabled);
}

#[test]
fn invalid_actions_rejected_and_retry_checks_again() {
    let mut a = scene(0);
    about(&mut a, Phase::Available);
    a.setting(Setting::Update(UpdateRequest::Download));
    assert!(matches!(request(&mut a, UpdateRequest::Download).as_slice(), [Effect::Update(UpdateRequest::Download)]));
    for phase in [Phase::Checking, Phase::Verifying] {
        a.updates.phase = phase;
        for r in [UpdateRequest::Check, UpdateRequest::Cancel, UpdateRequest::Download, UpdateRequest::Restart] {
            assert!(request(&mut a, r).is_empty());
        }
    }
    for failure in [Failure::Signature, Failure::Verifier, Failure::Network, Failure::Invalid, Failure::Unsupported, Failure::Io, Failure::Busy, Failure::Restart, Failure::Processes, Failure::Output] {
        a.updates.phase = Phase::Failed(failure);
        assert!(request(&mut a, UpdateRequest::Restart).is_empty());
        assert!(matches!(request(&mut a, UpdateRequest::Check).as_slice(), [Effect::Update(UpdateRequest::Check)]));
    }
}

#[test]
fn restart_defers_for_agents_hidden_chats_and_unsaved_editors() {
    let mut active = scene(1);
    about(&mut active, Phase::Ready);
    assert!(active.update_busy());
    assert!(request(&mut active, UpdateRequest::Restart).is_empty());
    for c in active.chats.values_mut() {
        c.status = SessionStatus::default();
    }
    assert!(active.update_busy());
    let mut a = scene(0);
    assert!(!a.update_busy());
    let id = a.current().unwrap();
    let other = *a.chats.keys().find(|&&k| k != id).unwrap();
    a.chats.get_mut(&other).unwrap().outbox.state.busy = true;
    assert!(a.update_busy());
    a.chats.get_mut(&other).unwrap().outbox.state.busy = false;
    assert!(a.open_side(id, ""));
    let side = a.sides.get_mut(&id).unwrap();
    side.editor.insert("pending", false);
    side.visible = false;
    assert!(a.update_busy());
    a.sides.clear();
    let c = a.chats.get_mut(&id).unwrap();
    c.editor.preedit = Preedit { text: "你".into(), cursor: None };
    assert!(a.update_busy());
    about(&mut a, Phase::Deferred);
    assert!(!request(&mut a, UpdateRequest::Restart).iter().any(|e| matches!(e, Effect::Update(_))));
}

#[test]
fn a_planned_wakeup_keeps_the_app_running_only_while_the_chat_is_connected() {
    let mut a = scene(1);
    for c in a.chats.values_mut() {
        *c = Chat::stored(StoredSession { meta: c.meta.clone(), revision: c.revision, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() });
    }
    assert!(!a.has_managed_work());
    let id = a.current().unwrap();
    let c = a.chats.get_mut(&id).unwrap();
    c.status.wakeup_ms = Some(900_000);
    assert!(!a.has_managed_work());
    a.chats.get_mut(&id).unwrap().status.connection = Some(ConnectionId(4));
    assert!(a.has_managed_work());
}

#[test]
fn restart_persists_unassigned_drafts_in_layout_even_on_retry() {
    let mut a = App::new(false);
    a.update(Update::Loaded(Box::default()));
    a.drain();
    a.take_effects();
    let tab = a.active().unwrap();
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    assert!(chat.meta.root.path.is_empty());
    chat.editor.insert("no project", false);
    about(&mut a, Phase::Ready);
    for phase in [Phase::Ready, Phase::Failed(Failure::Save)] {
        a.updates.phase = phase;
        assert!(!a.update_busy());
        let mut effects = request(&mut a, UpdateRequest::Restart);
        assert!(!effects.iter().any(|e| matches!(e, Effect::OpenSession { .. } | Effect::SaveDraft { .. } | Effect::Submit(_))));
        let [.., Effect::SaveLayout(layout), Effect::SaveSettings(_), Effect::Update(UpdateRequest::Restart)] = effects.as_mut_slice() else { panic!() };
        let drafts = layout.take_drafts();
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].tab, tab);
        assert_eq!(drafts[0].draft.text, "no project");
    }
}

#[test]
fn restart_saves_drafts_layout_and_preferences_before_preflight_and_retries_failed_writes() {
    let mut a = scene(0);
    about(&mut a, Phase::Ready);
    let id = a.chats.values().find(|c| c.persisted).unwrap().meta.id;
    a.chats.get_mut(&id).unwrap().editor.insert("draft", false);
    for phase in [Phase::Ready, Phase::Failed(Failure::Save)] {
        a.updates.phase = phase;
        assert!(!a.update_busy());
        let effects = request(&mut a, UpdateRequest::Restart);
        assert!(effects.iter().any(|e| matches!(e,Effect::SaveDraft {session,draft} if *session==id && draft.text=="draft")));
        assert!(matches!(effects.as_slice(), [.., Effect::SaveLayout(_), Effect::SaveSettings(_), Effect::Update(UpdateRequest::Restart)]));
        assert!(a.chats[&id].editor.due.is_none());
    }
}

#[test]
fn updater_restores_workspace_once_without_changing_user_preference() {
    let mut app = App::new(false);
    let mut layout = Layout::new();
    let pane = layout.focused();
    layout.open_tab(pane, 0).unwrap();
    layout.open_tab(pane, 1).unwrap();
    let snap = Snapshot { settings: Settings { restore_workspace: false, ..Default::default() }, layout: Some(layout), ..Default::default() };
    app.restore_after_update();
    app.update(Update::Loaded(Box::new(snap.clone())));
    app.drain();
    assert_eq!(app.layout.pane(pane).unwrap().tabs.len(), 2);
    assert!(!app.settings.restore_workspace);
    app.update(Update::Loaded(Box::new(snap)));
    app.drain();
    assert_ne!(app.layout.focused(), pane);
}

#[test]
fn unsafe_folders_explain_the_problem_instead_of_naming_a_package_manager() {
    for russian in [false, true] {
        let mut a = App::new(russian);
        a.settings.language = Language::System;
        about(&mut a, Phase::Idle);
        a.updates.release = None;
        a.updates.managed = true;
        let about_rows = |a: &mut App| {
            frame(a, 1200.);
            a.popup.as_ref().unwrap().entries.iter().map(|row| format!("{} {}", row.name, row.detail)).collect::<Vec<_>>().join("\n")
        };
        let packaged = about_rows(&mut a);
        a.updates.obstacle = Some(Obstacle::Permissions("/home/me/it's/bin".into()));
        let shared = about_rows(&mut a);
        assert!(shared.contains(r"chmod go-w,ug-s '/home/me/it'\''s/bin'"), "{shared}");
        a.updates.obstacle = Some(Obstacle::SpecialBits("/home/me/.local/bin".into()));
        let special = about_rows(&mut a);
        assert!(special.contains("setgid") && special.contains("chmod go-w,ug-s '/home/me/.local/bin'"));
        assert!(!special.contains(if russian { "другие пользователи" } else { "Other users" }));
        a.updates.obstacle = Some(Obstacle::Owner("/home/me/.local/bin".into()));
        let owned = about_rows(&mut a);
        assert!(owned.contains("/home/me/.local/bin") && !owned.contains("chmod"));
        let manager = if russian { "пакетный менеджер" } else { "package manager" };
        assert!(packaged.contains(manager) && !shared.contains(manager) && !owned.contains(manager));
        assert!(!a.auto_updates());
        assert!(request(&mut a, UpdateRequest::Download).is_empty());
    }
}

#[test]
fn a_manually_replaced_build_offers_only_to_finish_the_previous_update() {
    let mut a = scene(0);
    about(&mut a, Phase::Idle);
    assert!(request(&mut a, UpdateRequest::Settle).is_empty());
    a.updates.obstacle = Some(Obstacle::Replaced("C:/Apps/syntra.exe".into()));
    for phase in [Phase::Idle, Phase::Failed(Failure::Busy)] {
        a.updates.phase = phase;
        frame(&mut a, 1200.);
        let row = a.popup.as_ref().unwrap().entries.iter().find(|i| i.action == Action::Setting(Setting::Update(UpdateRequest::Settle))).unwrap().clone();
        assert!(row.detail.contains("C:/Apps/syntra.exe"));
        assert_eq!(row.detail.contains("Another Syntra window is busy"), phase != Phase::Idle);
        a.take_effects();
        for refused in [UpdateRequest::Check, UpdateRequest::Download, UpdateRequest::Restart] {
            assert!(request(&mut a, refused).is_empty());
        }
        assert!(matches!(request(&mut a, UpdateRequest::Settle).as_slice(), [Effect::Update(UpdateRequest::Settle)]));
    }
}

#[test]
fn a_save_failure_reported_after_reopening_allows_another_check() {
    let mut a = scene(0);
    about(&mut a, Phase::Failed(Failure::Save));
    a.updates.release = None;
    assert!(!a.update_available());
    assert!(request(&mut a, UpdateRequest::Restart).is_empty());
    assert!(matches!(request(&mut a, UpdateRequest::Check).as_slice(), [Effect::Update(UpdateRequest::Check)]));
}

#[test]
fn a_long_startup_message_wraps_inside_the_window() {
    let message = "Install the latest version of Syntra. ".repeat(6) + "\nC:/Users/somebody/AppData/Local/Syntra";
    for width in [480., 1200.] {
        let mut a = App::new(false);
        let mut gfx = Gfx::new(TestText, 1024);
        a.hold(Some(String::new()));
        a.frame(&mut gfx, info(width, 800.));
        let empty = gfx.dl.instances.len();
        a.hold(Some(message.clone()));
        a.frame(&mut gfx, info(width, 800.));
        let text = &gfx.dl.instances[empty..];
        assert!(!text.is_empty());
        assert!(text.iter().all(|glyph| glyph.rect[0] >= 0. && glyph.rect[0] + glyph.rect[2] <= width));
        assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Alert && n.name == message));
    }
}

#[test]
fn obstacle_paths_are_drawn_completely_in_a_narrow_window() {
    let path = |tail: &str| format!("/home/somebody/{}/bin/syntra{tail}", "applications/portable".repeat(5));
    for russian in [false, true] {
        for obstacle in [Obstacle::Replaced as fn(String) -> Obstacle, Obstacle::Permissions, Obstacle::SpecialBits, Obstacle::Owner] {
            let glyphs = |tail: &str| {
                let mut a = App::new(russian);
                a.settings.language = Language::System;
                about(&mut a, Phase::Idle);
                a.updates.release = None;
                a.updates.obstacle = Some(obstacle(path(tail)));
                let mut gfx = Gfx::new(TestText, 1024);
                a.frame(&mut gfx, info(740., 1400.));
                a.popup.as_mut().unwrap().scroll.jump(10_000.);
                a.frame(&mut gfx, info(740., 1400.));
                gfx.dl.instances.len()
            };
            assert_eq!(glyphs("abc"), glyphs("") + 3);
        }
    }
}

#[test]
fn pipeline_watcher_defers_until_finished_and_countdown_can_be_cancelled() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut watcher = worker("run-123", "Pipeline #123", WorkerKind::Task, None);
    watcher.can_stop = false;
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(vec![watcher.clone()]);
    about(&mut a, Phase::Ready);
    frame(&mut a, 1280.);
    assert!(a.popup.as_ref().unwrap().entries.iter().any(|i| i.name.contains("Pipeline #123") && i.name.contains("run-123")));
    a.take_effects();
    assert!(request(&mut a, UpdateRequest::StopAndUpdate).is_empty());
    assert!(matches!(request(&mut a, UpdateRequest::WhenSafe).as_slice(), [Effect::Update(UpdateRequest::WhenSafe)]));
    a.updates.phase = Phase::Scheduled;
    let now = Instant::now();
    assert!(a.update_countdown(now, true).is_none());
    watcher.status = WorkerStatus::Completed;
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(vec![watcher]);
    assert!(a.update_countdown(now, false).is_none());
    assert!(a.update_countdown(now, true).is_some());
    assert!(a.cancel_update_timer());
    assert!(matches!(a.take_effects().as_slice(), [Effect::Update(UpdateRequest::CancelPlan)]));
    assert!(a.update_countdown(now + Duration::from_secs(10), true).is_none());
    assert!(a.take_effects().is_empty());
    a.updates.phase = Phase::Scheduled;
    assert!(a.update_countdown(now, true).is_some());
    assert!(a.update_countdown(now + Duration::from_secs(10), true).is_none());
    assert!(matches!(a.take_effects().as_slice(), [.., Effect::SaveLayout(_), Effect::SaveSettings(_), Effect::Update(UpdateRequest::Restart)]));
}

#[test]
fn update_stop_confirmation_is_bound_to_the_exact_worker_run_and_connection() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let chat = a.chats.get_mut(&id).unwrap();
    let connection = chat.status.connection.unwrap();
    let mut watcher = worker("pipeline", "Pipeline", WorkerKind::Task, None);
    chat.workers = Workers::restore(vec![watcher.clone()]);
    chat.status.turn = None;
    about(&mut a, Phase::Ready);
    a.take_effects();
    assert!(request(&mut a, UpdateRequest::StopAndUpdate).is_empty());
    watcher.run += 1;
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(vec![watcher.clone()]);
    assert!(request(&mut a, UpdateRequest::ConfirmStop).is_empty());
    assert!(request(&mut a, UpdateRequest::KeepRunning).is_empty());
    assert!(request(&mut a, UpdateRequest::StopAndUpdate).is_empty());
    let effects = request(&mut a, UpdateRequest::ConfirmStop);
    assert!(
        matches!(effects.as_slice(), [Effect::Agent(CommandEnvelope { session, connection: c, command: AgentCommand::StopWorkers { confirmed, .. } }), Effect::Update(UpdateRequest::WhenSafe)] if *session == id && *c == connection && confirmed[0].run == watcher.run)
    );
}

#[test]
fn retry_preserves_verified_offer_and_skips_another_check() {
    for step in [syntra_core::update::Step::Verify, syntra_core::update::Step::Prepare] {
        let mut a = scene(0);
        about(&mut a, Phase::Retry(step, Failure::Io));
        a.take_effects();
        assert!(request(&mut a, UpdateRequest::Check).is_empty());
        assert!(matches!(request(&mut a, UpdateRequest::Download).as_slice(), [Effect::Update(UpdateRequest::Download)]));
    }
}

#[test]
fn about_links_stay_in_settings_and_failed_launch_offers_exact_copy() {
    use preferences::Destination;
    for width in [820., 1440.] {
        let mut a = scene(0);
        about(&mut a, Phase::Idle);
        let mut cx = Window::default();
        frame(&mut a, width);
        let rows = &a.popup.as_ref().unwrap().entries;
        assert_eq!(rows.iter().filter(|r| matches!(r.action, Action::Setting(Setting::Update(UpdateRequest::Check)))).count(), 1);
        assert!(rows.iter().all(|r| !matches!(r.name.as_str(), "Application details" | "Session privacy" | "Graphics")));
        let issue = Action::About(Destination::Issue, false);
        a.run(issue.clone(), button(&a, &issue), &mut cx);
        frame(&mut a, width);
        let copy = Action::About(Destination::Issue, true);
        a.run(copy.clone(), button(&a, &copy), &mut cx);
        assert!(cx.copied.starts_with("https://github.com/brano-san/syntra/issues/new?body=Syntra"));
        assert!(!cx.copied.contains("Orchard"));
        assert!(a.popup.is_some());
    }
}

#[test]
fn hiding_without_paint_restarts_the_full_countdown_on_explicit_return() {
    for visibility in [Some(Event::Focus(false)), Some(Event::Visible(false)), None] {
        let mut a = scene(0);
        about(&mut a, Phase::Scheduled);
        let mut cx = Window::default();
        let now = Instant::now();
        a.take_effects();
        assert!(a.update_countdown(now, true).is_some());
        assert!(a.restart_countdown_active());
        assert_eq!(a.update_notice.countdown, Some(10));
        assert!(matches!(a.update_cards()[0].dismiss, notification::Dismiss::Locked));
        if let Some(event) = visibility {
            a.event(event, &mut cx);
        } else {
            a.detach_window(&cx);
        }
        assert!(!a.restart_countdown_active());
        assert_eq!(a.updates.phase, Phase::Scheduled);
        let returned = now + Duration::from_secs(60);
        a.event(Event::Visible(true), &mut cx);
        a.event(Event::Focus(true), &mut cx);
        assert!(a.update_countdown(returned, true).is_some());
        assert!(a.update_countdown(returned + Duration::from_secs(9), true).is_some());
        assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Update(_))));
        assert!(a.update_countdown(returned + Duration::from_secs(10), true).is_none());
        assert!(matches!(a.take_effects().last(), Some(Effect::Update(UpdateRequest::Restart))));
    }
}

fn notice_status(version: &str, phase: Phase) -> Status {
    Status { phase, release: Some(Release { version: version.into(), notes: (0..100).map(|i| format!("- Item {i}\n")).collect() }), ..Status::default() }
}

#[test]
fn startup_offer_is_nonmodal_opt_in_and_dismissed_per_version() {
    use update_notice::Op;
    let mut a = scene(0);
    let mut cx = Window::default();
    let focused = a.current();
    a.settings.reduce_motion = true;
    let mut offer = notice_status("1.0.0", Phase::Available);
    a.settings.auto_updates = false;
    a.update_status(offer.clone());
    frame(&mut a, 1200.);
    assert!(a.notification_host.bounds().is_none());
    a.settings.auto_updates = true;
    offer.managed = true;
    a.update_status(offer.clone());
    frame(&mut a, 1200.);
    assert!(a.notification_host.bounds().is_none());
    offer.managed = false;
    a.show(Panel::Settings, Rect::default());
    a.update_status(offer.clone());
    frame(&mut a, 1200.);
    assert!(a.notification_host.bounds().is_none());
    a.popup = None;
    frame(&mut a, 1200.);
    assert!(a.notification_host.bounds().is_some());
    assert_eq!(a.current(), focused);
    let later = Action::UpdateNotice(update_notice::Subject::Syntra("1.0.0".into()), Op::Later);
    let rect = button(&a, &later);
    drag(&mut a, &mut cx, later.clone(), rect.x + 3., rect.y + 4., None);
    a.update_status(offer);
    frame(&mut a, 1200.);
    assert!(a.notification_host.bounds().is_none());
    assert!(a.update_available());
    let mut next = notice_status("1.0.0", Phase::Available);
    next.checked = Some(86400);
    a.update_status(next);
    frame(&mut a, 1200.);
    assert!(a.notification_host.bounds().is_some());
    a.update_status(notice_status("1.1.0", Phase::Available));
    frame(&mut a, 1200.);
    assert!(a.notification_host.bounds().is_some());
    a.run(later, Rect::default(), &mut cx);
    frame(&mut a, 1200.);
    assert!(a.notification_host.bounds().is_some());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Update(_))));
}

#[test]
fn update_notice_opens_verified_notes_and_only_runs_the_current_version_action() {
    use update_notice::Op;
    let mut a = scene(0);
    let mut cx = Window::default();
    a.settings.reduce_motion = true;
    a.update_status(notice_status("1.0.0", Phase::Available));
    let op = |op| Action::UpdateNotice(update_notice::Subject::Syntra("1.0.0".into()), op);
    frame(&mut a, 1200.);
    let action = op(Op::Notes);
    let rect = button(&a, &action);
    a.take_effects();
    drag(&mut a, &mut cx, action, rect.x + 5., rect.y + 6., None);
    assert!(matches!(a.take_effects().as_slice(), [Effect::OpenUrl { url }] if url == "https://github.com/brano-san/syntra/releases/tag/v1.0.0"));
    let install = op(Op::Run(UpdateRequest::Install));
    let rect = button(&a, &install);
    drag(&mut a, &mut cx, install.clone(), rect.x + 4., rect.y + 3., None);
    a.run(install.clone(), rect, &mut cx);
    assert!(matches!(a.take_effects().as_slice(), [Effect::Update(UpdateRequest::Install)]));
    a.update_status(notice_status("1.0.0", Phase::Downloading { received: 1, total: 4 }));
    frame(&mut a, 1200.);
    a.run(install.clone(), rect, &mut cx);
    assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::ProgressBar && n.value.as_ref().is_some_and(|s| s.contains("25%"))));
    a.run(op(Op::Run(UpdateRequest::Cancel)), rect, &mut cx);
    assert!(matches!(a.take_effects().as_slice(), [Effect::Update(UpdateRequest::Cancel)]));
    a.update_status(notice_status("1.1.0", Phase::Available));
    frame(&mut a, 1200.);
    a.run(install, rect, &mut cx);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Update(_))));
}

#[test]
fn staged_notice_preserves_running_jobs_and_retry_stages() {
    use update_notice::Op;
    use syntra_core::update::Step;
    let mut a = scene(1);
    let mut cx = Window::default();
    a.settings.reduce_motion = true;
    for (phase, expected) in [(Phase::Retry(Step::Verify, Failure::Verifier), UpdateRequest::Download), (Phase::Ready, UpdateRequest::WhenSafe), (Phase::Scheduled, UpdateRequest::CancelPlan)] {
        a.update_status(notice_status("1.0.0", phase));
        frame(&mut a, 1200.);
        a.take_effects();
        let action = Action::UpdateNotice(update_notice::Subject::Syntra("1.0.0".into()), Op::Run(expected));
        let rect = button(&a, &action);
        a.run(action, rect, &mut cx);
        assert!(matches!(a.take_effects().as_slice(),[Effect::Update(req)] if *req==expected));
    }
}

#[test]
fn same_retry_error_unlocks_one_more_attempt_only_after_a_response() {
    let mut a = scene(0);
    let mut cx = Window::default();
    a.settings.reduce_motion = true;
    for _ in 0..2 {
        a.update_status(notice_status("1.0.0", Phase::Retry(syntra_core::update::Step::Download, Failure::Io)));
        frame(&mut a, 1200.);
        a.take_effects();
        let action = Action::UpdateNotice(update_notice::Subject::Syntra("1.0.0".into()), update_notice::Op::Run(UpdateRequest::Download));
        let rect = button(&a, &action);
        a.run(action.clone(), rect, &mut cx);
        assert!(matches!(a.take_effects().as_slice(), [Effect::Update(UpdateRequest::Download)]));
        a.run(action, rect, &mut cx);
        assert!(a.take_effects().is_empty());
    }
}

#[test]
fn restart_needs_a_full_visible_countdown_after_a_pointer_capture_or_tiny_window() {
    let mut a = scene(0);
    a.update_status(notice_status("1.0.0", Phase::Scheduled));
    a.take_effects();
    let now = Instant::now();
    assert!(a.update_countdown(now, true).is_some());
    a.capture = Some(Capture::OverlayButton(Box::new(Action::Disabled)));
    assert!(a.update_countdown(now + Duration::from_secs(11), true).is_none());
    a.capture = None;
    assert!(a.update_countdown(now + Duration::from_secs(12), true).is_some());
    a.frame(&mut Gfx::new(TestText, 1024), info(300., 95.));
    assert!(!a.restart_countdown_active());
    assert!(a.update_countdown(now + Duration::from_secs(25), true).is_some());
    assert_eq!(a.update_notice.countdown, Some(10));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Update(UpdateRequest::Restart))));
}
