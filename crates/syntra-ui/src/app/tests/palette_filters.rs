use super::*;
use palette::{Choice as FilterChoice, Filter, Status};

fn search() -> (App, Window, SessionId, Target) {
    let mut a = scene(0);
    let mut cx = Window::default();
    let mut meta = a.chats.values().find(|c| c.persisted).unwrap().meta.clone();
    a.chats.retain(|_, c| !c.persisted);
    let first = Target::wsl("registration-a", "Ubuntu", "dev");
    let second = Target::wsl("registration-b", "Ubuntu", "dev");
    a.targets = vec![Target::Local, first.clone(), second.clone()];
    let wanted = SessionId::fresh();
    for index in 0..101 {
        meta.id = if index == 0 { wanted } else { SessionId::fresh() };
        meta.title = "Одинаковый чат".into();
        meta.project = ProjectId(if index < 3 { 2 } else { 1 });
        meta.root.target = if index == 0 { second.clone() } else { first.clone() };
        meta.active_ms = index;
        meta.pinned = false;
        let mut c = Chat::stored(StoredSession { meta: meta.clone(), revision: 1, blocks: 40, draft: Draft::default(), workers: Workers::default(), view: ViewState::default() });
        if index == 0 {
            c.notice.fail();
        }
        a.chats.insert(meta.id, c);
    }
    a.show(Panel::Palette, Rect::default());
    a.event(Event::Text("Одинаковый".into()), &mut cx);
    let hit = HistoryHit { session: wanted, block: Some(BlockId(23)), excerpt: "Одинаковый результат".into() };
    a.update(Update::HistoryHits { query: "Одинаковый".into(), hits: vec![hit], complete: true });
    frame(&mut a, 1280.);
    a.take_effects();
    (a, cx, wanted, second)
}

fn reveals(a: &App) -> Vec<(SessionId, Option<BlockId>)> {
    a.popup
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .filter_map(|row| match row.action {
            Action::Reveal(id, block) => Some((id, block)),
            _ => None,
        })
        .collect()
}

fn pick(a: &mut App, cx: &mut Window, choice: FilterChoice) {
    let r = button(a, &Action::Filter(choice));
    let (x, y) = (r.x + r.w / 2., r.y + r.h / 2.);
    a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, cx);
    a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, cx);
    frame(a, 1280.);
}

#[test]
fn filters_precede_title_ranking_keep_independent_history_hits_and_reveal_the_exact_block() {
    let (mut a, mut cx, wanted, second) = search();
    let initial = reveals(&a);
    assert_eq!(initial.len(), 101);
    assert!(!initial.contains(&(wanted, None)));
    assert!(initial.contains(&(wanted, Some(BlockId(23)))));
    pick(&mut a, &mut cx, FilterChoice::Open(Some(Filter::Project)));
    pick(&mut a, &mut cx, FilterChoice::Project(Some(ProjectId(2))));
    assert_eq!(reveals(&a).len(), 4);
    pick(&mut a, &mut cx, FilterChoice::Open(Some(Filter::Target)));
    let labels: Vec<_> = a.popup.as_ref().unwrap().entries.iter().filter(|row| row.name == "WSL · dev@Ubuntu").filter_map(|row| row.value.as_deref()).collect();
    assert_eq!(labels, ["registration-a", "registration-b"]);
    pick(&mut a, &mut cx, FilterChoice::Target(Some(second)));
    assert_eq!(reveals(&a), [(wanted, None), (wanted, Some(BlockId(23)))]);
    pick(&mut a, &mut cx, FilterChoice::Open(Some(Filter::Status)));
    pick(&mut a, &mut cx, FilterChoice::Status(Some(Status::Quiet)));
    assert!(reveals(&a).is_empty());
    pick(&mut a, &mut cx, FilterChoice::Reset);
    assert_eq!(reveals(&a), initial);
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "Одинаковый");
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::SearchHistory { .. })));
    pick(&mut a, &mut cx, FilterChoice::Open(Some(Filter::Status)));
    pick(&mut a, &mut cx, FilterChoice::Status(Some(Status::Failed)));
    assert_eq!(reveals(&a), [(wanted, None), (wanted, Some(BlockId(23)))]);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.current(), Some(wanted));
    assert!(matches!(a.chats[&wanted].current().unwrap().view.state().scroll, Scroll::Reading { at, .. } if at.block == BlockId(23)));
}

#[test]
fn filtered_results_keep_the_selected_chat_when_another_chat_changes_state() {
    let (mut a, mut cx, _, _) = search();
    pick(&mut a, &mut cx, FilterChoice::Open(Some(Filter::Status)));
    pick(&mut a, &mut cx, FilterChoice::Status(Some(Status::Quiet)));
    let rows = reveals(&a);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    let target = rows[1].0;
    let selected = |a: &App| {
        let p = a.popup.as_ref().unwrap();
        p.entries[p.selected].action.clone()
    };
    assert_eq!(selected(&a), Action::Reveal(target, None));
    a.chats.get_mut(&rows[0].0).unwrap().notice.fail();
    frame(&mut a, 1280.);
    assert_eq!(reveals(&a)[0], (target, None));
    assert_eq!(selected(&a), Action::Reveal(target, None));
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(a.current(), Some(target));
}

#[test]
fn keyboard_filter_and_escape_preserve_query_and_reset_only_filters() {
    let (mut a, mut cx, _, _) = search();
    let alt = Mods { alt: true, ..Mods::NONE };
    let initial = reveals(&a);
    key(&mut a, &mut cx, Key::Char('2'), alt);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(reveals(&a).is_empty());
    key(&mut a, &mut cx, Key::Char('1'), alt);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(reveals(&a).is_empty());
    key(&mut a, &mut cx, Key::Char('0'), alt);
    assert_eq!(reveals(&a), initial);
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "Одинаковый");
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    let first = a.active();
    key(&mut a, &mut cx, Key::Char('t'), Mods::CTRL);
    let second = a.active();
    assert_ne!(first, second);
    key(&mut a, &mut cx, Key::Char('1'), alt);
    assert!(a.popup.is_none());
    key(&mut a, &mut cx, Key::Char('1'), Mods::CTRL);
    assert_eq!(a.active(), first);
}
