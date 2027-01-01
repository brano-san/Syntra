use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::event::{ApprovalResolution, Question, QuestionChoice};
use syntra_core::session::PendingApproval;
use syntra_core::transcript::Block;
use super::super::statistics::{Menu as Filters, Op};
use crate::transcript::{Content, ContentType};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::Mutex;

const PLAIN: Mods = Mods::NONE;
const ALT: Mods = Mods { alt: true, ..Mods::NONE };
const SHIFT: Mods = Mods { shift: true, ..Mods::NONE };
const CTRL_ALT: Mods = Mods { ctrl: true, alt: true, ..Mods::NONE };

#[derive(Clone, Copy, PartialEq, Debug)]
enum Move {
    Press(Key, Mods),
    Type,
    AssistCopy(usize),
    AssistText(usize),
    AssistFeed(usize),
    AssistComposer(usize),
    AssistPrompt(usize),
    AssistAnswer,
    AssistSidebar,
    AssistSideFeed,
    RevealCopy(usize),
    InvokeComposer(usize),
    InvokeFeed(usize),
    SetAnswer,
    ClickFeed(usize),
    ClickComposer(usize),
    ClickAnswer,
    Wheel,
    Blur,
    Ask,
    Resolve,
    QueueStart,
    QueueStop,
    SideOpen,
    SideClose,
    Menu,
    Options,
    Search,
    AssistMenu,
    TabAnswer,
    Delete,
    Stats,
    StatsSearch,
    Workers,
    WorkerSearch,
    AssistWorker,
    Expand,
    ExpandMore,
    AssistCopyPlain,
    Gallery,
    RevealLast,
    Long,
    ScrollAway,
    ScrollFar,
}
use Move::*;

const MOVES: &[Move] = &[
    Press(Key::Tab, PLAIN),
    Press(Key::Tab, SHIFT),
    Press(Key::F(6), PLAIN),
    Press(Key::F(6), SHIFT),
    Press(Key::Up, ALT),
    Press(Key::Down, ALT),
    Press(Key::Up, PLAIN),
    Press(Key::Down, PLAIN),
    Press(Key::Escape, PLAIN),
    Press(Key::Left, CTRL_ALT),
    Press(Key::Right, CTRL_ALT),
    Type,
    AssistCopy(0),
    AssistCopy(1),
    AssistText(0),
    AssistFeed(0),
    AssistFeed(1),
    AssistComposer(0),
    AssistComposer(1),
    AssistPrompt(0),
    AssistPrompt(1),
    AssistAnswer,
    AssistSidebar,
    AssistSideFeed,
    RevealCopy(0),
    InvokeComposer(0),
    InvokeFeed(1),
    SetAnswer,
    ClickFeed(0),
    ClickFeed(1),
    ClickComposer(0),
    ClickAnswer,
    Wheel,
    Blur,
    Ask,
    Resolve,
    QueueStart,
    QueueStop,
    SideOpen,
    SideClose,
    Menu,
    Options,
    Search,
    AssistMenu,
    TabAnswer,
    Delete,
    Stats,
    StatsSearch,
    Workers,
    WorkerSearch,
    AssistWorker,
    Expand,
    ExpandMore,
    AssistCopyPlain,
    Gallery,
    RevealLast,
    ScrollAway,
    ScrollFar,
];

thread_local! {
    static GFX: RefCell<Vec<Gfx<TestText>>> = const { RefCell::new(Vec::new()) };
}

struct Desk {
    a: App,
    cx: Window,
    acted: bool,
    gfx: Gfx<TestText>,
    panes: [SessionId; 2],
    queue: Option<u64>,
    field: Option<u64>,
}

fn feed(side: &str, count: u32) -> Vec<Arc<Block>> {
    (0..count)
        .map(|i| {
            let body = if i % 2 == 0 {
                Body::User { key: format!("q{i}").as_str().into(), text: format!("{side} question {i}").into(), attachments: vec![], steering: false, delivery: Delivery::Accepted, answers: None }
            } else {
                Body::Assistant { key: format!("a{i}").as_str().into(), text: format!("{side} answer {i}"), complete: true, summary: None, duration_ms: None }
            };
            Arc::new(Block { id: BlockId(i), at_ms: 0, revision: 1, body })
        })
        .collect()
}

impl Stream {
    fn fill(&mut self, blocks: Vec<Arc<Block>>) {
        self.document = Document::new(blocks.iter().map(|b| BlockMeta::of(b)).collect());
        self.document.supply(blocks);
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let gfx = std::mem::replace(&mut self.gfx, Gfx::new(TestText, 1));
        GFX.with_borrow_mut(|spare| spare.push(gfx));
    }
}

impl Desk {
    fn new() -> Self {
        let mut a = scene(2);
        a.settings.reduce_motion = true;
        let mut gfx = GFX.with_borrow_mut(Vec::pop).unwrap_or_else(|| Gfx::new(TestText, 1024));
        a.frame(&mut gfx, info(1800., 720.));
        let mut panes: Vec<_> = a.visible_session_ids().collect();
        panes.sort_by(|x, y| a.chats[x].current().unwrap().bounds.x.total_cmp(&a.chats[y].current().unwrap().bounds.x));
        let panes = [panes[0], panes[1]];
        for (id, side) in panes.iter().zip(["left", "right"]) {
            let chat = a.chats.get_mut(id).unwrap();
            chat.status.turn = None;
            chat.meta.provider = ProviderKind::Claude;
            chat.editor.insert(&format!("{side} draft"), false);
            let stream = chat.current_mut().unwrap();
            stream.fill(feed(side, 4));
        }
        a.refresh_docs = true;
        let mut desk = Self { a, cx: Window::default(), acted: false, gfx, panes, queue: None, field: None };
        desk.settle();
        desk
    }

    fn settle(&mut self) {
        self.a.frame(&mut self.gfx, info(1800., 720.));
        self.field = self.answer().map(|n| n.id).or(self.field);
    }

    fn put(&mut self, resolution: Option<ApprovalResolution>) {
        let id = self.panes[0];
        let chat = self.a.chats.get_mut(&id).unwrap();
        let place = BlockId(chat.current().unwrap().document.len() as u32 / 4 * 4);
        let request = ApprovalRequest {
            id: ApprovalId { connection: chat.status.connection.unwrap(), serial: 9 },
            operation: None,
            blocking: true,
            subject: ApprovalSubject::Questions(vec![Question {
                id: "pick".into(),
                header: "Pick".into(),
                text: "Choose".into(),
                multiple: false,
                free_text: true,
                secret: false,
                optional: false,
                choices: vec![QuestionChoice { label: "English".into(), description: "Use English".into() }],
            }]),
            reason: None,
            options: vec![ApprovalOption { id: "answer".into(), kind: ApprovalChoice::Answer, detail: None }, ApprovalOption { id: "deny".into(), kind: ApprovalChoice::Deny, detail: None }],
        };
        chat.status.approvals = if resolution.is_none() { vec![PendingApproval { request: request.clone(), worker: None, block: place, answered: false, failures: 0 }] } else { vec![] };
        let stream = chat.current_mut().unwrap();
        let block = Arc::new(Block { id: place, at_ms: 0, revision: 1 + u32::from(resolution.is_some()), body: Body::Approval { request, worker: None, resolution, answers: None } });
        let applied = stream.document.apply(Patch::Put { meta: BlockMeta::of(&block), block });
        stream.view.sync(applied, &stream.document);
        self.a.refresh_docs = true;
    }

