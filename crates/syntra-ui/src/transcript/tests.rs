#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
mod navigator;
mod directives;
mod activity;
mod reading_drift;
mod diagram_math;
mod expanded_content;
mod transcript_audit;
mod gestures;
mod progress;
mod prompts;
mod image_stability;
mod workload;
use syntra_core::document::BlockMeta;
use syntra_core::ids::{NativeId, ConnectionId};
use syntra_core::target::Target;
use syntra_core::transcript::{Delivery, OperationRecord, OutputTail, WorkGroup};
use syntra_gfx::testing::{Canvas, TestText};
use syntra_gfx::text::Gfx;
use syntra_gfx::input::{Key, MouseButton, Mods};
use crate::theme::{DARK, LIGHT};

fn block(i: u32, body: Body) -> Arc<Block> {
    Arc::new(Block { id: BlockId(i), at_ms: 0, revision: 1, body })
}
fn prose(i: u32, text: &str) -> Arc<Block> {
    block(i, Body::Assistant { key: NativeId::from("m"), text: text.into(), complete: true, summary: None, duration_ms: None })
}
fn group(n: usize) -> WorkGroup {
    let mut group = WorkGroup::default();
    for i in 0..n {
        let mut result = OperationResult::running();
        result.exit_code = Some(0);
        result.status = OperationStatus::Succeeded;
        result.duration_ms = Some(51);
        let operation = Operation { invocation: None, kind: OperationKind::Command, title: "cargo test --offline".into(), input: Some("cargo test".into()), cwd: Some("/work".into()), paths: vec![], background: false };
        group.operations.push(Arc::new(OperationRecord { key: NativeId::from(i.to_string()), operation, result, started_ms: 0, output: OutputTail { text: "running tests\nall tests passed".into(), ..Default::default() } }));
    }
    group
}
fn pending() -> ApprovalRequest {
    ApprovalRequest {
        id: ApprovalId { connection: ConnectionId(21), serial: 1 },
        operation: None,
        blocking: true,
        subject: ApprovalSubject::Command { command: "cargo fmt --all --check".into(), kind: CommandRequest::Run, cwd: Some("/work/syntra".into()), extra: vec![] },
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
    detail: syntra_core::records::ActivityDetail,
    out: Vec<Effect>,
    find: String,
}
impl Test {
    fn new(blocks: Vec<Arc<Block>>) -> Self {
        let mut doc = Document::new(blocks.iter().map(|b| BlockMeta::of(b)).collect());
        doc.supply(blocks);
        let view = TranscriptView::new(SessionId(33), ViewState::default());
        let root = TargetPath { target: Target::Local, path: "/work".into() };
        Self { doc, view, gfx: Gfx::new(TestText, 512), area: Rect::new(0., 0., 600., 400.), budget: LayoutBudget::default(), status: SessionStatus::default(), root, ru: false, detail: Default::default(), out: Vec::new(), find: String::new() }
    }
    fn ui(&mut self) -> Ui<'_, TestText> {
        Ui { reading_width: 760., activity_detail: self.detail, gfx: &mut self.gfx, palette: DARK, scale: 1., text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: self.ru, animate: false, next_frame: None }
    }
    fn frame(&mut self) -> FrameStats {
        self.frame_at(Instant::now())
    }
    fn frame_at(&mut self, now: Instant) -> FrameStats {
        self.frame_in(now, &[])
    }
    fn frame_with_leaves(&mut self, leaves: &[LeafPage]) -> FrameStats {
        self.frame_in(Instant::now(), leaves)
    }
    fn frame_in(&mut self, now: Instant, leaves: &[LeafPage]) -> FrameStats {
        let palette = if self.ru { LIGHT } else { DARK };
        self.gfx.begin(palette.background);
        let mut ui = Ui { reading_width: 760., activity_detail: self.detail, gfx: &mut self.gfx, palette, scale: 1., text_scale: 1., now, now_ms: 0, pointer: None, russian: self.ru, animate: false, next_frame: None };
        let ctx = DocContext { root: &self.root, status: &self.status, budget: &self.budget, find: &self.find, images: &[], leaves, wheel: Default::default() };
        self.view.frame(&mut ui, self.area, &mut self.doc, &ctx, &mut self.out)
    }
    fn event(&mut self, event: Event) -> Response {
        let ctx = DocContext { root: &self.root, status: &self.status, budget: &self.budget, find: &self.find, images: &[], leaves: &[], wheel: Default::default() };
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

fn append(test: &mut Test, text: &mut String, revision: u32, suffix: &str) -> FrameStats {
    let patch = syntra_core::transcript::Patch::AppendText { block: BlockId(0), revision, at: text.len() as u64, text: suffix.into(), lines: 0 };
    let applied = test.doc.apply(patch);
    test.view.sync(applied, &test.doc);
    text.push_str(suffix);
    test.frame()
}

fn assert_same_layout(test: &Test, text: &str) {
    let mut reference = Test::new(vec![prose(0, text)]);
    reference.frame();
    let (actual, expected) = (&test.view.interact.texts, &reference.view.interact.texts);
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual.laid.rich, expected.laid.rich);
        let place = |laid: &super::cache::Laid| laid.layout.lines().iter().map(|line| (line.range.clone(), line.width, line.runs.len())).collect::<Vec<_>>();
        assert_eq!(place(&actual.laid), place(&expected.laid));
    }
}

#[test]
fn superseded_assistant_snapshot_disappears_without_a_gap() {
    let mut test = Test::new(vec![prose(0, ""), prose(1, "Original")]);
    test.frame();
    let original_height = test.view.heights.measured_height();
    for mut block in [prose(1, ""), prose(2, "Replacement")] {
        Arc::make_mut(&mut block).revision = 2;
        let applied = test.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&block), block });
        test.view.sync(applied, &test.doc);
    }
    test.frame();
    assert_same_layout(&test, "Replacement");
    assert_eq!(test.view.heights.height(1), 0.);
    assert_eq!(test.view.heights.measured_height(), original_height);
}

#[test]
fn a_growing_paragraph_keeps_its_finished_lines() {
    let sentence = "Слово, word (and more): **bold text**, `code`, then a [link](https://example.com/path) — конец. ";
    let mut text = sentence.repeat(60);
    let mut test = Test::new(vec![prose(0, &text)]);
    test.frame();
    let grown = "Next, **a bold tail** arrives; `let x = 1;` and שלום עולם with 日本語のテキスト. Конец!";
    let mut revision = 1;
    for chunk in grown.chars().collect::<Vec<_>>().chunks(3) {
        revision += 1;
        let stats = append(&mut test, &mut text, revision, &chunk.iter().collect::<String>());
        assert!(stats.layout_bytes < 900, "{} bytes laid out again", stats.layout_bytes);
        assert_same_layout(&test, &text);
    }
    append(&mut test, &mut text, revision + 1, "\n\nAnother paragraph, with its own words.");
    assert_same_layout(&test, &text);
}

#[test]
fn grouping() {
    let mut t = Test::new(vec![]);
    let mut g = group(3);
    let mut task = g.operations[0].as_ref().clone();
    task.key = "task".into();
    task.operation.kind = OperationKind::TaskControl;
    g.operations.push(Arc::new(task));
    assert_eq!(work::summary(&mut t.ui(), &g, 500.), "Managed 1 task · Ran 3 commands");
    t.ru = true;
    assert_eq!(work::summary(&mut t.ui(), &g, 500.), "Обработал задачу · Выполнил 3 команды");
    assert_eq!(work::summary(&mut t.ui(), &group(11), 500.), "Выполнил 11 команд");
    assert_eq!(work::summary(&mut t.ui(), &group(21), 500.), "Выполнил 21 команду");
    let last = Arc::make_mut(g.operations.last_mut().unwrap());
    last.result = OperationResult::running();
    last.operation.title = "запускает тесты".into();
    assert_eq!(work::summary(&mut t.ui(), &g, 135.), "Запускает тесты");
    Arc::make_mut(g.operations.last_mut().unwrap()).operation.title = "wait".into();
    assert_eq!(work::summary(&mut t.ui(), &g, 500.), "Выполнил 3 команды · ожидание агентов");
    Arc::make_mut(g.operations.last_mut().unwrap()).result.status = OperationStatus::Succeeded;
    assert_eq!(work::summary(&mut t.ui(), &g, 500.), "Выполнил 3 команды");
}

#[test]
fn fenwick() {
    let metas = vec![BlockMeta::of(&prose(0, "x")); 100000];
    let start = Instant::now();
    let mut h = heights::Heights::build(&metas, 500., 1., true);
    eprintln!("100k height rebuild {:?}, {} bytes", start.elapsed(), h.bytes());
    assert!(h.bytes() <= 450000);
    h.set(1, 1111.25);
    for i in [0, 1, 2, 65535, 99999] {
        assert_eq!(h.at(h.top(i)), i)
    }
    let mut small = heights::Heights::build(&metas[..3], 500., 1., true);
    small.extend(&metas[..15]);
    assert_eq!(small.top(15), 68. * 15.);
    small.extend(&metas);
    assert!(small.bytes() <= 450000);
    small.set(1, 1111.25);
    for i in [31, 32, 63, 64, 95, 512, 65000, 99999] {
        assert_eq!(small.top(i), h.top(i));
        assert_eq!(small.at(h.top(i)), i);
    }
}

#[test]
fn heights_grow_and_invalidate_across_group_boundaries() {
    let metas = vec![BlockMeta::of(&prose(0, "x")); 100001];
    let mut h = heights::Heights::build(&metas[..100000], 500., 1., true);
    h.extend(&metas);
    assert!(h.bytes() < 480000);
    h.rebuild(&[], 500., 1.);
    assert_eq!(h.at(0.), 0);
    assert_eq!(h.top(0), 0.);
    let mut values = Vec::new();
    for i in 0..271 {
        h.extend(&metas[..=i]);
        let value = 40.25 + i as f32;
        h.set(i, value);
        values.push(value as f64);
    }
    let mut measured = values.iter().sum::<f64>();
    assert_eq!(h.measured_height(), measured);
    for i in [0, 31, 32, 63, 65, 128, 270] {
        h.invalidate(i, &metas);
        measured -= values[i];
        values[i] = 68.;
    }
    assert_eq!(h.measured_height(), measured);
    let mut y = 0.;
    for (i, &v) in values.iter().enumerate() {
        assert_eq!(h.height(i), v);
        assert_eq!(h.top(i), y);
        assert_eq!(h.at(y), i);
        assert_eq!(h.at(y + v - 0.01), i);
        y += v;
    }
    assert_eq!(h.top(usize::MAX), y);
    assert_eq!(h.at(y), values.len() - 1);
}

#[test]
fn streaming_output_limits_reloads_while_painting_the_last_command() {
    let id = BlockId(0);
    let mut work = group(1);
    let previous = block(0, Body::Work(work.clone()));
    let mut t = Test::new(vec![previous.clone()]);
    t.doc.shed(0, 0..0);
    let at = work.operations[0].output.end();
    let change = t.doc.apply(syntra_core::transcript::Patch::Output { block: id, operation: "0".into(), index: 0, generation: 0, at, text: "more".into() });
    t.view.sync(change, &t.doc);
    for _ in 0..3 {
        t.frame();
        assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { .. }]));
        t.out.clear();
        t.view.loaded(0..1);
        assert!(!t.doc.supply([previous.clone()]));
        t.view.sync(Applied::Changed(id), &t.doc);
    }
    let refresh = t.doc.output_refresh(id).unwrap();
    t.frame_at(refresh - Duration::from_millis(1));
    assert!(t.out.is_empty());
    assert!(t.view.interact.missing.is_empty());
    t.frame_at(refresh);
    t.frame_at(refresh + Duration::from_millis(10));
    assert!(matches!(t.out.as_slice(), [Effect::LoadBlocks { .. }]));
    t.view.loaded(0..1);
    Arc::make_mut(&mut work.operations[0]).output.push("more");
    assert!(t.doc.supply([block(0, Body::Work(work))]));
    t.view.sync(Applied::Changed(id), &t.doc);
    t.out.clear();
    t.frame_at(refresh + Duration::from_secs(1));
    assert!(t.out.is_empty());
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
fn quote_refuses_partial_or_oversized_text_without_scheduling_a_copy() {
    let mut group = group(1);
    Arc::make_mut(&mut group.operations[0]).output.dropped = 100;
    let oversized = prose(0, &"x".repeat(64 << 10));
    let many = (0..129).map(|id| prose(id, "x")).collect();
    for (blocks, expected) in [(vec![block(0, Body::Work(group))], Label::QuoteMissing), (vec![oversized], Label::QuoteLimit), (many, Label::QuoteLimit), (vec![prose(0, "")], Label::QuoteEmpty)] {
        let mut t = Test::new(blocks);
        t.view.state.expanded.push(Expanded::new(BlockId(0), None));
        t.event(key(Key::Char('A')));
        let quote = t.view.quote_request(&t.doc, 0).unwrap();
        let response = t.view.text_command(TextCommand::Quote(quote), &mut t.doc, &mut t.out);
        assert_eq!(response.quote, Some(Err(expected)));
        assert!(response.clipboard.is_none() && response.pending.is_none());
        assert!(t.out.is_empty() && t.view.queued.is_none());
    }
}

#[test]
fn copy_and_quote_use_visible_command_order_and_skip_hidden_edits() {
    let b = BlockId(0);
    let mut group = group(3);
    Arc::make_mut(&mut group.operations[0]).operation.title = "first".into();
    Arc::make_mut(&mut group.operations[2]).operation.title = "second".into();
    let edit = Arc::make_mut(&mut group.operations[1]);
    edit.operation.kind = OperationKind::Edit;
    edit.output.dropped = 100;
    edit.result.changes.push(FileChange { path: "hidden.rs".into(), kind: ChangeKind::Modify, moved_to: None, added: 1, removed: 0, diff: Some("+hidden-only-2718".into()) });
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.view.state.expanded = vec![Expanded::new(b, None), Expanded::new(b, Some(1))];
    t.frame();
    let a = pos(b, operation(0, OperationField::Title, 0), 0);
    let z = pos(b, operation(2, OperationField::Title, 0), 6);
    for selection in [(a, z), (z, a)] {
        t.view.state.selection = Some(selection);
        assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("first\nsecond".into()));
        let quote = t.view.quote_request(&t.doc, 0).unwrap();
        assert_eq!(t.view.quote_text(&t.doc, quote), Ok("first\nsecond".into()));
    }
    let stale = t.view.quote_request(&t.doc, 0).unwrap();
    t.view.state.expanded.push(Expanded { section: Some(1), ..Expanded::new(b, None) });
    assert_eq!(t.view.quote_text(&t.doc, stale), Err(Label::QuoteChanged));
    assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("first\nsecond".into()));
    let diff = operation(1, OperationField::Diff, 0);
    assert_eq!(t.view.copy_range(&t.doc, pos(b, diff, 0), pos(b, diff, u64::MAX), None), CopyResult::Ready("+hidden-only-2718".into()));
    let page = [t.doc.block(b).unwrap().clone()];
    t.doc.shed(0, 0..0);
    assert!(matches!(t.view.copy(&mut t.doc), CopyResult::Pending(_)));
    let Some(Effect::CopyRange { from, to, russian, root, activity, .. }) = t.view.queued.take() else { panic!() };
    t.view.detail = syntra_core::records::ActivityDetail::Detailed;
    t.view.state.expanded.clear();
    let mut out = String::new();
    copy::copy_text(&page, from, to, &mut out, russian, &root, activity.as_deref());
    assert_eq!(out, "first\nsecond");
}

#[test]
fn reasoning_in_a_selection_follows_the_visual_timeline() {
    use syntra_core::records::ActivityDetail::*;
    use syntra_core::transcript::WorkItem;
    let b = BlockId(0);
    let mut group = group(2);
    Arc::make_mut(&mut group.operations[0]).operation.title = "first".into();
    Arc::make_mut(&mut group.operations[1]).operation.title = "second".into();
    group.reasoning.push("note".into());
    group.order = vec![WorkItem::Operation, WorkItem::Reasoning, WorkItem::Operation];
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    let a = pos(b, operation(0, OperationField::Title, 0), 0);
    let z = pos(b, operation(1, OperationField::Title, 0), 6);
    let note = pos(b, Leaf::Text, 2);
    for detail in [Compact, Detailed] {
        t.detail = detail;
        t.view.state.expanded = vec![Expanded { section: (detail == Detailed).then_some(1), ..Expanded::new(b, None) }];
        t.frame();
        for (start, end, expected) in [(a, z, "first\nnote\nsecond"), (note, a, "first\nno"), (z, note, "te\nsecond"), (pos(b, Leaf::Text, 0), z, "note\nsecond")] {
            t.view.state.selection = Some((start, end));
            t.frame();
            assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready(expected.into()));
            let quote = t.view.quote_request(&t.doc, 0).unwrap();
            assert_eq!(t.view.quote_text(&t.doc, quote), Ok(expected.into()));
        }
        let stale = t.view.quote_request(&t.doc, 0).unwrap();
        t.detail = Standard;
        t.frame();
        assert_eq!(t.view.quote_text(&t.doc, stale), Err(Label::QuoteChanged));
    }
}

