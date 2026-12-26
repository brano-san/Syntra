#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use melro_core::document::BlockMeta;
use melro_core::ids::{NativeId, ConnectionId};
use melro_core::target::Target;
use melro_core::transcript::{Delivery, OperationRecord, OutputTail, WorkGroup};
use melro_gfx::testing::{Canvas, TestText};
use melro_gfx::text::Gfx;
use melro_gfx::input::{Key, MouseButton, Mods};
use crate::theme::{DARK, LIGHT};

fn block(i: u32, body: Body) -> Arc<Block> {
    Arc::new(Block { id: BlockId(i), at_ms: 0, revision: 1, body })
}
fn prose(i: u32, text: &str) -> Arc<Block> {
    block(i, Body::Assistant { key: NativeId::from("m"), text: text.into(), complete: true })
}
fn group(n: usize) -> WorkGroup {
    let mut group = WorkGroup::default();
    for i in 0..n {
        let mut result = OperationResult::running();
        result.exit_code = Some(0);
        result.status = OperationStatus::Succeeded;
        result.duration_ms = Some(51);
        let operation = Operation { kind: OperationKind::Command, title: "cargo test --offline".into(), input: Some("cargo test".into()), cwd: Some("/work".into()), paths: vec![], background: false };
        group.operations.push(Arc::new(OperationRecord { key: NativeId::from(i.to_string()), operation, result, started_ms: 0, output: OutputTail { text: "running tests\nall tests passed".into(), ..Default::default() } }));
    }
    group
}
fn pending() -> ApprovalRequest {
    ApprovalRequest {
        id: ApprovalId { connection: ConnectionId(21), serial: 1 },
        operation: None,
        blocking: true,
        subject: ApprovalSubject::Command { command: "cargo fmt --all --check".into(), kind: CommandRequest::Run, cwd: Some("/work/melro".into()), extra: vec![] },
        reason: None,
        options: vec![ApprovalOption { id: "allow".into(), kind: ApprovalChoice::AllowOnce, detail: None }, ApprovalOption { id: "no".into(), kind: ApprovalChoice::Deny, detail: None }],
    }
}
fn key(key: Key) -> Event {
    Event::Key { key, mods: Mods::CTRL, pressed: true, repeat: false }
}
struct Test {
    doc: Document,
    view: TranscriptView,
    gfx: Gfx<TestText>,
    area: Rect,
    budget: LayoutBudget,
    status: SessionStatus,
    root: TargetPath,
    ru: bool,
    out: Vec<Effect>,
    find: String,
}
impl Test {
    fn new(blocks: Vec<Arc<Block>>) -> Self {
        let mut doc = Document::new(blocks.iter().map(|b| BlockMeta::of(b)).collect());
        doc.supply(blocks);
        let view = TranscriptView::new(SessionId(33), ViewState::default());
        let root = TargetPath { target: Target::Local, path: "/work".into() };
        Self { doc, view, gfx: Gfx::new(TestText, 512), area: Rect::new(0., 0., 600., 400.), budget: LayoutBudget::default(), status: SessionStatus::default(), root, ru: false, out: Vec::new(), find: String::new() }
    }
    fn ui(&mut self) -> Ui<'_, TestText> {
        Ui { gfx: &mut self.gfx, palette: DARK, scale: 1., text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: self.ru, animate: false, next_frame: None }
    }
    fn frame(&mut self) -> FrameStats {
        let palette = if self.ru { LIGHT } else { DARK };
        self.gfx.begin(palette.background);
        let mut ui = Ui { gfx: &mut self.gfx, palette, scale: 1., text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: self.ru, animate: false, next_frame: None };
        let ctx = DocContext { root: &self.root, status: &self.status, budget: &self.budget, find: &self.find, images: &[], leaves: &[] };
        self.view.frame(&mut ui, self.area, &mut self.doc, &ctx, &mut self.out)
    }
    fn event(&mut self, event: Event) -> Response {
        let ctx = DocContext { root: &self.root, status: &self.status, budget: &self.budget, find: &self.find, images: &[], leaves: &[] };
        self.view.event(&event, self.area, &mut self.doc, &ctx, &mut self.out)
    }
    fn click(&mut self, x: f32, y: f32, clicks: u8) {
        self.event(Event::MouseDown { x, y, clicks, button: MouseButton::Left, mods: Mods::NONE });
        self.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
    }
    fn action(&mut self, f: impl Fn(&Action) -> bool) -> u64 {
        self.view.interact.hits.iter().find(|h| f(&h.action)).unwrap().id
    }
}