    fn node(&self, pane: Option<usize>, test: impl Fn(&Node) -> bool) -> Option<Node> {
        let nodes = &self.a.surface.tree.nodes;
        nodes.iter().find(|n| pane.map(|i| self.panes[i]) == self.a.doc_nodes.get(&n.id).copied() && n.bounds.h > 0. && test(n)).cloned()
    }
    fn action(&self, test: impl Fn(&Action) -> bool) -> Option<Node> {
        let id = self.a.surface.actions.iter().find(|(_, act, _)| test(act))?.0;
        self.a.surface.tree.nodes.iter().find(|n| n.id == id).cloned()
    }
    fn copy(&self, pane: usize) -> Option<Node> {
        self.node(Some(pane), |n| n.role == Role::Button && n.name.contains("Копировать сообщение"))
    }
    fn wheel(&mut self, dy: f32) {
        let area = self.a.chats[&self.panes[0]].current().unwrap().bounds;
        self.a.event(Event::Wheel { x: area.x + area.w * 0.5, y: area.y + area.h * 0.5, dx: 0., dy, mods: PLAIN, precise: false }, &mut self.cx)
    }
    fn scrollable(&self) -> bool {
        self.a.popup.is_none() && !self.a.stats.open && !self.a.gallery.visible()
    }
    fn answer_shown(&self) -> Option<bool> {
        let node = self.a.surface.tree.nodes.iter().find(|n| n.role == Role::Edit && self.a.doc_nodes.contains_key(&n.id))?;
        let area = self.a.chats[&self.panes[0]].current()?.bounds;
        Some(node.bounds.h > 0. && node.bounds.y < area.bottom() && node.bounds.bottom() > area.y)
    }
    fn editing_hidden(&self) -> bool {
        let editor = self.a.chats.get(&self.panes[0]).and_then(Chat::current).is_some_and(|s| s.view.takes_text());
        let tabbed = matches!(self.a.focused, Some(Action::DocumentItem(_, node)) if self.field == Some(node));
        let held = self.a.holder() == Some(Holder::Feed(self.panes[0])) || self.a.current() == Some(self.panes[0]) && tabbed;
        let answering = editor && held && self.scrollable() && self.a.focus == Region::Document;
        answering && self.answer_shown() != Some(true)
    }
    fn answer(&self) -> Option<Node> {
        self.node(Some(0), |n| n.role == Role::Edit)
    }
    fn last_entry(&self) -> Option<Node> {
        let actions: Vec<_> = self.a.popup.as_ref()?.entries.iter().rev().map(|e| e.action.clone()).filter(|a| *a != Action::Disabled).collect();
        actions.iter().find_map(|entry| self.action(|act| act == entry))
    }
    fn plain_copy(&self) -> Option<Node> {
        self.node(None, |n| n.role == Role::MenuItem && n.name == "Копировать как текст")
    }
    fn send(&mut self, node: Option<Node>, event: impl Fn(u64) -> Event) {
        self.acted = node.is_some();
        if let Some(node) = node {
            self.a.event(event(node.id), &mut self.cx)
        }
    }
    fn click(&mut self, at: Option<(f32, f32)>) {
        let at = at.filter(|_| self.a.popup.is_none());
        self.acted = at.is_some();
        let Some((x, y)) = at else { return };
        self.a.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: PLAIN }, &mut self.cx);
        self.a.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: PLAIN }, &mut self.cx);
    }

    fn make(&mut self, step: Move) {
        let center = |n: Node| (n.bounds.x + n.bounds.w * 0.5, n.bounds.y + n.bounds.h * 0.5);
        let panes = self.panes;
        let doc = |i: usize| move |act: &Action| *act == Action::Doc(panes[i]);
        let composer = |i: usize| move |act: &Action| *act == Action::Field(Field::Composer(panes[i]));
        self.acted = true;
        match step {
            Press(code, mods) => key(&mut self.a, &mut self.cx, code, mods),
            Type => self.a.event(Event::Text("typed".into()), &mut self.cx),
            AssistCopy(i) => self.send(self.copy(i), Event::A11yFocus),
            AssistText(i) => self.send(self.node(Some(i), |n| n.role == Role::ListItem), Event::A11yFocus),
            AssistFeed(i) => self.send(self.action(doc(i)), Event::A11yFocus),
            AssistComposer(i) => self.send(self.action(composer(i)), Event::A11yFocus),
            AssistPrompt(i) => self.send(self.node(Some(i), |n| n.name.starts_with("Запрос ") && n.name.contains(" / ")), Event::A11yFocus),
            AssistAnswer => self.send(self.answer(), Event::A11yFocus),
            AssistSidebar => self.send(self.action(|act| matches!(act, Action::Expand(_))), Event::A11yFocus),
            AssistSideFeed => self.send(self.action(|act| matches!(act, Action::Side(_, side::Op::Body))), Event::A11yFocus),
            RevealCopy(i) => self.send(self.copy(i), Event::A11yReveal),
            InvokeComposer(i) => self.send(self.action(composer(i)), Event::A11yInvoke),
            InvokeFeed(i) => self.send(self.action(doc(i)), Event::A11yInvoke),
            SetAnswer => self.send(self.answer(), |id| Event::A11ySetValue { id, value: "filled".into() }),
            ClickFeed(i) => {
                let area = self.a.chats[&panes[i]].current().unwrap().bounds;
                self.click(Some((area.right() - 60., area.bottom() - 8.)))
            }
            ClickComposer(i) => self.click(self.action(composer(i)).map(center)),
            ClickAnswer => self.click(self.answer().map(center)),
            Wheel => self.wheel(2.),
            Blur => {
                self.a.event(Event::Focus(false), &mut self.cx);
                self.a.event(Event::Focus(true), &mut self.cx)
            }
            Ask => self.put(None),
            Resolve => {
                self.acted = !self.a.chats[&panes[0]].status.approvals.is_empty();
                if self.acted {
                    self.put(Some(ApprovalResolution::Allowed))
                }
            }
            QueueStart => {
                let item = syntra_core::records::QueueItem { message: "queued".into(), draft: Draft { text: "queued".into(), ..Default::default() }, answers: None };
                self.a.update(Update::QueueEditStarted { session: panes[0], item: Arc::new(item) })
            }
            QueueStop => self.a.update(Update::QueueEditFinished { session: panes[0], message: "queued".into(), success: true }),
            SideOpen => {
                self.acted = self.a.popup.is_none();
                if self.acted {
                    let question = if self.a.sides.contains_key(&panes[1]) { "" } else { "Question" };
                    self.a.open_side(panes[1], question);
                    if let Some(request) = self.a.take_effects().iter().find_map(|e| if let Effect::SideAsk { request, .. } = e { Some(*request) } else { None }) {
                        self.a.side_reply(panes[1], request, "side answer".into(), true, false)
                    }
                }
            }
            SideClose => self.a.side_action(panes[1], side::Op::Close),
            Menu => self.a.show(Panel::Chat(panes[0]), Rect::new(400., 200., 20., 20.)),
            Options => {
                self.a.show(Panel::Settings, Rect::default());
                self.a.category(preferences::Page::Appearance)
            }
            Search => self.a.show(Panel::Palette, Rect::default()),
            AssistMenu => self.send(self.last_entry(), Event::A11yFocus),
            RevealLast => self.send(self.last_entry(), Event::A11yReveal),
            TabAnswer => {
                self.acted = false;
                for _ in 0..60 {
                    if self.answer().is_none_or(|n| self.a.surface.tree.focus == Some(n.id)) || self.a.popup.is_some() || self.a.stats.open || self.a.gallery.visible() {
                        break;
                    }
                    self.acted = true;
                    key(&mut self.a, &mut self.cx, Key::Tab, PLAIN);
                    self.settle();
                }
            }
            Delete => self.a.show(Panel::Delete(panes[0]), Rect::default()),
            Stats => self.a.stats_action(Op::Toggle, Rect::default(), &mut self.cx),
            StatsSearch => {
                self.acted = self.a.stats.open && self.a.popup.is_none();
                if self.acted {
                    self.a.stats_action(Op::Menu(Filters::Search), Rect::new(600., 100., 90., 28.), &mut self.cx)
                }
            }
            Workers => {
                let mut workers = syntra_core::workers::Workers::default();
                for i in 0..40 {
                    workers.upsert(worker(&format!("w{i}"), &format!("Build part {i}"), WorkerKind::Agent, None));
                }
                self.a.chats.get_mut(&panes[0]).unwrap().workers = workers;
                self.a.show(Panel::Workers(panes[0], None), Rect::default())
            }
            WorkerSearch => {
                self.acted = self.a.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Workers(..)));
                if self.acted {
                    key(&mut self.a, &mut self.cx, Key::Char('f'), Mods::CTRL)
                }
            }
            AssistWorker => self.send(self.action(|act| matches!(act, Action::Stream(_, Some(_)))), Event::A11yFocus),
            Expand => {
                let block = Content { kind: ContentType::Table, source: "| Name | Size |\n| --- | --- |\n| one | 2 |".into(), files: vec![], position: 0, partial: false, pages: None };
                self.a.open_content(block, TargetPath { target: Target::Local, path: "D:/Projects/Syntra".into() })
            }
            ExpandMore => self.send(self.action(|act| matches!(act, Action::Viewer(_, viewer::Step::More))), Event::A11yInvoke),
            AssistCopyPlain => self.send(self.plain_copy(), Event::A11yFocus),
            Long => {
                let stream = self.a.chats.get_mut(&panes[0]).unwrap().current_mut().unwrap();
                stream.fill(feed("left", 48));
                stream.view.jump_to_latest();
                self.a.refresh_docs = true
            }
            ScrollAway => {
                self.acted = false;
                let mut still = 0;
                for _ in 0..400 {
                    if !self.scrollable() || self.answer_shown() != Some(true) {
                        break;
                    }
                    self.acted = true;
                    let before = self.answer().map(|n| n.bounds);
                    self.wheel(0.4);
                    self.settle();
                    still = if self.answer().map(|n| n.bounds) == before { still + 1 } else { 0 };
                    if still == 5 {
                        break;
                    }
                }
            }
            ScrollFar => {
                self.acted = self.scrollable();
                if self.acted {
                    self.wheel(150.)
                }
            }
            Gallery => self.a.open_gallery(super::gallery::entry(0), None),
        }
        self.settle();
    }

    fn outcome(&mut self) -> String {
        let quiet = ["Save", "Load", "Prepare", "Release", "Watch", "Decode", "Check", "Refresh", "SuggestPrompt"];
        let effects: Vec<_> = self.a.take_effects().iter().map(|e| format!("{e:?}")).filter(|e| !quiet.iter().any(|q| e.starts_with(q))).collect();
        let mut text = format!("{effects:?}");
        for (name, id) in ["left", "right"].iter().zip(self.panes) {
            let Some(chat) = self.a.chats.get(&id) else {
                text += &format!(" {name} is gone");
                continue;
            };
            let view = chat.current().map(|s| (s.view.history_available(), s.view.state().bookmarks.clone()));
            text += &format!(" {name}: {:?} {view:?};", chat.editor.draft.text);
            text = text.replace(&id.0.to_string(), name);
        }
        let side = self.a.sides.values().map(|t| (t.visible, t.editor.draft.text.clone())).collect::<Vec<_>>();
        let popup = self.a.popup.as_ref().map(|p| (std::mem::discriminant(&p.kind), p.entries.iter().map(|e| (e.name.clone(), e.checked)).collect::<Vec<_>>()));
        let folded = self.a.projects.iter().map(|p| p.collapsed).collect::<Vec<_>>();
        text += &format!(" copied {:?} popup {popup:?} projects {folded:?} side {side:?} bar {}", self.cx.copied, self.a.settings.sidebar_open);
        if self.a.stats.open || self.a.gallery.visible() || self.a.popup.as_ref().is_some_and(|p| p.viewer.is_some()) {
            self.settle();
            let nodes: Vec<_> = self.a.surface.tree.nodes.iter().filter(|n| n.role != Role::Window && n.bounds.x >= 280.).map(|n| (n.role, n.name.clone(), n.value.clone(), n.expanded)).collect();
            text += &format!(" shown {nodes:?} stats {}", self.a.stats.open).replace(|c: char| c.is_ascii_digit(), "#");
        }
        let word = |c: char| c.is_ascii_alphanumeric() || c == '-';
        let mut plain = String::new();
        for part in text.split_inclusive(|c: char| !word(c)) {
            let unique = part.matches('-').count() == 4 || part.chars().filter(char::is_ascii_digit).count() > 9;
            plain.push_str(if unique { "#" } else { part });
        }
        plain
    }
}