#[test]
fn paged_copy_uses_the_rendered_paths_and_language_for_both_bounds() {
    let file = |id, title: &str| {
        let mut g = group(1);
        let r = Arc::make_mut(&mut g.operations[0]);
        r.operation.title = title.into();
        r.operation.input = None;
        r.output = OutputTail::default();
        block(id, Body::Work(g))
    };
    let start = file(0, syntra_core::phrase!("/work/src/first.rs", "/work/src/начало.rs"));
    let end = file(129, syntra_core::phrase!("/work/tests/last.rs", "/work/tests/конец.rs"));
    let mut blocks = vec![start];
    blocks.extend((1..129).map(|i| prose(i, "**OK**")));
    blocks.push(end);
    let mut t = Test::new(blocks.clone());
    t.ru = true;
    t.view.state.expanded = vec![Expanded::new(BlockId(129), None)];
    t.frame();
    assert!(t.contains("tests/конец.rs"));
    let title = operation(0, OperationField::Title, 0);
    let a = pos(BlockId(0), title, "src/на".len() as u64);
    let b = pos(BlockId(129), title, "tests/кон".len() as u64);
    t.view.state.selection = Some((b, a));
    let pending = t.event(key(Key::Char('C'))).pending.unwrap();
    let Effect::CopyRange { request, from, to, russian, root, activity, .. } = t.out.pop().unwrap() else { panic!() };
    assert_eq!((request, from, to), (pending, a, b));
    t.ru = false;
    t.root.path = "/different".into();
    t.frame();
    let mut out = String::new();
    for page in blocks.chunks(128) {
        copy::copy_text(page, from, to, &mut out, russian, &root, activity.as_deref());
    }
    assert_eq!(out, format!("чало.rs\n{}tests/кон", "OK\n".repeat(128)));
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
    t.out.clear();
    t.root.target = Target::wsl("id", "Ubuntu", "demo");
    t.event(Event::MouseDown { x: rect.x + 11. * dx, y, button: MouseButton::Right, clicks: 1, mods: Mods::NONE });
    assert!(matches!(t.out.as_slice(),[Effect::ResolveLink{target:Target::Wsl(_),link,base,..}] if link=="src/lib.rs:3:8" && base=="/work"));
}

#[test]
fn redraw_reuses_label_storage_and_removes_obsolete_nodes() {
    let mut t = Test::new(vec![prose(0, "Original\n\nObsolete")]);
    t.frame();
    let original = t.view.interact.nodes.iter().find(|n| n.name == "Original").unwrap();
    let (id, storage) = (original.id, original.name.as_ptr());
    t.frame();
    let redrawn = t.view.interact.nodes.iter().find(|n| n.id == id).unwrap();
    assert_eq!(redrawn.name, "Original");
    assert_eq!(redrawn.name.as_ptr(), storage);
    let mut replacement = prose(0, "Edited");
    Arc::make_mut(&mut replacement).revision += 1;
    t.doc.supply([replacement]);
    t.view.sync(Applied::Changed(BlockId(0)), &t.doc);
    t.frame();
    assert!(t.contains("Edited"));
    assert!(!t.contains("Original"));
    assert!(!t.contains("Obsolete"));
    let mut fresh = Test::new(vec![prose(0, "Edited")]);
    fresh.frame();
    let names = |test: &Test| test.view.interact.nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&t), names(&fresh));
}

#[test]
fn search_highlights_original_utf8_after_case_expansion() {
    let mut t = Test::new(vec![prose(0, "İ текст\n\nРусский текст")]);
    let highlights = |t: &Test| t.gfx.dl.instances.iter().filter(|i| i.color == DARK.amber.alpha(90).0).count();
    t.find = "i".into();
    t.frame();
    assert_eq!(highlights(&t), 1);
    t.find = "ТЕКСТ".into();
    t.frame();
    assert_eq!(highlights(&t), 2);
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
        assert!((y + 2.5).abs() <= 0.5, "{y}");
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
fn followup_acp_file_label_marks_direction_controls() {
    let path = "src/\u{202e}txt.rs";
    let mut req = pending();
    req.subject = ApprovalSubject::Edit { changes: vec![FileChange { path: path.into(), kind: ChangeKind::Add, moved_to: None, added: 1, removed: 0, diff: Some("+a\n".into()) }] };
    let mut t = interactive(req);
    t.frame();
    assert!(t.contains("src/⟨U+202E⟩txt.rs"));
    assert!(t.view.interact.nodes.iter().any(|n| n.help.as_deref() == Some("src/⟨U+202E⟩txt.rs")));
    assert!(t.view.interact.hits.iter().any(|h| matches!(&h.action,Action::Link(s,_) if s==path)));
}

#[test]
fn review_acp_diff_marks_direction_controls() {
    let mut req = pending();
    req.subject = ApprovalSubject::Edit { changes: vec![FileChange { path: "index.rs".into(), kind: ChangeKind::Add, moved_to: None, added: 1, removed: 0, diff: Some("@@ -0,0 +1 @@\n+echo \u{202e}olleh\u{202c}\n".into()) }] };
    let mut t = interactive(req);
    t.frame();
    let line = &t.view.interact.texts.iter().find(|h| h.laid.rich.text.starts_with("+echo")).unwrap().laid.rich;
    assert_eq!(line.text, "+echo ⟨U+202E⟩olleh⟨U+202C⟩");
    assert_eq!(line.source(line.text.len(), true) - line.origin().unwrap(), "+echo \u{202e}olleh\u{202c}".len());
}

#[test]
fn review_acp_expanded_command_marks_direction_controls() {
    let mut g = group(1);
    let r = Arc::make_mut(&mut g.operations[0]);
    r.operation.input = Some("echo \u{202e}olleh\u{202c}".into());
    r.operation.invocation = Some(Invocation::CommandLine);
    let mut t = Test::new(vec![block(0, Body::Work(g))]);
    t.view.set_provider(ProviderKind::Acp(AcpAgent::Qwen));
    t.view.state.expanded = [None, Some(0)].map(|operation| Expanded::new(BlockId(0), operation)).to_vec();
    t.frame();
    assert!(t.contains("Ran echo ⟨U+202E⟩olleh⟨U+202C⟩"));
    let line = &t.view.interact.texts.iter().find(|h| matches!(h.leaf, Leaf::Operation { field: OperationField::Input, .. })).unwrap().laid.rich;
    assert_eq!(line.text, "echo ⟨U+202E⟩olleh⟨U+202C⟩");
    assert_eq!(line.source(line.text.len(), true), "echo \u{202e}olleh\u{202c}".len());
    let copy = t.view.interact.hits.iter().find(|h| matches!(h.action, Action::Copy(..))).unwrap().id;
    assert_eq!(t.event(Event::A11yInvoke(copy)).clipboard.as_deref(), Some("echo \u{202e}olleh\u{202c}"));
}

#[test]
fn acp_approval_exposes_direction_controls_and_copies_original_command() {
    let command = "echo \u{202e}olleh\u{202c} world \u{2066}a\u{2069}";
    for (width, ru) in [(320, true), (620, false)] {
        let mut req = pending();
        req.subject = ApprovalSubject::Command { command: command.into(), cwd: Some("/srv/other".into()), kind: CommandRequest::Run, extra: vec!["is_background: true".into()] };
        req.options[1] = ApprovalOption { id: "never".into(), kind: ApprovalChoice::DenyAlways, detail: Some("Block this".into()) };
        let mut t = Test::new(vec![block(0, Body::Approval { request: req.clone(), answers: None, worker: None, resolution: None })]);
        t.view.set_provider(ProviderKind::Acp(AcpAgent::Qwen));
        t.area = Rect::new(0., 0., width as f32, 460.);
        t.ru = ru;
        t.status.connection = Some(req.id.connection);
        t.status.approvals.push(syntra_core::session::PendingApproval { request: req.clone(), worker: None, failures: 0, block: BlockId(0), answered: false });
        t.frame();
        let shown = &t.view.interact.texts.iter().find(|t| t.laid.rich.text.starts_with("echo ")).unwrap().laid.rich;
        assert_eq!(shown.text, "echo ⟨U+202E⟩olleh⟨U+202C⟩ world ⟨U+2066⟩a⟨U+2069⟩");
        let after = shown.source(shown.text.len(), true);
        assert_eq!(after, command.len());
        assert_eq!(shown.source(shown.text.find("world").unwrap(), false), command.find("world").unwrap());
        let mut copied = String::new();
        copy::copy_text(std::slice::from_ref(t.doc.block(BlockId(0)).unwrap()), first(BlockId(0)), pos(BlockId(0), Leaf::Text, after as u64), &mut copied, ru, "", None);
        assert_eq!(copied, command);
        let label = if ru { "Всегда отклонять · Block this" } else { "Always deny · Block this" };
        assert!(t.view.interact.nodes.iter().any(|n| n.name == label));
        let id = t.action(|a| matches!(a, Action::Reply(_, _, 1)));
        t.event(Event::A11yInvoke(id));
        assert!(matches!(&t.out[0],Effect::Agent(cmd) if matches!(&cmd.command,syntra_core::command::AgentCommand::ResolveApproval {option,..} if option=="never")));
    }
}

#[test]
fn approval_once_and_stale() {
    let req = pending();
    let mut t = Test::new(vec![block(0, Body::Approval { answers: None, request: req.clone(), worker: None, resolution: None })]);
    t.status.connection = Some(req.id.connection);
    t.status.approvals.push(syntra_core::session::PendingApproval { request: req, worker: None, block: BlockId(0), answered: false, failures: 0 });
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
            block(0, Body::User { answers: None, key: "q".into(), text: "Can you verify the latest changes?".into(), attachments: vec![], delivery: Delivery::Accepted, steering: false }),
            prose(1, "## Review\n\nSee **the results** in [the report](docs/test.md).\n\n- [x] Run tests\n- [ ] Check formatting\n\n| Module | Result |\n|---|---|\n| UI | Passed |\n\n```rust\nfn main() {\n    let x = 10;\n}\n```"),
            block(2, Body::Work(g.clone())),
            block(3, Body::Approval { answers: None, request: req.clone(), worker: None, resolution: None }),
        ]);
        t.area = Rect::new(0., 0., w as f32, 920.);
        t.ru = ru;
        t.status.connection = Some(req.id.connection);
        t.status.approvals.push(syntra_core::session::PendingApproval { request: req.clone(), worker: None, block: BlockId(3), answered: false, failures: 0 });
        t.view.state.expanded = vec![Expanded::new(BlockId(2), None), Expanded::new(BlockId(2), Some(1))];
        t.frame();
        let mut canvas = Canvas::new(w, 920);
        canvas.render(&mut t.gfx);
        assert!(canvas.rgba.as_chunks::<4>().0.iter().any(|p| p != &canvas.rgba[0..4]));
        if let Some(dir) = std::env::var_os("SYNTRA_DOC_SHOTS") {
            let path = std::path::PathBuf::from(dir).join(format!("doc-{w}.rgba"));
            std::fs::write(path, canvas.rgba).unwrap();
        }
    }
}

#[test]
fn expand_stays_and_output_has_absolute_offsets() {
    let mut g = group(2);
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
    let before = t.view.scroll.max;
    t.frame();
    t.frame();
    assert_eq!(before, t.view.scroll.max);
}

#[test]
fn visible_end_restores_follow_after_resize() {
    let mut t = Test::new((0..100).map(|i| prose(i, "item")).collect());
    t.frame();
    assert!(t.view.following());
    t.event(key(Key::Home));
    t.frame();
    assert!(!t.view.following());
    assert_eq!(t.view.scroll.top, 0.);
    let b = prose(100, "new");
    let applied = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&b), block: b });
    t.view.sync(applied, &t.doc);
    t.frame();
    assert_eq!(t.view.unread_below(), 1);
    t.event(key(Key::PageDown));
    t.frame();
    assert!((t.view.scroll.top - 360.).abs() < 1.0);
    t.area.h = 8500.;
    t.frame();
    assert!(t.view.following());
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
        assert_eq!(t.view.scroll.top, 0.);
        assert!(!t.view.interact.texts.is_empty());
        t.click(t.area.w - 5., t.area.h / 2., 1);
        let jumped = t.frame();
        assert_eq!(jumped.missing_text, 0);
        assert!(jumped.visible_text > 0, "{jumped:?}");
        for _ in 0..80 {
            if !t.frame().pending {
                break;
            }
        }
        let hits = &t.view.interact.texts;
        assert!(!hits.is_empty(), "no hits at {} / {}", t.view.scroll.top, t.view.scroll.max);
        assert!(hits.iter().any(|hit| hit.laid.rich.source(0, false) > src.len() / 3));
    }
}

#[test]
fn keyboard_questions_require_explicit_submission_and_reject_stale_actions() {
    let press = |key| Event::Key { key, mods: Mods::NONE, pressed: true, repeat: false };
    let mut request = pending();
    let choices = ["Yes", "No"].map(|label| QuestionChoice { label: label.to_owned(), description: String::new() }).to_vec();
    request.subject = ApprovalSubject::Questions(vec![Question { id: "pick".into(), header: String::new(), text: "Continue?".into(), choices, multiple: false, free_text: false, secret: false, optional: false }]);
    request.options = vec![ApprovalOption { id: "submit".into(), kind: ApprovalChoice::Answer, detail: None }];
    for reconnect in [false, true] {
        let mut t = Test::new(vec![block(0, Body::Approval { answers: None, request: request.clone(), worker: None, resolution: None })]);
        t.frame();
        assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Choice(..) | Action::Reply(..))));
        t.status.connection = Some(request.id.connection);
        t.status.approvals.push(syntra_core::session::PendingApproval { request: request.clone(), worker: None, block: BlockId(0), answered: false, failures: 0 });
        t.frame();
        for key in [Key::Tab, Key::Down, Key::Space] {
            t.event(press(key));
            t.frame();
        }
        let mut nodes = Vec::new();
        t.view.accessibility(33, &mut nodes);
        assert!(nodes.iter().any(|node| node.name.contains("No") && node.selected == Some(true)));
        assert!(t.out.is_empty());
        t.event(press(Key::Tab));
        t.frame();
        let reply = t.action(|a| matches!(a, Action::Reply(..)));
        if reconnect {
            t.status.connection = Some(ConnectionId(34));
        }
        t.event(press(Key::Enter));
        t.event(Event::A11yInvoke(reply));
        if reconnect {
            assert!(t.out.is_empty());
        } else {
            assert_eq!(t.out.len(), 1);
            let Effect::Agent(cmd) = &t.out[0] else { panic!() };
            let syntra_core::command::AgentCommand::ResolveApproval { id, answers, .. } = &cmd.command else { panic!() };
            assert_eq!(id, &request.id);
            assert_eq!(answers.0["pick"], ["No"]);
        }
        t.frame();
        assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Choice(..) | Action::Reply(..))));
    }
}

