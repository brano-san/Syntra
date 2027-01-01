use super::*;
use crate::app::preferences::Page;
use std::collections::BTreeMap;
use syntra_core::{document::BlockMeta, transcript::Block};
use syntra_gfx::render::kind;

type Ink = ([u32; 5], f32);

struct Film {
    gfx: Gfx<TestText>,
    start: Instant,
    ms: f64,
    size: (f32, f32),
    scale: f32,
}

impl Film {
    fn new(w: f32, h: f32) -> Self {
        Self { gfx: Gfx::new(TestText, 2048), start: Instant::now() + Duration::from_secs(5), ms: 0., size: (w, h), scale: 1. }
    }

    fn shot(&mut self, a: &mut App, ms: f64) -> Option<Duration> {
        self.ms += ms;
        apply_all(a);
        let now = self.start + Duration::from_secs_f64(self.ms / 1000.);
        a.frame(&mut self.gfx, FrameInfo { now, scale: self.scale, ..info(self.size.0, self.size.1) }).next
    }

    fn ink(&self, region: Rect, across: bool) -> Vec<Ink> {
        let glyphs = self.gfx.dl.instances.iter().filter(|i| matches!(i.kind, kind::GLYPH | kind::LCD_GLYPH) && region.contains(i.rect[0], i.rect[1]));
        glyphs.map(|i| ([i.uv[0].to_bits(), i.uv[1].to_bits(), i.rect[2].to_bits(), i.rect[3].to_bits(), i.rect[usize::from(across)].to_bits()], i.rect[usize::from(!across)])).collect()
    }

    fn whole(&self) -> Rect {
        Rect::new(0., 0., self.size.0, self.size.1)
    }

    fn rest(&mut self, a: &mut App) {
        for _ in 0..60 {
            self.shot(a, 20.);
        }
    }
}

fn shift(before: &[Ink], after: &[Ink]) -> f32 {
    let mut known: HashMap<[u32; 5], Vec<f32>> = HashMap::new();
    for &(glyph, at) in before {
        known.entry(glyph).or_default().push(at);
    }
    let mut votes = BTreeMap::<i32, usize>::new();
    for (glyph, at) in after {
        for from in known.get(glyph).into_iter().flatten() {
            let moved = from - at;
            if moved.abs() < 22. {
                *votes.entry((moved * 4.).round() as i32).or_default() += 1;
            }
        }
    }
    votes.into_iter().max_by_key(|&(moved, count)| (count, -moved.abs())).map_or(0., |(moved, _)| moved as f32 / 4.)
}

fn turn(a: &mut App, cx: &mut Window, (x, y): (f32, f32), (dx, dy): (f32, f32), precise: bool) {
    a.event(Event::Wheel { x, y, dx, dy, precise, mods: Mods::NONE }, cx);
}

struct Part {
    area: Rect,
    fixed: HashSet<([u32; 5], u32)>,
}

fn place((glyph, at): &Ink) -> ([u32; 5], u32) {
    (*glyph, at.to_bits())
}

fn moving_part(film: &mut Film, a: &mut App, cx: &mut Window, at: (f32, f32), across: bool) -> Option<Part> {
    let step = if across { (0.5, 0.) } else { (0., -0.5) };
    let before: HashSet<_> = film.ink(film.whole(), across).iter().map(place).collect();
    turn(a, cx, at, step, true);
    film.shot(a, 20.);
    let after = film.ink(film.whole(), across);
    turn(a, cx, at, (-step.0, -step.1), true);
    film.rest(a);
    let (fixed, changed): (Vec<Ink>, Vec<Ink>) = after.into_iter().partition(|ink| before.contains(&place(ink)));
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, 0f32, 0f32);
    for (glyph, along) in &changed {
        let aside = f32::from_bits(glyph[4]);
        let (x, y) = if across { (*along, aside) } else { (aside, *along) };
        (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
    }
    (changed.len() > 3).then(|| Part { area: Rect::new(left, top, right - left + 1., bottom - top + 1.), fixed: fixed.iter().map(place).collect() })
}

fn movement(film: &mut Film, a: &mut App, part: &Part, frames: usize, across: bool) -> Vec<f32> {
    let ink = |film: &Film| film.ink(part.area, across).into_iter().filter(|ink| !part.fixed.contains(&place(ink))).collect::<Vec<_>>();
    let mut before = ink(film);
    (0..frames)
        .map(|_| {
            film.shot(a, 1000. / 240.);
            let after = ink(film);
            let moved = shift(&before, &after);
            before = after;
            moved
        })
        .collect()
}

