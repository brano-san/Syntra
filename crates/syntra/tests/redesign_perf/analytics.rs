use super::*;
use syntra_core::{
    records::*,
    statistics::*,
    event::*,
    session::{TurnRecord, Change, Batch},
    target::{Target, TargetPath},
    ids::*,
    transcript::TurnSummary,
};
use syntra_store::Store;
fn capture(screen: &mut Offscreen, name: &str, w: u32, h: u32) {
    if let Some(dir) = env::var_os("SYNTRA_SHOTS") {
        stage::png(std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap(), w, h, &screen.capture().unwrap().rgba);
    }
}

#[test]
#[ignore = "optimized D3D11 trace"]
fn horizontal_trace() {
    let (mut scene, updates) = fixture::workspace_at(Case::Scroll(0), Language::Russian, 5000);
    let mut screen = Offscreen::new(1536, 960, 1., false).unwrap();
    let mut desk = stage::Desk::default();
    frame(&mut scene, &mut screen);
    for u in updates {
        scene.0.update(u);
    }
    for _ in 0..10 {
        frame(&mut scene, &mut screen);
    }
    capture(&mut screen, "inline-table", 1536, 960);
    let tree = scene.accessibility().unwrap();
    let y = tree.nodes.iter().find(|n| n.name.contains("Приоритет")).map(|n| n.bounds.y + 12.).unwrap_or(590.);
    println!("wheel_y={y}");
    let start = Instant::now();
    let mut times = Vec::new();
    let mut frames = 0;
    let mut previous = None;
    let mut inputs = Vec::new();
    for i in 0..150u64 {
        scene.1 = Some(start + Duration::from_secs_f64(i as f64 / 144.));
        let before = Instant::now();
        let input = matches!(i, 0 | 7 | 15 | 23 | 31 | 40 | 48 | 56 | 64 | 72 | 80 | 88);
        if input {
            scene.event(Event::Wheel { x: 600., y, dx: 0., dy: if (31..64).contains(&i) { 1. } else { -1. }, precise: false, mods: Mods::SHIFT }, &mut desk);
        }
        let (_, t) = frame(&mut scene, &mut screen);
        if input {
            inputs.push(before.elapsed().as_secs_f64() * 1000.);
        }
        times.push(t[2]);
        let image = screen.capture().unwrap();
        let mut hash = 0u64;
        for row in image.rgba.as_chunks::<{ 1536 * 4 }>().0.iter().skip(y as usize).take(100) {
            for b in row[460 * 4..816 * 4].iter().step_by(4) {
                hash = hash.wrapping_mul(31).wrapping_add(*b as u64);
            }
        }
        frames += usize::from(previous.is_some_and(|p| p != hash));
        previous = Some(hash);
        if matches!(i, 0 | 4 | 8 | 18 | 27 | 47 | 110) {
            capture(&mut screen, &format!("pan-{i}"), 1536, 960);
        }
    }
    times.sort_by(f64::total_cmp);
    inputs.sort_by(f64::total_cmp);
    println!("horizontal changes={frames} p50={:.3} p95={:.3} max={:.3} input_p95={:.3} over_16={}", times[74], times[142], times[149], inputs[11], times.iter().filter(|x| **x > 16.667).count());
    assert!(frames > 45, "expected intermediate wheel frames");
}
fn seed(store: &Store) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    for (i, name) in ["Atlas", "Relay", "Harbor"].iter().enumerate() {
        let project = ProjectId(i as u64 + 1);
        let workspace = WorkspaceId(project.0);
        let root = TargetPath { target: Target::Local, path: format!("C:/work/{name}").into() };
        store.create_project(Project { id: project, name: (*name).into(), workspaces: vec![Workspace { id: workspace, root: root.clone() }], icon_revision: 0, has_icon: false, archived: false, collapsed: false, order: i as i64 }).unwrap().wait().unwrap();
        for j in 0..3 {
            let id = SessionId(i as u64 * 7 + j + 1);
            let provider = ProviderKind::ALL[id.0 as usize % 2];
            store
                .create_session(SessionMeta {
                    history: Default::default(),
                    id,
                    project,
                    workspace,
                    root: root.clone(),
                    provider,
                    facts: None,
                    external_id: None,
                    title: "private search title".into(),
                    titled_by_user: true,
                    settings: Default::default(),
                    pinned: false,
                    archived: false,
                    created_ms: 1,
                    active_ms: 1,
                })
                .unwrap()
                .wait()
                .unwrap();
            let changes = (0..60u32)
                .map(|n| {
                    let day = (n as i64 + 2 * j as i64 + i as i64) % 60;
                    let day = if day < 30 { day } else { 30 + ((day - 30) * 11 + (i as i64 * 5 + j as i64 * 2) % 7 + (j as i64 * day) % 3) % 334 };
                    let started_ms = now - 3600000 - day * 86400000;
                    let weight = (((n as u64 + 1) * 43 + id.0 * 719) % 177) + 15;
                    let usage = TurnUsage { input: Some(weight * 311), output: Some(weight * 19), cached_input: Some(weight * 280), ..Default::default() };
                    let summary = TurnSummary {
                        started_ms,
                        ended_ms: started_ms + (weight * 1050) as i64,
                        model: Some(
                            if provider == ProviderKind::Codex {
                                if j == 0 {
                                    "GPT-6.3 Astra"
                                } else {
                                    "GPT-6.2 Astra"
                                }
                            } else if i == 1 {
                                "Sonnet"
                            } else {
                                "Opus"
                            }
                            .into(),
                        ),
                        effort: Some("high".into()),
                        fast: Some(n % 3 == 0),
                        commands: (weight % 11) as u32,
                        files: Some(n % 4),
                        added: weight,
                        removed: weight / 2,
                        usage: Some(usage),
                        agents: Some(n % 3),
                        tool_ms: Some(weight * 450),
                        ..Default::default()
                    };
                    Change::Turn(TurnRecord { git: None, turn: format!("t{n}").into(), source: None, first: n * 2, end: n * 2 + 2, completed: true, failed: false, interrupted: false, user_prompt: Some(true), usage: Some(usage), summary: Some(Arc::new(summary)) })
                })
                .collect();
            store.commit_buffered(vec![Batch { session: id, from: 0, through: 1, changes: Arc::new(changes) }]).unwrap().wait().unwrap();
        }
    }
}
#[test]
fn interactive_dashboard() {
    let path = env::temp_dir().join(format!("syntra-stat-{}.db", NativeId::unique().as_str()));
    let store = Store::open(&path).unwrap();
    seed(&store);
    let q = Query::default();
    let report = store.statistics(&q, &Task::Load, || false).unwrap();
    let turns = report.total.turns;
    assert!(turns > 200);
    assert_eq!(report.chart.iter().map(|b| b.totals.turns).sum::<u64>(), turns);
    assert_eq!(report.projects.values().map(|g| g.totals.turns).sum::<u64>(), turns);
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(report.total, store.statistics(&q, &Task::Load, || false).unwrap().total);
    for ext in ["csv", "json"] {
        let out = path.with_extension(ext);
        store.statistics(&q, &Task::Export(out.clone(), Dataset::Turns), || false).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(!text.contains("private search title"));
        if ext == "json" {
            assert_eq!(serde_json::from_str::<serde_json::Value>(&text).unwrap()["rows"].as_array().unwrap().len(), turns as usize);
        } else {
            assert_eq!(text.lines().count(), turns as usize + 1);
        }
        std::fs::remove_file(out).unwrap();
    }
    assert_eq!(store.statistics(&q, &Task::Clear, || false).unwrap().total.turns, 0);
    drop(store);
    std::fs::remove_file(path).unwrap();
    let report = Arc::new(report);
    let recording = env::var_os("SYNTRA_CALENDAR_CLIP").is_some();
    let mut cases = vec![(1440, 940, 1., Language::Russian), (1120, 830, 1.25, Language::English), (900, 850, 1.5, Language::Russian)];
    if recording {
        cases.push((2400, 1680, 2., Language::English));
    }
    for (w, h, dpi, lang) in cases {
        let case = if w == 900 { Case::One } else { Case::Four };
        let (mut scene, updates) = fixture::workspace_at(case, lang, 5000);
        let mut desk = stage::Desk::default();
        let mut screen = Offscreen::new(w, h, dpi, false).unwrap();
        frame(&mut scene, &mut screen);
        for u in updates {
            scene.0.update(u);
        }
        for _ in 0..6 {
            frame(&mut scene, &mut screen);
        }
        let id = scene.accessibility().unwrap().nodes.iter().find(|n| matches!(n.name.as_str(), "Статистика" | "Statistics")).unwrap().id;
        scene.event(Event::A11yInvoke(id), &mut desk);
        frame(&mut scene, &mut screen);
        let request = scene.0.take_effects().into_iter().find_map(|e| if let Effect::Statistics { request, .. } = e { Some(request) } else { None }).unwrap();
        scene.0.update(Update::Statistics { request, report: Some(report.clone()) });
        let start = Instant::now();
        let mut times = Vec::new();
        for i in 0..60 {
            scene.1 = Some(start + Duration::from_millis(i * 10));
            let (_, t) = frame(&mut scene, &mut screen);
            times.push(t[2]);
        }
        times.sort_by(f64::total_cmp);
        println!("dashboard {w} p50={:.3} p95={:.3}", times[29], times[56]);
        if recording {
            let mut sparse = (*report).clone();
            let len = sparse.chart.len();
            for (i, b) in sparse.chart.iter_mut().enumerate() {
                b.tracked = i + 5 >= len;
                if !b.tracked || i + 3 == len {
                    b.series.clear();
                    b.totals = Totals::default();
                }
            }
            sparse.first = sparse.chart[len - 5].label.clone();
            scene.0.update(Update::Statistics { request, report: Some(Arc::new(sparse)) });
            frame(&mut scene, &mut screen);
            if matches!(w, 900 | 1120) {
                scene.event(Event::Wheel { x: 620., y: 370., dx: 0., dy: if w == 900 { -7.5 } else { -6. }, precise: false, mods: Mods::NONE }, &mut desk);
                frame(&mut scene, &mut screen);
            }
            let zoom = scene.accessibility().unwrap().nodes.iter().find(|n| matches!(n.name.as_str(), "Tracked dates" | "Дни наблюдения")).unwrap().id;
            scene.event(Event::A11yInvoke(zoom), &mut desk);
            frame(&mut scene, &mut screen);
            let full = scene.accessibility().unwrap().nodes.iter().find(|n| matches!(n.name.as_str(), "Full range" | "Весь период")).unwrap().id;
            capture(&mut screen, &format!("dashboard-{w}-sparse"), w, h);
            scene.event(Event::A11yInvoke(full), &mut desk);
            frame(&mut scene, &mut screen);
            if matches!(w, 900 | 1120) {
                scene.event(Event::Key { key: Key::Home, mods: Mods::NONE, pressed: true, repeat: false }, &mut desk);
                frame(&mut scene, &mut screen);
            }
            assert!(!scene.0.take_effects().iter().any(|e| matches!(e, Effect::Statistics { .. })));
            scene.0.update(Update::Statistics { request, report: Some(report.clone()) });
            frame(&mut scene, &mut screen);
        }
        for (i, dy) in [0., -7.5, -8., -6., -6.].into_iter().enumerate() {
            if dy != 0. {
                scene.event(Event::Wheel { x: w as f32 * 0.7, y: 370., dx: 0., dy, precise: false, mods: Mods::NONE }, &mut desk);
            }
            frame(&mut scene, &mut screen);
            capture(&mut screen, &format!("dashboard-{w}-{i}"), w, h);
        }
        if w == 900 {
            scene.event(Event::Key { key: Key::End, mods: Mods::NONE, pressed: true, repeat: false }, &mut desk);
            frame(&mut scene, &mut screen);
            capture(&mut screen, "dashboard-narrow-history", w, h);
            for _ in 0..10 {
                if scene.accessibility().unwrap().nodes.iter().any(|n| n.name.contains("Объём")) {
                    break;
                }
                scene.event(Event::Wheel { x: 600., y: 390., dx: 0., dy: 2., precise: false, mods: Mods::NONE }, &mut desk);
                frame(&mut scene, &mut screen);
            }
            assert!(scene.accessibility().unwrap().nodes.iter().any(|n| n.name.contains("Объём")));
            capture(&mut screen, "dashboard-narrow-year", w, h);
        }
        if w == 1440 {
            use syntra_gfx::input::MouseButton;
            scene.event(Event::Key { key: Key::Home, mods: Mods::NONE, pressed: true, repeat: false }, &mut desk);
            frame(&mut scene, &mut screen);
            let button = MouseButton::Left;
            let x = w as f32 - 7.;
            let mods = Mods::NONE;
            scene.event(Event::MouseDown { x, y: 170., button, clicks: 1, mods }, &mut desk);
            scene.event(Event::MouseMove { x: x + 260., y: h as f32 + 180., mods }, &mut desk);
            scene.event(Event::MouseUp { x: x + 260., y: h as f32 + 180., button, mods }, &mut desk);
            frame(&mut scene, &mut screen);
            assert!(scene.accessibility().unwrap().nodes.iter().any(|n| n.name.contains("Объём")));
            scene.event(Event::Wheel { x: 900., y: 390., dx: 0., dy: 50., precise: true, mods }, &mut desk);
            frame(&mut scene, &mut screen);
            let time = start + Duration::from_secs(2);
            for i in 0..45 {
                scene.1 = Some(time + Duration::from_millis(i * 33));
                if matches!(i, 4 | 25) {
                    let label = if i == 4 { "Объём" } else { "Сетка" };
                    let id = scene.accessibility().unwrap().nodes.iter().find(|n| n.role == Role::ToggleButton && n.name.contains(label)).unwrap().id;
                    scene.event(Event::A11yInvoke(id), &mut desk);
                }
                frame(&mut scene, &mut screen);
                if env::var_os("SYNTRA_CALENDAR_CLIP").is_some() {
                    capture(&mut screen, &format!("calendar-{i:03}"), w, h);
                }
                if i == 20 {
                    capture(&mut screen, "dashboard-skyline", w, h);
                    if recording {
                        let mut sparse = (*report).clone();
                        sparse.today = sparse.days.last_key_value().unwrap().0.clone();
                        sparse.first = sparse.days.keys().rev().nth(4).unwrap().clone();
                        for (index, day) in sparse.days.values_mut().rev().enumerate() {
                            *day = if index < 4 { Totals { turns: 100, timed: 1, milliseconds: 23_374_001 + index as u64 * 1000, tokens: Some(1_234_567), ..Default::default() } } else { Totals::default() };
                        }
                        scene.0.update(Update::Statistics { request, report: Some(Arc::new(sparse)) });
                        frame(&mut scene, &mut screen);
                        let cell = scene.accessibility().unwrap().nodes.iter().find(|n| n.name.contains("6 ч 29 мин 34 с")).unwrap().bounds;
                        for (face, x, y) in [("top", 0.5, cell.w * 0.25), ("front", 0.25, cell.h * 0.5), ("side", 0.75, cell.h * 0.5)] {
                            scene.event(Event::MouseMove { x: cell.x + x * cell.w, y: cell.y + y, mods }, &mut desk);
                            frame(&mut scene, &mut screen);
                            capture(&mut screen, &format!("skyline-{face}"), w, h);
                        }
                        scene.event(Event::MouseMove { x: 30., y: 100., mods }, &mut desk);
                        scene.0.update(Update::Statistics { request, report: Some(report.clone()) });
                        frame(&mut scene, &mut screen);
                    }
                }
            }
            let mut action = |label: &str| {
                let tree = scene.accessibility().unwrap();
                let rect = tree.nodes.iter().rev().find(|n| matches!(n.role, Role::Button | Role::ToggleButton | Role::MenuItem) && n.bounds.x > 300. && n.name.contains(label)).unwrap_or_else(|| panic!("missing {label}")).bounds;
                let x = rect.x + rect.w * 0.5;
                let y = rect.y + rect.h * 0.5;
                scene.event(Event::MouseMove { x, y, mods: Mods::NONE }, &mut desk);
                scene.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut desk);
                scene.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut desk);
                frame(&mut scene, &mut screen);
            };
            action("Фильтры");
            action("Провайдер");
            action("Codex");
            let chosen = scene.0.take_effects().into_iter().find_map(|e| if let Effect::Statistics { query, .. } = e { Some(query) } else { None }).unwrap();
            assert!(chosen.filters[&Dimension::Provider].contains("Codex"));
            capture(&mut screen, "dashboard-filters", w, h);
        }
        scene.event(Event::Key { key: Key::Escape, mods: Mods::NONE, pressed: true, repeat: false }, &mut desk);
        frame(&mut scene, &mut screen);
        assert_eq!(scene.accessibility().unwrap().nodes.iter().filter(|n| n.role == Role::Edit).count(), case.running());
    }
}