#[test]
fn questions_mask_secret_and_use_only_offered_option() {
    let mut req = pending();
    let question = Question { id: "a".into(), header: "Pick".into(), text: "Select one".into(), choices: vec![QuestionChoice { label: "First".into(), description: String::new() }], multiple: true, free_text: true, secret: true, optional: false };
    req.subject = ApprovalSubject::Questions(vec![question]);
    req.options = vec![ApprovalOption { id: "submit-42".into(), kind: ApprovalChoice::Answer, detail: None }];
    let mut t = Test::new(vec![block(0, Body::Approval { answers: None, request: req.clone(), worker: None, resolution: None })]);
    t.status.connection = Some(req.id.connection);
    t.status.approvals.push(syntra_core::session::PendingApproval { request: req, worker: None, block: BlockId(0), answered: false, failures: 0 });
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
    let ctx = DocContext { root: &t.root, status: &t.status, budget: &t.budget, find: &t.find, images: &[], leaves: &[], wheel: Default::default() };
    let refused = t.view.event_with_paste(&Event::A11yInvoke(send), t.area, &mut t.doc, &ctx, &mut t.out, &[BlockId(0)]);
    assert!(refused.refused == Some(BlockId(0)) && t.out.is_empty());
    t.event(Event::A11yInvoke(send));
    let Effect::Agent(cmd) = &t.out[0] else { panic!() };
    let syntra_core::command::AgentCommand::ResolveApproval { answers, option, .. } = &cmd.command else { panic!() };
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
fn opening_gallery_preserves_original_image_source() {
    let mut t = Test::new(vec![block(0, Body::Image { key: NativeId::from("a"), image: ImageSource::Path("/work/a.png".into()), alt: "Plot".into() })]);
    t.frame();
    t.frame();
    assert_eq!(t.out.len(), 1);
    assert!(matches!(t.out.first(), Some(Effect::DecodeImage { .. })));
    let id = t.action(|a| matches!(a, Action::Picture(..)));
    let image = t.event(Event::A11yInvoke(id)).gallery.unwrap();
    assert_eq!(image.source, ImageSource::Path("/work/a.png".into()));
    assert_eq!(image.location, ImageLocation { block: BlockId(0), index: 0 });
    assert!(matches!(image.decode(1, u32::MAX), Effect::DecodeImage { max_side: u32::MAX, .. }));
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
fn exhausted_prefetch_budget_still_renders_visible_paragraphs() {
    let mut t = Test::new(vec![prose(0, &"one ".repeat(100000))]);
    let now = Instant::now();
    t.budget.begin(now);
    t.budget.used.set(Duration::from_millis(2));
    let ctx = DocContext { root: &t.root, status: &t.status, budget: &t.budget, find: "", images: &[], leaves: &[], wheel: Default::default() };
    let mut ui = Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut t.gfx, palette: DARK, scale: 1., text_scale: 1., now, now_ms: 0, pointer: None, russian: false, animate: false, next_frame: None };
    let deferred = t.view.frame(&mut ui, t.area, &mut t.doc, &ctx, &mut t.out);
    assert!(!deferred.pending);
    assert!(deferred.visible_text > 0);
    assert!(deferred.layout_bytes > 0 && deferred.layout_bytes < 16384);
    assert_eq!(deferred.missing_text, 0);
    ui.now += Duration::from_millis(16);
    let next = t.view.frame(&mut ui, t.area, &mut t.doc, &ctx, &mut t.out);
    assert_eq!(next.layout_bytes, 0);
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
    let mut t = Test::new(blocks.to_vec());
    t.view.state.expanded = vec![Expanded::new(b, None), Expanded::new(b, Some(0))];
    let activity = t.view.activity_view(first(b), last(b));
    copy::copy_text(&blocks, pos(b, operation(0, OperationField::Output, 0), 8_000_000_005), pos(b, operation(0, OperationField::Diff, 1), 2), &mut out, false, "", Some(&activity));
    assert_eq!(out, "rs:7:2\n-red\n+g");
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

#[test]
#[ignore]
fn million_word_scroll_cost() {
    let source = "Read the report and compare the results. Проверим таблицу ещё раз. ".repeat(9);
    assert_eq!(source.split_whitespace().count(), 99);
    let mut t = Test::new((0..10000).map(|i| prose(i, &format!("**{i}** {source}"))).collect());
    t.area = Rect::new(0., 0., 760., 900.);
    t.frame();
    let mut times = Vec::new();
    for i in 0..1050 {
        let start = Instant::now();
        t.view.seek(t.view.scroll.top - 55., false, scroll::Input::new("wheel", "benchmark", -55.));
        std::hint::black_box(t.frame());
        if i >= 50 {
            times.push(start.elapsed())
        }
    }
    times.sort_unstable();
    eprintln!("million words 1000 frames p50 {:?} p95 {:?} p99 {:?}", times[499], times[949], times[989]);
}

fn interactive(request: ApprovalRequest) -> Test {
    let mut t = Test::new(vec![block(0, Body::Approval { answers: None, request: request.clone(), worker: None, resolution: None })]);
    t.status.connection = Some(request.id.connection);
    t.status.approvals.push(syntra_core::session::PendingApproval { request, block: BlockId(0), answered: false, failures: 0, worker: None });
    t
}

fn press(k: Key) -> Event {
    Event::Key { key: k, mods: Mods::NONE, pressed: true, repeat: false }
}

impl Test {
    fn contains(&self, s: &str) -> bool {
        self.view.interact.nodes.iter().any(|n| n.name.contains(s))
    }
    fn render_at(&mut self, scale: f32, dark: bool, ms: i64, motion: bool, images: &[ImageInfo]) -> (FrameStats, Option<Duration>) {
        self.render_time(scale, dark, ms, motion, images, Instant::now())
    }
    fn render_time(&mut self, scale: f32, dark: bool, ms: i64, motion: bool, images: &[ImageInfo], now: Instant) -> (FrameStats, Option<Duration>) {
        let palette = if dark { DARK } else { LIGHT };
        self.gfx.begin(palette.background);
        let mut ui = Ui { reading_width: 760., activity_detail: self.detail, gfx: &mut self.gfx, palette, scale, text_scale: 1., now, now_ms: ms, pointer: None, russian: self.ru, animate: motion, next_frame: None };
        let ctx = DocContext { root: &self.root, status: &self.status, budget: &self.budget, find: &self.find, images, leaves: &[], wheel: Default::default() };
        let stats = self.view.frame(&mut ui, self.area, &mut self.doc, &ctx, &mut self.out);
        (stats, ui.next_frame)
    }
}

#[test]
fn expand_collapse_at_end_keeps_header_and_hides_jump() {
    let mut t = Test::new(vec![prose(0, "Start"), block(1, Body::Work(group(2))), prose(2, "Finish")]);
    let row = |t: &Test, op| t.view.interact.hits.iter().find(|h| matches!(h.action,Action::Expand(e) if e.operation==op)).unwrap().rect;
    t.frame();
    let summary = row(&t, None);
    t.click(summary.x + 4., summary.y + 8., 1);
    t.frame();
    assert!(t.view.following());
    assert_eq!(row(&t, None).y, summary.y);
    let operation = row(&t, Some(0));
    t.click(operation.x + 4., operation.y + 8., 1);
    t.frame();
    assert!(t.view.following());
    t.area.h = 220.;
    t.view.reveal(BlockId(0));
    t.frame();
    assert!(!t.view.following());
    let before = row(&t, Some(0));
    t.click(before.x + 4., before.y + 8., 1);
    t.frame();
    assert_eq!(row(&t, Some(0)).y, before.y);
    assert!(t.view.following());
    t.event(key(Key::End));
    t.frame();
    let before = row(&t, None);
    t.click(before.x + 4., before.y + 8., 1);
    t.frame();
    assert_eq!(row(&t, None).y, before.y);
    assert!(t.view.following());
}

#[test]
fn options_wrap_preserve_order_and_decisions_reopen() {
    let mut req = pending();
    req.options.insert(1, ApprovalOption { id: "session".into(), kind: ApprovalChoice::AllowSession, detail: None });
    req.options.insert(2, ApprovalOption { id: "rule".into(), kind: ApprovalChoice::AllowRule { rule: "git --version".into() }, detail: None });
    let mut t = interactive(req.clone());
    t.area.w = 320.;
    t.frame();
    let actions = t.view.interact.hits.iter().filter_map(|h| if let Action::Reply(_, _, i) = h.action { Some((i, h.rect)) } else { None }).collect::<Vec<_>>();
    assert_eq!(actions.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2, 3]);
    assert!(actions.windows(2).all(|pair| pair[0].1.w == pair[1].1.w && pair[0].1.bottom() < pair[1].1.y));
    assert!(t.contains("Allow rule"));
    assert!(!t.contains("Allow rule git --version"));
    let review = t.action(|a| matches!(a, Action::Reply(.., 2)));
    t.event(Event::A11yInvoke(review));
    t.frame();
    assert!(t.contains("Allow rule git --version"));
    assert!(t.out.is_empty());
    let mut t = Test::new(vec![block(0, Body::Approval { answers: None, request: req, worker: None, resolution: Some(ApprovalResolution::Allowed) })]);
    t.frame();
    assert!(t.contains("Allowed on this PC · cargo fmt --all --check"));
    assert!(!t.contains("/work/syntra"));
    let id = t.action(|a| matches!(a, Action::Expand(_)));
    t.event(Event::A11yInvoke(id));
    t.frame();
    assert!(t.contains("/work/syntra"));
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(..))));
}

#[test]
fn codex_warning_details_are_copied_only_when_visible() {
    let mut t = Test::new(vec![block(0, Body::Notice { severity: Severity::Warning, text: "Review settings".into(), detail: Some("Additional information".into()) })]);
    t.view.set_provider(ProviderKind::Codex);
    t.frame();
    for open in [false, true, false] {
        assert_eq!(t.contains("Additional information"), open);
        t.event(key(Key::Char('A')));
        let copied = t.event(key(Key::Char('C'))).clipboard.unwrap();
        assert!(copied.contains("Review settings"));
        assert_eq!(copied.contains("Additional information"), open);
        let id = t.action(|a| matches!(a, Action::Expand(_)));
        t.event(Event::A11yInvoke(id));
        t.frame();
    }
}

#[test]
fn keyboard_focus_only_and_question_choice_includes_description() {
    let mut req = pending();
    req.subject = ApprovalSubject::Questions(vec![Question {
        id: "choice".into(),
        header: "Language".into(),
        text: "Choose".into(),
        multiple: false,
        free_text: true,
        secret: false,
        optional: false,
        choices: vec![QuestionChoice { label: "English".into(), description: "Use English".into() }],
    }]);
    req.options[0].kind = ApprovalChoice::Answer;
    let mut t = interactive(req);
    t.frame();
    let item = t.view.interact.nodes.iter().find(|n| n.name.contains("English")).unwrap();
    assert_eq!(item.help.as_deref(), Some("Use English"));
    assert!(t.contains("Your answer"));
    t.click(item.bounds.x + 30., item.bounds.bottom() - 6., 1);
    t.frame();
    assert!(t.view.interact.nodes.iter().any(|n| n.name == "English" && n.selected == Some(true)));
    let has_focus = |t: &Test| t.gfx.dl.instances.iter().any(|i| i.color == DARK.focus.0 && i.border == 1.);
    assert!(!has_focus(&t));
    t.event(press(Key::Down));
    t.frame();
    assert!(has_focus(&t));
    t.event(press(Key::Right));
    t.frame();
    assert!(t.view.interact.nodes.iter().any(|n| n.name == "English" && n.selected == Some(true)));
    t.event(press(Key::Tab));
    t.event(Event::Text("Italian".into()));
    t.frame();
    let buttons = t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::Reply(..))).collect::<Vec<_>>();
    assert!(buttons[0].rect.bottom() < buttons[1].rect.y);
    t.event(press(Key::Enter));
    let Effect::Agent(cmd) = &t.out[0] else { panic!() };
    let syntra_core::command::AgentCommand::ResolveApproval { answers, .. } = &cmd.command else { panic!() };
    assert_eq!(answers.0["choice"], ["Italian"]);
}

#[test]
fn commands_are_verbatim_and_tool_copy_is_raw() {
    let mut g = group(2);
    let first = Arc::make_mut(&mut g.operations[0]);
    first.operation.input = Some(r#"{"command":"git --version","description":"Check Git version"}"#.into());
    first.result = OperationResult::running();
    let second = Arc::make_mut(&mut g.operations[1]);
    second.operation.kind = OperationKind::Read;
    second.operation.title = "/work/src/main.rs".into();
    second.operation.paths.push("/work/src/main.rs".into());
    let json = r#"{"file":"/work/src/main.rs","limit":10}"#;
    second.operation.input = Some(json.into());
    second.result.duration_ms = Some(1250);
    let mut t = Test::new(vec![]);
    assert_eq!(work::summary(&mut t.ui(), &g, 500.), "Read 1 file · running git --version");
    let second = g.operations.pop().unwrap();
    assert_eq!(work::summary(&mut t.ui(), &g, 500.), "Running git --version");
    g.operations.push(second);

    let r = Arc::make_mut(&mut g.operations[0]);
    r.result.status = OperationStatus::Succeeded;
    r.result.duration_ms = Some(999);
    r.result.exit_code = Some(0);
    let mut t = Test::new(vec![block(0, Body::Work(g))]);
    t.area.h = 800.;
    t.view.state.expanded = [None, Some(0), Some(1)].map(|operation| Expanded::new(BlockId(0), operation)).to_vec();
    t.view.state.expanded.push(Expanded { block: BlockId(0), operation: None, section: Some(1) });
    t.frame();
    assert!(t.contains("git --version") && t.contains("Exit code 0"));
    assert!(!t.contains("description") && !t.contains("999"));
    assert!(t.contains("1.2 s") && t.contains("file: src/main.rs"));
    let raw = t.action(|a| matches!(a, Action::RawInput(..)));
    assert_eq!(t.event(Event::A11yInvoke(raw)).clipboard.as_deref(), Some(json));
    let path = t.action(|a| matches!(a, Action::CopyPath(..)));
    assert_eq!(t.event(Event::A11yInvoke(path)).clipboard.as_deref(), Some("/work/src/main.rs"));
    assert_eq!(work::relative(r"C:\Orchard\src\a.rs", "c:/orchard"), r"src\a.rs");
    assert_eq!(work::relative("/work-old/a", "/work"), "/work-old/a");
}

#[test]
fn progress_uses_turn_clock_reuses_layout_and_stops_when_hidden() {
    let mut t = Test::new((0..40).map(|i| prose(i, "item")).collect());
    let turn = syntra_core::session::Turn { id: "t".into(), origin: TurnOrigin::Unknown, started_ms: 2000, interrupting: false };
    t.status.turn = Some(turn.clone());
    let (stats, next) = t.render_at(1., true, 14300, false, &[]);
    assert!(stats.measured > 0 && t.contains("Working") && t.contains("12s"));
    assert_eq!(next, Some(Duration::from_millis(700)));
    let last_y = t.view.interact.texts.last().unwrap().rect.y;
    let (stats, _) = t.render_at(1., true, 15000, false, &[]);
    assert!(t.contains("13s"));
    assert_eq!(stats.measured, 0);
    t.status.turn = None;
    assert_eq!(t.render_at(1., true, 15001, true, &[]).1, None);
    assert!(!t.contains("Working"));
    assert_eq!(last_y, t.view.interact.texts.last().unwrap().rect.y);
    t.status.turn = Some(turn.clone());
    t.event(key(Key::Home));
    t.render_at(1., true, 16000, true, &[]);
    assert!(!t.contains("Working"));
    t.view.hidden = true;
    assert_eq!(t.render_at(1., true, 16000, true, &[]).1, None);
    assert!(!t.contains("Working"));
    let mut stream = block(0, Body::Assistant { key: "m".into(), text: "stream".into(), complete: false, summary: None, duration_ms: None });
    Arc::make_mut(&mut stream).at_ms = turn.started_ms;
    let mut t = Test::new(vec![stream]);
    t.status.turn = Some(turn);
    assert!(t.render_at(1., true, 16000, true, &[]).1.is_some());
    assert!(t.contains("Working · Writing a reply") && t.contains("14s"));
}

#[test]
fn event_phrases_switch_before_layout_selection_search_and_accessibility() {
    let mut req = pending();
    req.reason = Some(syntra_core::phrase!("Explanation", "Причина").into());
    req.options[0].detail = Some(syntra_core::phrase!("Limited", "Ограничено").into());
    let mut t = interactive(req);
    let mut g = group(1);
    let op = Arc::make_mut(&mut g.operations[0]);
    op.operation.title = syntra_core::phrase!("Title", "Название").into();
    op.result.error = Some(syntra_core::phrase!("Broken", "Сбой").into());
    op.result.status = OperationStatus::Failed;
    for b in [block(1, Body::Notice { severity: Severity::Error, text: syntra_core::phrase!("Notice", "Уведомление").into(), detail: Some(syntra_core::phrase!("Detail", "Подробности").into()) }), block(2, Body::Work(g))] {
        let change = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&b), block: b });
        t.view.sync(change, &t.doc);
    }
    t.view.state.expanded = [None, Some(0)].map(|operation| Expanded::new(BlockId(2), operation)).to_vec();
    t.area.h = 900.;
    t.frame();
    assert!(t.contains("Explanation") && !t.contains("Сбой"));
    t.ru = true;
    t.find = "подробности".into();
    t.render_at(1., true, 0, false, &[]);
    assert!(t.gfx.dl.instances.iter().any(|i| i.color == DARK.amber.alpha(90).0));
    t.event(key(Key::Char('A')));
    let copied = t.event(key(Key::Char('C'))).clipboard.unwrap();
    for word in ["Причина", "Ограничено", "Название", "Сбой", "Уведомление", "Подробности"] {
        assert!(t.contains(word) && copied.contains(word), "{word} / {copied}");
    }
    assert!(!copied.contains(['\u{1e}', '\u{1f}']) && !t.contains("Notice") && !t.contains("Title"));
    let line = t.view.interact.texts.iter().find(|h| h.laid.rich.text == "Подробности").unwrap().rect;
    t.click(line.x + 3., line.y + 5., 3);
    assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("Подробности".into()));
}