#[test]
fn grouping() {
    let mut t = Test::new(vec![]);
    let mut g = group(3);
    let mut task = g.operations[0].as_ref().clone();
    task.operation.kind = OperationKind::TaskControl;
    g.operations.push(Arc::new(task));
    assert_eq!(work::summary(&mut t.ui(), &g, 500.), "Ran 3 commands, created 1 task");
    t.ru = true;
    assert_eq!(work::summary(&mut t.ui(), &g, 500.), "Выполнено 3 команды, создана задача");
    assert_eq!(work::summary(&mut t.ui(), &group(11), 500.), "Выполнено 11 команд");
    assert_eq!(work::summary(&mut t.ui(), &group(21), 500.), "Выполнена 21 команда");
    let last = Arc::make_mut(g.operations.last_mut().unwrap());
    last.result = OperationResult::running();
    last.operation.title = "запускает тесты".into();
    assert_eq!(work::summary(&mut t.ui(), &g, 135.), "Запускает тесты");
}

#[test]
fn fenwick() {
    let metas = vec![BlockMeta::of(&prose(0, "x")); 100000];
    let start = Instant::now();
    let mut h = heights::Heights::build(&metas, 500., 1.);
    eprintln!("100k height rebuild {:?}, {} bytes", start.elapsed(), h.bytes());
    assert_eq!(h.bytes(), 1200000);
    h.set(1, 1111.25);
    for i in [0, 1, 2, 65535, 99999] {
        assert_eq!(h.at(h.top(i)), i)
    }
    let mut small = heights::Heights::build(&metas[..3], 500., 1.);
    small.extend(&metas[..15]);
    assert_eq!(small.top(15), 34. * 15.);
}

#[test]
fn missing_and_copy() {
    let mut t = Test::new(vec![prose(0, "one"), prose(1, "**two**"), prose(2, "[three](https://a.com)")]);
    t.doc.shed(0, 0..1);
    t.frame();
    t.frame();
    assert_eq!(t.out.len(), 1);
    assert!(matches!(&t.out[0],Effect::LoadBlocks{blocks,..} if blocks==&(1..3)));
    t.event(key(Key::Char('A')));
    let a = t.event(key(Key::Char('C'))).pending.unwrap();
    let b = t.event(key(Key::Char('C'))).pending.unwrap();
    assert!(b > a);
    assert!(matches!(t.out.last(),Some(Effect::CopyRange{request,..}) if *request==b));
    t.view.loaded(1..3);
    t.doc.supply([prose(1, "**two**")]);
    t.frame();
    assert!(matches!(t.out.last(),Some(Effect::LoadBlocks{blocks,..}) if blocks==&(2..3)));
    t.doc.supply([prose(2, "[three](https://a.com)")]);
    assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("one\ntwo\nthree".into()));
}

#[test]
fn hit_grapheme_and_link() {
    let mut t = Test::new(vec![prose(0, "**A👩‍💻B** hello [open](src/lib.rs:3:8)")]);
    t.find = "Hello".into();
    t.frame();
    let rect = t.view.interact.texts[0].rect;
    assert!(t.gfx.dl.instances.iter().any(|i| i.color == DARK.amber.alpha(90).0));
    let y = rect.y + 11.;
    let dx = 14.5 * 0.6;
    t.click(rect.x + 1.9 * dx, y, 1);
    assert_eq!(t.view.state.selection.unwrap().0.byte, ("**A👩‍💻".len()) as u64);
    t.click(rect.x + 5.2 * dx, y, 2);
    assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("hello".into()));
    t.click(rect.x + 5.2 * dx, y, 3);
    assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("A👩‍💻B hello open".into()));
    t.click(rect.x + 11. * dx, y, 1);
    assert!(matches!(t.out.last(),Some(Effect::ResolveLink{link,..}) if link=="src/lib.rs:3:8"));
}