fn arrive(path: &[Move]) -> Desk {
    let mut desk = Desk::new();
    for step in path {
        desk.make(*step);
    }
    desk.a.take_effects();
    desk.cx.copied.clear();
    desk
}

fn press(path: &[Move], code: Key) -> (Desk, String) {
    let mut desk = arrive(path);
    key(&mut desk.a, &mut desk.cx, code, PLAIN);
    if code == Key::Space {
        desk.a.event(Event::Text(" ".into()), &mut desk.cx);
    }
    let outcome = desk.outcome();
    (desk, outcome)
}

fn broken(path: &[Move], seen: &mut BTreeSet<String>, idle: &Mutex<BTreeSet<String>>) -> Option<String> {
    let mut desk = arrive(path);
    if !desk.acted && !idle.lock().unwrap().insert(format!("{:?}", &path[..path.len() - 1])) {
        return None;
    }
    let still = desk.outcome();
    let tree = &desk.a.surface.tree;
    let focus = tree.focus.and_then(|id| tree.nodes.iter().find(|n| n.id == id)).cloned();
    let shown = focus.as_ref().map_or("nothing".to_owned(), |n| format!("{:?} {:?}", n.role, n.name));
    if tree.focus.is_some() != focus.is_some() {
        return Some("focus is on a node that is not in the tree".into());
    }
    let action = focus.as_ref().and_then(|n| desk.a.surface.actions.iter().find(|v| v.0 == n.id)).map(|v| v.1.clone());
    seen.insert(match (&action, &focus) {
        (_, None) => "nothing".into(),
        (Some(Action::Field(field)), _) => format!("field {}", desk.slot(*field)),
        (Some(Action::Doc(_)), _) => "feed".into(),
        (Some(Action::Side(_, side::Op::Body)), _) => "side feed".into(),
        (_, Some(node)) if node.name.starts_with("Запрос ") && node.role == Role::Button => "prompt".into(),
        (_, Some(node)) if desk.a.doc_nodes.contains_key(&node.id) => format!("message {:?}", node.role),
        (_, Some(node)) => format!("{:?}", node.role),
    });
    let fail = |expected: &str, got: &str| {
        let same = expected.chars().zip(got.chars()).take_while(|(a, b)| a == b).count().saturating_sub(60);
        let part = |text: &str| text.chars().skip(same).take(300).collect::<String>();
        Some(format!("focus on {shown}\n expected {}\n got      {}", part(expected), part(got)))
    };
    if let Some((shown, got)) = desk.misplaced(path, focus.as_ref(), action.as_ref()) {
        return fail(&shown, &got);
    }
    let (mut pressed, enter) = press(path, Key::Enter);
    match action {
        Some(Action::Field(field)) => {
            let (mut after, _) = press(path, Key::Space);
            let (before, after) = (desk.texts(), after.texts());
            let slot = desk.slot(field);
            if matches!(field, Field::Queue(id, generation) if !desk.a.chats[&id].outbox.active(generation)) {
                return (before != after || enter != still).then(|| fail("a field that is being saved to stay as it is", &enter)).flatten();
            }
            for (i, (old, new)) in before.iter().zip(&after).enumerate() {
                if i == slot && new.len() != old.len() + 1 && new != " " || i != slot && old != new {
                    return fail("a space in the focused field only", &format!("{before:?} -> {after:?}"));
                }
            }
            let changed: Vec<_> = before.iter().zip(pressed.texts()).enumerate().filter(|(i, (old, new))| **old != *new && !(*i > 2 && new.is_empty())).map(|(i, _)| i).collect();
            if changed.iter().any(|i| *i != slot) || enter.contains("ResolveApproval") || !enter.contains("copied \"\"") {
                return fail("only the focused field to react", &enter);
            }
            None
        }
        _ if focus.is_none() || matches!(action, Some(Action::Doc(_) | Action::Side(_, side::Op::Body))) => {
            let (_, space) = press(path, Key::Space);
            (enter != still || space != still).then(|| fail(&still, if enter != still { &enter } else { &space })).flatten()
        }
        _ => {
            let node = focus?;
            if node.role == Role::Edit {
                let filled = enter.contains("ResolveApproval");
                return (enter != still && !filled).then(|| fail("the answer to be sent", &enter)).flatten();
            }
            let mut invoked = arrive(path);
            let Some(target) = invoked.a.surface.tree.focus else { return fail("the same node on a second run", "nothing") };
            if node.role != Role::ListItem {
                invoked.a.event(Event::A11yInvoke(target), &mut invoked.cx);
            }
            let expected = invoked.outcome();
            if enter != expected {
                return fail(&expected, &enter);
            }
            let (_, space) = press(path, Key::Space);
            let bookmark = node.name.starts_with("Запрос ") && desk.a.chats[&desk.a.current()?].current()?.view.keyboard_preview();
            (space != expected && !bookmark).then(|| fail(&expected, &format!("(Space) {space}"))).flatten()
        }
    }
}