#[test]
fn width_scale_theme_and_language_matrix() {
    let mut req = pending();
    req.options.insert(1, ApprovalOption { id: "allow-rule".into(), kind: ApprovalChoice::AllowRule { rule: "git --version".into() }, detail: None });
    let mut t = interactive(req);
    let b = prose(1, "## Results\n\n1. First line\n2. Another line which wraps in narrow columns\n\n| A long table heading which needs scrolling | Count |\n|---|---|\n| alpha | 1 |\n| beta | 123 |\n\n~~~rust\nlet x = 1;\n~~~");
    let change = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&b), block: b });
    t.view.sync(change, &t.doc);
    for width in [300., 460., 760., 1200.] {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for dark in [true, false] {
                for ru in [true, false] {
                    t.ru = ru;
                    t.area = Rect::new(0., 0., width * scale, 850. * scale);
                    t.render_at(scale, dark, 0, false, &[]);
                    let replies = t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::Reply(..))).collect::<Vec<_>>();
                    assert_eq!(replies.len(), 3);
                    assert!(replies.iter().all(|h| h.rect.h >= 25. * scale && h.rect.right() <= t.area.right() && h.rect.x > 0.));
                    let heading = t.view.interact.texts.iter().find(|h| h.laid.rich.text == "Results").unwrap();
                    assert!(heading.rect.w <= 760. * scale);
                    if width == 300. {
                        assert!(t.view.interact.bars.iter().any(|bar| bar.horizontal))
                    }
                    let numbers = t.view.interact.texts.iter().filter(|h| matches!(h.laid.rich.text.as_str(), "1" | "123")).map(|h| h.rect.x + h.laid.layout.lines()[0].width).collect::<Vec<_>>();
                    if numbers.len() == 2 {
                        assert!((numbers[0] - numbers[1]).abs() < 1.);
                    }
                    assert!(t.view.following());
                }
            }
        }
    }
}

#[test]
fn long_diff_and_image_failures() {
    let mut t = Test::new(vec![prose(0, &format!("~~~diff\n@@ -8,12 +8,12 @@\n{}~~~\n", " context\n-old\n+new\n".repeat(4)))]);
    t.frame();
    assert!(t.contains("Show more") && t.contains("8"));
    let id = t.action(|a| matches!(a, Action::Diff(_)));
    t.event(Event::A11yInvoke(id));
    t.frame();
    assert!(t.contains("Show less") && t.contains("15"));
    let mut t = Test::new(vec![block(0, Body::Image { key: "i".into(), image: ImageSource::Path("test.png".into()), alt: "".into() })]);
    t.frame();
    let Effect::DecodeImage { key, .. } = t.out[0] else { panic!() };
    for (error, title) in [("TooLarge", "Image is too large"), ("NotFound", "Image unavailable")] {
        t.render_at(1., true, 0, false, &[ImageInfo { key, width: 0, height: 0, error: Some(error.into()) }]);
        assert!(t.contains(title));
    }
    assert_eq!(t.out.len(), 1);
}

#[test]
fn a_plan_is_shown_once_and_a_written_plan_keeps_its_markdown() {
    use syntra_core::event::{PlanStatus, PlanStep};
    let steps = vec![PlanStep { text: "Read the file".into(), status: PlanStatus::Done }, PlanStep { text: "Run tests".into(), status: PlanStatus::Pending }];
    let plan = |steps: &[PlanStep], text: &str| block(0, Body::Plan { key: "p".into(), steps: steps.to_vec(), proposal: Some(text.into()) });
    let shown = |block| {
        let mut test = Test::new(vec![block]);
        test.frame();
        test.view.interact.texts.iter().map(|text| text.laid.rich.text.clone()).collect::<Vec<_>>()
    };
    assert_eq!(shown(plan(&steps, "1. Read the file\n2. Run tests")), ["Read the file", "Run tests"]);
    assert_eq!(shown(plan(&steps, "Read the file, then think")).len(), 3);
    assert_eq!(shown(plan(&[], "# Plan\n\nMove **one** file")), ["Plan", "Move one file"]);
}

#[test]
fn edit_card_includes_move_and_diff() {
    let change = FileChange { path: "old.txt".into(), moved_to: Some("new.txt".into()), kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("-old\n+new".into()) };
    let shown = copy::approval_text(&ApprovalSubject::Edit { changes: vec![change] });
    assert!(shown.contains("new.txt") && shown.contains("-old\n+new"));
}

#[test]
fn approval_buttons_say_what_is_allowed_and_for_how_long() {
    let name = |kind, detail: &str, ru| crate::strings::Lang(ru).option(&ApprovalOption { id: "x".into(), kind, detail: (!detail.is_empty()).then(|| detail.into()) });
    let mode = |mode: &str, to: &str| ApprovalChoice::AllowMode { mode: mode.into(), destination: to.into() };
    assert_eq!(name(mode("acceptEdits", "session"), "acceptEdits (session)", false), "Allow edits without asking in this chat");
    assert_eq!(name(mode("plan", "userSettings"), "", true), "Разрешить режим plan всегда, во всех проектах");
    let rule = ApprovalChoice::AllowRule { rule: "Bash(git status:*)".into() };
    assert_eq!(name(rule.clone(), "Bash(git status:*) (localSettings)", false), "Allow Bash(git status:*) always in this project");
    assert_eq!(name(rule, "", false), "Allow rule Bash(git status:*)");
    assert_eq!(name(ApprovalChoice::AllowSession, "Bash (session)", true), "Разрешить Bash в этом чате");
    assert_eq!(name(ApprovalChoice::AllowOnce, "", true), "Разрешить один раз");
}

#[test]
fn summary_reports_actual_outcomes() {
    let mut t = Test::new(vec![]);
    let mut g = group(6);
    for (record, status) in g.operations.iter_mut().zip([OperationStatus::Failed, OperationStatus::Cancelled, OperationStatus::Denied, OperationStatus::Running, OperationStatus::Running, OperationStatus::Succeeded]) {
        Arc::make_mut(record).result.status = status;
    }
    assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Ran 2 commands · 1 cancelled · 1 denied · running cargo test (+1)");
    t.ru = true;
    assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Выполнил 2 команды · отменено 1 · отклонено 1 · выполняет cargo test (+1)");
    let mut t = Test::new(vec![block(0, Body::Work(g))]);
    t.ru = true;
    t.area.w = 1000.;
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    t.frame();
    for label in ["Ошибка", "Отклонено", "Отменено"] {
        assert!(t.contains(label))
    }
}

#[test]
fn unsuccessful_edits_do_not_hide_a_successful_change_to_the_same_file() {
    let mut t = Test::new(vec![]);
    let mut g = group(3);
    for (record, status) in g.operations.iter_mut().zip([OperationStatus::Failed, OperationStatus::Succeeded, OperationStatus::Succeeded]) {
        let r = Arc::make_mut(record);
        r.operation.kind = OperationKind::Edit;
        r.result.status = status;
        r.result.changes.push(FileChange { kind: ChangeKind::Modify, path: "src/lib.rs".into(), added: 1, removed: 0, moved_to: None, diff: None });
    }
    for _ in 0..2 {
        assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Edited 1 file");
        g.operations.reverse();
    }
}

#[test]
fn large_work_summary_is_reused_until_the_block_changes() {
    let mut group = group(4096);
    Arc::make_mut(&mut group.operations[0]).result.status = OperationStatus::Running;
    let original = block(0, Body::Work(group));
    let mut t = Test::new(vec![original.clone()]);
    t.frame();
    let view = t.view.id;
    let cached = |b: &Block| {
        let entry = cache::take(view, b);
        let summary = entry.summary.clone().unwrap();
        cache::put(view, b.id, entry);
        summary
    };
    let summary = cached(&original);
    for _ in 0..3 {
        t.view.sync(Applied::Output { block: BlockId(0), index: 0 }, &t.doc);
        t.frame();
        assert!(Rc::ptr_eq(&summary, &cached(&original)));
    }
    let mut changed = original.as_ref().clone();
    changed.revision += 1;
    let Body::Work(group) = &mut changed.body else { panic!() };
    Arc::make_mut(&mut group.operations[0]).result.status = OperationStatus::Succeeded;
    let changed = Arc::new(changed);
    let applied = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&changed), block: changed.clone() });
    t.view.sync(applied, &t.doc);
    t.frame();
    assert!(!Rc::ptr_eq(&summary, &cached(&changed)));
    assert!(t.contains("Ran 4096 commands"));
}

#[test]
fn narrow_file_rows_and_diffs_match_the_selection_order() {
    let mut g = group(1);
    let r = Arc::make_mut(&mut g.operations[0]);
    r.result.status = OperationStatus::Failed;
    r.result.duration_ms = Some(1240);
    r.result.error = Some("Failed to save".into());
    r.result.changes.push(FileChange { kind: ChangeKind::Modify, path: "src/long folder/another folder/target.rs".into(), added: 2000, removed: 20, moved_to: None, diff: Some("Binary files differ".into()) });
    let mut t = Test::new(vec![block(0, Body::Work(g))]);
    t.ru = true;
    t.area = Rect::new(0., 0., 225., 700.);
    t.view.state.expanded = [None, Some(0)].map(|operation| Expanded::new(BlockId(0), operation)).to_vec();
    t.frame();
    let node = |s: &str| t.view.interact.nodes.iter().find(|n| n.name == s).unwrap().bounds;
    assert!(node("target.rs").bottom() <= node("Копировать путь").y);
    assert!(node("+2000").right() < node("Копировать путь").x);
    assert!(node("Binary files differ").bottom() <= node("Failed to save").y);
    assert!(!t.view.interact.nodes.iter().any(|n| n.name == "1"));
    assert!(t.contains("1,2 с"));
    let b = BlockId(0);
    let a = pos(b, operation(0, OperationField::Diff, 0), 0);
    let z = pos(b, operation(0, OperationField::Error, 0), 6);
    for selection in [(a, z), (z, a)] {
        t.view.state.selection = Some(selection);
        assert_eq!(t.view.copy(&mut t.doc), CopyResult::Ready("Binary files differ\nFailed".into()))
    }
}

#[test]
fn inline_code_table_and_selection_use_the_same_font_and_visible_background() {
    let mut t = Test::new(vec![prose(0, "|Name|Result|\n|---|---|\n| `release-optimized-trace-2026` | 32 |\n\n```rust\nlet value = 42;\n```")]);
    t.area.w = 380.;
    t.view.state.selection = Some((first(BlockId(0)), last(BlockId(0))));
    for dark in [true, false] {
        t.render_at(1., dark, 0, false, &[]);
        let cell = t.view.interact.texts.iter().find(|h| h.laid.rich.text.starts_with("release")).unwrap();
        assert!(cell.laid.layout.lines()[0].width <= cell.rect.w);
        assert_eq!(cell.laid.spans[0].style.px(), TextRole::Code.size());
        let shade = if dark { 0x324a65 } else { 0xc4d8ef };
        assert!(t.gfx.dl.instances.iter().any(|i| i.color == Color::rgb(shade).0));
        assert!(!t.gfx.dl.instances.iter().any(|i| i.color == if dark { DARK.blue.0 } else { LIGHT.blue.0 }));
    }
}

#[test]
fn extreme_aspect_ratio_previews_have_reachable_targets() {
    let mut t = Test::new(vec![block(0, Body::Image { key: "pic".into(), image: ImageSource::Path("photo.png".into()), alt: "photo.png".into() })]);
    t.frame();
    let Effect::DecodeImage { key, .. } = t.out[0] else { panic!() };
    for (width, height) in [(1600, 4), (4, 1600)] {
        t.render_at(1., true, 0, false, &[ImageInfo { key, width, height, error: None }]);
        let hit = t.view.interact.hits.iter().find(|h| matches!(h.action, Action::Picture(_))).unwrap();
        assert!(hit.rect.w.min(hit.rect.h) >= 24.);
        assert!(t.view.interact.nodes.iter().any(|n| n.role == Role::Text && n.name == "photo.png"));
    }
    t.render_at(1., true, 0, false, &[ImageInfo { key, width: 0, height: 0, error: Some("Missing".into()) }]);
    assert!(t.contains("Image unavailable · photo.png"));
}

#[test]
fn rejected_messages_offer_explicit_retry() {
    let mut t = Test::new(vec![block(0, Body::User { answers: None, key: "m".into(), text: "Save".into(), attachments: vec![], steering: false, delivery: Delivery::Rejected })]);
    t.frame();
    assert!(t.contains("Not sent"));
    assert!(t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Retry(_))));
}

#[test]
fn retry_stays_next_to_the_right_aligned_message_when_it_wraps() {
    let mut t = Test::new(vec![block(0, Body::User { answers: None, key: "m".into(), text: "Повтор".into(), attachments: vec![], steering: false, delivery: Delivery::Unconfirmed })]);
    t.ru = true;
    t.area.w = 235.;
    t.frame();
    let retry = t.view.interact.hits.iter().find(|h| matches!(h.action, Action::Retry(_))).unwrap();
    let label = t.view.interact.nodes.iter().find(|n| n.name == "Доставка не подтверждена").unwrap();
    assert!(retry.rect.y >= label.bounds.bottom());
    assert!((retry.rect.right() - label.bounds.right()).abs() < 1.);
}

#[test]
fn approval_scrollbar_aligns_with_inset_and_accounts_for_tabs() {
    let mut req = pending();
    req.subject = ApprovalSubject::Edit { changes: vec![FileChange { path: "a".into(), kind: ChangeKind::Add, moved_to: None, added: 1, removed: 0, diff: Some(format!("+{}end", "\t".repeat(34)).into()) }] };
    let mut t = interactive(req);
    t.area.w = 440.;
    t.frame();
    let area = t.area;
    let inset = t.ui().reading_column(area).x + 12.;
    let bar = t.view.interact.bars.iter().find(|b| b.horizontal).unwrap();
    assert_eq!(bar.area.x, inset);
    assert_eq!(bar.thumb.x, inset);
    assert!(bar.max > 0.);
}

#[test]
fn diff_scrolled_past_a_thousand_lines_keeps_hunk_numbers() {
    let mut g = group(1);
    let r = Arc::make_mut(&mut g.operations[0]);
    r.operation.input = None;
    r.output = OutputTail::default();
    let diff = format!("@@ -12,0 +401,2000 @@\n{}", "+new\n".repeat(2000));
    r.result.changes.push(FileChange { path: "index".into(), kind: ChangeKind::Modify, moved_to: None, added: 2000, removed: 0, diff: Some(diff.into()) });
    let mut t = Test::new(vec![block(0, Body::Work(g))]);
    t.area.h = 650.;
    t.view.state.expanded = [None, Some(0)].map(|operation| Expanded::new(BlockId(0), operation)).to_vec();
    t.frame();
    let id = t.action(|a| matches!(a, Action::Diff(_)));
    t.event(Event::A11yInvoke(id));
    t.frame();
    let bar = t.view.interact.bars.iter().find(|b| !b.horizontal && b.region.is_some()).unwrap();
    t.event(Event::Wheel { x: bar.area.x + 20., y: bar.area.y + 35., dx: 0., dy: -50000., precise: true, mods: Mods::NONE });
    assert!(t.frame().code_lines < 20);
    assert!(t.view.interact.nodes.iter().any(|n| n.name == "2400"));
    assert!(t.frame().layout_bytes == 0);
}

#[test]
fn transcript_text_contrast_meets_aa() {
    use crate::markdown::syntax::Tone;
    let over = |fg: Color, bg: Color| {
        let [r, g, b, a] = fg.to_f32();
        let [x, y, z, _] = bg.to_f32();
        let channel = |f: f32, b: f32| ((f * a + b * (1. - a)) * 255.).round() as u32;
        Color::rgb(channel(r, x) << 16 | channel(g, y) << 8 | channel(b, z))
    };
    let luminance = |c: Color| {
        let [r, g, b, _] = c.to_f32().map(|x| if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) });
        0.05 + 0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let check = |fg: Color, bg: Color| {
        let ratio = luminance(fg) / luminance(bg);
        let contrast = ratio.max(1. / ratio);
        assert!(contrast >= 4.5, "{fg:?} on {bg:?}: {contrast}");
    };
    for p in [DARK, LIGHT] {
        for fg in [p.text, p.secondary, p.amber, p.red, p.green, p.blue] {
            check(fg, p.background);
        }
        for tone in [Tone::Comment, Tone::Number, Tone::Keyword, Tone::String, Tone::Macro, Tone::Attribute, Tone::Value, Tone::Field, Tone::Type, Tone::Function, Tone::Escape, Tone::Punctuation] {
            check(code::tone(p, Some(tone), p.text), p.code)
        }
        let plus = over(p.added, p.code);
        let minus = over(p.removed, p.code);
        check(code::tone(p, Some(Tone::Added), p.text), over(p.added.alpha(70), plus));
        check(code::tone(p, Some(Tone::Removed), p.text), minus);
        for bg in [plus, minus] {
            check(if p.dark { p.secondary } else { Color::rgb(0x605d58) }, bg)
        }
        check(p.on_accent, p.accent);
        check(p.text, over(p.selection, p.background));
        check(p.text, if p.dark { Color::rgb(0x324a65) } else { Color::rgb(0xc4d8ef) });
    }
}