#[test]
fn anchor_stays_on_byte() {
    let mut t = Test::new((0..30).map(|i| prose(i, &"long text ".repeat(24))).collect());
    let at = pos(BlockId(10), Leaf::Text, 103);
    t.view.state.scroll = Scroll::Reading { at, offset: 2.5 };
    let verify = |t: &mut Test| {
        t.frame();
        let text = t.view.interact.texts.iter().find(|t| t.block == BlockId(10)).unwrap();
        let y = text.rect.y + text.laid.layout.caret(103, false).y;
        assert!((y + 2.5).abs() < 0.01, "{y}");
        assert_eq!(t.view.state.scroll, Scroll::Reading { at, offset: 2.5 });
    };
    verify(&mut t);
    let mut b = prose(9, &"changed ".repeat(75));
    Arc::make_mut(&mut b).revision = 2;
    t.doc.supply([b]);
    t.view.sync(Applied::Changed(BlockId(9)), &t.doc);
    verify(&mut t);
    t.area.w = 270.;
    verify(&mut t);
    t.view.release_layout();
    assert_eq!(t.view.heap_bytes(), 0);
    verify(&mut t);
}

#[test]
fn huge_code_and_paragraph() {
    let mut t = Test::new(vec![prose(0, &format!("```rust\n{}```", "let x = 1;\n".repeat(100000)))]);
    let start = Instant::now();
    let stats = t.frame();
    eprintln!("100k code {:?}, {} lines, layout {}, budget {:?}", start.elapsed(), stats.code_lines, stats.layout_bytes, t.budget.elapsed());
    assert!((10..100).contains(&stats.code_lines));
    assert!(t.view.heap_bytes() < 1024 * 1024);
    assert!(t.view.interact.texts.iter().any(|t| t.laid.rich.source(0, false) > 1000000));
    let mut t = Test::new(vec![prose(0, &"words ".repeat(250000))]);
    let start = Instant::now();
    let stats = t.frame();
    eprintln!("giant paragraph {:?}, layout {}, budget {:?}", start.elapsed(), stats.layout_bytes, t.budget.elapsed());
    assert!(stats.layout_bytes < 20000);
    assert!(t.view.heap_bytes() < 1024 * 1024);
    for _ in 0..80 {
        if !t.frame().pending {
            break;
        }
    }
    assert!(t.view.interact.texts.iter().any(|t| t.laid.rich.source(0, false) > 1400000));
}

#[test]
fn long_code_line() {
    let mut t = Test::new(vec![prose(0, &format!("```txt\n{}\n```", "q".repeat(500000)))]);
    assert!(t.frame().layout_bytes < 4096);
    t.event(Event::Wheel { x: 100., y: 40., dx: 1000., dy: 0., precise: true, mods: Mods::NONE });
    assert!(t.frame().layout_bytes < 4096);
    for _ in 0..50 {
        if !t.frame().pending {
            break;
        }
    }
    assert!(t.view.interact.texts[0].laid.rich.source(0, false) > 5000);
}

#[test]
fn approval_once_and_stale() {
    let req = pending();
    let mut t = Test::new(vec![block(0, Body::Approval { request: req.clone(), worker: None, resolution: None })]);
    t.status.connection = Some(req.id.connection);
    t.status.approvals.push(melro_core::session::PendingApproval { request: req, worker: None, block: BlockId(0), answered: false });
    t.frame();
    let id = t.action(|a| matches!(a, Action::Reply(..)));
    t.status.connection = Some(ConnectionId(12));
    t.event(Event::A11yInvoke(id));
    assert!(t.out.is_empty());
    t.status.connection = Some(ConnectionId(21));
    t.event(Event::A11yInvoke(id));
    t.event(Event::A11yInvoke(id));
    assert_eq!(t.out.len(), 1);
    assert!(matches!(&t.out[0],Effect::Agent(cmd) if cmd.connection==ConnectionId(21)));
}

