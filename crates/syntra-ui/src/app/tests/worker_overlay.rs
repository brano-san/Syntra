use super::*;

#[test]
fn background_tasks_share_one_indent_across_agent_depths() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let workers = &mut a.chats.get_mut(&id).unwrap().workers;
    workers.upsert(worker("build", "cargo build", WorkerKind::Task, Some("builder")));
    workers.upsert(worker("suite", "cargo test --workspace", WorkerKind::Task, Some("linux")));
    let rows = a.workers(id, None);
    for key in ["test", "build", "suite"] {
        let task = rows.iter().find(|row| row.action == Action::Stream(id, Some(key.into()))).unwrap();
        assert_eq!(task.indent, 1, "{key}");
    }
}

#[test]
fn workers_finish_in_place_and_reopen_above_the_composer() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let mut workers = Workers::default();
    for i in 0..3 {
        workers.upsert(worker(&format!("w{i}"), &"Multi-language worker • Проверка ".repeat(12), WorkerKind::Agent, None));
    }
    a.chats.get_mut(&id).unwrap().workers = workers;
    a.show(Panel::Workers(id, None), Rect::default());
    let frame = info(1100., 720.);
    a.frame(&mut gfx, frame);
    let selected = Action::Stream(id, Some("w0".into()));
    let initial = button(&a, &selected);
    for i in 0..3 {
        let mut w = worker(&format!("w{i}"), "Done", WorkerKind::Agent, None);
        w.status = WorkerStatus::Completed;
        a.chats.get_mut(&id).unwrap().workers.upsert(w);
        a.popup.as_mut().unwrap().workers_changed = true;
        a.frame(&mut gfx, frame);
        let popup = a.popup.as_ref().unwrap();
        assert_eq!(popup.entries[popup.selected].action, selected);
        assert_eq!(button(&a, &selected).right(), initial.right());
    }
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.popup.is_none());
    a.show(Panel::Workers(id, None), Rect::default());
    a.frame(&mut gfx, frame);
    let items = &a.popup.as_ref().unwrap().entries;
    assert_eq!(items.len(), 4);
    assert!(items.iter().all(|i| !matches!(i.decor, Decor::Header(_) | Decor::Stop)));
    let input = button(&a, &Action::Field(Field::Composer(id)));
    assert!(matches!(a.surface.at(input.x + 10., input.y + 15.), Some((Action::Dismiss, ..))));
    let toggle = items[0].action.clone();
    a.run(toggle, Rect::default(), &mut cx);
    a.frame(&mut gfx, frame);
    assert_eq!(a.popup.as_ref().unwrap().entries.len(), 1);
}

#[test]
fn workers_short_split_scrolls_without_covering_multiline_input() {
    let mut a = scene(2);
    a.settings.sidebar_open = false;
    let id = a.current().unwrap();
    a.chats.get_mut(&id).unwrap().editor = Editor::from_draft(Draft { text: "draft\n".repeat(12), ..Draft::default() });
    let mut gfx = Gfx::new(TestText, 1024);
    for count in [0, 1, 80] {
        let mut workers = Workers::default();
        for i in 0..count {
            workers.upsert(worker(&format!("agent{i}"), "Build", WorkerKind::Agent, None));
        }
        a.chats.get_mut(&id).unwrap().workers = workers;
        a.show(Panel::Workers(id, None), Rect::default());
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let frame = FrameInfo { scale, ..info(960. * scale, 278. * scale) };
            a.frame(&mut gfx, frame);
            let area = a.surface.worker_space[&id];
            let menu = a.surface.tree.nodes.iter().find(|n| n.role == Role::Menu).unwrap();
            let input = button(&a, &Action::Field(Field::Composer(id)));
            assert!(menu.bounds.bottom() <= input.y + 0.1 && menu.bounds.x >= area.x && menu.bounds.right() <= area.right() + 0.1);
            assert!(a.surface.tree.nodes.iter().any(|n| n.role == Role::Button && n.name == a.lang().t(L::Back)));
            if count > 1 {
                let pop = a.popup.as_mut().unwrap();
                pop.selected = pop.entries.len() - 1;
                pop.reveal = true;
                a.frame(&mut gfx, frame);
                assert!(a.popup.as_ref().unwrap().scroll.offset() > 0.);
            }
        }
    }
}

use workers::{Op, list::State};