#[test]
fn keyboard_skips_offscreen_controls_and_duplicate_targets() {
    let mut t = Test::new(vec![prose(0, "```rust\nlet n = 1;\n```"), block(1, Body::Work(group(1))), prose(2, "[a link long enough to wrap across several lines in this narrow pane](docs/notes.md)")]);
    t.area = Rect::new(0., 0., 210., 218.);
    t.frame();
    let nodes = &t.view.interact.nodes;
    assert_eq!(nodes.iter().filter(|n| n.role == Role::Link && n.focusable).count(), 1);
    assert_eq!(nodes.iter().filter(|n| n.role == Role::ToggleButton && n.focusable).count(), 1);
    assert!(!nodes.iter().any(|n| n.name == "Copy" && n.focusable));
    assert!(nodes.iter().filter(|n| n.focusable && n.role != Role::ListItem).all(|n| n.bounds.y >= 0. && n.bounds.bottom() <= t.area.bottom()));
}

#[test]
fn one_edit_keeps_one_header_and_the_raw_patch() {
    let mut group = group(1);
    let r = Arc::make_mut(&mut group.operations[0]);
    let path = "/work/src/store.ts";
    r.operation.kind = OperationKind::Edit;
    r.operation.title = path.into();
    r.operation.input = Some(r#"{"file":"/work/src/store.ts"}"#.into());
    r.operation.paths.push(path.into());
    r.output = OutputTail::default();
    let diff = "--- a/src/store.ts\n+++ b/src/store.ts\n@@ -30 +30 @@\n-const n = 1;\n+const n = 2;";
    r.result.changes.push(FileChange { path: path.into(), kind: ChangeKind::Modify, moved_to: None, added: 1, removed: 1, diff: Some(diff.into()) });
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.view.state.expanded = [None, Some(0)].map(|operation| Expanded::new(BlockId(0), operation)).to_vec();
    t.frame();
    for s in ["src/store.ts", "+1", "−1"] {
        assert_eq!(t.view.interact.nodes.iter().filter(|n| n.role == Role::Text && n.name == s).count(), 1);
    }
    assert!(!t.contains("Changes"));
    let line = t.view.interact.texts.iter().find(|t| t.laid.rich.text.starts_with("+const")).unwrap();
    assert!(line.laid.spans.iter().any(|span| span.color == DARK.blue));
    let copy = t.action(|a| matches!(a, Action::Copy(..)));
    assert_eq!(t.event(Event::A11yInvoke(copy)).clipboard.as_deref(), Some(diff));
    let file = t.action(|a| matches!(a, Action::CopyPath(..)));
    assert_eq!(t.event(Event::A11yInvoke(file)).clipboard.as_deref(), Some(path));
}

#[test]
fn code_controls_reflow_only_the_requested_block() {
    let code = "const longIdentifier = 123456789012345678901234567890;\nconst b = 2;";
    let text = format!("~~~ts\n{code}\n~~~");
    let mut t = Test::new(vec![prose(0, &text), prose(1, &text)]);
    t.area = Rect::new(0., 0., 250., 600.);
    t.frame();
    let overflow = |t: &Test| t.view.interact.bars.iter().filter(|b| b.horizontal).count();
    assert_eq!(overflow(&t), 2);
    for mode in [code::OptionKind::Numbers, code::OptionKind::Wrap] {
        let id = t.action(|a| matches!(a,Action::CodeOption((BlockId(0),..),kind) if *kind==mode));
        t.event(Event::A11yInvoke(id));
        t.frame();
    }
    assert_eq!(overflow(&t), 1);
    let first = t.view.interact.texts.iter().find(|h| h.block == BlockId(0)).unwrap();
    assert_eq!(first.laid.rich.text, code);
    assert!(first.laid.layout.lines().len() > 2);
    assert!(t.contains("Line numbers") && t.contains("Wrap long lines"));
    assert_eq!(t.frame().layout_bytes, 0);
}

#[test]
fn command_review_keeps_compact_rows_and_requires_explicit_confirmation() {
    let mut req = pending();
    let script = format!("Get-Content 'C:\\Dev\\Проект Орчард\\Source files\\test.txt'\n{}Write-Output 'end'", "Write-Output 'test'\n".repeat(90));
    let rule = format!("PowerShell({script})");
    req.subject = ApprovalSubject::Command { command: script.clone(), kind: CommandRequest::Run, cwd: Some("C:\\Dev\\Проект Орчард\\Source files".into()), extra: vec![] };
    req.options.insert(1, ApprovalOption { id: "allow-local".into(), kind: ApprovalChoice::AllowRule { rule: rule.clone() }, detail: Some(format!("{rule} (localSettings)")) });
    req.options.push(ApprovalOption { id: "interrupt".into(), kind: ApprovalChoice::DenyAndStop, detail: None });
    let id = req.id;
    for ru in [false, true] {
        let mut t = interactive(req.clone());
        t.ru = ru;
        t.area = Rect::new(0., 0., 380., 900.);
        t.frame();
        let buttons = t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::Reply(..))).collect::<Vec<_>>();
        assert_eq!(buttons.len(), 4);
        assert!(buttons.iter().all(|h| h.rect.h == buttons[0].rect.h && h.rect.h <= 56.));
        assert!(t.view.interact.nodes.iter().filter(|n| n.role == Role::Button).all(|n| !n.name.contains("PowerShell(")));
        let review = buttons[1].id;
        let copy = t.action(|a| matches!(a, Action::CopyPreview((_, _, 0), _)));
        assert_eq!(t.event(Event::A11yInvoke(copy)).clipboard.as_ref(), Some(&script));
        t.event(Event::A11yFocus(copy));
        t.view.set_tab_focus(Some(copy));
        assert!(matches!(t.view.interact.keyboard, Some(Action::CopyPreview(..))));
        t.view.set_tab_focus(Some(review));
        assert!(t.view.interact.keyboard.is_none());
        t.view.set_tab_focus(None);
        for key in [Key::Tab, Key::Tab, Key::End] {
            t.event(press(key));
            t.frame();
        }
        let bar = t.view.interact.bars.iter().find(|b| b.region.is_some()).unwrap();
        assert_eq!(bar.position, bar.max);
        t.event(press(Key::Home));
        t.frame();
        let bar = t.view.interact.bars.iter().find(|b| b.region.is_some()).unwrap();
        assert_eq!(bar.position, 0.);
        for key in [Key::Tab, Key::Tab, Key::Enter, Key::Enter] {
            t.event(press(key));
            t.frame();
        }
        assert!(t.out.is_empty());
        let confirm = t.action(|a| matches!(a, Action::ConfirmRule(..)));
        let scope = t.action(|a| matches!(a,Action::CopyPreview((_,_,base),_) if *base>0));
        assert_eq!(t.event(Event::A11yInvoke(scope)).clipboard, Some(crate::strings::Lang(ru).option(&req.options[1])));
        t.event(press(Key::Escape));
        t.frame();
        t.event(Event::A11yInvoke(confirm));
        assert!(t.out.is_empty());
        t.event(Event::A11yInvoke(review));
        t.frame();
        t.event(Event::A11yInvoke(review));
        assert!(t.out.is_empty());
        t.event(Event::A11yInvoke(confirm));
        t.event(Event::A11yInvoke(confirm));
        assert!(matches!(t.out.as_slice(), [Effect::Agent(cmd)] if cmd.connection==id.connection && matches!(&cmd.command,syntra_core::command::AgentCommand::ResolveApproval{id:a,option,..} if *a==id && option=="allow-local")));
    }
}

#[test]
fn permission_release_cannot_answer_a_replacement_request() {
    let req = pending();
    let mut t = interactive(req.clone());
    t.frame();
    let old = t.action(|a| matches!(a, Action::Reply(.., 0)));
    let rect = t.view.interact.hits.iter().find(|h| h.id == old).unwrap().rect;
    let (x, y) = (rect.x + 10., rect.y + 10.);
    t.event(Event::MouseDown { x, y, clicks: 1, button: MouseButton::Left, mods: Mods::NONE });
    let mut next = req;
    next.id.serial += 1;
    t.status.approvals[0].request = next.clone();
    let b = Arc::new(Block { id: BlockId(0), at_ms: 0, revision: 2, body: Body::Approval { answers: None, request: next, worker: None, resolution: None } });
    let change = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&b), block: b });
    t.view.sync(change, &t.doc);
    t.frame();
    t.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
    t.event(Event::A11yInvoke(old));
    t.click(x, y, 2);
    assert!(t.out.is_empty());
    t.click(x, y, 1);
    assert_eq!(t.out.len(), 1);
}

#[test]
fn repeated_permission_labels_map_to_their_own_description() {
    let mut req = pending();
    req.options = vec![ApprovalOption { id: "read".into(), kind: ApprovalChoice::AllowOnce, detail: Some("Read only".into()) }, ApprovalOption { id: "check".into(), kind: ApprovalChoice::AllowOnce, detail: Some("Check package".into()) }];
    let mut t = interactive(req);
    t.area.h = 800.;
    t.frame();
    for label in ["Allow once 1", "Allow once 2"] {
        assert!(t.view.interact.nodes.iter().any(|n| n.name == label));
    }
    assert!(t.contains("Allow once 1 · Read only") && t.contains("Allow once 2 · Check package"));
}

#[test]
fn turn_duration_and_timestamps_localize_milliseconds() {
    for (ru, duration, start) in [(true, "1,005 с", ":00,123"), (false, "1.005 s", ":00.123")] {
        let summary = syntra_core::transcript::TurnSummary { started_ms: 123, ended_ms: 1128, ..Default::default() };
        let mut t = Test::new(vec![block(0, Body::Assistant { key: "test".into(), text: "Result".into(), complete: true, duration_ms: Some(1005), summary: Some(Arc::new(summary)) })]);
        t.ru = ru;
        t.view.interact.turn_details = Some(BlockId(0));
        t.frame();
        assert!(t.contains(duration) && t.contains(start));
    }
}

#[test]
fn compact_approval_actions_and_environment() {
    let mut req = pending();
    req.options.insert(1, ApprovalOption { id: "session".into(), kind: ApprovalChoice::AllowSession, detail: None });
    let mut t = interactive(req);
    t.root.target = Target::wsl("id", "Ubuntu", "demo");
    t.area = Rect::new(0., 0., 245., 640.);
    for ru in [true, false] {
        t.ru = ru;
        t.frame();
        let actions = t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::Reply(..))).map(|h| h.rect).collect::<Vec<_>>();
        assert_eq!(actions.len(), 3);
        assert!(t.contains(if ru { "Разрешить один раз" } else { "Allow once" }));
        assert!(actions.iter().all(|r| r.x >= 0. && r.right() <= t.area.w));
        assert!(actions.windows(2).all(|w| w[0].x == w[1].x && w[0].w == w[1].w && w[0].bottom() < w[1].y));
        assert!(t.contains("WSL · demo@Ubuntu") && t.contains("/work/syntra"));
    }
}

#[test]
fn text_preferences_invalidate_idle_frames() {
    let mut t = Test::new(vec![prose(0, "Read this paragraph")]);
    t.status.turn = Some(syntra_core::session::Turn { id: "t".into(), origin: TurnOrigin::Unknown, started_ms: 0, interrupting: false });
    t.frame();
    assert_eq!(t.frame().measured, 0);
    for (font, extra) in [(1, 0), (1, 3), (2, 3)] {
        let palette = crate::theme::Palette { reading_font: font, line_height: extra, ..DARK };
        t.gfx.begin(palette.background);
        let mut ui = Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut t.gfx, palette, scale: 1., text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: false, animate: false, next_frame: None };
        let ctx = DocContext { root: &t.root, status: &t.status, budget: &t.budget, find: "", images: &[], leaves: &[], wheel: Default::default() };
        let stats = t.view.frame(&mut ui, t.area, &mut t.doc, &ctx, &mut t.out);
        assert!(stats.measured > 0);
        let message = &t.view.interact.texts[0];
        assert_eq!(message.rect.h, ui.line_height(TextRole::Prose));
        assert_eq!(message.laid.spans[0].style, ui.style(TextRole::Prose));
    }
}

#[test]
fn background_commands_are_separate_from_foreground_work() {
    let mut g = group(3);
    Arc::make_mut(&mut g.operations[0]).operation.background = true;
    let r = Arc::make_mut(&mut g.operations[1]);
    r.operation.background = true;
    r.result.status = OperationStatus::Running;
    r.result.exit_code = None;
    let mut t = Test::new(vec![]);
    assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Ran 1 command · started 1 background command · finished 1 background command");
    Arc::make_mut(&mut g.operations[0]).result.exit_code = None;
    assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Ran 1 command · started 2 background commands");
    Arc::make_mut(&mut g.operations[1]).result.status = OperationStatus::Succeeded;
    Arc::make_mut(&mut g.operations[2]).operation.background = true;
    Arc::make_mut(&mut g.operations[2]).result.exit_code = None;
    assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Started 3 background commands");
    t.ru = true;
    assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Запущено 3 фоновые команды");
    Arc::make_mut(&mut g.operations[2]).result.exit_code = Some(0);
    assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Запущено 2 фоновые команды · завершена 1 фоновая команда");
    Arc::make_mut(&mut g.operations[1]).result.status = OperationStatus::Denied;
    Arc::make_mut(&mut g.operations[2]).result.status = OperationStatus::Failed;
    assert_eq!(work::summary(&mut t.ui(), &g, 1600.), "Запущена 1 фоновая команда · отклонено 1");
}

fn replay_scroll(t: &mut Test, dy: f32, precise: bool) {
    t.event(Event::Wheel { x: 30., y: 120., dx: 0., dy, precise, mods: Mods::NONE });
}

fn transcript_bar(t: &Test) -> scene::Bar {
    t.view.interact.bars.iter().copied().find(|b| b.region.is_none()).unwrap()
}

#[test]
fn replay_wheel_over_blank_code_line_does_not_reset_to_the_start() {
    let source = format!("# Results\n\nRead [file](src/main.rs)\n\n~~~rust\n{}\n{}~~~", "let x = 0;\n".repeat(75), "let y = 1;\n".repeat(75));
    let mut t = Test::new(vec![prose(0, &source)]);
    t.frame();
    t.event(key(Key::Home));
    t.frame();
    for _ in 0..250 {
        let before = t.view.scroll.top;
        replay_scroll(&mut t, -0.25, true);
        let requested = t.view.scroll.top;
        let anchor = t.view.state.scroll;
        t.frame();
        assert!((requested - t.view.scroll.top).abs() < 0.001, "wheel -0.25 before {before} requested {requested} anchor {anchor:?} applied {}", t.view.scroll.top);
        if t.view.scroll.top == t.view.scroll.max {
            break;
        }
    }
    assert!(t.view.following());
}

#[test]
fn replay_drag_during_stream_does_not_lose_the_grab_point() {
    let mut t = Test::new((0..100).map(|i| prose(i, "item")).collect());
    t.frame();
    let b = transcript_bar(&t);
    let x = b.thumb.x + 1.;
    let grab = 6.;
    assert!(t.event(Event::MouseDown { x, y: b.thumb.y + grab, clicks: 1, button: MouseButton::Left, mods: Mods::NONE }).capture);
    let y = b.area.y + (b.area.h - b.thumb.h) * 0.5 + grab;
    t.event(Event::MouseMove { x, y, mods: Mods::NONE });
    t.frame();
    let before = transcript_bar(&t);
    let append = prose(100, &"Streaming output\n".repeat(1024));
    let applied = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&append), block: append });
    t.view.sync(applied, &t.doc);
    t.frame();
    let after = transcript_bar(&t);
    assert!((after.thumb.y + grab - y).abs() < 0.01, "drag target {y} grab {grab} old thumb {} max {} new thumb {} max {}", before.thumb.y, before.max, after.thumb.y, after.max);
    t.event(Event::MouseMove { x, y: y - 1., mods: Mods::NONE });
    t.frame();
    let moved = transcript_bar(&t);
    assert!((0. ..=100.).contains(&(after.position - moved.position)), "before {} after {}", after.position, moved.position);
    t.event(Event::MouseMove { x, y, mods: Mods::NONE });
    t.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE });
    let since = t.view.scroll.settling.unwrap().1;
    t.render_time(1., true, 0, true, &[], since + Duration::from_millis(40));
    let settling = transcript_bar(&t);
    assert!((settling.position - after.position).abs() < 0.01);
    assert!(settling.thumb.y < after.thumb.y);
    let y = settling.thumb.y + grab;
    assert!(t.event(Event::MouseDown { x, y, clicks: 1, button: MouseButton::Left, mods: Mods::NONE }).capture);
    t.event(Event::MouseMove { x, y: y - 1., mods: Mods::NONE });
    t.frame();
    assert!((0. ..=100.).contains(&(settling.position - t.view.scroll.top)), "regrab before {} after {}", settling.position, t.view.scroll.top);
}