impl Desk {
    fn misplaced(&mut self, path: &[Move], focus: Option<&Node>, action: Option<&Action>) -> Option<(String, String)> {
        let reported = match action {
            Some(Action::Field(field)) => Some(self.slot(*field)),
            _ => focus.filter(|n| n.role == Role::Edit).map(|_| ANSWER),
        };
        let popup = self.a.popup.as_ref();
        let hidden = self.editing_hidden();
        let redirected = if self.a.gallery.visible() {
            None
        } else if hidden {
            Some(ANSWER)
        } else if let Some(popup) = popup {
            (popup.kind == Panel::Settings && !self.a.ignore_settings_text()).then_some(4)
        } else if self.a.stats.open {
            None
        } else if let Some(field) = self.a.field() {
            Some(self.slot(field))
        } else {
            self.a.current().filter(|_| self.a.focus == Region::Document).map(|id| self.slot(Field::Composer(id)))
        };
        let press = |code| Event::Key { key: code, mods: PLAIN, pressed: true, repeat: false };
        let compose = |text: &str| Event::Preedit(Preedit { text: text.into(), cursor: None });
        for (typed, events) in [('z', vec![press(Key::Char('z')), Event::Text("z".into())]), (' ', vec![press(Key::Space), Event::Text(" ".into())]), ('語', vec![Event::CompositionStart, compose("ご"), compose(""), Event::Commit("語".into())])] {
            let expected = reported.or(redirected.filter(|_| typed != ' ' || hidden));
            let mut after = arrive(path);
            let before = after.texts();
            for event in events {
                after.a.event(event, &mut after.cx);
            }
            after.settle();
            let texts = after.texts();
            let count = |text: &str| text.chars().filter(|c| *c == typed).count();
            let landed: Vec<_> = (0..texts.len()).filter(|i| texts[*i] != before[*i] && (texts[*i] == typed.to_string() || texts[*i].len() == before[*i].len() + typed.len_utf8() && count(&texts[*i]) == count(&before[*i]) + 1)).collect();
            if hidden {
                after.settle();
                if after.a.surface.tree.focus != after.answer().map(|n| n.id) || after.answer_shown() != Some(true) {
                    return Some(("the answer back on screen".into(), format!("{:?} after {typed:?}", after.answer())));
                }
            }
            let saving = matches!(action, Some(Action::Field(Field::Queue(id, generation))) if !self.a.chats[id].outbox.active(*generation));
            if !saving && landed != Vec::from_iter(expected) {
                return Some((format!("{typed:?} in {expected:?}"), format!("{landed:?}: {before:?} -> {texts:?}")));
            }
        }
        let statistics = self.a.stats.open && popup.is_none();
        let behind = popup.is_some() || statistics || hidden || self.a.field().is_some();
        let expected = reported.or(redirected.filter(|_| behind));
        let saving = matches!(action, Some(Action::Field(Field::Queue(id, generation))) if !self.a.chats[id].outbox.active(*generation));
        for (code, mods) in [(Key::Char('v'), Mods::CTRL), (Key::Insert, SHIFT), (Key::Backspace, PLAIN)] {
            let mut after = arrive(path);
            let before = after.texts();
            after.cx.token = 0;
            key(&mut after.a, &mut after.cx, code, mods);
            if after.cx.token != 0 {
                after.a.event(Event::Clipboard { token: after.cx.token, content: ClipboardContent { text: Some("語語".into()), ..Default::default() } }, &mut after.cx);
            }
            after.settle();
            let texts = after.texts();
            let changed: Vec<_> = (0..texts.len()).filter(|i| texts[*i] != before[*i]).collect();
            let expected = expected.filter(|_| !saving && !(statistics && code != Key::Backspace));
            let right = if code == Key::Backspace { changed.iter().all(|i| Some(*i) == expected && texts[*i].len() < before[*i].len()) } else { changed == Vec::from_iter(expected) };
            let erased = code != Key::Backspace || expected != Some(ANSWER) || before[ANSWER].is_empty() || !changed.is_empty();
            if !right || !erased {
                return Some((format!("{code:?} in {expected:?}"), format!("{changed:?}: {before:?} -> {texts:?}")));
            }
        }
        None
    }
    fn texts(&mut self) -> [String; 6] {
        let answer = self.a.chats.get(&self.panes[0]).and_then(Chat::current).map_or(String::new(), |s| s.view.typed_answer());
        let [left, right] = self.panes.map(|id| self.a.chats.get(&id).map_or(String::new(), |c| c.editor.draft.text.clone()));
        let side = self.a.sides.get(&self.panes[1]).map_or(String::new(), |t| t.editor.draft.text.clone());
        let queue = self.a.surface.actions.iter().find_map(|(_, act, _)| if let Action::Field(Field::Queue(_, generation)) = act { Some(*generation) } else { None });
        self.queue = queue.or(self.queue);
        let queue = self.queue.and_then(|generation| self.a.chats.get_mut(&self.panes[0])?.outbox.editor(generation)).map_or(String::new(), |e| e.draft.text.clone());
        let dialog = self.a.popup.as_ref().map_or(String::new(), |p| p.editor.draft.text.clone());
        [left, right, side, queue, dialog, answer]
    }
    fn slot(&self, field: Field) -> usize {
        match field {
            Field::Composer(id) => self.panes.iter().position(|p| *p == id).unwrap(),
            Field::Side(_) => 2,
            Field::Queue(..) => 3,
            Field::Question(..) => ANSWER,
            Field::Dialog(_) => 4,
            Field::AutoCompact(..) => unreachable!(),
        }
    }
}