#[test]
#[ignore = "D3D11 multiple DPI and wide table"]
fn wide_table_and_four_offers() {
    for dpi in [1., 1.25, 1.5, 2.] {
        let (mut scene, updates) = fixture::workspace_at(Case::Scroll(0), Language::Russian, 5000);
        let mut screen = Offscreen::new(1920, 1080, dpi, false).unwrap();
        frame(&mut scene, &mut screen);
        for update in updates {
            scene.0.update(update);
        }
        for _ in 0..7 {
            frame(&mut scene, &mut screen);
        }
        capture(&mut screen, &format!("inline-{}", (dpi * 100.) as u32), 1920, 1080);
    }
    let (mut scene, updates) = fixture::workspace_at(Case::Scroll(1), Language::Russian, 5000);
    let mut screen = Offscreen::new(1600, 920, 1., false).unwrap();
    let mut desk = stage::Desk::default();
    frame(&mut scene, &mut screen);
    for update in updates {
        scene.0.update(update);
    }
    let cold = Instant::now();
    for _ in 0..8 {
        frame(&mut scene, &mut screen);
    }
    let warmup = cold.elapsed();
    let start = Instant::now();
    let mut frames = vec![];
    for i in 0..120 {
        scene.1 = Some(start + Duration::from_secs_f64(i as f64 / 120.));
        if i % 7 == 0 {
            scene.event(Event::Wheel { x: 500., y: 390., dx: 0., dy: if (45..88).contains(&i) { 1. } else { -1. }, precise: false, mods: Mods::SHIFT }, &mut desk);
        }
        let (_, t) = frame(&mut scene, &mut screen);
        frames.push(t[2]);
        if i == 0 || i == 44 {
            capture(&mut screen, &format!("wide-{i}"), 1600, 920);
        }
    }
    frames.sort_by(f64::total_cmp);
    println!("1000 x 20 warmup_8_frames={warmup:?} p50={:.3} p95={:.3} max={:.3}", frames[59], frames[113], frames[119]);
    let (mut scene, updates) = fixture::workspace_fixture(Case::Four, Language::Russian, 5000, true);
    frame(&mut scene, &mut screen);
    for update in updates {
        scene.0.update(update);
    }
    for _ in 0..7 {
        frame(&mut scene, &mut screen);
    }
    capture(&mut screen, "four-suggestions", 1600, 920);
    assert_eq!(scene.accessibility().unwrap().nodes.iter().filter(|n| n.role == Role::Edit && n.help.is_some()).count(), 4);
}