#[test]
fn replay_drag_during_resize_and_dpi_change() {
    let mut t = Test::new((0..100).map(|i| prose(i, "item")).collect());
    t.frame();
    let bar = transcript_bar(&t);
    let x = bar.thumb.x + 1.;
    let grab = 7.5;
    let y = bar.area.y + grab + 0.5 * (bar.area.h - bar.thumb.h);
    assert!(t.event(Event::MouseDown { x, y: bar.thumb.y + grab, clicks: 1, button: MouseButton::Left, mods: Mods::NONE }).capture);
    t.event(Event::MouseMove { x, y, mods: Mods::NONE });
    t.frame();
    let anchor = t.view.state().scroll;
    for (scale, offset, height) in [(1., 40., 720.), (1.25, 30., 960.), (1.75, 12., 830.), (1., 56., 650.)] {
        t.area = Rect::new(0., offset, 720. * scale, height);
        t.render_at(scale, true, 0, true, &[]);
        let after = transcript_bar(&t);
        let (Scroll::Reading { at, offset }, Scroll::Reading { at: kept, offset: distance }) = (t.view.state().scroll, anchor) else { panic!() };
        assert_eq!((at.block, at.leaf, at.byte, offset), (kept.block, kept.leaf, kept.byte, distance));
        assert!((after.thumb.y + grab - y).abs() < 0.01, "scale {scale} cursor {y} thumb {}", after.thumb.y + grab);
    }
    let top = t.view.scroll.top;
    t.event(Event::MouseMove { x, y: y - 1., mods: Mods::NONE });
    t.frame();
    assert!((0. ..=100.).contains(&(top - t.view.scroll.top)));
}

#[test]
fn replay_precise_batches_share_the_last_painted_origin() {
    let source = format!("# Read\n\n{}\n\n<literal>\n\n{}", "word ".repeat(600), "tail ".repeat(400));
    let mut t = Test::new(vec![prose(0, &source)]);
    t.frame();
    t.event(press(Key::Home));
    t.frame();
    for _ in 0..15 {
        let start = t.view.scroll.top;
        for _ in 0..20 {
            replay_scroll(&mut t, -0.0375, true);
        }
        t.frame();
        assert!((t.view.scroll.top - start - 49.5).abs() < 0.001, "before {start} after {}", t.view.scroll.top);
        assert_eq!(t.view.scroll.glide.rest(), 0.);
    }
    let old = t.view.scroll.top;
    t.event(Event::Wheel { x: 10., y: 80., dx: 4., dy: 0., precise: true, mods: Mods::NONE });
    t.frame();
    assert_eq!(t.view.scroll.top, old);
}

#[test]
fn replay_mixed_wheel_events_keep_same_direction_remainder() {
    let mut t = Test::new(vec![prose(0, &"word ".repeat(1200))]);
    t.frame();
    t.event(press(Key::Home));
    t.frame();
    for direction in [-1., 1.] {
        let start = t.view.scroll.top;
        replay_scroll(&mut t, direction * 0.25, true);
        replay_scroll(&mut t, direction, false);
        replay_scroll(&mut t, direction * 0.25, true);
        t.frame();
        assert_eq!(t.view.scroll.top, start - direction as f64 * 99.);
        assert_eq!(t.view.scroll.glide.rest(), 0.);
    }
    replay_scroll(&mut t, -1., false);
    replay_scroll(&mut t, 0.25, true);
    t.frame();
    assert_eq!(t.view.scroll.top, 0.);
}

#[test]
fn replay_nested_output_wheel_moves_only_the_listing() {
    let mut g = group(1);
    let r = Arc::make_mut(&mut g.operations[0]);
    r.operation.input = None;
    r.output.text = "running tests and checks\n".repeat(90);
    let mut t = Test::new(vec![block(0, Body::Work(g)), prose(1, &"word ".repeat(1200))]);
    t.area.h = 560.;
    t.view.state.expanded = [None, Some(0)].map(|operation| Expanded::new(BlockId(0), operation)).to_vec();
    t.view.reveal(BlockId(0));
    t.frame();
    let nested = |t: &Test| *t.view.interact.bars.iter().find(|b| !b.horizontal && b.region.is_some()).unwrap();
    let listing = nested(&t);
    let offset = listing.area.y - t.area.y + 52.;
    t.event(Event::Wheel { x: t.area.x + 1., y: t.area.y + 1., dx: 0., dy: -offset / 66., precise: true, mods: Mods::NONE });
    t.frame();
    let top = t.view.scroll.top;
    assert!((top - offset as f64).abs() < 0.01);
    let initial = nested(&t).position;
    let direction = if initial > 20. { 1. } else { -1. };
    for dy in [direction * 0.1, direction * -0.1] {
        let before = nested(&t);
        let x = before.area.x + 45.;
        let y = before.area.y + 120.;
        t.event(Event::Wheel { x, y, dx: 0., dy, precise: true, mods: Mods::NONE });
        t.frame();
        let after = nested(&t);
        assert!((after.position - before.position + dy as f64 * 66.).abs() <= 1., "nested {} -> {}", before.position, after.position);
        assert!((t.view.scroll.top - top).abs() < 0.01, "outer {top} -> {} nested {} -> {}", t.view.scroll.top, before.position, after.position);
    }
    let before = nested(&t);
    let x = before.thumb.x + 1.;
    let y = before.thumb.y + 6.;
    assert!(t.event(Event::MouseDown { x, y, clicks: 1, button: MouseButton::Left, mods: Mods::NONE }).capture);
    t.event(Event::MouseMove { x, y: y - direction, mods: Mods::NONE });
    t.frame();
    let after = nested(&t);
    assert_ne!(before.position, after.position);
    assert!((t.view.scroll.top - top).abs() < 0.01);
    t.event(Event::MouseUp { x, y: y - direction, button: MouseButton::Left, mods: Mods::NONE });
    t.frame();
    assert!((t.view.scroll.top - top).abs() < 0.01);
}

#[test]
fn replay_drag_targets_outside_release_and_loss() {
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let mut t = Test::new(vec![prose(0, &format!("~~~rust\n{}~~~", "fn demo() {}\n".repeat(900)))]);
        t.area = Rect::new(47., 29., 600. * scale, 390. * scale);
        t.render_at(scale, true, 0, false, &[]);
        let bar = transcript_bar(&t);
        let x = bar.thumb.x + 1.;
        let grab = 3.125 * scale;
        let y = bar.thumb.y + grab;
        let start = t.view.scroll.top;
        assert!(t.event(Event::MouseDown { x, y, clicks: 1, button: MouseButton::Left, mods: Mods::NONE }).capture);
        assert_eq!(start, t.view.scroll.top);
        for fraction in [0., 0.1, 0.5, 0.9, 1., 0.9, 0.5, 0.1, 0.] {
            let y = bar.area.y + grab + fraction * (bar.area.h - bar.thumb.h);
            t.event(Event::MouseMove { x: -250., y, mods: Mods::NONE });
            t.render_at(scale, true, 0, false, &[]);
            let after = transcript_bar(&t);
            assert!((after.thumb.y + grab - y).abs() < 0.001);
            assert!((after.position / after.max - fraction as f64).abs() < 0.0001);
            assert!(!t.view.interact.texts.is_empty());
            t.event(Event::MouseLeave);
            t.event(press(Key::PageDown));
            t.event(Event::Wheel { x, y, dx: 0., dy: 1., precise: false, mods: Mods::NONE });
            t.render_at(scale, true, 0, false, &[]);
            assert!((t.view.scroll.top - after.position).abs() < 1e-7);
        }
        t.event(Event::MouseUp { x: -5., y: bar.area.bottom() + 200., button: MouseButton::Left, mods: Mods::NONE });
        t.render_at(scale, true, 0, false, &[]);
        assert!(t.view.interact.drag.is_none());
        assert_eq!(t.view.scroll.top, t.view.scroll.max);
        assert!(matches!(t.view.state.scroll, Scroll::Follow));
        for cancel in [Event::CaptureLost, Event::Focus(false), Event::Visible(false), press(Key::Escape)] {
            let y = transcript_bar(&t).thumb.y + grab;
            assert!(t.event(Event::MouseDown { x, y, clicks: 1, button: MouseButton::Left, mods: Mods::NONE }).capture);
            t.event(cancel);
            t.event(Event::MouseMove { x, y: 0., mods: Mods::NONE });
            assert!(t.view.interact.drag.is_none());
            assert_eq!(t.view.scroll.top, t.view.scroll.max);
        }
    }
}

#[test]
fn replay_reading_anchor_survives_history_stream_dimensions_resize_and_restoration() {
    let source = format!("![image](local.png)\n\n## Analysis\n\n{}\n\n{}", "Some text with [links](http://example.test) ".repeat(100), "Tail ".repeat(400));
    let mut t = Test::new(vec![prose(0, &"Earlier ".repeat(600)), prose(1, &source), prose(2, "tail")]);
    let first = t.doc.block(BlockId(0)).cloned().unwrap();
    t.doc.shed(0, 1..3);
    t.view.reveal(BlockId(1));
    t.frame();
    replay_scroll(&mut t, -4.25, true);
    t.frame();
    let anchor = t.view.state.scroll;
    let Scroll::Reading { at, offset } = anchor else { panic!() };
    assert!(at.byte > 0 && at.block == BlockId(1));
    let image = t.out.iter().find_map(|e| if let Effect::DecodeImage { key, .. } = e { Some(*key) } else { None }).unwrap();
    let images = [ImageInfo { key: image, width: 1200, height: 100, error: None }];
    t.doc.supply([first]);
    t.view.sync(Applied::Changed(BlockId(0)), &t.doc);
    let next = prose(3, &"More text ".repeat(250));
    let applied = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&next), block: next });
    t.view.sync(applied, &t.doc);
    for (width, scale) in [(600., 1.), (282., 1.25), (760., 1.5), (500., 1.75), (710., 2.), (600., 1.)] {
        t.area = Rect::new(25., 34., width * scale, 450. * scale);
        t.render_at(scale, false, 0, false, &images);
        assert_eq!(t.view.state.scroll, anchor);
        let hit = t.view.interact.texts.iter().find(|h| h.block == at.block && h.laid.rich.origin().is_some_and(|s| s <= at.byte as usize) && h.laid.rich.source(h.laid.rich.text.len(), true) > at.byte as usize).unwrap();
        let y = hit.rect.y + hit.laid.layout.caret(hit.laid.rich.visible(at.byte as usize), at.after).y;
        assert!(((y - t.area.y) as f64 + offset * scale as f64).abs() <= 0.51, "offset {offset} y {y} scale {scale}");
        let state = t.view.state();
        t.view = TranscriptView::new(t.view.session, state);
    }
}

#[test]
fn replay_missing_and_shrunk_history_keep_nearest_surviving_block() {
    let blocks = (0..100).map(|i| prose(i, &format!("Row {i} {}", "test ".repeat(80)))).collect::<Vec<_>>();
    let mut t = Test::new(blocks.clone());
    t.view.reveal(BlockId(80));
    t.frame();
    replay_scroll(&mut t, -1.25, true);
    t.frame();
    let expected = t.view.state.scroll;
    t.view.release_layout();
    t.doc.shed(0, 0..0);
    t.frame();
    assert_eq!(t.view.state.scroll, expected);
    t.doc.supply(blocks[70..90].iter().cloned());
    t.view.loaded(70..90);
    t.frame();
    assert_eq!(t.view.state.scroll, expected);
    t.doc = Document::new(vec![]);
    t.frame();
    assert_eq!(t.view.state.scroll, expected);
    t.doc = Document::new(blocks[..79].iter().map(|b| BlockMeta::of(b)).collect());
    t.doc.supply(blocks[..79].iter().cloned());
    t.frame();
    assert!(matches!(t.view.state.scroll, Scroll::Reading { at, .. } if at.block == BlockId(78)));
    assert!(t.view.interact.texts.iter().any(|h| h.block == BlockId(78)));
    assert!(t.view.scroll.top > 0.);
}

#[test]
fn replay_visible_end_during_resize_does_not_opt_in_to_stream_follow() {
    let mut t = Test::new((0..40).map(|i| prose(i, "item")).collect());
    t.view.reveal(BlockId(18));
    t.frame();
    let reading = t.view.state.scroll;
    t.area.h = 5000.;
    t.frame();
    let next = prose(40, &"New text ".repeat(850));
    let applied = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&next), block: next });
    t.view.sync(applied, &t.doc);
    t.area.h = 400.;
    t.frame();
    assert_eq!(t.view.state.scroll, reading);
    assert!(!t.view.following());
    t.view.jump_to_latest();
    t.frame();
    assert!(t.view.following());
}

#[test]
fn replay_fixed_mixed_content_sweeps_are_monotonic() {
    let rich = "## Heading\n\n[link](a.rs) <span>literal</span> $E=mc^2$\n\n- [x] Done\n- [ ] Todo\n  - Nested\n\n| A | B |\n|---|---|\n| | 2 |\n| 3 | |\n\n~~~rust\nlet a = 1;\n\nlet b = 2;\n~~~\n\nМатематика\n\n$$\n\\sum_{k=1}^{n}k\n$$";
    let mut t = Test::new((0..12).map(|i| if i % 4 == 3 { block(i, Body::Work(group(2))) } else { prose(i, rich) }).collect());
    for id in [3, 7, 11] {
        t.view.state.expanded.push(Expanded::new(BlockId(id), None));
        t.view.state.expanded.push(Expanded::new(BlockId(id), Some(0)));
    }
    t.view.reveal(BlockId(0));
    t.frame();
    for (step, precise) in [(0.25, true), (3., false), (0.15, true), (6., false)] {
        for down in [true, false] {
            for _ in 0..2000 {
                let previous = t.view.scroll.top;
                replay_scroll(&mut t, if down { -step } else { step }, precise);
                let stats = t.frame();
                let top = t.view.scroll.top;
                assert!(!stats.visible.is_empty() && !t.view.interact.texts.is_empty(), "blank at {top} / {}", t.view.scroll.max);
                assert!(if down { top > previous || top == t.view.scroll.max } else { top < previous || top == 0. }, "down {down}, before {previous}, after {top}, {:?}", t.view.state.scroll);
                if (down && top == t.view.scroll.max) || (!down && top == 0.) {
                    break;
                }
            }
            assert_eq!(t.view.scroll.top, if down { t.view.scroll.max } else { 0. });
        }
    }
}

#[test]
fn task_and_math_fixture_preserves_source_and_has_equal_static_boxes() {
    let source = r#"- [x] Заголовки разных уровней
- [ ] Проверка отображения в харнесе

8. Математические выражения

Встроенная формула $E = mc^2$ и отдельный математический блок.

$$
\sum_{k=1}^{n} k = \frac{n(n+1)}{2}
$$"#;
    let mut t = Test::new(vec![prose(0, source)]);
    t.frame();
    let task = |label| t.view.interact.nodes.iter().find(|n| n.name == label).unwrap();
    let (a, b) = (task("Completed"), task("Not completed"));
    assert_eq!(a.bounds.h, b.bounds.h);
    assert_eq!(a.bounds.w, b.bounds.w);
    assert_eq!(a.bounds.x, b.bounds.x);
    assert!(!a.focusable && !b.focusable);
    let formulas: Vec<_> = t.view.interact.texts.iter().filter(|hit| !hit.laid.formulas.is_empty()).collect();
    assert_eq!(formulas.len(), 2);
    assert_eq!(formulas[0].laid.formulas[0].source, "$E = mc^2$");
    assert!(formulas[1].rect.h > formulas[0].rect.h);
    let mut out = String::new();
    let start = source.find("$$").unwrap();
    copy::markdown_text(&Markdown::parse(source), source, start as u64..source.len() as u64, &mut out);
    assert_eq!(out, &source[start..]);
    let offset = source.find("$E").unwrap();
    let rich = &formulas[0].laid.rich;
    let shown = rich.visible(offset);
    assert_eq!(rich.source(shown, false), offset);
    assert_eq!(rich.source(shown + 3, true), offset + "$E = mc^2$".len());
    assert_eq!(formulas[0].laid.layout.selection(shown..shown + 3).len(), 1);
    let mut md = Markdown::default();
    for (i, c) in source.char_indices() {
        md.append(&source[..i + c.len_utf8()]);
    }
    assert_eq!(md.parts, Markdown::parse(source).parts);
}