fn glides(film: &mut Film, a: &mut App, at: (f32, f32), across: bool, name: &str) -> Option<f32> {
    let mut cx = Window::default();
    film.rest(a);
    let part = moving_part(film, a, &mut cx, at, across)?;
    turn(a, &mut cx, at, if across { (1., 0.) } else { (0., -1.) }, false);
    let moves = movement(film, a, &part, 72, across);
    let total = moves.iter().sum::<f32>();
    assert!(moves[0] > 0., "{name}: {moves:?}");
    assert!(moves.iter().all(|step| *step >= 0. && step.fract() == 0.), "{name}: {moves:?}");
    assert!(moves.iter().filter(|step| **step > 0.).count() >= 8.min(total as usize / 2), "{name}: {moves:?}");
    assert!(moves.iter().all(|step| *step <= (total * 0.2).max(3.)), "{name}: {moves:?}");
    assert!(moves[60..].iter().all(|step| *step == 0.), "{name}: {moves:?}");
    Some(total)
}

fn inside(r: Rect) -> (f32, f32) {
    (r.x + r.w * 0.5, r.y + r.h * 0.5)
}

#[test]
fn every_settings_page_glides() {
    let mut scrolled = vec![];
    for &page in Page::ALL {
        let mut a = scene(1);
        a.motion = true;
        a.show(Panel::Settings, Rect::default());
        a.category(page);
        let mut film = Film::new(1100., 420.);
        let Some(total) = glides(&mut film, &mut a, (700., 260.), false, &format!("{page:?}")) else { continue };
        let max = a.popup.as_ref().map_or(0., |p| p.scroll.max());
        assert!(total == 66. || total == max, "{page:?} {total} of {max}");
        scrolled.push(page);
    }
    assert!(scrolled.len() >= 10, "{scrolled:?}");
}

fn long_reply(a: &mut App, id: SessionId, text: String) {
    let c = a.chats.get_mut(&id).unwrap();
    let block = Arc::new(Block { id: BlockId(c.blocks), revision: 1, at_ms: 0, body: Body::Assistant { key: NativeId::unique(), text, complete: true, summary: None, duration_ms: None } });
    let (from, through) = (c.revision, c.revision + 1);
    a.update(Update::Session(Batch { session: id, from, through, changes: Arc::new(vec![Change::Block { stream: Scope::Foreground, patch: Patch::Put { meta: BlockMeta::of(&block), block } }]) }));
    a.drain();
}

fn numbered(lines: usize) -> String {
    (0..lines).map(|i| format!("Line {i} of the sample {}\n\n", i * 7919 % 1009)).collect()
}

fn calm(panes: usize) -> (App, SessionId) {
    let mut a = scene(panes);
    a.motion = true;
    let ids: Vec<_> = a.chats.keys().copied().collect();
    for id in ids {
        a.chats.get_mut(&id).unwrap().status = SessionStatus::default();
    }
    let id = a.current().unwrap();
    (a, id)
}

#[test]
fn every_window_glides() {
    let mut scrolled = vec![];
    let id = calm(1).1;
    let panels = [
        Panel::Palette,
        Panel::Quota,
        Panel::Shortcuts,
        Panel::Accounts(None),
        Panel::ProviderList(None),
        Panel::ProcessUsage,
        Panel::WorkOptions,
        Panel::Working(0),
        Panel::Chat(id),
        Panel::Commands(id, suggestions::Listing::Help),
        Panel::Workers(id, None),
        Panel::Select(id, Selector::Model),
        Panel::Select(id, Selector::Composer),
        Panel::Select(id, Selector::Project),
        Panel::Select(id, Selector::Permission),
    ];
    for panel in panels {
        let (mut a, id) = calm(1);
        let c = a.chats.get_mut(&id).unwrap();
        for i in 0..40 {
            c.workers.upsert(worker(&format!("w{i}"), &format!("Build part {i}"), WorkerKind::Agent, None));
        }
        let panel = match panel {
            Panel::Chat(_) => Panel::Chat(id),
            Panel::Commands(_, listing) => Panel::Commands(id, listing),
            Panel::Workers(..) => Panel::Workers(id, None),
            Panel::Select(_, selector) => Panel::Select(id, selector),
            other => other,
        };
        let name = format!("{panel:?}");
        a.show(panel, Rect::new(300., 60., 80., 24.));
        let mut film = Film::new(900., 300.);
        film.rest(&mut a);
        let Some(p) = a.popup.as_ref() else { continue };
        if p.scroll.max() == 0. {
            continue;
        }
        let max = p.scroll.max();
        let Some(total) = glides(&mut film, &mut a, (450., 170.), false, &name) else { panic!("{name}") };
        assert!((54. ..=66.).contains(&total) || total == max, "{name} {total} of {max}");
        scrolled.push(name);
    }
    assert!(scrolled.len() >= 7, "{scrolled:#?}");
}