#[test]
fn rendered() {
    let req = pending();
    let mut g = group(2);
    let last = Arc::make_mut(&mut g.operations[1]);
    last.result.changes.push(FileChange { path: "src/lib.rs".into(), kind: ChangeKind::Modify, moved_to: None, added: 1, removed: 1, diff: Some("@@ -1 +1 @@\n-let x = 0;\n+let x = 1;".into()) });
    for (w, ru) in [(720, false), (300, true)] {
        let mut t = Test::new(vec![
            block(0, Body::User { key: "q".into(), text: "Can you verify the latest changes?".into(), attachments: vec![], delivery: Delivery::Accepted, steering: false }),
            prose(1, "## Review\n\nSee **the results** in [the report](docs/test.md).\n\n- [x] Run tests\n- [ ] Check formatting\n\n| Module | Result |\n|---|---|\n| UI | Passed |\n\n```rust\nfn main() {\n    let x = 10;\n}\n```"),
            block(2, Body::Work(g.clone())),
            block(3, Body::Approval { request: req.clone(), worker: None, resolution: None }),
        ]);
        t.area = Rect::new(0., 0., w as f32, 920.);
        t.ru = ru;
        t.status.connection = Some(req.id.connection);
        t.status.approvals.push(melro_core::session::PendingApproval { request: req.clone(), worker: None, block: BlockId(3), answered: false });
        t.view.state.expanded = vec![Expanded { block: BlockId(2), operation: None }, Expanded { block: BlockId(2), operation: Some(1) }];
        t.frame();
        let mut canvas = Canvas::new(w, 920);
        canvas.render(&mut t.gfx);
        assert!(canvas.rgba.as_chunks::<4>().0.iter().any(|p| p != &canvas.rgba[0..4]));
        if let Some(dir) = std::env::var_os("MELRO_DOC_SHOTS") {
            let path = std::path::PathBuf::from(dir).join(format!("doc-{w}.rgba"));
            std::fs::write(path, canvas.rgba).unwrap();
        }
    }
}

#[test]
fn expand_stays_and_output_has_absolute_offsets() {
    let mut g = group(1);
    let r = Arc::make_mut(&mut g.operations[0]);
    r.output.dropped = 88000;
    let mut t = Test::new(vec![prose(0, "summary"), block(1, Body::Work(g)), prose(2, &"text ".repeat(1000))]);
    t.view.reveal(BlockId(0));
    t.frame();
    let row = |t: &Test| t.view.interact.hits.iter().find(|h| matches!(h.action, Action::Expand(Expanded { operation: None, .. }))).unwrap().rect;
    let initial = row(&t);
    t.click(initial.x + 3., initial.y + 4., 1);
    t.frame();
    assert_eq!(row(&t).y, initial.y);
    let id = t.action(|a| matches!(a, Action::Expand(Expanded { operation: Some(0), .. })));
    t.event(Event::A11yInvoke(id));
    t.frame();
    let leaf = operation(0, OperationField::Output, 0);
    let line = t.view.interact.texts.iter().find(|t| t.leaf == leaf).unwrap();
    assert_eq!(line.laid.rich.source(0, false), 88000);
    t.view.state.selection = Some((pos(BlockId(1), leaf, 88000), pos(BlockId(1), leaf, 88007)));
    assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("running".into()));
    let id = t.action(|a| matches!(a, Action::Page(..)));
    t.event(Event::A11yInvoke(id));
    t.frame();
    assert_eq!(t.out.len(), 1);
    assert!(matches!(t.out.last(),Some(Effect::LoadLeaf{leaf:l,from:0,limit:65536,..}) if *l==leaf));
    let before = t.view.max;
    t.frame();
    t.frame();
    assert_eq!(before, t.view.max);
}

#[test]
fn manual_scroll_is_only_way_back_to_follow() {
    let mut t = Test::new((0..100).map(|i| prose(i, "item")).collect());
    t.frame();
    assert!(t.view.following());
    t.event(key(Key::Home));
    t.frame();
    assert!(!t.view.following());
    assert_eq!(t.view.top, 0.);
    let b = prose(100, "new");
    let applied = t.doc.apply(melro_core::transcript::Patch::Put { meta: BlockMeta::of(&b), block: b });
    t.view.sync(applied, &t.doc);
    t.frame();
    assert_eq!(t.view.unread_below(), 1);
    t.event(key(Key::PageDown));
    t.frame();
    assert!((t.view.top - 360.).abs() < 1.0);
    t.area.h = 5000.;
    t.frame();
    assert!(!t.view.following());
    t.event(key(Key::End));
    assert!(t.view.following());
}

#[test]
fn giant_middle_and_home() {
    for src in ["A word. ".repeat(120000), format!("```js\n{}```\n", "const x = 1;\n".repeat(100000))] {
        let mut t = Test::new(vec![prose(0, &src)]);
        t.frame();
        t.event(key(Key::Home));
        for _ in 0..70 {
            if !t.frame().pending {
                break;
            }
        }
        assert_eq!(t.view.top, 0.);
        assert!(!t.view.interact.texts.is_empty());
        t.click(t.area.w - 5., t.area.h / 2., 1);
        for _ in 0..80 {
            if !t.frame().pending {
                break;
            }
        }
        let hits = &t.view.interact.texts;
        assert!(!hits.is_empty(), "no hits at {} / {}", t.view.top, t.view.max);
        assert!(hits.iter().any(|hit| hit.laid.rich.source(0, false) > src.len() / 3));
    }
}