#[test]
fn math_bounds_currency_escaping_and_code() {
    let formulas = |src: &str| {
        let mut t = Test::new(vec![prose(0, src)]);
        t.frame();
        t.view.interact.texts.iter().flat_map(|hit| &hit.laid.formulas).map(|f| f.source.clone()).collect::<Vec<_>>()
    };
    assert!(formulas(r"Cost $12.30 or $7 and \$x\$ and \(\$0\)").is_empty());
    assert!(formulas(r"~ incomplete $x^2").is_empty());
    assert!(formulas(r"$\frac{1}$ and $x^$ and $\input{private}$").is_empty());
    assert!(formulas(r"\$a\$").is_empty());
    assert!(formulas("~ \u{0060}$x$\u{0060}\n\n~~~rust\nlet n = \"$x$\";\n~~~").is_empty());
    assert!(formulas(&format!("${}x{}$", "{".repeat(90), "}".repeat(90))).is_empty());
    assert_eq!(formulas(r"$\sqrt[3]{x_2^3}$"), [r"$\sqrt[3]{x_2^3}$"]);
    let mut t = Test::new(vec![prose(0, &format!("$${}z$$", "a+".repeat(70)))]);
    t.area.w = 260.;
    t.frame();
    assert!(t.view.interact.bars.iter().any(|b| b.horizontal && b.max > 0.));
}

#[test]
fn task_items_preserve_empty_nested_and_literal_markers() {
    let source = "- [ ]\n- [x]\n- [ ]  \n- [X] Title\n  - [ ] Child\n- \\[x] intact";
    let parts = Markdown::parse(source).parts;
    let states: Vec<_> = parts.iter().filter_map(|p| p.task).collect();
    assert_eq!(states, vec![false, true, false, true, false]);
    let mut t = Test::new(vec![prose(0, source)]);
    t.frame();
    let boxes: Vec<_> = t.view.interact.nodes.iter().filter(|n| n.name == "Completed" || n.name == "Not completed").map(|n| n.bounds).collect();
    assert_eq!(boxes.len(), 5);
    assert!(boxes.windows(2).all(|pair| pair[0].bottom() <= pair[1].y));
    assert!(boxes[4].x > boxes[3].x);
}

#[path = "fence/tests.rs"]
mod fence;

#[test]
fn image_failures_wrap_the_localized_reason_below_the_caption() {
    for ru in [true, false] {
        let mut t = Test::new(vec![block(0, Body::Image { key: "pic".into(), image: ImageSource::Path("private/preview.png".into()), alt: "private/preview.png".into() })]);
        t.ru = ru;
        t.area.w = 220.;
        t.frame();
        let Effect::DecodeImage { key, .. } = t.out[0] else { panic!() };
        let reason = syntra_core::phrase!("The image is incomplete. Download it again or export a new copy.", "Изображение неполное. Скачайте его заново или сохраните новую копию.");
        t.render_at(1., true, 0, false, &[ImageInfo { key, width: 0, height: 0, error: Some(reason.into()) }]);
        let text = pick(reason, ru);
        let title = t.view.interact.nodes.iter().find(|n| n.name.ends_with("preview.png")).unwrap();
        let description = t.view.interact.nodes.iter().find(|n| n.name == text).unwrap();
        assert!(!title.name.contains("private/"));
        assert!(description.bounds.y >= title.bounds.bottom() - 1.);
        assert!(description.bounds.h >= 2. * TextRole::Caption.line());
        assert_eq!(t.out.len(), 1);
    }
}

#[test]
fn separate_image_sections_only_expand_the_selected_diagnostic() {
    let mut group = group(0);
    for filename in ["a.png", "b.png"] {
        group.images.push(syntra_core::transcript::ViewedImage { key: filename.into(), at_ms: 0, operation: None, image: ImageSource::Path(filename.into()), alt: filename.into() });
        group.order.push(syntra_core::transcript::WorkItem::Image);
    }
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.detail = syntra_core::records::ActivityDetail::Detailed;
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    t.view.state.expanded.push(Expanded { block: BlockId(0), operation: None, section: Some(1) });
    t.frame();
    let errors = t.out.iter().filter_map(|e| if let Effect::DecodeImage { key, .. } = e { Some(ImageInfo { key: *key, width: 0, height: 0, error: Some("missing".into()) }) } else { None }).collect::<Vec<_>>();
    assert_eq!(errors.len(), 2);
    t.render_at(1., true, 0, false, &errors);
    let details = t.action(|a| matches!(a, Action::ImageDetails((_, 1))));
    t.event(Event::A11yInvoke(details));
    t.render_at(1., true, 0, false, &errors);
    assert!(!t.contains("Image 1 · Check the source file"));
    assert!(t.contains("Image 2 · Check the source file"));
}

#[test]
fn work_thumbnail_error_has_a_collapsed_localized_reason_and_retry() {
    let mut group = group(1);
    group.images.push(syntra_core::transcript::ViewedImage { key: "pic".into(), at_ms: 0, operation: None, image: ImageSource::Path("sample.png".into()), alt: String::new() });
    let mut t = Test::new(vec![block(0, Body::Work(group))]);
    t.ru = true;
    t.view.state.expanded.push(Expanded { block: BlockId(0), operation: None, section: Some(1) });
    t.frame();
    let Effect::DecodeImage { key, .. } = t.out[0] else { panic!() };
    let reason = syntra_core::phrase!("The PNG is incomplete.", "Данные PNG неполные.");
    t.render_at(1., true, 0, false, &[ImageInfo { key, width: 0, height: 0, error: Some(reason.into()) }]);
    assert!(t.contains("Не удалось загрузить 1 изображение"));
    assert!(!t.contains("Данные PNG неполные."));
    let details = t.action(|a| matches!(a, Action::ImageDetails(_)));
    t.event(Event::A11yInvoke(details));
    t.render_at(1., true, 0, false, &[ImageInfo { key, width: 0, height: 0, error: Some(reason.into()) }]);
    assert!(t.contains("Изображение 1 · Данные PNG неполные."));
    assert!(!t.contains("The PNG"));
    assert_eq!(t.out.len(), 1);
    let retry = t.action(|a| matches!(a, Action::RetryImage(_)));
    t.event(Event::A11yInvoke(retry));
    assert!(matches!(t.out.last(), Some(Effect::DecodeImage { key: k, max_side: 480, .. }) if *k == key));
}

#[test]
fn expanded_prompt_keeps_every_visible_page_during_reversals_and_drag() {
    let source = "Inspect each frame before drawing.\nCheck the next line too.\n".repeat(12_000);
    let mut t = Test::new(vec![block(0, Body::User { answers: None, key: "q".into(), text: source.into(), attachments: vec![], delivery: Delivery::Accepted, steering: false }), prose(1, "Done")]);
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    sweep_large_text(t);
}

#[test]
fn assistant_markdown_keeps_visible_pages_during_reversals_and_drag() {
    let source = "### Заголовок\n\nТеперь **проверяем** текст и `cargo test`.\n\n".repeat(9000);
    sweep_large_text(Test::new(vec![prose(0, &source)]));
}

fn sweep_large_text(mut t: Test) {
    t.area = Rect::new(0., 0., 820., 908.);
    t.frame();
    t.event(key(Key::Home));
    let check = |t: &mut Test| {
        let stats = t.frame();
        assert_eq!(stats.missing_text, 0, "{:?} at {:?}", stats, t.view.state.scroll);
        assert!(stats.visible_text > 0);
        assert!(stats.layout_bytes < 32000);
        assert!(t.view.heap_bytes() < 24 << 20);
    };
    check(&mut t);
    for (n, dy) in [(40, -1.), (16, 1.5), (56, -5.75), (48, 4.5), (12, -1.), (8, 1.)] {
        for _ in 0..n {
            replay_scroll(&mut t, dy, true);
            check(&mut t);
        }
    }
    let b = transcript_bar(&t);
    let x = b.thumb.x + 1.;
    let grab = 5.;
    assert!(t.event(Event::MouseDown { x, y: b.thumb.y + grab, clicks: 1, button: MouseButton::Left, mods: Mods::NONE }).capture);
    for fraction in [0.87, 0.12, 0.999, 0.27, 0.001, 0.67, 0.25] {
        let y = b.area.y + (b.area.h - b.thumb.h) * fraction + grab;
        t.event(Event::MouseMove { x, y, mods: Mods::NONE });
        check(&mut t);
        assert!((transcript_bar(&t).thumb.y + grab - y).abs() < 0.5);
    }
    t.event(Event::MouseUp { x, y: b.thumb.y + grab, button: MouseButton::Left, mods: Mods::NONE });
    for scale in [1., 1.25, 1.5, 2., 1.] {
        t.area.w = 510. * scale;
        t.area.h = 710. * scale;
        let stats = t.render_at(scale, scale != 1.5, 0, false, &[]).0;
        assert_eq!(stats.missing_text, 0);
        assert!(stats.visible_text > 0);
    }
}

#[test]
fn unread_badge_counts_assistant_messages_once_and_ignores_tools() {
    let mut t = Test::new((0..50).map(|i| prose(i, "read")).collect());
    t.frame();
    t.event(key(Key::Home));
    t.frame();
    for b in [block(50, Body::Work(group(3))), prose(51, "new"), prose(52, "next")] {
        let applied = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&b), block: b });
        t.view.sync(applied, &t.doc);
        t.frame();
    }
    assert_eq!(t.view.unread_below(), 2);
    t.frame();
    assert_eq!(t.view.unread_below(), 2);
    t.view.jump_to_latest();
    assert_eq!(t.view.unread_below(), 0);
    t.frame();
    t.event(key(Key::Home));
    t.frame();
    assert_eq!(t.view.unread_below(), 0);
}

#[test]
fn search_last_page_keeps_text_above_the_match_after_clamping() {
    let source = "a\n".repeat(10 * 1024 + 8) + "needle";
    let mut t = Test::new(vec![block(0, Body::User { answers: None, key: "q".into(), text: source.into(), attachments: vec![], delivery: Delivery::Accepted, steering: false })]);
    t.view.reveal(BlockId(0));
    t.view.find_prompt(BlockId(0), "needle".into());
    let stats = t.frame();
    assert_eq!(stats.missing_text, 0);
    assert!(t.contains("needle"));
}

#[test]
fn upward_wheel_keeps_dense_page_boundaries_continuous() {
    let source = "a\n".repeat(10 * 1024);
    let mut t = Test::new(vec![block(0, Body::User { answers: None, key: "dense".into(), text: source.into(), attachments: vec![], delivery: Delivery::Accepted, steering: false })]);
    t.view.state.expanded.push(Expanded::new(BlockId(0), None));
    t.frame();
    let mut previous = None;
    for _ in 0..420 {
        replay_scroll(&mut t, 1., true);
        let stats = t.frame();
        assert_eq!(stats.missing_text, 0);
        let Scroll::Reading { at, .. } = t.view.state.scroll else { panic!() };
        if let Some(byte) = previous {
            assert!(at.byte < byte && byte - at.byte <= 8, "{byte} -> {}", at.byte);
        }
        previous = Some(at.byte);
    }
}

#[test]
fn nested_horizontal_wheel_reverses_and_precision_deltas_are_direct() {
    let mut t = Test::new(vec![prose(0, &format!("~~~text\n{}\n~~~", "line ".repeat(110)))]);
    t.frame();
    let bar = *t.view.interact.bars.iter().find(|b| b.horizontal).unwrap();
    let key = bar.region.unwrap();
    let wheel = |dx, dy, precise| Event::Wheel { x: bar.area.x + 7., y: bar.area.y + 6., dx, dy, precise, mods: if dx == 0. { Mods::SHIFT } else { Mods::NONE } };
    let start = Instant::now();
    let at = |t: &mut Test, ms: u64| {
        t.render_time(1., true, 0, true, &[], start + Duration::from_millis(ms));
        t.view.interact.pan[&key].0
    };
    t.event(wheel(0., -1., false));
    let first = at(&mut t, 0);
    assert!(first > 0. && first < 57.);
    assert!(t.view.scroll.pan.is_some());
    let second = at(&mut t, 20);
    assert!(second > first && second < 57.);
    for ms in (40..400).step_by(20) {
        at(&mut t, ms);
    }
    assert!((t.view.interact.pan[&key].0 - 57.).abs() < 0.01);
    assert!(t.view.scroll.pan.is_none());
    t.event(wheel(0., -1., false));
    let ahead = at(&mut t, 400);
    assert!(ahead > 57.);
    t.event(wheel(0., 1., false));
    for ms in (420..800).step_by(20) {
        at(&mut t, ms);
    }
    let back = t.view.interact.pan[&key].0;
    assert!((back - ahead + 57.).abs() < 0.3, "{ahead} -> {back}");
    t.event(wheel(0.25, 0., true));
    assert!((t.view.interact.pan[&key].0 - back - 14.25).abs() < 0.1);
    assert!(t.view.scroll.pan.is_none());
    assert_eq!(t.view.scroll.glide.rest(), 0.);
}

fn form(questions: Vec<Question>) -> Test {
    let mut request = pending();
    request.subject = ApprovalSubject::Questions(questions);
    let cancel = ApprovalOption { id: "cancel".into(), kind: ApprovalChoice::Deny, detail: Some(syntra_core::phrase!("cancel the request", "отменить запрос").into()) };
    request.options = vec![ApprovalOption { id: "answer".into(), kind: ApprovalChoice::Answer, detail: None }, ApprovalOption { id: "decline".into(), kind: ApprovalChoice::Deny, detail: None }, cancel];
    let mut reloaded = request.clone();
    if let ApprovalSubject::Questions(questions) = &mut reloaded.subject {
        questions.iter_mut().for_each(|question| question.optional = false);
    }
    let mut t = Test::new(vec![block(0, Body::Approval { request: reloaded, answers: None, worker: None, resolution: None })]);
    t.status.connection = Some(request.id.connection);
    t.status.approvals.push(syntra_core::session::PendingApproval { request, block: BlockId(0), answered: false, failures: 0, worker: None });
    t.area.h = 900.;
    t.frame();
    t
}

fn field(id: &str, secret: bool, optional: bool) -> Question {
    Question { id: id.into(), header: id.into(), text: format!("Value of {id}"), choices: Vec::new(), multiple: false, free_text: true, secret, optional }
}

fn type_into(t: &mut Test, index: usize, text: &str) {
    let edit = t.action(|a| matches!(a, Action::Edit(_, i) if *i == index));
    t.event(Event::A11yInvoke(edit));
    t.event(Event::Text(text.into()));
    t.frame();
}

fn submitted(t: &mut Test) -> syntra_core::command::Answers {
    let reply = t.action(|a| matches!(a, Action::Reply(_, _, 0)));
    t.event(Event::A11yInvoke(reply));
    t.frame();
    let Some(Effect::Agent(command)) = t.out.pop() else { panic!() };
    let syntra_core::command::AgentCommand::ResolveApproval { answers, .. } = command.command else { panic!() };
    answers
}

#[test]
fn rejected_form_keeps_plain_answers_and_clears_secrets() {
    let mut t = form(vec![field("copies", false, false), field("pin", true, false)]);
    type_into(&mut t, 0, "three");
    type_into(&mut t, 1, "2468");
    assert_eq!(submitted(&mut t).0["copies"], ["three"]);
    t.status.approvals[0].answered = true;
    t.frame();
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(..))));
    t.status.approvals[0].answered = false;
    t.frame();
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(_, _, 0))));
    type_into(&mut t, 1, "1357");
    let answers = submitted(&mut t);
    assert_eq!((&answers.0["copies"], &answers.0["pin"]), (&vec!["three".to_owned()], &vec!["1357".to_owned()]));
    let request = t.status.approvals.pop().unwrap();
    t.frame();
    t.status.approvals.push(request);
    t.frame();
    type_into(&mut t, 1, "1357");
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(_, _, 0))));
}

#[test]
fn optional_form_field_can_be_left_empty() {
    let mut t = form(vec![field("title", false, false), field("note", false, true)]);
    assert!(t.contains("note · optional"));
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(_, _, 0))));
    type_into(&mut t, 0, "Report");
    let answers = submitted(&mut t);
    assert_eq!(answers.0.into_iter().collect::<Vec<_>>(), [("title".to_owned(), vec!["Report".to_owned()])]);
}

#[test]
fn form_buttons_name_different_actions() {
    let t = form(vec![field("title", false, false)]);
    assert!(t.contains("Skip") && t.contains("Deny · cancel the request"));
}