#[test]
fn long_worker_section_animates_visible_height_in_both_directions() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let workers = (0..26)
        .map(|i| {
            let mut w = worker(&format!("w{i}"), "Review", WorkerKind::Agent, None);
            if i >= 2 {
                w.status = WorkerStatus::Completed;
            }
            w
        })
        .collect();
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(workers);
    a.motion = true;
    a.settings.reduce_motion = false;
    let start = Instant::now();
    let mut height = |a: &mut App, ms| {
        a.frame(&mut gfx, FrameInfo { now: start + Duration::from_millis(ms), ..info(1280., 800.) });
        a.surface.tree.nodes.iter().find(|n| n.role == Role::Menu).unwrap().bounds.h
    };
    a.show(Panel::Workers(id, None), Rect::default());
    height(&mut a, 0);
    let closed = height(&mut a, 250);
    let fold = a.popup.as_ref().unwrap().entries.last().unwrap().action.clone();
    assert_eq!(results(&a).len(), 2);
    a.run(fold.clone(), Rect::default(), &mut cx);
    assert_eq!(height(&mut a, 250), closed);
    let opening = height(&mut a, 320);
    let opened = height(&mut a, 475);
    assert!(closed < opening && opening < opened - 10.);
    assert_eq!(results(&a).len(), 26);
    a.run(fold.clone(), Rect::default(), &mut cx);
    assert_eq!(height(&mut a, 475), opened);
    let closing = height(&mut a, 540);
    assert!(closed < closing && closing < opened);
    a.run(fold.clone(), Rect::default(), &mut cx);
    assert!((height(&mut a, 540) - closing).abs() < 0.1);
    assert_eq!(height(&mut a, 750), opened);
    a.settings.reduce_motion = true;
    a.run(fold.clone(), Rect::default(), &mut cx);
    assert_eq!(height(&mut a, 751), closed);
    a.run(fold, Rect::default(), &mut cx);
    assert_eq!(height(&mut a, 752), opened);
}

#[test]
fn running_sections_keep_independent_folds_during_updates_and_search() {
    let mut a = scene(3);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let f = info(1180., 750.);
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(vec![worker("agent", "Audit", WorkerKind::Agent, None), worker("task", "Audit", WorkerKind::Task, None)]);
    a.show(Panel::Workers(id, None), Rect::default());
    a.frame(&mut gfx, f);
    let folds: Vec<_> = a.popup.as_ref().unwrap().entries.iter().filter(|r| matches!(r.action, Action::WorkerControl(Op::Fold { .. }))).map(|r| r.action.clone()).collect();
    assert_eq!(folds.len(), 2);
    a.take_effects();
    a.run(folds[0].clone(), Rect::default(), &mut cx);
    assert_eq!(results(&a), ["task"]);
    a.run(folds[1].clone(), Rect::default(), &mut cx);
    a.chats.get_mut(&id).unwrap().workers.upsert(worker("new", "Audit", WorkerKind::Agent, None));
    a.popup.as_mut().unwrap().workers_changed = true;
    a.frame(&mut gfx, f);
    assert!(results(&a).is_empty());
    assert!(!a.popup.as_ref().unwrap().entries.iter().any(|r| matches!(r.action, Action::StopGroup(..))));
    assert_eq!(a.surface.tree.nodes.iter().filter(|n| n.role == Role::MenuItem && n.expanded == Some(false)).count(), 2);
    key(&mut a, &mut cx, Key::Char('f'), Mods::CTRL);
    a.event(Event::Text("audit".into()), &mut cx);
    assert_eq!(results(&a).len(), 3);
    a.run(folds[0].clone(), Rect::default(), &mut cx);
    assert_eq!(results(&a), ["task"]);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(results(&a).is_empty());
    a.run(folds[0].clone(), Rect::default(), &mut cx);
    assert_eq!(results(&a).len(), 2);
    key(&mut a, &mut cx, Key::Space, Mods::NONE);
    assert!(results(&a).is_empty());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
}

