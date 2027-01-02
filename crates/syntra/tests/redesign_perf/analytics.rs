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
                scene.event(Event::Wheel { x: 620., y: 370., dx: 0., dy: if w == 900 { -255. } else { -204. } / 66., precise: true, mods: Mods::NONE }, &mut desk);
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
        for (i, dy) in [0., -255., -272., -204., -204.].into_iter().enumerate() {
            if dy != 0. {
                scene.event(Event::Wheel { x: w as f32 * 0.7, y: 370., dx: 0., dy: dy / 66., precise: true, mods: Mods::NONE }, &mut desk);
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
                scene.event(Event::Wheel { x: 600., y: 390., dx: 0., dy: 68. / 66., precise: true, mods: Mods::NONE }, &mut desk);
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
            scene.event(Event::Wheel { x: 900., y: 390., dx: 0., dy: 50. / 66., precise: true, mods }, &mut desk);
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

#[test]
fn december_trends_and_cache_views() {
    for (w, h, dpi, lang) in [(1440, 940, 1., Language::English), (950, 840, 1.25, Language::Russian)] {
        let ru = lang == Language::Russian;
        let (mut scene, updates) = fixture::workspace_at(Case::One, lang, 5000);
        let mut desk = stage::Desk::default();
        let mut screen = Offscreen::new(w, h, dpi, false).unwrap();
        frame(&mut scene, &mut screen);
        for u in updates {
            scene.0.update(u);
        }
        frame(&mut scene, &mut screen);
        let action = |s: &mut Scene, role: Role, en: &str, rus: &str| {
            let name = if ru { rus } else { en };
            s.accessibility().unwrap().nodes.iter().find(|n| n.role == role && n.name == name).map(|n| n.id)
        };
        let open = action(&mut scene, Role::Button, "Statistics", "Статистика").unwrap();
        scene.event(Event::A11yInvoke(open), &mut desk);
        frame(&mut scene, &mut screen);
        let request = scene.0.take_effects().into_iter().find_map(|e| if let Effect::Statistics { request, .. } = e { Some(request) } else { None }).unwrap();
        let mut r = Report { from: "2026-12-27".into(), to: "2026-12-31".into(), first: "2026-12-27".into(), today: "2026-12-31".into(), interval: Interval::Day, zone: "UTC".into(), midnight_ms: 100000, ..Default::default() };
        let mut total = Totals::default();
        for day in 27..=31 {
            let label = format!("2026-12-{day}");
            let n = day - 26;
            let input = 75000 * n;
            let cached = 10000 * n * n;
            let output = 1900 * n;
            let mut b = Bucket { tracked: true, label: label.clone(), timestamp: label, ..Default::default() };
            if day != 29 {
                b.totals = Totals { turns: 1, measured: 1, input: Some(input), cache_base: Some(input), cached: Some(cached), output: Some(output), tokens: Some(input + output), ..Default::default() };
                b.series.insert("Claude".into(), b.totals.clone());
                total.turns += 1;
                total.measured += 1;
                *total.input.get_or_insert(0) += input;
                *total.cache_base.get_or_insert(0) += input;
                *total.cached.get_or_insert(0) += cached;
                *total.output.get_or_insert(0) += output;
                *total.tokens.get_or_insert(0) += input + output;
            }
            r.chart.push(b);
        }
        r.total = total;
        scene.0.update(Update::Statistics { request, report: Some(Arc::new(r.clone())) });
        let start = Instant::now();
        let mut step = 0;
        let mut render = |s: &mut Scene, screen: &mut Offscreen| {
            for _ in 0..2 {
                step += 1;
                s.1 = Some(start + Duration::from_millis(300 * step));
                frame(s, screen);
            }
        };
        render(&mut scene, &mut screen);
        let scroll = |s: &mut Scene, dy: f32, desk: &mut stage::Desk| {
            s.event(Event::Wheel { x: w as f32 * 0.75, y: 400., dx: 0., dy: dy / (66. * dpi), precise: true, mods: Mods::NONE }, desk);
        };
        let mut zoom = None;
        for _ in 0..15 {
            zoom = action(&mut scene, Role::ToggleButton, "Tracked dates", "Дни наблюдения");
            if let Some(key) = zoom {
                let top = scene.accessibility().unwrap().nodes.iter().find(|n| n.id == key).unwrap().bounds.y;
                scroll(&mut scene, top.min(245. * dpi) - top, &mut desk);
                render(&mut scene, &mut screen);
                zoom = action(&mut scene, Role::ToggleButton, "Tracked dates", "Дни наблюдения");
                break;
            }
            scroll(&mut scene, -140., &mut desk);
            render(&mut scene, &mut screen);
        }
        let zoom = zoom.unwrap();
        let tree = scene.accessibility().unwrap();
        let disabled = tree.nodes.iter().find(|n| n.id == zoom).unwrap();
        assert!(disabled.focusable && !disabled.enabled && disabled.help.is_some());
        scene.event(Event::A11yFocus(zoom), &mut desk);
        render(&mut scene, &mut screen);
        capture(&mut screen, &format!("december-{w}-exact"), w, h);
        r.from = "2026-12-02".into();
        r.chart.splice(0..0, (2..27).map(|i| Bucket { label: format!("2026-12-{i:02}"), ..Default::default() }));
        scene.0.update(Update::Statistics { request, report: Some(Arc::new(r)) });
        render(&mut scene, &mut screen);
        let zoom = action(&mut scene, Role::ToggleButton, "Tracked dates", "Дни наблюдения").unwrap();
        assert!(scene.accessibility().unwrap().nodes.iter().any(|n| n.id == zoom && n.enabled));
        scene.event(Event::A11yInvoke(zoom), &mut desk);
        render(&mut scene, &mut screen);
        capture(&mut screen, &format!("december-{w}-tracked"), w, h);
        for (role, en, rus, suffix) in [(Role::Button, "Trend settings", "Настройки динамики", "settings"), (Role::MenuItem, "Metric", "Показатель", "metrics")] {
            let key = action(&mut scene, role, en, rus).unwrap();
            scene.event(Event::A11yInvoke(key), &mut desk);
            render(&mut scene, &mut screen);
            capture(&mut screen, &format!("december-{w}-{suffix}"), w, h);
        }
        scene.event(Event::Key { key: Key::Escape, mods: Mods::NONE, pressed: true, repeat: false }, &mut desk);
        render(&mut scene, &mut screen);
        assert!(action(&mut scene, Role::MenuItem, "Metric", "Показатель").is_none());
        for _ in 0..30 {
            if let Some(key) = action(&mut scene, Role::Button, "Cache hit rate", "Доля попаданий") {
                let top = scene.accessibility().unwrap().nodes.iter().find(|n| n.id == key).unwrap().bounds.y;
                scroll(&mut scene, top.min(310. * dpi) - top, &mut desk);
                break;
            }
            scroll(&mut scene, -155., &mut desk);
            render(&mut scene, &mut screen);
        }
        render(&mut scene, &mut screen);
        capture(&mut screen, &format!("december-{w}-volume"), w, h);
        for (en, rus) in [("Reads", "Чтение"), ("Misses", "Промахи"), ("Cache hit rate", "Доля попаданий")] {
            let key = action(&mut scene, Role::Button, en, rus).unwrap();
            scene.event(Event::A11yInvoke(key), &mut desk);
            render(&mut scene, &mut screen);
            if en == "Misses" {
                assert!(scene.accessibility().unwrap().nodes.iter().any(|n| n.name == if ru { "Промахи" } else { "Misses" } && n.selected == Some(false)));
                capture(&mut screen, &format!("december-{w}-output"), w, h);
            }
        }
        capture(&mut screen, &format!("december-{w}-rate"), w, h);
        let info = action(&mut scene, Role::Button, "Cache coverage", "Охват данных о кеше").unwrap();
        scene.event(Event::A11yFocus(info), &mut desk);
        render(&mut scene, &mut screen);
        capture(&mut screen, &format!("december-{w}-coverage"), w, h);
        assert!(action(&mut scene, Role::Button, "Misses", "Промахи").is_none());
    }
}

#[test]
#[ignore = "native import fixtures with Local Claude and WSL Codex"]
fn import_coverage_examples() {
    use syntra_ui::{effect::Snapshot, model::HostStatus};
    use syntra_core::{
        history::{Preview, Listing},
        target::TargetFacts,
    };
    for (provider, target, total, unreadable, name) in [(ProviderKind::Claude, Target::Local, 99, 2, "local-claude"), (ProviderKind::Codex, Target::wsl("test", "Ubuntu", "demo"), 3, 1, "wsl-codex")] {
        let wsl = Target::wsl("test", "Ubuntu", "demo");
        let (w, h) = (1440, 1000);
        let mut scene = Scene(App::new(false), None, None);
        let mut desk = stage::Desk::default();
        let mut screen = Offscreen::new(w, h, 1., false).unwrap();
        frame(&mut scene, &mut screen);
        let settings = Settings { last_import_provider: Some(provider), language: Language::English, theme: ThemeChoice::Dark, reduce_motion: true, ..Default::default() };
        scene.0.update(Update::Loaded(Box::new(Snapshot { settings, targets: vec![Target::Local, wsl.clone()], ..Default::default() })));
        scene.0.update(Update::Host {
            target: wsl,
            status: HostStatus::Ready(TargetFacts { registration: Some("test".into()), os: "linux".into(), distro: Some("Ubuntu".into()), user: "demo".into(), home: "/home/demo".into(), uid: Some(1000), helper_version: "test".into() }),
        });
        let mut click = |role, label: &str| {
            frame(&mut scene, &mut screen);
            let tree = scene.accessibility().unwrap();
            let id = tree.nodes.iter().find(|n| n.role == role && n.name.contains(label)).unwrap_or_else(|| panic!("missing {label} {:?}", tree.nodes.iter().filter(|n| n.role == role).map(|n| &n.name).collect::<Vec<_>>())).id;
            scene.event(Event::A11yInvoke(id), &mut desk);
        };
        click(Role::Button, "Settings");
        click(Role::Tab, "Import");
        if !target.is_local() {
            click(Role::Button, "Local ·");
            click(Role::MenuItem, "Ubuntu");
        }
        frame(&mut scene, &mut screen);
        let request = scene
            .0
            .take_effects()
            .into_iter()
            .find_map(|e| match e {
                Effect::BrowseImport { request, provider: p, target: t } if p == provider && t == target => Some(request),
                _ => None,
            })
            .unwrap();
        let mut listing = Listing { unreadable, ..Default::default() };
        for i in 0..total {
            let directory = if i == 1 { "/demo/Studio" } else { "/demo/Orchard" };
            listing.rows.push(Arc::new(Preview {
                lineage: Default::default(),
                provider,
                file: TargetPath { target: target.clone(), path: format!("{directory}/{i}.jsonl").into() },
                source: HistorySource { session: format!("sample-{:08}", total - i).into(), profile: 8, directory: directory.into(), agent: None },
                title: if i < 2 { "Review the release notes".into() } else { format!("Workspace tests · {}", total - i) },
                at_ms: 0,
                last_activity_ms: 0,
                date: Some("2026-12-29 11:15".into()),
                count: None,
                size: 10500 + i * 134,
                model: None,
                damaged: false,
            }));
        }
        scene.0.update(Update::ImportListing { request, listing });
        for _ in 0..3 {
            frame(&mut scene, &mut screen);
        }
        let tree = scene.accessibility().unwrap();
        assert_eq!(tree.nodes.iter().filter(|n| n.role == Role::ListItem && n.name == "Review the release notes").count(), 2);
        capture(&mut screen, &format!("import-{name}"), w, h);
    }
}

#[test]
#[ignore = "D3D11 update notice snapshots"]
fn update_notice_at_startup() {
    use syntra_core::update::{Phase, Release, Status, Step, Failure};
    for (w, h, dpi, lang) in [(1400, 900, 1., Language::Russian), (960, 820, 1.25, Language::English), (540, 920, 1.5, Language::Russian), (640, 420, 1., Language::English)] {
        let ru = lang == Language::Russian;
        let (mut scene, updates) = if ru {
            fixture::workspace_at(Case::One, lang, 5000)
        } else {
            let settings = Settings { language: lang, theme: ThemeChoice::Light, ..Settings::default() };
            let snapshot = syntra_ui::effect::Snapshot { settings, targets: vec![Target::Local], ..Default::default() };
            (Scene(App::new(false), None, None), vec![Update::Loaded(Box::new(snapshot))])
        };
        let mut desk = stage::Desk::default();
        let mut screen = Offscreen::new(w, h, dpi, false).unwrap();
        frame(&mut scene, &mut screen);
        for u in updates {
            scene.0.update(u);
        }
        let notes = if ru {
            "## Что изменилось\n- В списке агентов можно сворачивать группы.\n- Скачивание обновления продолжается с места остановки.\n- В поиске появились фильтры по статусу."
        } else {
            "## Changes\n- Collapse groups in the agents menu.\n- Resume an interrupted download.\n- Filter search results by status."
        };
        let status = |phase| Status { phase, release: Some(Release { version: "0.7.0".into(), notes: notes.into() }), ..Status::default() };
        let start = Instant::now();
        for (i, (name, phase)) in
            [("offer", Phase::Available), ("notes", Phase::Available), ("download", Phase::Downloading { received: 3_120_000, total: 8_000_000 }), ("retry", Phase::Retry(Step::Download, Failure::Network)), ("ready", Phase::Ready)].into_iter().enumerate()
        {
            scene.0.update_status(status(phase));
            if name == "notes" {
                let tree = scene.accessibility().unwrap();
                let button = tree.nodes.iter().find(|n| n.role == Role::Button && n.name == if ru { "Что нового" } else { "What’s new" }).unwrap();
                scene.event(Event::A11yInvoke(button.id), &mut desk);
            }
            for ms in [0, 250] {
                scene.1 = Some(start + Duration::from_millis(i as u64 * 300 + ms));
                frame(&mut scene, &mut screen);
            }
            let tree = scene.accessibility().unwrap();
            let notice = tree.nodes.iter().find(|n| n.role == Role::Alert && n.name.contains("Syntra")).unwrap();
            assert!(notice.bounds.x >= 0. && notice.bounds.right() <= w as f32 && notice.bounds.bottom() <= h as f32);
            if name == "offer" {
                for input in tree.nodes.iter().filter(|n| n.role == Role::Edit && n.focusable) {
                    assert!(notice.bounds.bottom() <= input.bounds.y || notice.bounds.y >= input.bounds.bottom(), "notice {:?} overlaps input {:?}", notice.bounds, input.bounds);
                }
            }
            if name == "notes" {
                assert!(scene.0.take_effects().iter().any(|e| matches!(e, Effect::OpenUrl { url } if url == &format!("{}/releases/tag/v0.7.0", env!("CARGO_PKG_REPOSITORY")))));
            }
            capture(&mut screen, &format!("notice-{w}-{name}"), w, h);
        }
    }
}