#[test]
fn a_reply_the_app_could_not_send_unlocks_the_form_before_the_next_frame() {
    let mut t = form(vec![field("copies", false, false), field("pin", true, false)]);
    type_into(&mut t, 0, "three");
    type_into(&mut t, 1, "2468");
    let reply = t.action(|a| matches!(a, Action::Reply(_, _, 0)));
    t.event(Event::A11yInvoke(reply));
    t.out.clear();
    let id = t.status.approvals[0].request.id;
    t.view.approval_not_sent(ApprovalId { serial: id.serial + 1, ..id });
    t.frame();
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(..))));
    t.view.approval_not_sent(id);
    t.frame();
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(_, _, 0))));
    type_into(&mut t, 1, "1357");
    let answers = submitted(&mut t);
    assert_eq!((&answers.0["copies"], &answers.0["pin"]), (&vec!["three".to_owned()], &vec!["1357".to_owned()]));
}

#[test]
fn rejection_before_the_next_frame_unlocks_the_form() {
    let mut t = form(vec![field("copies", false, false)]);
    type_into(&mut t, 0, "three");
    let reply = t.action(|a| matches!(a, Action::Reply(_, _, 0)));
    t.event(Event::A11yInvoke(reply));
    t.event(Event::A11yInvoke(reply));
    assert_eq!(t.out.len(), 1);
    t.frame();
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Reply(..))));
    t.status.approvals[0].failures += 1;
    t.frame();
    t.out.clear();
    assert_eq!(submitted(&mut t).0["copies"], ["three"]);
}

#[test]
fn answered_question_preserves_context_selection_and_unrelated_legacy_bubbles() {
    use syntra_core::records::{QuestionPair, QuestionReply};
    let answer = "  Сохранить\n  отступы  ";
    let q = QuestionPair { request: "request".into(), source: BlockId(0), question: "language".into(), order: 0, text: "Which language?".into(), answer: answer.into() };
    assert_eq!(q.surrounding_text("Overview\nWhich language?\n- English\n- Spanish"), "Overview");
    assert_eq!(q.surrounding_text("Overview\nWhich language?\nRelated text"), "Overview\nWhich language?\nRelated text");
    let reply = Arc::new(QuestionReply { session: SessionId(33), pairs: vec![q], delivery: Delivery::Accepted });
    let text: Arc<str> = reply.follow_up().into();
    let user = |id, answers| block(id, Body::User { key: format!("msg-{id}").into(), answers, text: text.clone(), attachments: vec![], steering: false, delivery: Delivery::Accepted });
    let source = prose(0, "Overview\nWhich language?\n- English\n- Spanish");
    let b = user(1, Some(reply));
    let regular = user(2, None);
    let mut t = Test::new(vec![source, b.clone(), regular.clone()]);
    t.ru = true;
    t.frame();
    assert!(t.doc.answered_question(BlockId(0)).is_some());
    let mut copy = String::new();
    copy::copy_text(&[b], copy::first(BlockId(1)), copy::last(BlockId(1)), &mut copy, true, "", None);
    assert_eq!(copy, format!("Which language?\n{answer}"));
    copy.clear();
    copy::copy_text(&[regular], copy::first(BlockId(2)), copy::last(BlockId(2)), &mut copy, true, "", None);
    assert_eq!(copy, text.as_ref());
}

#[test]
fn messages_name_their_author_and_position() {
    let user = Body::User { key: "u".into(), answers: None, text: "Question".into(), attachments: vec![], steering: false, delivery: syntra_core::transcript::Delivery::Accepted };
    for (ru, provider, names) in [(true, ProviderKind::Claude, ["Вы", "Claude", "Действия агента"]), (false, ProviderKind::Codex, ["You", "Codex", "Agent actions"])] {
        let mut t = Test::new(vec![block(0, user.clone()), prose(1, "Answer"), block(2, Body::Work(group(1)))]);
        t.ru = ru;
        t.view.set_provider(provider);
        t.frame();
        let items: Vec<_> = t.view.nodes().iter().filter(|n| n.role == Role::ListItem).map(|n| (n.name.as_str(), n.position.map(|p| (p.index, p.size)))).collect();
        assert_eq!(items, [(names[0], Some((0, 3))), (names[1], Some((1, 3))), (names[2], Some((2, 3)))]);
    }
}

#[test]
fn accessibility_focus_scrolls_only_to_reach_hidden_nodes() {
    let find = |t: &Test, block: u32| t.view.nodes().iter().find(|n| n.id == cache::hash((t.view.id, BlockId(block)))).unwrap().clone();
    let mut t = Test::new((0..60).map(|i| prose(i, "One line of text")).collect());
    t.frame();
    let visible = t.view.nodes().iter().rev().find(|n| n.focusable && n.bounds.y > 40. && n.bounds.bottom() <= t.area.bottom()).unwrap().clone();
    for event in [Event::A11yFocus(visible.id), Event::A11yReveal(visible.id)] {
        t.event(event);
        t.frame();
        assert_eq!(t.view.state.scroll, Scroll::Follow);
        assert_eq!(t.view.nodes().iter().find(|n| n.id == visible.id).unwrap().bounds, visible.bounds);
    }
    t.view.reveal(BlockId(20));
    t.frame();
    let top = t.view.scroll.top;
    let inside = (20..30).map(|i| (i, find(&t, i))).take_while(|(_, n)| n.bounds.bottom() <= t.area.bottom()).last().unwrap();
    t.event(Event::A11yFocus(inside.1.id));
    t.frame();
    assert_eq!((t.view.scroll.top, find(&t, inside.0).bounds), (top, inside.1.bounds));
    let below = find(&t, inside.0 + 2);
    assert!(below.bounds.bottom() > t.area.bottom());
    t.event(Event::A11yFocus(below.id));
    t.frame();
    assert!((find(&t, inside.0 + 2).bounds.bottom() - t.area.bottom()).abs() < 1.);
    let above = find(&t, 18);
    assert!(above.bounds.y < 0.);
    t.event(Event::A11yFocus(above.id));
    t.frame();
    assert!((find(&t, 18).bounds.y - t.area.y).abs() < 1.);
}

#[test]
fn accessibility_focus_scrolls_a_partly_hidden_button_into_full_view() {
    let mut t = Test::new((0..60).map(|i| prose(i, "One line of text")).collect());
    t.view.reveal(BlockId(20));
    t.frame();
    let buttons = |t: &Test| t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::CopyMessage(_)) && h.rect.h > 0.).map(|h| (h.id, h.rect)).collect::<Vec<_>>();
    for below in [true, false] {
        t.view.reveal(BlockId(20));
        t.frame();
        let whole: Vec<_> = buttons(&t).into_iter().filter(|(_, r)| r.y > t.area.y && r.bottom() < t.area.bottom()).collect();
        let (id, now) = if below { whole[whole.len() - 1] } else { whole[0] };
        let half = now.h / 2.;
        let shift = if below { now.bottom() - t.area.bottom() - half } else { now.y - t.area.y + half };
        t.event(Event::Wheel { x: 300., y: 200., dx: 0., dy: -shift / 66., precise: true, mods: Mods::NONE });
        t.frame();
        let cut = t.view.nodes().iter().find(|n| n.id == id).unwrap().bounds;
        assert!((cut.h - half).abs() < 1., "{cut:?} of {now:?}");
        t.event(Event::A11yFocus(id));
        t.frame();
        let shown = t.view.nodes().iter().find(|n| n.id == id).unwrap().bounds;
        assert!((shown.h - now.h).abs() < 0.1, "{shown:?} of {now:?}");
        assert!((if below { shown.bottom() - t.area.bottom() } else { shown.y - t.area.y }).abs() < 1.);
    }
}

#[test]
fn a_reply_id_never_reaches_another_reply_that_took_its_place() {
    let mut t = Test::new(vec![]);
    let show = |t: &mut Test, serial: u32, kinds: [ApprovalChoice; 2]| {
        let mut request = pending();
        request.id.serial = serial;
        request.options = kinds.into_iter().map(|kind| ApprovalOption { id: format!("{kind:?}"), kind, detail: None }).collect();
        let shown = block(0, Body::Approval { request: request.clone(), answers: None, worker: None, resolution: None });
        t.doc = Document::new(vec![BlockMeta::of(&shown)]);
        t.doc.supply([shown]);
        t.view.sync(Applied::Changed(BlockId(0)), &t.doc);
        t.status.connection = Some(request.id.connection);
        t.status.approvals = vec![syntra_core::session::PendingApproval { request, worker: None, block: BlockId(0), answered: false, failures: 0 }];
        t.frame();
        t.view.interact.hits.iter().filter(|h| matches!(h.action, Action::Reply(..))).map(|h| h.id).collect::<Vec<_>>()
    };
    let old = show(&mut t, 1, [ApprovalChoice::Deny, ApprovalChoice::AllowOnce]);
    let new = show(&mut t, 2, [ApprovalChoice::AllowOnce, ApprovalChoice::Deny]);
    assert_eq!((old.len(), new.len()), (2, 2));
    for id in old {
        t.event(Event::A11yInvoke(id));
        assert!(t.out.is_empty());
    }
    t.event(Event::A11yInvoke(new[0]));
    assert_eq!(t.out.len(), 1);
}

#[test]
fn six_permission_rows_scroll_into_view_without_activating_grants() {
    let mut request = pending();
    request.options.extend([
        ApprovalOption { id: "reject-stop".into(), kind: ApprovalChoice::DenyAndStop, detail: None },
        ApprovalOption { id: "session".into(), kind: ApprovalChoice::AllowSession, detail: None },
        ApprovalOption { id: "rule".into(), kind: ApprovalChoice::AllowRule { rule: "git status".into() }, detail: None },
        ApprovalOption { id: "mode".into(), kind: ApprovalChoice::AllowMode { mode: "acceptEdits".into(), destination: "session".into() }, detail: None },
    ]);
    let mut t = interactive(request);
    t.ru = true;
    t.area = Rect::new(0., 0., 300., 310.);
    t.frame();
    let mut reached = Vec::new();
    for _ in 0..10 {
        t.event(press(Key::Tab));
        t.frame();
        if let Some(Action::Reply(_, _, choice)) = t.view.interact.keyboard {
            let hit = t.view.interact.hits.iter().find(|h| Some(&h.action) == t.view.interact.keyboard.as_ref()).unwrap();
            assert!(hit.rect.h >= 33.9, "{:?}", hit.rect);
            reached.push(choice);
            if reached.len() == 6 {
                break;
            }
        }
    }
    assert_eq!(reached, [0, 3, 4, 5, 1, 2]);
    assert!(t.out.is_empty());
}

#[test]
fn a_plan_request_copies_as_text_and_opens_its_table() {
    let text = "## Plan\n\n- First\n\n| Step | Owner |\n| --- | --- |\n| Tests | Agent |\n";
    let request = ApprovalRequest {
        id: ApprovalId { connection: ConnectionId::fresh(), serial: 1 },
        operation: None,
        blocking: true,
        subject: ApprovalSubject::Tool { name: "ExitPlanMode".into(), input: text.into() },
        reason: None,
        options: vec![ApprovalOption { id: "a".into(), kind: ApprovalChoice::AllowOnce, detail: Some("Approve".into()) }],
    };
    let shown = block(0, Body::Approval { request, answers: None, worker: None, resolution: None });
    let mut copied = String::new();
    copy::copy_text(std::slice::from_ref(&shown), first(BlockId(0)), pos(BlockId(0), Leaf::Text, u64::MAX), &mut copied, false, "", None);
    assert!(copied.contains("Plan") && copied.contains("First") && !copied.contains("ExitPlanMode") && !copied.contains("##"), "{copied}");
    let t = Test::new(vec![shown.clone()]);
    let table = text.find('|').unwrap()..text.len();
    assert!(t.view.table_text(&shown, table, false).unwrap().contains("Tests"));
}

#[test]
fn streamed_frames_reuse_the_idle_copy_and_release_it_after_the_turn() {
    let mut t = Test::new(vec![prose(0, "Read this paragraph")]);
    t.status.turn = Some(syntra_core::session::Turn { id: "t".into(), origin: TurnOrigin::Unknown, started_ms: 0, interrupting: false });
    t.frame();
    let buffer = (t.view.idle_instances.as_ptr(), t.view.idle_instances.capacity());
    assert!(buffer.1 > 0 && t.view.heap_bytes() >= buffer.1 * size_of::<syntra_gfx::render::Instance>());
    for _ in 0..3 {
        t.view.idle = None;
        t.frame();
        assert!(t.view.idle.is_some());
        assert_eq!((t.view.idle_instances.as_ptr(), t.view.idle_instances.capacity()), buffer);
    }
    let drawn = t.gfx.dl.instances.len();
    assert_eq!(t.frame().measured, 0);
    assert_eq!(t.gfx.dl.instances.len(), drawn);
    t.status.turn = None;
    t.frame();
    assert_eq!(t.view.idle_instances.capacity(), 0);
}

#[test]
fn nested_listing_hands_over_at_its_end_and_a_gliding_chat_keeps_the_wheel() {
    let mut g = group(1);
    let r = Arc::make_mut(&mut g.operations[0]);
    r.operation.input = None;
    r.output.text = "running tests and checks\n".repeat(90);
    let mut t = Test::new(vec![block(0, Body::Work(g)), prose(1, &"word ".repeat(3000))]);
    t.view.state.expanded = [None, Some(0)].map(|operation| Expanded::new(BlockId(0), operation)).to_vec();
    t.view.reveal(BlockId(0));
    t.frame();
    let start = Instant::now();
    let mut ms = 0;
    let mut play = |t: &mut Test, frames: usize| {
        (0..frames)
            .map(|_| {
                ms += 8;
                t.render_time(1., true, 0, true, &[], start + Duration::from_millis(ms)).1
            })
            .last()
            .flatten()
    };
    play(&mut t, 4);
    let nested = |t: &Test| *t.view.interact.bars.iter().find(|b| !b.horizontal && b.region.is_some()).unwrap();
    let bar = nested(&t);
    let notch = |dy| Event::Wheel { x: bar.area.x + 45., y: bar.area.y + 60., dx: 0., dy, precise: false, mods: Mods::NONE };
    let region = bar.region.unwrap();
    t.view.interact.pan.insert(region, (0., bar.max as f32 - 30.));
    play(&mut t, 2);
    let top = t.view.scroll.top;
    t.event(notch(-1.));
    play(&mut t, 1);
    assert!(t.view.scroll.pan.is_some());
    play(&mut t, 60);
    let ended = |t: &Test| nested(t).position == nested(t).max;
    assert!(ended(&t));
    assert_eq!(t.view.scroll.top, top);
    assert!(t.view.scroll.pan.is_none());
    t.event(notch(-1.));
    play(&mut t, 2);
    let moved = t.view.scroll.top;
    assert!(moved > top);
    t.event(notch(1.));
    play(&mut t, 60);
    assert!(ended(&t));
    assert!((t.view.scroll.top - moved + 66.).abs() < 1. || t.view.scroll.top == 0., "{} {moved}", t.view.scroll.top);
    t.event(notch(1.));
    play(&mut t, 60);
    assert!((nested(&t).position - nested(&t).max + 66.).abs() < 1.);
}

#[test]
fn a_manual_wheel_wins_over_following_while_the_answer_streams() {
    let mut text = "First paragraph of the answer.\n\n".repeat(60);
    let mut t = Test::new(vec![prose(0, &text)]);
    let start = Instant::now();
    t.render_time(1., true, 0, true, &[], start);
    assert!(t.view.following());
    t.event(Event::Wheel { x: 30., y: 120., dx: 0., dy: 2., precise: false, mods: Mods::NONE });
    let mut last = t.view.scroll.top;
    let begin = last;
    for frame in 0..80 {
        let extra = "More streamed words arrive here.\n\n";
        let patch = syntra_core::transcript::Patch::AppendText { block: BlockId(0), revision: frame + 2, at: text.len() as u64, text: extra.into(), lines: 2 };
        let applied = t.doc.apply(patch);
        t.view.sync(applied, &t.doc);
        text.push_str(extra);
        t.render_time(1., true, 0, true, &[], start + Duration::from_millis(u64::from(frame) * 8));
        assert!(t.view.scroll.top <= last + 0.01, "{last} -> {}", t.view.scroll.top);
        last = t.view.scroll.top;
    }
    assert!(!t.view.following());
    assert!((begin - last - 132.).abs() < 1., "{begin} -> {last}");
    t.view.jump_to_latest();
    t.render_time(1., true, 0, true, &[], start + Duration::from_millis(900));
    assert!(t.view.following());
    assert_eq!(t.view.scroll.top, t.view.scroll.max);
}