fn results(a: &App) -> Vec<&str> {
    a.popup
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .filter_map(|row| match &row.action {
            Action::Stream(_, Some(key)) => Some(key.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn eight_running_agents_open_and_filter_stopped_history() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut workers = Workers::default();
    workers.upsert(Worker { status: WorkerStatus::Stopped, ..worker("old", "Stopped agent", WorkerKind::Agent, None) });
    for i in 0..8 {
        workers.upsert(worker(&format!("live{i}"), "Running agent", WorkerKind::Agent, None));
    }
    a.chats.get_mut(&id).unwrap().workers = workers;
    frame(&mut a, 1200.);
    let open = Action::Open(Panel::Workers(id, None));
    let anchor = button(&a, &open);
    a.run(open, anchor, &mut cx);
    assert_eq!(results(&a).len(), 8);
    a.run(Action::WorkerControl(Op::Filter), Rect::default(), &mut cx);
    frame(&mut a, 1200.);
    let stopped = a.surface.tree.nodes.iter().find(|n| n.role == Role::MenuItem && n.name == a.lang().t(L::Stopped)).unwrap();
    assert_eq!(stopped.value.as_deref(), Some("1"));
    a.run(Action::WorkerControl(Op::Status(Some(State::Stopped))), Rect::default(), &mut cx);
    assert_eq!(results(&a), ["old"]);

    a.chats.get_mut(&id).unwrap().workers.upsert(Worker { status: WorkerStatus::Stopped, ..worker("task", "Stopped task", WorkerKind::Task, None) });
    a.popup.as_mut().unwrap().workers_changed = true;
    frame(&mut a, 1200.);
    assert_eq!(results(&a), ["old", "task"]);
    a.run(Action::WorkerControl(Op::Type(Some(WorkerKind::Task))), Rect::default(), &mut cx);
    assert_eq!(results(&a), ["task"]);
}

#[test]
fn popup_searches_collapsed_history_and_keeps_scope_and_focus() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut entries = vec![worker("busy", "build", WorkerKind::Agent, None)];
    for n in 0..125 {
        let status = match n {
            3 => WorkerStatus::Failed,
            7 => WorkerStatus::Lost,
            _ => WorkerStatus::Completed,
        };
        entries.push(Worker { status, ..worker(&format!("W{n:02}"), "Тестирование Audit", WorkerKind::Agent, None) });
    }
    entries.push(Worker { status: WorkerStatus::Lost, ..worker("cmd", "Audit тестирование", WorkerKind::Task, None) });
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(entries);
    a.show(Panel::Workers(id, None), Rect::default());
    frame(&mut a, 1100.);
    assert_eq!(results(&a), ["busy"]);
    assert!(!a.popup.as_ref().unwrap().editable());
    button(&a, &Action::WorkerControl(Op::Filter));
    key(&mut a, &mut cx, Key::Char('f'), Mods::CTRL);
    a.event(Event::Text("w03   ТЕСТИРОВАНИЕ".into()), &mut cx);
    assert_eq!(results(&a), ["W03"]);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(results(&a), ["busy"]);
    a.event(Event::Text("audit".into()), &mut cx);
    assert_eq!(results(&a).len(), 126);
    for op in [Op::Filter, Op::Type(Some(WorkerKind::Agent)), Op::Status(Some(State::Failed)), Op::Status(Some(State::Lost))] {
        a.run(Action::WorkerControl(op), Rect::default(), &mut cx);
    }
    assert_eq!(results(&a), ["W07", "W03"]);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "audit");
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    let pop = a.popup.as_ref().unwrap();
    assert_eq!(pop.entries[pop.selected].action, Action::Stream(id, Some("W03".into())));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(results(&a), ["W07", "W03"]);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert!(a.popup.is_none());
    a.show(Panel::Workers(id, None), Rect::default());
    assert_eq!(results(&a), ["busy"]);
    assert_eq!(a.chats[&id].workers.active().agents, 1);
}

#[test]
fn worker_popup_limits_bulk_confirmation_to_visible_execution_ids() {
    let mut a = scene(3);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let mut entries = Workers::default();
    for (name, cmd) in [("only", "cargo test"), ("hidden", "git status")] {
        entries.upsert(worker(name, cmd, WorkerKind::Task, None));
    }
    a.chats.get_mut(&id).unwrap().workers = entries;
    a.show(Panel::Workers(id, None), Rect::default());
    let f = info(1180., 750.);
    a.frame(&mut gfx, f);
    assert!(!a.surface.actions.iter().any(|(_, act, _)| *act == Action::WorkerControl(Op::Filter)));
    a.take_effects();
    key(&mut a, &mut cx, Key::Char('F'), Mods::CTRL);
    a.event(Event::Text("cargo".into()), &mut cx);
    let bulk = a.popup.as_ref().unwrap().entries.iter().find(|r| matches!(r.action, Action::Open(Panel::Confirm(..)))).unwrap().action.clone();
    a.run(bulk, Rect::default(), &mut cx);
    assert!(matches!(&a.popup.as_ref().unwrap().kind, Panel::Confirm(_,_,WorkerKind::Task,jobs) if jobs.len()==1 && jobs[0].id.as_str()=="only"));
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.frame(&mut gfx, f);
    assert_eq!(results(&a), ["only"]);
    a.run(Action::WorkerControl(Op::Status(Some(State::Running))), Rect::default(), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.chats.get_mut(&id).unwrap().workers.upsert(Worker { status: WorkerStatus::Failed, ..worker("only", "cargo test", WorkerKind::Task, None) });
    a.popup.as_mut().unwrap().workers_changed = true;
    a.frame(&mut gfx, f);
    assert!(results(&a).is_empty());
    assert_eq!(a.popup.as_ref().unwrap().editor.draft.text, "cargo");
    assert!(a.surface.tree.nodes.iter().any(|n| n.name == "Ничего не найдено"));
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
    assert_eq!(a.chats[&id].workers.active().tasks, 1);
}

#[test]
fn task_preview_is_one_line_but_search_and_copy_use_the_original_command() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let raw = format!("cd /e/Projects/Syntra && cargo clippy\n{}\r\n --workspace", "αβ ".repeat(6000));
    let mut t = syntra_core::transcript::Transcript::default();
    t.operation_started(1, &"op".into(), Operation { kind: OperationKind::Command, invocation: Some(Invocation::CommandLine), input: Some(raw.clone().into()), title: "cargo clippy".into(), cwd: Some("C:/Сборка".into()), paths: vec![], background: true });
    let c = a.chats.get_mut(&id).unwrap();
    let mut doc = syntra_core::document::Document::default();
    for patch in t.take_patches() {
        doc.apply(patch);
    }
    c.streams.get_mut(&Scope::Foreground).unwrap().document = doc;
    c.workers = Workers::restore(vec![Worker { operation: Some("op".into()), ..worker("w", "cargo clippy", WorkerKind::Task, None) }]);
    a.show(Panel::Workers(id, None), Rect::default());
    key(&mut a, &mut cx, Key::Char('f'), Mods::CTRL);
    a.event(Event::Text("сборка  --WORKSPACE".into()), &mut cx);
    assert_eq!(results(&a), ["w"]);
    let p = a.popup.as_ref().unwrap();
    let title = &p.entries[p.selected].name;
    assert!(!title.contains(['\n', '\r']) && title.starts_with("cargo clippy"));
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    key(&mut a, &mut cx, Key::Tab, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert_eq!(cx.copied.len(), raw.len());
    assert_eq!(cx.copied, raw);
    cx.copied.clear();
    key(&mut a, &mut cx, Key::Tab, Mods::NONE);
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(a.popup.as_ref().unwrap().viewer.is_some());
    assert!(cx.copied.is_empty());
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_) | Effect::Submit(_))));
}