#[test]
fn sidebar_statistics_and_import_glide() {
    let (mut a, _) = calm(1);
    let mut film = Film::new(1000., 300.);
    assert!(glides(&mut film, &mut a, (100., 180.), false, "sidebar").is_some());

    let (mut a, _) = calm(1);
    a.stats.open = true;
    let mut report = syntra_core::statistics::Report { history_count: 800, from: "2026-12-02".into(), to: "2026-12-31".into(), first: "2026-12-02".into(), ..Default::default() };
    report.chart = (2..=31).map(|i| syntra_core::statistics::Bucket { tracked: true, label: format!("2026-12-{i:02}"), ..Default::default() }).collect();
    report.total.turns = 42;
    a.receive_stats(0, Some(Arc::new(report)));
    let mut film = Film::new(1000., 420.);
    assert_eq!(glides(&mut film, &mut a, (600., 300.), false, "statistics"), Some(66.));

    let (mut a, _) = calm(1);
    a.open_import(None);
    let folders: Vec<_> = (0..60).map(|i| format!("D:/folder{i}")).collect();
    super::history::browse_import(&mut a, super::history::import_listing_rows(&folders.iter().map(String::as_str).collect::<Vec<_>>()));
    let mut film = Film::new(1100., 620.);
    assert_eq!(glides(&mut film, &mut a, (650., 480.), false, "import"), Some(66.));
}

#[test]
fn conversation_code_and_composer_glide() {
    let (mut a, id) = calm(1);
    long_reply(&mut a, id, format!("~~~text\n{}\n~~~\n\n{}", (0..400).map(|i| format!("w{i} ")).collect::<String>(), numbered(120)));
    let mut film = Film::new(1200., 800.);
    film.rest(&mut a);
    a.focus_field(Field::Composer(id));
    let stream = a.chats.get_mut(&id).unwrap().streams.get_mut(&Scope::Foreground).unwrap();
    stream.view.reveal(BlockId(stream.document.len() as u32 - 1));
    stream.draw.clear();
    let area = button(&a, &Action::Doc(id));
    let middle = (area.x + area.w / 2., area.y + area.h * 0.6);
    assert_eq!(glides(&mut film, &mut a, middle, false, "conversation"), Some(66.));
    let stream = a.chats.get_mut(&id).unwrap().streams.get_mut(&Scope::Foreground).unwrap();
    stream.view.reveal(BlockId(stream.document.len() as u32 - 1));
    stream.draw.clear();
    film.rest(&mut a);
    let code = (area.x + area.w / 2., area.y + 50.);
    assert_eq!(glides(&mut film, &mut a, code, true, "wide code"), Some(57.));
    a.chats.get_mut(&id).unwrap().editor.insert(&numbered(80), false);
    film.rest(&mut a);
    let field = button(&a, &Action::Field(Field::Composer(id)));
    let up = Event::Wheel { x: field.x + 40., y: field.y + 40., dx: 0., dy: 12., precise: true, mods: Mods::NONE };
    a.event(up, &mut Window::default());
    assert_eq!(glides(&mut film, &mut a, (field.x + 40., field.y + 40.), false, "composer"), Some(66.));
}