#[test]
fn questions_mask_secret_and_use_only_offered_option() {
    let mut req = pending();
    let question = Question { id: "a".into(), header: "Pick".into(), text: "Select one".into(), choices: vec![QuestionChoice { label: "First".into(), description: String::new() }], multiple: true, free_text: true, secret: true };
    req.subject = ApprovalSubject::Questions(vec![question]);
    req.options = vec![ApprovalOption { id: "submit-42".into(), kind: ApprovalChoice::Answer, detail: None }];
    let mut t = Test::new(vec![block(0, Body::Approval { request: req.clone(), worker: None, resolution: None })]);
    t.status.connection = Some(req.id.connection);
    t.status.approvals.push(melro_core::session::PendingApproval { request: req, worker: None, block: BlockId(0), answered: false });
    t.frame();
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(..))));
    let pick = t.action(|a| matches!(a, Action::Choice(..)));
    let edit = t.action(|a| matches!(a, Action::Edit(..)));
    t.event(Event::A11yInvoke(pick));
    t.event(Event::A11yInvoke(edit));
    t.event(Event::Text("sample-answer".into()));
    t.frame();
    let mut nodes = Vec::new();
    t.view.accessibility(33, &mut nodes);
    assert!(!format!("{nodes:?}").contains("sample-answer"));
    let send = t.action(|a| matches!(a, Action::Reply(..)));
    t.event(Event::A11yInvoke(send));
    let Effect::Agent(cmd) = &t.out[0] else { panic!() };
    let melro_core::command::AgentCommand::ResolveApproval { answers, option, .. } = &cmd.command else { panic!() };
    assert_eq!(option, "submit-42");
    assert_eq!(answers.0["a"], ["First", "sample-answer"]);
}

#[test]
fn language_tables_and_continuation() {
    use crate::markdown::syntax::{language, highlight, Tone};
    for name in ["rust", "python", "js", "ts", "typescript", "json", "toml", "yaml", "sh", "powershell", "c", "cpp", "c#", "go", "sql", "html", "css", "diff"] {
        assert!(language(name).is_some(), "{name}");
    }
    let mut state = None;
    let mut out = Vec::new();
    let sql = language("sql").unwrap();
    highlight(sql, "SELECT 1 /*", &mut state, &mut out);
    assert_eq!(out[0].2, Tone::Keyword);
    out.clear();
    highlight(sql, "hi */", &mut state, &mut out);
    assert_eq!(out[0].2, Tone::Comment);
    assert!(state.is_none());
}

#[test]
fn image_overlay_actions_and_loading() {
    let mut t = Test::new(vec![block(0, Body::Image { key: NativeId::from("a"), image: ImageSource::Path("/work/a.png".into()), alt: "Plot".into() })]);
    t.frame();
    t.frame();
    assert_eq!(t.out.len(), 1);
    assert!(matches!(t.out.first(), Some(Effect::DecodeImage { .. })));
    let id = t.action(|a| matches!(a, Action::Picture(..)));
    t.event(Event::A11yInvoke(id));
    t.frame();
    let save = t.action(|a| matches!(a, Action::Resource(OpenAction::Save)));
    t.event(Event::A11yInvoke(save));
    assert!(matches!(t.out.last(),Some(Effect::OpenResource{path,action:OpenAction::Save,..}) if path=="/work/a.png"));
    t.event(key(Key::Escape));
    assert!(t.view.interact.zoom.is_none());
}

#[test]
fn shared_lru_evicts_oldest_and_release_drops_layout() {
    let a = TranscriptView::new(SessionId(1), ViewState::default());
    let b = TranscriptView::new(SessionId(2), ViewState::default());
    let source = "a".repeat(1 << 20);
    for i in 0..25 {
        let mut entry = cache::Cache::default();
        entry.fragment(&source, 0..source.len());
        cache::put(if i == 0 { a.id } else { b.id }, BlockId(i), entry);
    }
    assert_eq!(a.heap_bytes(), 0);
    assert!((1 << 20..=24 << 20).contains(&b.heap_bytes()));
    let id = b.id;
    drop(b);
    assert_eq!(cache::bytes(id), 0);
}