#[test]
fn a_task_sent_as_json_is_listed_by_its_command() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let raw = r#"{"command":"cargo test --locked","cwd":".","timeout":30}"#;
    let mut t = syntra_core::transcript::Transcript::default();
    t.operation_started(1, &"op".into(), Operation { kind: OperationKind::Command, invocation: Some(Invocation::CommandLine), input: Some(raw.into()), title: "Run tests".into(), cwd: None, paths: vec![], background: true });
    let mut doc = syntra_core::document::Document::default();
    for patch in t.take_patches() {
        doc.apply(patch);
    }
    let c = a.chats.get_mut(&id).unwrap();
    c.streams.get_mut(&Scope::Foreground).unwrap().document = doc;
    c.workers = Workers::restore(vec![Worker { operation: Some("op".into()), ..worker("w", "", WorkerKind::Task, None) }]);
    a.show(Panel::Workers(id, None), Rect::default());
    let p = a.popup.as_ref().unwrap();
    assert!(p.entries.iter().any(|entry| entry.name.contains("cargo test --locked")));
    assert!(!p.entries.iter().any(|entry| entry.name.contains("timeout")));
}

#[test]
fn worker_chevron_reverses_at_current_angle_and_respects_reduced_motion() {
    let mut a = scene(3);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    a.motion = true;
    a.settings.reduce_motion = false;
    let start = Instant::now();
    let mut draw = |a: &mut App, ms| {
        a.frame(&mut gfx, FrameInfo { now: start + Duration::from_millis(ms), ..info(1300., 800.) });
        a.surface.worker_motion.angle(id)
    };
    assert_eq!(draw(&mut a, 0), 0.);
    a.show(Panel::Workers(id, None), Rect::default());
    draw(&mut a, 10);
    let mid = draw(&mut a, 60);
    assert!(mid > -90. && mid < 0.);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(draw(&mut a, 60), mid);
    let leaving = draw(&mut a, 100);
    assert!(leaving > mid && leaving < 0.);
    a.show(Panel::Workers(id, None), Rect::default());
    assert_eq!(draw(&mut a, 100), leaving);
    assert_eq!(draw(&mut a, 350), -90.);
    a.settings.reduce_motion = true;
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    assert_eq!(draw(&mut a, 351), 0.);
}