#[test]
fn a_gliding_draft_keeps_its_line_breaks() {
    let (mut a, id) = calm(1);
    let mut film = Film::new(1000., 700.);
    film.rest(&mut a);
    a.focus_field(Field::Composer(id));
    let words: String = (0..900u32).map(|i| "w".repeat(1 + (i.wrapping_mul(2_654_435_761) >> 27) as usize % 11) + " ").collect();
    a.chats.get_mut(&id).unwrap().editor.insert(&words, false);
    film.rest(&mut a);
    let field = button(&a, &Action::Field(Field::Composer(id)));
    let at = (field.x + 40., field.y + 60.);
    let inner = Rect::new(field.x, field.y + 24., field.w, field.h - 90.);
    let rows = |film: &Film| {
        let mut rows: BTreeMap<i32, Vec<(u32, [u32; 5])>> = BTreeMap::new();
        for ([u, v, w, h, x], y) in film.ink(inner, false) {
            rows.entry(y.round() as i32 / 4).or_default().push((x, [u, v, w, h, 0]));
        }
        rows.into_values().collect::<Vec<_>>()
    };
    let mut seen = rows(&film);
    assert!(seen.len() > 4, "{}", seen.len());
    let mut cx = Window::default();
    for frame in 0..120 {
        if frame % 12 == 0 {
            turn(&mut a, &mut cx, at, (0., if frame < 84 { 1. } else { -1. }), false);
        }
        film.shot(&mut a, 1000. / 120.);
        let now = rows(&film);
        let fresh = now[1..now.len() - 1].iter().filter(|row| !seen.contains(row)).count();
        assert!(fresh <= 1, "frame {frame}: {fresh} rows changed their words");
        seen = now;
    }
}

#[test]
fn a_wheel_at_the_end_changes_nothing_and_requests_no_frame() {
    let (mut a, id) = calm(1);
    long_reply(&mut a, id, numbered(120));
    let mut film = Film::new(1200., 800.);
    film.rest(&mut a);
    let area = button(&a, &Action::Doc(id));
    let middle = (area.x + area.w / 2., area.y + area.h * 0.6);
    let requested = |a: &mut App, at: (f32, f32), dy: f32, precise: bool| {
        let mut cx = Window::default();
        turn(a, &mut cx, at, (0., dy), precise);
        cx.frames
    };
    for precise in [false, true] {
        assert_eq!(requested(&mut a, middle, -1., precise), 0, "conversation end, precise {precise}");
        assert!(!a.chats[&id].streams[&Scope::Foreground].draw.is_empty());
    }
    assert!(requested(&mut a, middle, 1., false) > 0);
    film.rest(&mut a);
    a.chats.get_mut(&id).unwrap().editor.insert(&numbered(80), false);
    film.rest(&mut a);
    let field = button(&a, &Action::Field(Field::Composer(id)));
    let inside = (field.x + 40., field.y + 60.);
    assert_eq!(requested(&mut a, inside, -1., false), 0, "composer end");
    assert!(requested(&mut a, inside, 1., false) > 0);
    film.rest(&mut a);
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Appearance);
    film.rest(&mut a);
    let page = (700., 400.);
    for precise in [false, true] {
        assert_eq!(requested(&mut a, page, 1., precise), 0, "settings top, precise {precise}");
    }
    assert!(requested(&mut a, page, -1., false) > 0);
}

#[test]
fn closing_or_switching_a_window_leaves_no_movement_behind() {
    let (mut a, _) = calm(1);
    let mut cx = Window::default();
    let mut film = Film::new(1100., 420.);
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Appearance);
    film.rest(&mut a);
    for _ in 0..5 {
        turn(&mut a, &mut cx, (700., 260.), (0., -1.), false);
    }
    film.shot(&mut a, 8.);
    assert!(a.popup.as_ref().unwrap().scroll.moving());
    a.category(Page::Chat);
    for _ in 0..30 {
        film.shot(&mut a, 8.);
        let scroll = a.popup.as_ref().unwrap().scroll;
        assert!(!scroll.moving() && scroll.offset() == 0.);
    }
    turn(&mut a, &mut cx, (700., 260.), (0., -1.), false);
    film.shot(&mut a, 8.);
    a.popup = None;
    film.rest(&mut a);
    a.show(Panel::Settings, Rect::default());
    film.rest(&mut a);
    let scroll = a.popup.as_ref().unwrap().scroll;
    assert!(!scroll.moving() && scroll.offset() == 0.);
}

#[test]
fn a_chat_keeps_its_own_movement_when_another_one_is_shown() {
    let (mut a, first) = calm(1);
    let mut cx = Window::default();
    let second = a.chats.keys().copied().find(|id| *id != first).unwrap();
    let mut film = Film::new(1200., 700.);
    let top = |a: &App, id: SessionId| a.chats[&id].streams[&Scope::Foreground].view.state().scroll;
    long_reply(&mut a, first, numbered(300));
    a.run(Action::Working(second), Rect::default(), &mut cx);
    film.rest(&mut a);
    long_reply(&mut a, second, numbered(300));
    film.rest(&mut a);
    let area = button(&a, &Action::Doc(second));
    turn(&mut a, &mut cx, inside(area), (0., 4.), false);
    film.rest(&mut a);
    let kept = top(&a, second);
    a.run(Action::Working(first), Rect::default(), &mut cx);
    film.rest(&mut a);
    let area = button(&a, &Action::Doc(first));
    for _ in 0..6 {
        turn(&mut a, &mut cx, inside(area), (0., 1.), false);
    }
    film.shot(&mut a, 8.);
    let left = top(&a, first);
    a.run(Action::Working(second), Rect::default(), &mut cx);
    film.rest(&mut a);
    assert_eq!(top(&a, second), kept);
    a.run(Action::Working(first), Rect::default(), &mut cx);
    film.rest(&mut a);
    assert_eq!(top(&a, first), left);
}