const ANSWER: usize = 5;

const HOLDERS: &[&[Move]] = &[
    &[Long, Ask, AssistFeed(0), TabAnswer, Type],
    &[Long, Ask, AssistFeed(0), TabAnswer, Type, ScrollAway],
    &[Long, Ask, AssistFeed(0), TabAnswer, Type, ScrollFar],
    &[Long, Ask, AssistFeed(0), TabAnswer, Type, Press(Key::Tab, PLAIN)],
    &[Long, Ask, SetAnswer, ScrollFar],
    &[Long, Ask, AssistFeed(0), TabAnswer, Type, ScrollFar, Blur],
    &[Ask, AssistFeed(0), TabAnswer],
    &[Ask, AssistFeed(0), TabAnswer, Blur],
    &[Delete],
    &[Stats],
    &[Stats, StatsSearch],
    &[Stats, StatsSearch, AssistSidebar],
    &[Workers],
    &[Workers, WorkerSearch],
    &[Expand],
    &[Expand, ExpandMore, AssistCopyPlain],
    &[Gallery, Press(Key::Tab, PLAIN)],
    &[ClickComposer(0)],
    &[ClickComposer(1)],
    &[AssistCopy(0)],
    &[AssistCopy(1)],
    &[Press(Key::Up, ALT)],
    &[Ask, SetAnswer],
    &[Ask, ClickAnswer, Type],
    &[Ask, AssistAnswer, Type],
    &[QueueStart],
    &[SideOpen, Type],
    &[Menu],
    &[Options, Press(Key::Down, PLAIN)],
    &[Search],
    &[SideOpen, AssistSideFeed],
    &[AssistSidebar],
];

fn check(paths: Vec<Vec<Move>>) -> BTreeSet<String> {
    let idle = Mutex::default();
    let run = |first: usize| {
        let (mut failures, mut seen) = (vec![], BTreeSet::new());
        for path in paths.iter().skip(first).step_by(4) {
            if let Some(reason) = broken(path, &mut seen, &idle) {
                failures.push(format!("{path:?}\n {reason}"));
            }
        }
        (failures, seen)
    };
    let (mut failures, mut seen) = (vec![], BTreeSet::new());
    std::thread::scope(|scope| {
        let parts: Vec<_> = (0..4).map(|first| scope.spawn(move || run(first))).collect();
        for part in parts {
            let (failed, met) = part.join().unwrap();
            failures.extend(failed);
            seen.extend(met);
        }
    });
    let count = failures.len();
    failures.truncate(12);
    assert!(count == 0, "{count} of {} paths\n{}", paths.len(), failures.join("\n"));
    seen
}

fn walks(mut seed: u64, count: usize) -> Vec<Vec<Move>> {
    let mut pick = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    (0..count)
        .map(|_| {
            let mut path = HOLDERS[pick(HOLDERS.len())].to_vec();
            path.extend((0..2 + pick(5)).map(|_| MOVES[pick(MOVES.len())]));
            path
        })
        .collect()
}

#[test]
fn enter_and_space_act_on_the_reported_node_after_every_single_move() {
    let seen = check(HOLDERS.iter().flat_map(|start| MOVES.iter().map(|step| [*start, &[*step]].concat())).collect());
    for holder in ["field 0", "field 1", "field 2", "field 3", "field 4", "feed", "side feed", "prompt", "message Button", "message Edit", "message ListItem", "Button", "MenuItem", "Tab"] {
        assert!(seen.contains(holder), "{holder} is missing in {seen:?}");
    }
}

#[test]
fn enter_and_space_act_on_the_reported_node_after_longer_walks() {
    check(walks(7, 150));
}

#[test]
#[ignore = "several thousand random focus walks"]
fn enter_and_space_act_on_the_reported_node_after_many_walks() {
    check(walks(99, 6000));
}

#[test]
fn leaving_an_answer_through_the_prompt_navigator_does_not_send_it() {
    let (desk, outcome) = press(&[Ask, SetAnswer, Press(Key::Up, ALT), AssistCopy(0)], Key::Enter);
    assert!(!outcome.contains("ResolveApproval"), "{outcome}");
    assert_eq!(desk.cx.copied, "left question 0");
    let mut desk = arrive(&[Ask, SetAnswer, AssistCopy(0), AssistAnswer]);
    assert_eq!(desk.a.surface.tree.focus, desk.answer().map(|n| n.id));
    key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
    assert!(desk.outcome().contains("ResolveApproval"));
}