#[test]
fn task_press_cannot_target_a_different_run_or_neighbor_after_live_changes() {
    let mut a = scene(3);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let f = info(1400., 800.);
    let task = |key: &str| worker(key, "dev server", WorkerKind::Task, None);
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(vec![task("A"), task("B")]);
    a.show(Panel::Workers(id, None), Rect::default());
    a.run(Action::WorkerControl(Op::Status(Some(State::Running))), Rect::default(), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    a.frame(&mut gfx, f);
    let stop = a.popup.as_ref().unwrap().entries.iter().find(|r| matches!(r.action, Action::StopGroup(..))).unwrap().action.clone();
    let rect = button(&a, &stop);
    let (x, y) = (rect.x + 10., rect.y + 10.);
    let down = Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE };
    let up = Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE };
    a.take_effects();
    a.event(down.clone(), &mut cx);
    let c = a.chats.get_mut(&id).unwrap();
    c.workers.upsert(Worker { status: WorkerStatus::Failed, ..task("A") });
    a.popup.as_mut().unwrap().workers_changed = true;
    a.frame(&mut gfx, f);
    a.event(up.clone(), &mut cx);
    assert!(!a.take_effects().iter().any(|e| matches!(e, Effect::Agent(_))));
    assert_eq!(results(&a), ["B"]);
    a.event(down, &mut cx);
    a.event(up, &mut cx);
    assert!(a.take_effects().iter().any(|e| matches!(e,Effect::Agent(CommandEnvelope{command:AgentCommand::StopWorkers{confirmed,..},..}) if confirmed.len()==1 && confirmed[0].id.as_str()=="B")));
}

#[test]
fn scrolled_search_anchors_visible_runs_and_never_redirects_selection() {
    let mut a = scene(3);
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let f = info(1400., 800.);
    let agent = |n| worker(&format!("W{n:03}"), "Performance", WorkerKind::Agent, None);
    a.chats.get_mut(&id).unwrap().workers = Workers::restore((0..110).map(agent).collect());
    a.show(Panel::Workers(id, None), Rect::default());
    a.run(Action::WorkerControl(Op::Status(Some(State::Running))), Rect::default(), &mut cx);
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    key(&mut a, &mut cx, Key::Down, Mods::NONE);
    a.frame(&mut gfx, f);
    a.popup.as_mut().unwrap().scroll.jump(607.);
    a.frame(&mut gfx, f);
    let visible = Action::Stream(id, Some("W020".into()));
    let before = button(&a, &visible);
    a.chats.get_mut(&id).unwrap().workers.upsert(Worker { status: WorkerStatus::Completed, ..agent(0) });
    a.popup.as_mut().unwrap().workers_changed = true;
    a.frame(&mut gfx, f);
    assert_eq!(results(&a).len(), 109);
    assert_eq!(button(&a, &visible).y, before.y);
    let p = a.popup.as_ref().unwrap();
    assert!(p.entries.get(p.selected).is_none());
    key(&mut a, &mut cx, Key::Enter, Mods::NONE);
    assert!(matches!(a.popup.as_ref().unwrap().kind, Panel::Workers(..)));
}