#[test]
fn scrolling_reuses_the_drawing_of_other_panes() {
    let (mut a, _) = calm(3);
    let mut cx = Window::default();
    let mut film = Film::new(1600., 900.);
    film.rest(&mut a);
    let shown: Vec<_> = a.surface.hits.iter().filter_map(|h| if let Action::Doc(id) = a.surface.actions[h.action].1 { Some(id) } else { None }).collect();
    assert_eq!(shown.len(), 4);
    for &id in &shown {
        long_reply(&mut a, id, numbered(60));
    }
    film.rest(&mut a);
    let mark = |a: &mut App, id: SessionId| {
        let stream = a.chats.get_mut(&id).unwrap().streams.get_mut(&Scope::Foreground).unwrap();
        assert!(!stream.draw.is_empty());
        stream.draw[0].radius = 77.;
    };
    for &id in &shown {
        mark(&mut a, id);
    }
    let marked = |a: &App, id: SessionId| a.chats[&id].streams[&Scope::Foreground].draw.first().is_some_and(|i| i.radius == 77.);
    let area = button(&a, &Action::Doc(shown[0]));
    turn(&mut a, &mut cx, inside(area), (0., 2.), false);
    for _ in 0..80 {
        film.shot(&mut a, 1000. / 240.);
        assert!(!marked(&a, shown[0]));
        assert!(shown[1..].iter().all(|&id| marked(&a, id)));
    }
    mark(&mut a, shown[0]);
    a.show(Panel::Settings, Rect::default());
    film.shot(&mut a, 8.);
    for &id in &shown {
        mark(&mut a, id);
    }
    turn(&mut a, &mut cx, (800., 450.), (0., -1.), false);
    for _ in 0..40 {
        film.shot(&mut a, 1000. / 240.);
        assert!(shown.iter().all(|&id| marked(&a, id)));
    }
}

#[test]
fn a_still_app_requests_no_frames_after_the_movement() {
    let mut a = App::new(true);
    a.motion = true;
    let mut cx = Window::default();
    let mut film = Film::new(1100., 420.);
    a.show(Panel::Settings, Rect::default());
    a.category(Page::Appearance);
    film.rest(&mut a);
    let quiet = film.shot(&mut a, 20.);
    assert!(quiet.is_none_or(|delay| delay > Duration::from_millis(50)), "{quiet:?}");
    turn(&mut a, &mut cx, (700., 260.), (0., -1.), false);
    let mut frames = 0;
    while film.shot(&mut a, 1000. / 240.).is_some_and(|delay| delay.is_zero()) {
        frames += 1;
        assert!(frames < 60);
    }
    assert!(frames > 20, "{frames}");
    for _ in 0..40 {
        let next = film.shot(&mut a, 1000. / 240.);
        assert!(next.is_none_or(|delay| !delay.is_zero()), "{next:?}");
    }
}

#[test]
fn display_scales_keep_whole_pixels_and_the_same_logical_distance() {
    for scale in [1.25, 1.5, 1.75, 2.] {
        let (mut a, id) = calm(1);
        long_reply(&mut a, id, numbered(200));
        let mut film = Film::new(1200. * scale, 800. * scale);
        film.scale = scale;
        film.rest(&mut a);
        let area = button(&a, &Action::Doc(id));
        turn(&mut a, &mut Window::default(), inside(area), (0., 10.), true);
        let chat = glides(&mut film, &mut a, inside(area), false, &format!("chat at {scale}")).unwrap();
        a.show(Panel::Settings, Rect::default());
        a.category(Page::Shortcuts);
        let settings = glides(&mut film, &mut a, (700. * scale, 500. * scale), false, &format!("settings at {scale}")).unwrap();
        assert!((chat - 66. * scale).abs() <= 1. && (settings - 66. * scale).abs() <= 1., "{scale}: {chat} {settings}");
    }
}