#[test]
fn a_keyboard_move_to_the_feed_of_another_pane_activates_that_pane() {
    let mut desk = arrive(&[AssistCopy(1), AssistComposer(1)]);
    for _ in 0..8 {
        desk.make(Press(Key::F(6), SHIFT));
        if desk.a.focused == Some(Action::Doc(desk.panes[0])) {
            break;
        }
    }
    assert_eq!(desk.a.focused, Some(Action::Doc(desk.panes[0])));
    assert_eq!(desk.a.current(), Some(desk.panes[0]));
    assert_eq!(desk.a.surface.tree.focus, desk.action(|act| *act == Action::Doc(desk.panes[0])).map(|n| n.id));
    key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
    assert_eq!(desk.cx.copied, "");
}

fn walk_to_feed(code: Key, mods: Mods) -> (Desk, bool) {
    let mut desk = arrive(&[AssistCopy(0), AssistComposer(0)]);
    let mut crossed = false;
    for _ in 0..200 {
        desk.make(Press(code, mods));
        crossed |= desk.a.current() != Some(desk.panes[0]);
        if desk.a.focused == Some(Action::Doc(desk.panes[0])) {
            return (desk, crossed);
        }
    }
    panic!("{code:?} {mods:?} never reaches the feed");
}

#[test]
fn returning_to_the_feed_of_the_same_pane_keeps_the_message_button() {
    for code in [Key::Tab, Key::F(6)] {
        let (mut desk, crossed) = walk_to_feed(code, PLAIN);
        assert!(!crossed);
        assert_eq!(desk.a.surface.tree.focus, desk.copy(0).map(|n| n.id));
        key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
        assert_eq!(desk.cx.copied, "left question 0");
    }
}

#[test]
fn walking_back_through_the_prompts_of_both_panes_reaches_the_feed() {
    for code in [Key::Tab, Key::F(6)] {
        let (desk, crossed) = walk_to_feed(code, SHIFT);
        assert!(crossed);
        assert_eq!(desk.a.current(), Some(desk.panes[0]));
    }
}

#[test]
fn a_control_that_has_gone_is_neither_reported_nor_pressed() {
    let mut desk = arrive(&[Menu, AssistMenu]);
    let entry = desk.a.popup.as_ref().map(|p| p.entries[p.selected].action.clone()).unwrap();
    assert_eq!(desk.a.surface.tree.focus, desk.action(|act| *act == entry).map(|n| n.id));
    desk.make(Press(Key::Escape, PLAIN));
    assert!(matches!(desk.a.holder(), Some(Holder::Field(Field::Composer(_)))));
    let project = Action::Expand(ProjectId(1));
    desk.a.focus = Region::Sidebar;
    desk.a.focused = Some(project.clone());
    desk.settle();
    assert_eq!(desk.a.surface.tree.focus, desk.action(|act| *act == project).map(|n| n.id));
    desk.a.settings.sidebar_open = false;
    desk.a.focused = Some(Action::Side(desk.panes[0], side::Op::Clear));
    desk.settle();
    assert_eq!(desk.a.surface.tree.focus, None);
    let still = desk.outcome();
    key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
    assert_eq!(desk.outcome(), still);
}

#[test]
fn a_control_behind_the_open_statistics_search_is_pressed_only_after_the_search_closes() {
    let mut desk = Desk::new();
    desk.a.stats_action(Op::Toggle, Rect::default(), &mut desk.cx);
    desk.settle();
    desk.a.stats_action(Op::Menu(Filters::Search), Rect::new(600., 100., 90., 28.), &mut desk.cx);
    desk.settle();
    let search = desk.a.surface.tree.focus;
    let project = desk.action(|act| matches!(act, Action::Expand(_))).unwrap();
    desk.a.event(Event::A11yFocus(project.id), &mut desk.cx);
    desk.settle();
    assert!(search.is_some());
    assert_eq!(desk.a.surface.tree.focus, search);
    let before = desk.a.projects.iter().filter(|p| p.collapsed).count();
    key(&mut desk.a, &mut desk.cx, Key::Escape, PLAIN);
    desk.settle();
    assert_eq!(desk.a.projects.iter().filter(|p| p.collapsed).count(), before);
    desk.a.event(Event::A11yFocus(project.id), &mut desk.cx);
    desk.settle();
    assert_eq!(desk.a.surface.tree.focus, Some(project.id));
    key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
    assert_ne!(desk.a.projects.iter().filter(|p| p.collapsed).count(), before);
    assert!(desk.a.stats.open);
}

#[test]
fn a_link_focused_in_a_file_preview_is_reported_and_opened() {
    let mut desk = Desk::new();
    desk.a.show(Panel::Preview(71, TargetPath { target: Target::Local, path: "D:/Projects/Syntra/readme.md".into() }, None), Rect::default());
    desk.a.popup.as_mut().unwrap().viewer.as_mut().unwrap().loaded(71, FilePreview::Text { text: "# Intro\n\n[guide](guide.md)".into(), truncated: false });
    desk.settle();
    let link = desk.a.surface.tree.nodes.iter().find(|n| n.role == Role::Link).unwrap().id;
    desk.a.event(Event::A11yFocus(link), &mut desk.cx);
    desk.settle();
    assert_eq!(desk.a.surface.tree.focus, Some(link));
    desk.a.take_effects();
    key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
    assert!(desk.a.take_effects().iter().any(|e| matches!(e, Effect::ResolveLink { link, .. } if link.contains("guide.md"))));
}

#[test]
fn an_answer_reached_with_tab_takes_everything_typed() {
    let mut desk = arrive(&[Ask, TabAnswer]);
    let before = desk.texts();
    assert_eq!(desk.a.surface.tree.focus, desk.answer().map(|n| n.id));
    for part in ["my", " ", "answer!"] {
        if part == " " {
            key(&mut desk.a, &mut desk.cx, Key::Space, PLAIN);
        }
        desk.a.event(Event::Text(part.into()), &mut desk.cx);
    }
    desk.a.event(Event::CompositionStart, &mut desk.cx);
    desk.a.event(Event::Preedit(Preedit { text: "ご".into(), cursor: None }), &mut desk.cx);
    desk.a.event(Event::Preedit(Preedit::default()), &mut desk.cx);
    desk.a.event(Event::Commit("語x".into()), &mut desk.cx);
    key(&mut desk.a, &mut desk.cx, Key::Backspace, PLAIN);
    key(&mut desk.a, &mut desk.cx, Key::Char('v'), Mods::CTRL);
    desk.a.event(Event::Clipboard { token: desk.cx.token, content: ClipboardContent { text: Some(" pasted".into()), ..Default::default() } }, &mut desk.cx);
    desk.settle();
    let after = desk.texts();
    assert_eq!(after[ANSWER], "my answer!語 pasted");
    assert_eq!(after[..ANSWER], before[..ANSWER]);
    desk.a.take_effects();
    key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
    let outcome = desk.outcome();
    assert!(outcome.contains("ResolveApproval"), "{outcome}");
}

#[test]
fn escape_leaves_an_answer_reached_with_tab() {
    let mut desk = arrive(&[Ask, TabAnswer, Type, Press(Key::Escape, PLAIN)]);
    assert_eq!(desk.a.surface.tree.focus, desk.action(|act| *act == Action::Doc(desk.panes[0])).map(|n| n.id));
    key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
    assert!(!desk.outcome().contains("ResolveApproval"));
}

