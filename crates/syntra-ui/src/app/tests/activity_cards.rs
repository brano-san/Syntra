use super::*;
use navigation::{WorkGroup, WorkRow};
use syntra_core::records::UnreadResult;
use syntra_core::records::WorkingLimit;
use syntra_gfx::render::kind;

#[test]
fn results_survive_saving_a_hidden_chat_and_only_the_viewed_result_is_cleared() {
    let mut a = scene(1);
    let id = a.chats.values().find(|c| c.persisted && c.streams.is_empty()).unwrap().meta.id;
    let c = a.chats.get_mut(&id).unwrap();
    c.notice.status(&SessionStatus::default(), &SessionStatus { finished_turns: 1, last_outcome: Some(TurnOutcome::Completed), ..Default::default() }, Notifications::default());
    a.save_due(Instant::now(), true);
    let view = a
        .take_effects()
        .into_iter()
        .find_map(|e| match e {
            Effect::SaveView { session, view, .. } if session == id => Some(view),
            _ => None,
        })
        .unwrap();
    assert_eq!(view.unread_result, Some(UnreadResult::Completed));
    let view: ViewState = serde_json::from_slice(&serde_json::to_vec(&view).unwrap()).unwrap();
    let workers = Workers::restore(vec![worker("server", "Serve", WorkerKind::Task, None)]);
    let stored = StoredSession { meta: a.chats[&id].meta.clone(), revision: 1, blocks: 0, workers, draft: Default::default(), view };
    let c = Chat::stored(stored);
    assert_eq!(c.notice.mark(), Some(attention::Mark::Finished));
    assert_eq!(c.work_activity(), Activity::Quiet);
    assert_eq!(c.work_start(), None);
    assert_eq!(c.workers.active().tasks, 1);
    a.chats.insert(id, c);
    a.event(Event::Focus(true), &mut Window::default());
    frame(&mut a, 1280.);
    assert_eq!(a.chats[&id].notice.mark(), Some(attention::Mark::Finished));
    a.chats.get_mut(&id).unwrap().show(&mut a.effects);
    a.acknowledge(id);
    assert_eq!(a.chats[&id].notice.mark(), None);
    a.rebuild_sidebar();
    assert!(!a.navigation.working.contains(&id));
    a.save_due(Instant::now(), true);
    assert!(a.take_effects().iter().any(|e| matches!(e, Effect::SaveView {session, view, ..} if *session == id && view.unread_result.is_none())));
}

#[test]
fn card_sweep_changes_only_glyph_color_and_stops_for_attention() {
    let mut a = scene(1);
    let mut gfx = Gfx::new(TestText, 65536);
    let running = a.current().unwrap();
    let start = Instant::now();
    let draw = |a: &mut App, g: &mut Gfx<TestText>, ms| {
        a.frame(g, FrameInfo { now: start + Duration::from_millis(ms), focused: false, ..info(1280., 800.) });
        let r = button(a, &Action::Working(running));
        let op = Rect::new(r.x, r.y + r.h * 0.37, r.w, r.h * 0.24);
        g.dl.instances.iter().filter(|i| matches!(i.kind, kind::GLYPH | kind::LCD_GLYPH) && op.contains(i.rect[0], i.rect[1] + 0.5 * i.rect[3])).map(|i| (i.rect, i.color)).collect::<Vec<_>>()
    };
    let first = draw(&mut a, &mut gfx, 0);
    assert!(!first.is_empty());
    let mut changes = 0;
    for ms in (120..2100).step_by(120) {
        let next = draw(&mut a, &mut gfx, ms);
        assert!(first.iter().map(|g| g.0).eq(next.iter().map(|g| g.0)));
        changes += usize::from(first != next);
    }
    assert!(changes > 1);
    a.chats.get_mut(&running).unwrap().notice.fail();
    a.sidebar_dirty = true;
    let failed = draw(&mut a, &mut gfx, 2600);
    assert_eq!(failed, draw(&mut a, &mut gfx, 3300));
    assert_eq!(a.chats[&running].notice.mark(), Some(attention::Mark::Failed));
    a.settings.sidebar_open = false;
    draw_hidden(&mut a, &mut gfx, start + Duration::from_secs(4));
    assert!(a.navigation.cards.is_empty());
}

fn draw_hidden(a: &mut App, g: &mut Gfx<TestText>, now: Instant) {
    for offset in [0, 210] {
        a.frame(g, FrameInfo { now: now + Duration::from_millis(offset), ..info(1280., 800.) });
    }
}