#[test]
fn same_frame_cannot_spend_paragraph_budget_twice() {
    let mut t = Test::new(vec![prose(0, &"one ".repeat(100000))]);
    let now = Instant::now();
    t.budget.begin(now);
    t.budget.used.set(Duration::from_millis(2));
    let ctx = DocContext { root: &t.root, status: &t.status, budget: &t.budget, find: "", images: &[], leaves: &[] };
    let mut ui = Ui { gfx: &mut t.gfx, palette: DARK, scale: 1., text_scale: 1., now, now_ms: 0, pointer: None, russian: false, animate: false, next_frame: None };
    let deferred = t.view.frame(&mut ui, t.area, &mut t.doc, &ctx, &mut t.out);
    assert!(deferred.pending);
    assert_eq!(deferred.layout_bytes, 0);
    assert_eq!(ui.next_frame, Some(Duration::ZERO));
    ui.now += Duration::from_millis(16);
    let next = t.view.frame(&mut ui, t.area, &mut t.doc, &ctx, &mut t.out);
    assert!(next.layout_bytes > 0);
}

#[test]
fn virtual_column_pages_preserve_graphemes_and_offsets() {
    let mut t = Test::new(vec![prose(0, &format!("```\n{}\n```", "👩‍💻".repeat(10000)))]);
    t.frame();
    t.event(Event::Wheel { x: 100., y: 55., dx: 500., dy: 0., precise: true, mods: Mods::NONE });
    for _ in 0..80 {
        if !t.frame().pending {
            break;
        }
    }
    let rich = &t.view.interact.texts[0].laid.rich;
    assert!(rich.text.starts_with("👩‍💻"));
    assert!(rich.source(0, false) > 1000);
    assert_eq!((rich.source(0, false) - 4) % "👩‍💻".len(), 0);
}

#[test]
fn source_offsets_in_output_and_diff() {
    let mut g = group(1);
    let r = Arc::make_mut(&mut g.operations[0]);
    r.output.dropped = 8_000_000_000;
    r.output.text = "file.rs:7:2".into();
    for s in ["-red", "+green"] {
        r.result.changes.push(FileChange { path: "a".into(), kind: ChangeKind::Modify, moved_to: None, added: 0, removed: 0, diff: Some(s.into()) });
    }
    let blocks = [block(0, Body::Work(g))];
    let b = BlockId(0);
    let mut out = String::new();
    copy::copy_text(&blocks, pos(b, operation(0, OperationField::Output, 0), 8_000_000_005), pos(b, operation(0, OperationField::Diff, 1), 2), &mut out);
    assert_eq!(out, "rs:7:2\n-red\n+g");
    let mut t = Test::new(blocks.to_vec());
    t.view.state.expanded = vec![Expanded { block: b, operation: None }, Expanded { block: b, operation: Some(0) }];
    t.frame();
    let id = t.action(|a| matches!(a,Action::Link(s,_) if s=="file.rs:7:2"));
    t.event(Event::A11yInvoke(id));
    assert!(matches!(t.out.last(),Some(Effect::ResolveLink{base,link,..}) if base=="/work" && link=="file.rs:7:2"));
}

#[test]
fn drag_across_missing_bodies() {
    let mut t = Test::new(vec![prose(0, "one"), prose(1, "two"), prose(2, "three")]);
    t.doc.shed(0, 0..1);
    t.frame();
    let y = t.view.interact.missing[1].0.bottom() - 2.;
    t.event(Event::MouseDown { x: 20., y: 20., button: MouseButton::Left, clicks: 1, mods: Mods::NONE });
    t.event(Event::MouseMove { x: 40., y, mods: Mods::NONE });
    t.event(Event::MouseUp { x: 40., y, button: MouseButton::Left, mods: Mods::NONE });
    assert_eq!(t.view.state.selection.unwrap().1, last(BlockId(2)));
    assert!(matches!(t.view.copy(&mut t.doc), CopyResult::Pending(_)));
    t.frame();
    assert!(matches!(t.out.last(),Some(Effect::CopyRange{to,..}) if to.block==BlockId(2)));
}

#[test]
fn mixed_giant_fence_and_text() {
    let src = format!("## Title\n\n```rust\n{}```\n\n**end**", "let x = 1;\n".repeat(100000));
    let mut t = Test::new(vec![prose(0, &src)]);
    let stats = t.frame();
    assert!(stats.code_lines < 30);
    assert!(t.view.interact.texts.iter().any(|t| t.laid.rich.text == "end"));
    t.event(key(Key::Home));
    t.frame();
    assert!(t.view.interact.texts.iter().any(|t| t.laid.rich.text == "Title"));
}