#[test]
fn revealing_the_delete_button_keeps_cancel_as_the_choice() {
    let mut desk = arrive(&[Delete]);
    let id = desk.panes[0];
    let marked = desk.a.surface.tree.focus;
    let delete = desk.action(|act| *act == Action::Delete(id));
    assert!(delete.is_some() && delete.as_ref().map(|n| n.id) != marked);
    desk.send(delete, Event::A11yReveal);
    desk.settle();
    assert_eq!(desk.a.surface.tree.focus, marked);
    key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
    assert!(desk.a.chats.contains_key(&id) && desk.a.deleting.is_empty());
    assert!(!desk.outcome().contains("Delete"));
}

#[test]
fn revealing_any_node_changes_nothing_that_enter_acts_on() {
    let extra: &[&[Move]] = &[&[Menu, AssistMenu], &[Options], &[Workers, AssistWorker], &[Expand, ExpandMore], &[Gallery], &[Ask]];
    for path in HOLDERS.iter().chain(extra) {
        let mut desk = arrive(path);
        let scrolls = path.first() == Some(&Long);
        let choice = |desk: &Desk| (desk.a.holder(), desk.a.focus, desk.a.focused.clone(), desk.a.popup.as_ref().map(|p| p.selected), desk.a.surface.tree.focus.filter(|_| !scrolls), desk.a.current());
        let (before, texts) = (choice(&desk), desk.texts());
        for node in desk.a.surface.tree.nodes.clone() {
            desk.a.event(Event::A11yReveal(node.id), &mut desk.cx);
            desk.settle();
            assert_eq!(choice(&desk), before, "{path:?} {:?} {}", node.role, node.name);
        }
        assert_eq!(desk.texts(), texts, "{path:?}");
        if scrolls {
            continue;
        }
        key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
        assert_eq!(desk.outcome(), press(path, Key::Enter).1, "{path:?}");
    }
}

#[test]
fn revealing_a_worker_scrolls_to_it_and_keeps_the_search_focused() {
    let mut desk = arrive(&[Workers, WorkerSearch]);
    let row = desk.last_entry().unwrap();
    let scroll = desk.a.popup.as_ref().unwrap().scroll.offset();
    let full = desk.action(|act| matches!(act, Action::Stream(_, Some(_)))).unwrap().bounds.h;
    assert!(row.bounds.h < full, "{} {full}", row.bounds.h);
    desk.a.event(Event::A11yReveal(row.id), &mut desk.cx);
    desk.settle();
    assert!(desk.a.popup.as_ref().unwrap().scroll.offset() > scroll);
    desk.a.event(Event::Text("part 7".into()), &mut desk.cx);
    assert_eq!(desk.a.popup.as_ref().unwrap().editor.draft.text, "part 7");
}

#[test]
fn a_space_that_ran_a_command_is_never_typed() {
    let space = |desk: &mut Desk| {
        key(&mut desk.a, &mut desk.cx, Key::Space, PLAIN);
        desk.a.event(Event::Text(" ".into()), &mut desk.cx);
        desk.settle();
    };
    let mut desk = arrive(&[Stats]);
    desk.a.chats.get_mut(&desk.panes[0]).unwrap().editor.select_all();
    let chat = desk.action(|act| matches!(act, Action::Reveal(id, _) if *id == desk.panes[0])).unwrap();
    desk.a.event(Event::A11yFocus(chat.id), &mut desk.cx);
    space(&mut desk);
    assert!(!desk.a.stats.open);
    assert_eq!(desk.texts()[0], "left draft");

    let mut desk = arrive(&[Stats, StatsSearch, AssistSidebar]);
    let collapsed = desk.a.projects.iter().filter(|p| p.collapsed).count();
    space(&mut desk);
    assert_eq!(desk.texts()[4], " ");
    assert_eq!(desk.a.projects.iter().filter(|p| p.collapsed).count(), collapsed);

    let mut desk = arrive(&[Gallery]);
    for _ in 0..20 {
        let focus = desk.a.surface.tree.focus;
        if desk.a.surface.tree.nodes.iter().any(|n| Some(n.id) == focus && n.name.starts_with("Закрыть")) {
            break;
        }
        desk.make(Press(Key::Tab, PLAIN));
    }
    space(&mut desk);
    assert!(!desk.a.gallery.visible());
    assert_eq!(desk.texts()[..2], ["left draft", "right draft"]);
}

#[test]
fn a_copy_button_that_closed_with_its_menu_is_not_pressed_again() {
    let mut desk = arrive(&[Expand, ExpandMore, AssistCopyPlain]);
    assert_eq!(desk.a.surface.tree.focus, desk.plain_copy().map(|n| n.id));
    desk.make(Press(Key::Enter, PLAIN));
    assert!(!std::mem::take(&mut desk.cx.copied).is_empty());
    assert!(desk.plain_copy().is_none());
    let focus = desk.a.surface.tree.focus;
    assert!(desk.a.surface.tree.nodes.iter().any(|n| Some(n.id) == focus && n.role == Role::Button && n.name == "Закрыть"));
    desk.make(Press(Key::Enter, PLAIN));
    assert_eq!(desk.cx.copied, "");
    assert!(desk.a.popup.is_none());
}

#[test]
fn keys_do_not_edit_the_settings_search_behind_an_open_list() {
    let mut desk = arrive(&[Options]);
    desk.a.event(Event::Text("Тема".into()), &mut desk.cx);
    desk.a.setting(Setting::Menu(preferences::Select::Theme));
    key(&mut desk.a, &mut desk.cx, Key::Backspace, PLAIN);
    desk.a.event(Event::CompositionStart, &mut desk.cx);
    desk.a.event(Event::Preedit(Preedit { text: "ご".into(), cursor: None }), &mut desk.cx);
    let editor = &desk.a.popup.as_ref().unwrap().editor;
    assert_eq!((editor.draft.text.as_str(), editor.preedit.text.as_str()), ("Тема", ""));
}

#[test]
fn enter_brings_a_choice_scrolled_away_back_before_running_it() {
    let mut desk = arrive(&[Workers]);
    let selected = desk.a.popup.as_ref().unwrap().selected;
    let area = desk.action(|act| matches!(act, Action::Stream(_, Some(_)))).unwrap().bounds;
    for _ in 0..12 {
        desk.a.event(Event::Wheel { x: area.x + 5., y: area.y + 5., dx: 0., dy: -3., mods: PLAIN, precise: false }, &mut desk.cx);
        desk.settle();
    }
    assert_eq!(desk.a.surface.tree.focus, None);
    desk.make(Press(Key::Enter, PLAIN));
    let popup = desk.a.popup.as_ref().expect("the list stays open");
    assert_eq!(popup.selected, selected);
    let row = desk.action(|act| *act == popup.entries[selected].action).map(|n| n.id);
    assert!(row.is_some());
    assert_eq!(desk.a.surface.tree.focus, row);
    desk.make(Press(Key::Enter, PLAIN));
    assert!(desk.a.popup.is_none());
}