#[test]
fn selector_focus_and_hover_are_distinct_and_backdrop_has_no_tooltip() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    let mut setup = model_setup("Demo");
    if let ProviderSetup::Ready { models, .. } = &mut setup {
        models[0].supports_fast = true;
    }
    a.setup.insert((ProviderKind::Codex, Target::Local, None), setup);
    a.choose(id, Choice::Model(ProviderKind::Codex, None));
    let mut cx = Window::default();
    let mut g = Gfx::new(TestText, 65536);
    let start = Instant::now();
    let draw = |a: &mut App, g: &mut Gfx<TestText>, ms| {
        a.frame(g, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 720.) });
    };
    draw(&mut a, &mut g, 0);
    let area = button(&a, &Action::Open(Panel::Select(id, Selector::Effort)));
    let point = |a: &mut App, cx: &mut Window, x, y| a.event(Event::MouseMove { x, y, mods: Mods::NONE }, cx);
    point(&mut a, &mut cx, area.x + 4., area.y + 4.);
    a.show(Panel::Select(id, Selector::Effort), area);
    assert!(a.hover_id.is_none());
    draw(&mut a, &mut g, 1);
    let fast = button(&a, &Action::Pick(id, Choice::Fast(true)));
    let colors = |g: &Gfx<TestText>| g.dl.instances.iter().filter(|i| i.rect == [fast.x, fast.y, fast.w, fast.h]).map(|i| i.color).collect::<Vec<_>>();
    let initial = colors(&g);
    point(&mut a, &mut cx, fast.x + 10., fast.y + 8.);
    draw(&mut a, &mut g, 20);
    draw(&mut a, &mut g, 140);
    let hot = colors(&g);
    assert_ne!(hot, initial);
    point(&mut a, &mut cx, fast.right() + 4., fast.y + 3.);
    draw(&mut a, &mut g, 145);
    draw(&mut a, &mut g, 165);
    assert_ne!(colors(&g), hot);
    draw(&mut a, &mut g, 245);
    assert_eq!(colors(&g), initial);
    let shadows = |g: &Gfx<TestText>| g.dl.instances.iter().filter(|i| i.kind == kind::SHADOW).count();
    let panels = shadows(&g);
    draw(&mut a, &mut g, 1200);
    assert_eq!(shadows(&g), panels);
    key(&mut a, &mut cx, Key::Tab, Mods::NONE);
    assert!(a.tabbed);
    a.event(Event::Visible(false), &mut cx);
    assert!(a.pointer.is_none() && a.hover_id.is_none());
}

#[test]
fn unavailable_fast_keeps_its_label_and_reason_but_never_appears_selected() {
    let mut a = scene(0);
    let id = a.current().unwrap();
    a.setup.insert((ProviderKind::Codex, Target::Local, None), model_setup("Demo"));
    a.choose(id, Choice::Model(ProviderKind::Codex, None));
    a.chats.get_mut(&id).unwrap().meta.settings.fast = true;
    frame(&mut a, 1280.);
    let r = button(&a, &Action::Open(Panel::Select(id, Selector::Effort)));
    a.show(Panel::Select(id, Selector::Effort), r);
    frame(&mut a, 1280.);
    let fast = a.surface.tree.nodes.iter().find(|n| n.role == Role::ToggleButton && n.name.contains("Fast")).unwrap();
    assert!(!fast.enabled);
    assert_eq!(fast.selected, Some(false));
    assert!(fast.help.as_ref().is_some_and(|s| s.contains("недоступен") || s.contains("unavailable")));
}

#[test]
fn working_cards_never_overlap_reserved_navigation_even_at_large_font_sizes() {
    let a = scene(3);
    let mut navigation = navigation::Navigation::default();
    navigation.refresh(&a.chats);
    for (heading, card) in [(24., 65.), (32., 94.), (52., 143.)] {
        for space in (0..720).step_by(7) {
            let rows = navigation.work_preview(space as f32, heading, card, None);
            let height = rows
                .iter()
                .map(|r| match r {
                    WorkRow::Heading(..) | WorkRow::More(_) => heading,
                    WorkRow::Chat(_) => card,
                })
                .sum::<f32>();
            assert!(height <= space as f32);
        }
    }
}

fn active_chats(count: usize) -> App {
    let mut a = scene(0);
    a.settings.reduce_motion = true;
    a.settings.language = Language::Russian;
    let mut meta = a.chats.values().next().unwrap().meta.clone();
    for index in 0..count {
        meta.id = SessionId::fresh();
        meta.title = format!("Job {index}");
        let workers = Workers::restore(vec![worker("agent", "Build", WorkerKind::Agent, None)]);
        let chat = Chat::stored(StoredSession { meta: meta.clone(), revision: 1, blocks: 0, workers, draft: Default::default(), view: Default::default() });
        a.chats.insert(meta.id, chat);
    }
    a.rebuild_sidebar();
    assert_eq!(a.navigation.working.len(), count);
    a
}