#[test]
fn task_command_previews_are_bounded_and_do_not_strip_ambiguous_scripts() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    let cases = [
        (r"powershell.exe -File C:\projects\Syntra\tools\build.ps1", "PowerShell · build.ps1"),
        ("bash /var/lib/syntra/run-tests.sh", "Bash · run-tests.sh"),
        ("cd /e/Projects/Syntra && cargo test\n  --workspace", "cargo test --workspace"),
        ("cd 'dir; with space'; git status", "cd 'dir; with space'; git status"),
        ("cd /tmp; git status\n[обрезано]", "git status…"),
        ("bash foo.sh test.sh", "bash foo.sh test.sh"),
    ];
    let mut records: Vec<_> = cases.iter().enumerate().map(|(i, (text, _))| worker(&i.to_string(), text, WorkerKind::Task, None)).collect();
    for (i, prefix) in ["powershell.exe -Command ", "bash -lc ", "wsl.exe -d Ubuntu -- "].iter().enumerate() {
        records.push(Worker { status: WorkerStatus::Completed, ..worker(&format!("long{i}"), &format!("{prefix}{}\r\n [обрезано]", "veryLongCommand Проверка ".repeat(3100)), WorkerKind::Task, None) });
    }
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(records);
    let rows = a.workers(id, Some(WorkerKind::Task));
    for (i, (_, expected)) in cases.iter().enumerate() {
        assert_eq!(&rows.iter().find(|r| r.action == Action::Stream(id, Some(i.to_string().into()))).unwrap().name, expected);
    }
    for row in rows.iter().filter(|e| matches!(e.action, Action::Stream(..))) {
        assert!(!row.name.contains(['\n', '\r']));
        assert!(row.name.len() <= 771);
    }
}

#[test]
fn popup_wheel_settles_and_precision_input_cancels_the_glide() {
    let mut a = scene(1);
    a.motion = true;
    a.settings.reduce_motion = false;
    let id = a.current().unwrap();
    let mut gfx = Gfx::new(TestText, 1024);
    let mut cx = Window::default();
    a.chats.get_mut(&id).unwrap().workers = Workers::restore((0..110).map(|i| worker(&format!("t{i}"), "git status", WorkerKind::Task, None)).collect());
    a.show(Panel::Workers(id, None), Rect::default());
    let f = info(1200., 760.);
    a.frame(&mut gfx, f);
    let wheel = |dy, precise| Event::Wheel { x: 400., y: 390., dx: 0., dy, precise, mods: Mods::NONE };
    let now = Instant::now();
    let mut at = |a: &mut App, ms| {
        a.frame(&mut gfx, FrameInfo { now: now + Duration::from_millis(ms), ..f });
        a.popup.as_ref().unwrap().scroll.offset()
    };
    a.event(wheel(-3., false), &mut cx);
    let mut previous = at(&mut a, 0);
    assert!(previous > 0. && previous < 198.);
    for ms in (10..=150).step_by(10) {
        let y = at(&mut a, ms);
        assert!(y >= previous && y <= 198.);
        previous = y;
    }
    for ms in (160..=400).step_by(20) {
        at(&mut a, ms);
    }
    assert_eq!(a.popup.as_ref().unwrap().scroll.offset(), 198.);
    assert!(!a.popup.as_ref().unwrap().scroll.moving());
    a.event(wheel(-1., false), &mut cx);
    let y = at(&mut a, 500);
    assert!(y > 198.);
    a.event(wheel(0.5, true), &mut cx);
    assert!(!a.popup.as_ref().unwrap().scroll.moving());
    assert!((at(&mut a, 1000) - y + 33.).abs() <= 1.);
}

#[test]
fn long_command_requires_explicit_inspection_and_escape_preserves_list() {
    let mut a = scene(1);
    a.motion = false;
    let id = a.current().unwrap();
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    a.chats.get_mut(&id).unwrap().workers = Workers::restore(vec![worker("a", &"git status --untracked-files ".repeat(120), WorkerKind::Task, None)]);
    a.show(Panel::Workers(id, None), Rect::default());
    let f = info(1200., 760.);
    a.frame(&mut gfx, f);
    let r = button(&a, &Action::Stream(id, Some("a".into())));
    a.event(Event::MouseMove { x: r.x + 32., y: r.y + r.h / 2., mods: Mods::NONE }, &mut cx);
    let now = Instant::now();
    let mut draw = |a: &mut App, ms| {
        a.frame(&mut gfx, FrameInfo { now: now + Duration::from_millis(ms), ..f });
        gfx.dl.instances.len()
    };
    let waiting = draw(&mut a, 350);
    let tip = draw(&mut a, 480);
    assert_eq!(tip, waiting);
    a.event(Event::MouseLeave, &mut cx);
    draw(&mut a, 490);
    let inspect = Action::WorkerControl(Op::Inspect(WorkerRun { id: "a".into(), run: 1 }));
    let bounds = button(&a, &inspect);
    a.run(inspect, bounds, &mut cx);
    draw(&mut a, 500);
    assert!(a.popup.as_ref().unwrap().viewer.is_some());
    assert!(cx.copied.is_empty());
    key(&mut a, &mut cx, Key::Escape, Mods::NONE);
    draw(&mut a, 750);
    assert_eq!(results(&a), ["a"]);
}