#[test]
fn a_hidden_answer_is_shown_again_before_it_is_sent_or_edited() {
    for enter in [&[Ask, TabAnswer, Type][..], &[Ask, ClickAnswer, Type]] {
        for away in [ScrollAway, ScrollFar] {
            let path = [&[Long], enter, &[away]].concat();
            let mut desk = arrive(&path);
            assert_ne!(desk.answer_shown(), Some(true), "{path:?}");
            assert_eq!(desk.answer_shown().is_some(), away == ScrollAway, "{path:?}");
            key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
            desk.settle();
            desk.settle();
            assert!(!desk.outcome().contains("ResolveApproval"), "{path:?}");
            assert_eq!(desk.answer_shown(), Some(true), "{path:?}");
            assert_eq!(desk.a.surface.tree.focus, desk.answer().map(|n| n.id));
            key(&mut desk.a, &mut desk.cx, Key::Enter, PLAIN);
            assert!(desk.outcome().contains("ResolveApproval"), "{path:?}");

            let mut desk = arrive(&path);
            desk.a.event(Event::Text(" more".into()), &mut desk.cx);
            desk.settle();
            desk.settle();
            assert_eq!(desk.answer_shown(), Some(true), "{path:?}");
            assert_eq!(desk.texts()[ANSWER], "typed more");
            assert_eq!(desk.texts()[0], "left draft");
        }
    }
}

#[test]
fn editing_keys_on_the_answer_button_leave_the_answer_alone() {
    let mut desk = arrive(&[Ask, TabAnswer, Type]);
    desk.make(Press(Key::Tab, PLAIN));
    let focus = desk.a.surface.tree.focus;
    assert!(desk.a.surface.tree.nodes.iter().any(|n| Some(n.id) == focus && n.role == Role::Button));
    desk.cx.token = 0;
    for (code, mods) in [(Key::Char('v'), Mods::CTRL), (Key::Insert, SHIFT), (Key::Backspace, PLAIN)] {
        key(&mut desk.a, &mut desk.cx, code, mods);
    }
    assert_eq!((desk.cx.token, desk.texts()[ANSWER].as_str()), (0, "typed"));

    let mut desk = arrive(&[Ask, TabAnswer, Type]);
    key(&mut desk.a, &mut desk.cx, Key::Insert, SHIFT);
    let token = desk.cx.token;
    desk.make(Press(Key::Tab, PLAIN));
    desk.a.event(Event::Clipboard { token, content: ClipboardContent { text: Some(" pasted".into()), ..Default::default() } }, &mut desk.cx);
    assert_eq!(desk.texts()[ANSWER], "typed pasted");
}

#[test]
fn an_account_scrolled_away_in_the_limits_window_is_not_pinned() {
    for code in [Key::Enter, Key::Space] {
        let mut a = scene(1);
        a.motion = false;
        let mut cx = Window::default();
        let mut gfx = Gfx::new(TestText, 1024);
        let size = info(1100., 260.);
        a.frame(&mut gfx, size);
        a.show(Panel::Quota, Rect::default());
        a.frame(&mut gfx, size);
        for _ in 0..40 {
            if matches!(a.popup.as_ref().map(|p| &p.entries[p.selected].action), Some(Action::PinQuota(_))) {
                break;
            }
            key(&mut a, &mut cx, Key::Down, PLAIN);
        }
        a.frame(&mut gfx, size);
        let focus = a.surface.tree.focus;
        let row = a.surface.tree.nodes.iter().find(|n| Some(n.id) == focus).unwrap().bounds;
        for _ in 0..30 {
            a.event(Event::Wheel { x: row.x + 5., y: row.y + 5., dx: 0., dy: -3., mods: PLAIN, precise: false }, &mut cx);
            a.frame(&mut gfx, size);
        }
        assert_eq!(a.surface.tree.focus, None);
        let pins = format!("{:?}", a.settings);
        key(&mut a, &mut cx, code, PLAIN);
        assert_eq!(format!("{:?}", a.settings), pins);
        a.frame(&mut gfx, size);
        assert_eq!(a.surface.tree.focus, focus);
        key(&mut a, &mut cx, code, PLAIN);
        assert_ne!(format!("{:?}", a.settings), pins);
    }
}

#[test]
fn a_stop_button_cut_off_by_the_edge_of_the_workers_window_stops_nothing() {
    let mut a = scene(1);
    let id = a.current().unwrap();
    for i in 0..40 {
        a.chats.get_mut(&id).unwrap().workers.upsert(worker(&format!("w{i}"), &format!("Build part {i}"), WorkerKind::Agent, None));
    }
    let mut cx = Window::default();
    let mut gfx = Gfx::new(TestText, 1024);
    let size = info(1100., 500.);
    a.frame(&mut gfx, size);
    a.show(Panel::Workers(id, None), Rect::default());
    a.frame(&mut gfx, size);
    let popup = a.popup.as_mut().unwrap();
    popup.selected = popup.entries.iter().position(|i| matches!(i.decor, Decor::Stop) && !matches!(i.action, Action::Open(_))).unwrap();
    popup.reveal = true;
    a.frame(&mut gfx, size);
    let focus = a.surface.tree.focus;
    let button = a.surface.tree.nodes.iter().find(|n| Some(n.id) == focus).unwrap().bounds;
    for _ in 0..400 {
        a.event(Event::Wheel { x: button.x + 5., y: button.y + 200., dx: 0., dy: -1. / 66., mods: PLAIN, precise: true }, &mut cx);
        a.frame(&mut gfx, size);
        if a.surface.tree.focus.is_none() {
            break;
        }
    }
    assert_eq!(a.surface.tree.focus, None);
    let popup = a.popup.as_ref().unwrap();
    assert!(popup.drawn.contains(&popup.selected));
    a.take_effects();
    key(&mut a, &mut cx, Key::Enter, PLAIN);
    assert!(a.take_effects().is_empty());
    a.frame(&mut gfx, size);
    assert_eq!(a.surface.tree.focus, focus);
    key(&mut a, &mut cx, Key::Enter, PLAIN);
    assert!(matches!(&a.take_effects()[..], [Effect::Agent(CommandEnvelope { command: AgentCommand::StopWorkers { .. }, .. })]));
}

#[test]
fn the_chosen_row_of_the_text_menu_is_reported_and_its_space_is_not_typed() {
    let mut desk = arrive(&[Search]);
    desk.a.event(Event::Text("typed".into()), &mut desk.cx);
    let field = desk.a.field().unwrap();
    desk.a.open_edit_menu(field, Rect::new(500., 300., 1., 1.));
    desk.settle();
    let undo = desk.action(|act| *act == Action::Edit(field, Key::Char('z'))).unwrap();
    assert_eq!(desk.a.surface.tree.focus, Some(undo.id));
    key(&mut desk.a, &mut desk.cx, Key::Space, PLAIN);
    desk.a.event(Event::Text(" ".into()), &mut desk.cx);
    desk.settle();
    assert_eq!(desk.a.popup.as_ref().unwrap().editor.draft.text, "");
    assert_eq!(desk.a.surface.tree.focus, desk.action(|act| *act == Action::Field(field)).map(|n| n.id));
}