#[test]
fn working_cards_fill_the_measured_space_up_to_the_selected_limit() {
    for count in [0, 1, 3, 4, 6, 7, 12, 19] {
        let a = active_chats(count);
        for limit in WorkingLimit::OPTIONS {
            let visible = limit.maximum().unwrap_or(count).min(count);
            let rows = a.navigation.work_preview(1800., 26., 65., limit.maximum());
            assert_eq!(rows.len(), visible + usize::from(visible < count));
            for (row, expected) in rows.iter().zip(a.navigation.working.iter().take(visible)) {
                assert!(matches!(row, WorkRow::Chat(id) if id == expected));
            }
            if visible < count {
                assert!(matches!(rows.last(), Some(WorkRow::More(n)) if *n == count - visible));
            }
        }
    }
    let a = active_chats(7);
    let rows = a.navigation.work_preview(6. * 65. + 26., 26., 65., WorkingLimit::default().maximum());
    assert_eq!(rows.len(), 7);
    assert!(matches!(rows.last(), Some(WorkRow::More(1))));
    let rows = a.navigation.work_preview(6. * 65. + 25., 26., 65., None);
    assert_eq!(rows.len(), 6);
    assert!(matches!(rows.last(), Some(WorkRow::More(2))));
    let rows = a.navigation.work_preview(7. * 65., 26., 65., None);
    assert_eq!(rows.len(), 7);
    assert!(rows.iter().all(|row| matches!(row, WorkRow::Chat(_))));
}

#[test]
fn working_groups_respect_priority_folds_and_the_card_limit() {
    let mut a = active_chats(7);
    let failure = a.navigation.working[6];
    a.chats.get_mut(&failure).unwrap().notice.fail();
    a.rebuild_sidebar();
    let nav = &mut a.navigation;
    let rows = nav.work_preview(500., 26., 65., Some(1));
    assert!(matches!(&rows[..], [WorkRow::Heading(WorkGroup::Failed, 1), WorkRow::Chat(id), WorkRow::More(6)] if *id == failure));
    let rows = nav.work_preview(500., 26., 65., Some(2));
    assert!(matches!(&rows[..], [WorkRow::Heading(WorkGroup::Failed, 1), WorkRow::Chat(id), WorkRow::Heading(WorkGroup::Running, 6), WorkRow::Chat(_), WorkRow::More(5)] if *id == failure));
    nav.toggle_group(WorkGroup::Failed);
    let rows = nav.work_preview(500., 26., 65., Some(2));
    assert!(matches!(&rows[..], [WorkRow::Heading(WorkGroup::Failed, 1), WorkRow::Heading(WorkGroup::Running, 6), WorkRow::Chat(_), WorkRow::Chat(_), WorkRow::More(5)]));
    let rows = nav.work_preview(65. + 26., 26., 65., None);
    assert!(matches!(&rows[..], [WorkRow::Chat(id), WorkRow::More(6)] if *id != failure));
}

#[test]
fn working_header_options_and_more_are_distinct_from_project_and_footer_actions() {
    let mut a = active_chats(12);
    let mut gfx = Gfx::new(TestText, 65536);
    for scale in [1., 1.25, 2.] {
        for height in [400., 510., 800., 1200.] {
            a.frame(&mut gfx, FrameInfo { scale, ..info(1280. * scale, height * scale) });
            let fold = button(&a, &Action::FoldWorking);
            let options = button(&a, &Action::Open(Panel::WorkOptions));
            assert_eq!((options.w, options.h), (24. * scale, 24. * scale));
            assert_eq!(options.y + options.h * 0.5, fold.y + fold.h * 0.5);
            assert!(fold.right() <= options.x);
            let (projects, row) = a.navigation.sidebar_view;
            assert!(projects.h >= row && projects.bottom() < fold.y);
            let more = button(&a, &Action::Open(Panel::Working(0)));
            assert!(fold.bottom() <= more.y && more.bottom() <= button(&a, &Action::Stats(statistics::Op::Toggle)).y);
            assert!(more.bottom() < button(&a, &Action::Archive).y && button(&a, &Action::Open(Panel::Settings)).bottom() <= fold.y);
            let visible = a.navigation.work_lines.len();
            assert!(visible <= 6);
            if height == 1200. {
                assert_eq!(visible, 6);
            }
            let expected = navigation::more_chats(Lang(true), 12 - visible);
            assert!(a.surface.tree.nodes.iter().any(|node| node.name == expected));
        }
    }
    a.settings.working_open = false;
    frame(&mut a, 1280.);
    assert!(a.navigation.work_lines.is_empty());
    assert!(a.surface.actions.iter().any(|(_, action, _)| *action == Action::Open(Panel::WorkOptions)));
}

#[test]
fn more_row_keeps_the_hovered_cards_stable_during_a_priority_change() {
    let mut a = active_chats(4);
    a.settings.working_limit = WorkingLimit::Count(2);
    frame(&mut a, 1280.);
    let first = a.navigation.work_lines[0];
    let next = a.navigation.work_lines[1];
    let bounds = button(&a, &Action::Working(first));
    a.pointer = Some((bounds.x + 10., bounds.y + 10.));
    a.chats.get_mut(&next).unwrap().notice.fail();
    a.sidebar_dirty = true;
    frame(&mut a, 1280.);
    assert_eq!(a.navigation.working[0], next);
    assert_eq!(button(&a, &Action::Working(first)), bounds);
    a.pointer = None;
    frame(&mut a, 1280.);
    assert_eq!(button(&a, &Action::Working(next)), bounds);
}

#[test]
fn more_chats_uses_the_hidden_count_in_both_languages() {
    for (number, noun) in [(1, "чат"), (2, "чата"), (5, "чатов"), (11, "чатов"), (14, "чатов"), (21, "чат"), (102, "чата")] {
        assert_eq!(navigation::more_chats(Lang(true), number), format!("Ещё {number} {noun}"));
    }
    assert_eq!(navigation::more_chats(Lang(false), 1), "1 more chat");
    assert_eq!(navigation::more_chats(Lang(false), 2), "2 more chats");
}

#[test]
fn hovered_card_stays_in_place_when_status_groups_appear() {
    let mut a = active_chats(5);
    let mut gfx = Gfx::new(TestText, 65536);
    a.frame(&mut gfx, info(1280., 1080.));
    let first = a.navigation.working[0];
    let last = a.navigation.working[4];
    let bounds = button(&a, &Action::Working(first));
    a.pointer = Some((bounds.x + 10., bounds.y + 10.));
    a.chats.get_mut(&last).unwrap().notice.fail();
    a.sidebar_dirty = true;
    a.frame(&mut gfx, info(1280., 1080.));
    assert_eq!(button(&a, &Action::Working(first)), bounds);
    a.pointer = None;
    a.frame(&mut gfx, info(1280., 1080.));
    assert_eq!(a.navigation.work_lines[0], last);
}

#[test]
fn selection_follows_priority_changes_across_active_chat_pages() {
    let mut a = active_chats(130);
    a.show(Panel::Working(1), Rect::default());
    let selected = a.navigation.working[128];
    a.chats.get_mut(&selected).unwrap().notice.fail();
    a.sidebar_dirty = true;
    frame(&mut a, 1280.);
    let popup = a.popup.as_ref().unwrap();
    assert_eq!(popup.kind, Panel::Working(0));
    assert_eq!(popup.entries[popup.selected].action, Action::Working(selected));
}

#[test]
fn all_work_pages_keep_every_session_reachable() {
    let a = active_chats(265);
    let mut seen = Vec::new();
    for page in 0..3 {
        let items = a.working_items(page);
        assert_eq!(items.iter().any(|i| matches!(i.action, Action::Open(Panel::Working(n)) if n > page)), page < 2);
        assert_eq!(items.iter().any(|i| matches!(i.action, Action::Open(Panel::Working(n)) if n < page)), page > 0);
        seen.extend(items.iter().filter_map(|i| match i.action {
            Action::Working(id) => Some(id),
            _ => None,
        }));
    }
    assert_eq!(seen, a.navigation.working);
}

#[test]
fn feedback_20_21_main_chats_retained_after_reading_and_explicitly_cleared() {
    let mut a = scene(2);
    let ids: Vec<_> = a.chats.values().filter(|c| c.status.turn.is_some()).map(|c| c.meta.id).collect();
    assert_eq!(ids.len(), 2);
    for id in &ids {
        a.chats.get_mut(id).unwrap().workers = Default::default();
    }
    a.rebuild_sidebar();
    let before = a.navigation.work_preview(620., 26., 65., None);
    let rows = a.all_workers(false, 0);
    for id in &ids {
        assert!(rows.iter().any(|r| r.action == Action::Working(*id)));
    }
    let id = ids[0];
    let c = a.chats.get_mut(&id).unwrap();
    c.status = SessionStatus::default();
    c.notice = Default::default();
    c.work_result = Some(syntra_core::records::WorkResult::Done);
    a.rebuild_sidebar();
    let after = a.navigation.work_preview(620., 26., 65., None);
    assert_eq!(before, after);
    assert_eq!(a.navigation.counts.values().sum::<usize>(), 1);
    a.run(Action::ClearFinished, Rect::default(), &mut Window::default());
    a.rebuild_sidebar();
    assert_eq!(a.navigation.working, vec![ids[1]]);
}
