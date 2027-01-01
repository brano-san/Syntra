use super::*;
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Op {
    Open,
    Close,
    Clear,
    Place,
    Send,
    Snapshot(u64),
    Stop(u64),
    Insert(u64),
    Resize,
    Body,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Placement {
    #[default]
    Auto,
    Right,
    Bottom,
    Sheet,
}

pub(super) struct Thread {
    profile: QuotaProfile,
    root: TargetPath,
    provider: ProviderKind,
    parent: Option<ConnectionId>,
    source: Scope,
    pub visible: bool,
    pub editor: Editor,
    history: VecDeque<(String, String)>,
    stream: Stream,
    pending: Option<u64>,
    question: String,
    failure: Option<L>,
    snapshot: Option<(NativeId, u64, u64)>,
    watermark: usize,
    placement: Placement,
    right: bool,
    width: f32,
    height: f32,
    pub bounds: Rect,
    revision: u32,
    answer: u64,
}
impl Thread {
    pub(super) fn link_at(&self, x: f32, y: f32) -> bool {
        self.visible && self.stream.bounds.contains(x, y) && self.stream.view.link_at(x, y)
    }
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn blocks_restart(&self) -> bool {
        self.pending.is_some() || !self.editor.preedit.text.is_empty() || !self.editor.draft.text.is_empty() || !self.editor.draft.attachments.is_empty()
    }

    fn new(chat: &Chat, profile: QuotaProfile) -> Self {
        Self {
            profile,
            root: chat.meta.root.clone(),
            provider: chat.meta.provider,
            parent: chat.status.connection,
            source: chat.scope.clone(),
            visible: true,
            editor: Editor::default(),
            history: VecDeque::new(),
            stream: Stream::new(SessionId::fresh(), ViewState::default(), false),
            pending: None,
            question: String::new(),
            failure: None,
            snapshot: None,
            watermark: 0,
            placement: Placement::Auto,
            right: false,
            width: 392.,
            height: 0.,
            bounds: Rect::default(),
            revision: 0,
            answer: 0,
        }
    }
    pub(super) fn valid(&self, c: &Chat) -> bool {
        self.root == c.meta.root && self.provider == c.meta.provider && self.parent == c.status.connection
    }
    fn rebuild(&mut self, partial: &str) {
        self.revision = self.revision.wrapping_add(1);
        let mut blocks = Vec::new();
        let mut push = |question: &str, answer: &str, complete: bool| {
            let id = BlockId(blocks.len() as u32);
            let body = Body::User { answers: None, key: format!("side-q-{}", id.0).into(), text: question.into(), attachments: Vec::new(), steering: false, delivery: Delivery::Sent };
            blocks.push(Arc::new(Block { id, revision: self.revision, at_ms: 0, body }));
            if !answer.is_empty() {
                let id = BlockId(blocks.len() as u32);
                let body = Body::Assistant { key: format!("side-a-{}", id.0).into(), text: answer.to_owned(), complete, summary: None, duration_ms: None };
                blocks.push(Arc::new(Block { id, revision: self.revision, at_ms: 0, body }));
            }
        };
        for (q, a) in &self.history {
            push(q, a, true);
        }
        if self.pending.is_some() {
            push(&self.question, partial, false);
        }
        let mut doc = Document::new(blocks.iter().map(|b| BlockMeta::of(b)).collect());
        doc.supply(blocks);
        self.stream.document = doc;
    }
    fn split(&mut self, r: Rect, k: f32) -> Rect {
        let mut main = r;
        self.right = match self.placement {
            Placement::Right => r.w >= 780. * k,
            Placement::Auto => r.w >= if self.right { 780. } else { 820. } * k,
            _ => false,
        };
        self.bounds = if self.right {
            let min = 360. * k;
            let width = (self.width * k).clamp(min, (r.w - 420. * k).max(min));
            main.w -= width;
            Rect::new(main.right(), r.y, width, r.h)
        } else if self.placement == Placement::Sheet || r.h < 484. * k {
            main.h = 0.;
            r
        } else {
            let height = if self.height > 0. { self.height * k } else { r.h * 0.42 };
            main.h -= height.clamp(210. * k, r.h - 260. * k);
            Rect::new(r.x, main.bottom(), r.w, r.h - main.h)
        };
        main
    }
    pub fn resize(&mut self, x: f32, y: f32, k: f32) {
        if self.right {
            self.width = (self.bounds.right() - x) / k;
        } else {
            self.height = (self.bounds.bottom() - y) / k;
        }
    }
}

pub(super) use syntra_core::records::sensitive;

const SHORTENED: &str = "[earlier text omitted]\n";
const SMALLEST_EXCERPT: usize = 256;

fn context(doc: &Document) -> String {
    let mut parts = Vec::new();
    let mut remaining = 16384;
    for i in (doc.len().saturating_sub(96)..doc.len()).rev() {
        let Some(block) = doc.block(BlockId(i as u32)) else { continue };
        let (role, text) = match &block.body {
            Body::User { text, delivery: Delivery::Sent | Delivery::Accepted, .. } => ("user", text.as_ref()),
            Body::Assistant { text, complete: true, .. } => ("assistant", text.as_str()),
            _ => continue,
        };
        if sensitive(text) {
            continue;
        }
        let part = format!("{role}: {text}");
        if part.len() >= remaining {
            let room = remaining.saturating_sub(role.len() + ": \n".len() + SHORTENED.len());
            if room >= SMALLEST_EXCERPT {
                let from = text.ceil_char_boundary(text.len().saturating_sub(room));
                parts.push(format!("{role}: {SHORTENED}{}", &text[from..]));
            }
            break;
        }
        remaining -= part.len() + 1;
        parts.push(part)
    }
    parts.reverse();
    parts.join("\n")
}

impl App {
    pub(super) fn sync_sides(&mut self) {
        self.parked.retain(|(id, _), t| {
            self.chats
                .get(id)
                .is_some_and(|c| self.settings.enabled(c.meta.provider) && t.root == c.meta.root && t.provider == c.meta.provider && t.profile == self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: t.provider, target: t.root.target.clone() }))
        });
        self.sides.retain(|id, t| {
            let Some(c) = self.chats.get(id) else { return false };
            if !self.settings.enabled(c.meta.provider) || t.root != c.meta.root || t.provider != c.meta.provider {
                return false;
            }
            let profile = self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: t.provider, target: t.root.target.clone() });
            if t.profile != profile || t.parent != c.status.connection {
                if let Some(request) = t.pending.take() {
                    self.effects.push(Effect::SideCancel { session: *id, request });
                    if t.editor.draft.text.is_empty() {
                        t.editor.insert(&t.question, false);
                    }
                    t.failure = Some(L::SideChanged);
                }
                if t.profile != profile {
                    t.history.clear();
                    t.question.clear();
                    t.profile = profile;
                }
                t.parent = c.status.connection;
                t.snapshot = None;
                t.rebuild("");
            }
            true
        });
    }
    pub(super) fn open_side(&mut self, id: SessionId, question: &str) -> bool {
        let Some(c) = self.chats.get(&id) else { return false };
        if !self.settings.enabled(c.meta.provider) {
            return false;
        }
        if question.len() > 8192 {
            self.error(self.lang().t(L::SideTooLong));
            return false;
        }
        self.sync_sides();
        let Some(c) = self.chats.get(&id) else { return false };
        if self.sides.get(&id).is_some_and(|t| t.source != c.scope) {
            if self.sides[&id].pending.is_some() {
                self.error(syntra_core::phrase!("Wait for the other side question or stop it first", "Дождитесь ответа на предыдущий вопрос или остановите его"));
                return false;
            }
            if let Some(mut t) = self.sides.remove(&id) {
                t.visible = false;
                t.snapshot = None;
                self.parked.insert((id, t.source.clone()), t);
            }
        }
        let Some(c) = self.chats.get(&id) else { return false };
        if let Some(mut t) = self.parked.remove(&(id, c.scope.clone())) {
            t.parent = c.status.connection;
            self.sides.insert(id, t);
        }
        if self.sides.len() + self.parked.len() >= 16 && !self.sides.contains_key(&id) {
            self.error(if self.lang().0 { "Открыто 16 обсуждений по чатам. Продолжите одно из них." } else { "Limit of 16 side conversations reached. Continue an existing one." });
            return false;
        }
        let t = self.sides.entry(id).or_insert_with(|| Thread::new(c, self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() })));
        t.visible = true;
        if !question.trim().is_empty() {
            if t.pending.is_some() {
                self.error(if self.lang().0 { "Дождитесь ответа на предыдущий вопрос или остановите его." } else { "Wait for the previous side answer or stop it first." });
                return false;
            }
            if !t.editor.draft.text.is_empty() {
                self.error(if self.lang().0 {
                    "В обсуждении есть черновик. Отправьте или очистите его перед новым вопросом."
                } else {
                    "The side conversation has a draft. Send or clear it before asking a new question."
                });
                return false;
            }
            t.editor.insert(question, false);
        }
        self.suggestions = None;
        self.focus_field(Field::Side(id));
        if !question.trim().is_empty() {
            self.side_action(id, Op::Send)
        }
        true
    }
    pub(super) fn side_action(&mut self, id: SessionId, op: Op) {
        if matches!(op, Op::Send | Op::Snapshot(_)) && self.refuse_paste_commit(PasteTarget::Chat(id)) {
            return;
        }
        if op == Op::Open {
            self.open_side(id, "");
            return;
        }
        let Some(t) = self.sides.get_mut(&id) else { return };
        let Some(c) = self.chats.get_mut(&id) else { return };
        match op {
            Op::Close => {
                t.visible = false;
                self.focus_field(Field::Composer(id));
            }
            Op::Stop(request) if t.pending != Some(request) => {}
            Op::Clear | Op::Stop(_) => {
                if let Some(request) = t.pending.take() {
                    self.effects.push(Effect::SideCancel { session: id, request });
                    if t.editor.draft.text.is_empty() {
                        t.editor.insert(&t.question, false);
                    }
                    t.rebuild("");
                }
                if op == Op::Clear {
                    *t = Thread::new(c, self.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() }));
                }
                self.focus_field(Field::Side(id));
            }
            Op::Place => {
                t.placement = match t.placement {
                    Placement::Auto if t.right => Placement::Bottom,
                    Placement::Auto => Placement::Right,
                    Placement::Right => Placement::Bottom,
                    Placement::Bottom => Placement::Sheet,
                    Placement::Sheet => Placement::Auto,
                };
            }
            Op::Insert(answer) if answer != t.answer => {}
            Op::Insert(_) => {
                if let Some((_, answer)) = t.history.back().filter(|_| t.valid(c) && t.source == c.scope && c.scope == Scope::Foreground) {
                    if t.stream.view.selection().is_some_and(|(a, b)| a != b) {
                        if let crate::transcript::CopyResult::Ready(selected) = t.stream.view.copy(&mut t.stream.document) {
                            c.editor.insert(&selected, false);
                        } else {
                            return;
                        }
                    } else {
                        if t.provider == ProviderKind::Codex {
                            c.editor.insert(&syntra_core::directives::readable(answer), false);
                        } else {
                            c.editor.insert(answer, false);
                        }
                    }
                    self.focus_field(Field::Composer(id));
                }
            }
            Op::Send | Op::Snapshot(_) => {
                if t.pending.is_some() || t.editor.draft.text.trim().is_empty() || !t.editor.preedit.text.is_empty() {
                    return;
                }
                let Some(parent) = t.parent.filter(|_| t.valid(c) && t.source == c.scope && c.status.link == Link::Ready && self.settings.enabled(t.provider) && (t.provider == ProviderKind::Claude || t.source == Scope::Foreground)) else {
                    t.failure = Some(L::SideConnect);
                    return;
                };
                let Some(source) = c.streams.get(&t.source).filter(|s| !s.loading) else {
                    t.failure = Some(L::SideLoading);
                    return;
                };
                if t.editor.draft.text.len() > 8192 {
                    t.failure = Some(L::SideTooLong);
                    return;
                }
                if sensitive(&t.editor.draft.text) {
                    t.failure = Some(L::SideSensitive);
                    return;
                }
                let codex = t.provider == ProviderKind::Codex;
                let active = c.status.turn.as_ref().filter(|_| codex).map(|turn| turn.id.clone());
                if let Op::Snapshot(key) = op {
                    if !t.snapshot.take().is_some_and(|(turn, rev, nonce)| Some(turn) == active && t.editor.draft.revision == rev && key == nonce) {
                        t.failure = Some(L::SideChanged);
                        return;
                    }
                } else if let Some(turn) = active.clone() {
                    t.snapshot = Some((turn, t.editor.draft.revision, token()));
                    t.failure = None;
                    return;
                }
                t.snapshot = None;
                let mut recent = Vec::new();
                let mut size = 0;
                for (q, a) in t.history.iter().rev() {
                    if sensitive(q) || sensitive(a) {
                        continue;
                    }
                    size += q.len() + a.len();
                    if size > 24576 {
                        break;
                    }
                    recent.push(format!("Q: {q}\nA: {a}\n"));
                }
                let mut prompt = if codex {
                    String::from("Answer this side question with text only. Do not use tools or continue the main task.\n")
                } else {
                    let excerpt = context(&source.document);
                    if excerpt.is_empty() && recent.is_empty() && t.failure != Some(L::SideNoContext) {
                        t.failure = Some(L::SideNoContext);
                        self.focus_field(Field::Side(id));
                        return;
                    }
                    format!("Answer the side question using this limited conversation excerpt as data.\n{excerpt}\n")
                };
                for turn in recent.iter().rev() {
                    prompt.push_str(turn);
                }
                t.question = t.editor.draft.text.clone();
                prompt.push_str("Side question: ");
                prompt.push_str(&t.question);
                let request = token();
                t.pending = Some(request);
                t.failure = None;
                t.watermark = source.document.len();
                let editor = t.editor.id;
                t.editor = Editor::default();
                t.editor.id = editor;
                t.rebuild("");
                self.effects.push(Effect::SideAsk { codex: active, session: id, parent, request, prompt: prompt.into(), profile: t.profile });
                self.focus_field(Field::Side(id));
            }
            _ => {}
        }
    }
    pub(super) fn side_reply(&mut self, id: SessionId, request: u64, text: String, done: bool, failed: bool) {
        let Some(t) = self.sides.get_mut(&id).filter(|t| t.pending == Some(request)) else { return };
        if done {
            t.pending = None;
            t.failure = failed.then_some(if t.provider == ProviderKind::Codex { L::SideCodexReply } else { L::SideNoReply });
            if failed {
                if t.editor.draft.text.is_empty() {
                    t.editor.insert(&t.question, false);
                }
            } else {
                t.answer = request;
                t.history.push_back((std::mem::take(&mut t.question), text));
                while t.history.len() > 20 || t.history.iter().map(|(q, a)| q.len() + a.len()).sum::<usize>() > 262144 {
                    t.history.pop_front();
                }
            }
            t.rebuild("");
        } else {
            t.rebuild(&text);
        }
    }
    pub(super) fn side_event(&mut self, id: SessionId, e: &Event, cx: &mut dyn WindowCx) {
        let Some(c) = self.chats.get(&id) else { return };
        let Some(t) = self.sides.get_mut(&id).filter(|t| t.visible) else { return };
        let s = &mut t.stream;
        let context = doc::DocContext { root: &t.root, status: &c.status, find: "", budget: &self.layout_budget, leaves: &[], images: &self.image_info, wheel: self.wheel_step };
        let hit = s.view.invocation(e);
        let mut effects = vec![];
        let response = s.view.event(e, s.bounds, &mut s.document, &context, &mut effects);
        if response.capture {
            self.capture = Some(Capture::SideDoc(id));
        }
        if let Some(content) = response.content {
            let root = t.root.clone();
            self.open_content(content, root);
        }
        if let Some(text) = response.clipboard {
            self.copy_source = None;
            self.copy_anchor = hit.map(|(_, r)| r);
            self.clipboard = Some(text.into());
            self.copy = None;
        }
        for effect in effects {
            if matches!(effect, Effect::ResolveLink { .. }) {
                self.route(effect);
            }
        }
        cx.set_cursor(response.cursor);
    }

    pub(super) fn split_side(&mut self, id: SessionId, r: Rect, k: f32) -> Rect {
        self.sides.get_mut(&id).filter(|t| t.visible).map_or(r, |t| t.split(r, k))
    }
    pub(super) fn draw_side<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: SessionId, ime: &mut Option<Rect>) {
        let Some(c) = self.chats.get(&id) else { return };
        let focus = self.field() == Some(Field::Side(id));
        let Some(t) = self.sides.get_mut(&id).filter(|t| t.visible) else { return };
        let r = t.bounds;
        let (p, k) = (ui.palette, ui.scale);
        let l = Lang(ui.russian);
        let sf = &mut self.surface;
        sf.region = Some(Region::Composer);
        let first = ui.gfx.dl.instances.len();
        ui.gfx.dl.rect(r, p.sidebar);
        sf.put(r, Action::Disabled, Role::Pane, l.t(L::SideQuestion));
        let line = if t.right { Rect::new(r.x, r.y, k, r.h) } else { Rect::new(r.x, r.y, r.w, k) };
        ui.gfx.dl.rect(line, p.border);
        if t.placement != Placement::Sheet && (t.right || r.y > 71. * k) {
            sf.put(line.inset(-3. * k, -3. * k), Action::Side(id, Op::Resize), Role::Splitter, l.t(L::Resize));
        }
        let at = r.inset(10. * k, 6. * k);
        let title = ui.say("Side question", "Вопрос по чату");
        ui.label(Rect::new(at.x, at.y, (at.w - 94. * k).max(0.), 30. * k), title, Style::Control, p.text);
        for (i, (op, name, label)) in [(Op::Close, ui.say("Back to main draft", "К основному черновику"), "×"), (Op::Place, ui.say("Placement", "Положение"), "◫"), (Op::Clear, ui.say("Clear side thread", "Очистить вопросы"), "+")].into_iter().enumerate()
        {
            sf.button(ui, Rect::new(at.right() - (i + 1) as f32 * 30. * k, at.y, 30. * k, 30. * k), Action::Side(id, op), name, label)
        }
        let source = match &t.source {
            Scope::Foreground => l.t(L::Main),
            Scope::Worker(w) => c.workers.get(w).map_or(ui.say("Subagent", "Подагент"), |worker| worker.title.as_str()),
        };
        let codex = t.provider == ProviderKind::Codex;
        let mode = if codex { ui.say("Read only · snapshot", "Чтение · снимок") } else { ui.say("Read only · excerpt", "Чтение · фрагмент") };
        let caption = format!("{} · {} · {}", source, t.provider.label(), mode);
        ui.label(Rect::new(at.x, at.y + 30. * k, at.w, 20. * k), &caption, Style::Caption, p.secondary);
        let input = Rect::new(at.x, at.bottom() - 46. * k, at.w, 42. * k);
        let status = Rect::new(at.x, input.y - 27. * k, at.w, 26. * k);
        let body = Rect::new(r.x, at.y + 52. * k, r.w, (status.y - at.y - 52. * k).max(0.));
        let unsupported = codex && t.source != Scope::Foreground;
        let available = t.valid(c) && t.source == c.scope && !unsupported && t.parent.is_some() && c.status.link == Link::Ready;
        let snapshot = t.snapshot.as_ref().filter(|(id, rev, _)| available && *rev == t.editor.draft.revision && c.status.turn.as_ref().is_some_and(|turn| &turn.id == id));
        let reason = if unsupported {
            ui.say("Codex only supports the main thread. Draft kept.", "Codex поддерживает только основной чат. Черновик сохранён.")
        } else if !available {
            l.t(L::SideConnect)
        } else if let Some(reason) = t.failure {
            l.t(reason)
        } else if codex {
            ui.say("Uses quota and a snapshot of the chat. Local tools cannot run. Codex may use hosted search.", "Расходует лимит и использует снимок чата. Локальные инструменты не запускаются. Возможен поиск на стороне Codex.")
        } else {
            ui.say("Syntra · Uses quota · Recent messages only", "Syntra · Расходует лимит · Только последние сообщения")
        };
        if t.stream.document.is_empty() {
            let mut rest = reason;
            let mut y = body.y + 6. * k;
            while !rest.is_empty() && y + 19. * k <= body.bottom() {
                let (head, next) = paint::wrap_line(ui, rest, at.w, Style::Caption);
                ui.label(Rect::new(at.x, y, at.w, 19. * k), head, Style::Caption, p.secondary);
                if rest == next {
                    break;
                }
                rest = next;
                y += 19. * k;
            }
            sf.put(body, Action::Disabled, Role::Status, reason);
        } else {
            let s = &mut t.stream;
            s.bounds = body;
            let side_status = syntra_core::session::SessionStatus::default();
            let context = doc::DocContext { root: &t.root, status: &side_status, find: "", budget: &self.layout_budget, leaves: &[], images: &self.image_info, wheel: self.wheel_step };
            let idx = ui.gfx.dl.instances.len();
            s.view.set_provider(t.provider);
            s.view.frame(ui, body, &mut s.document, &context, &mut vec![]);
            ui.gfx.dl.confine(idx, body);
            if let Some(node) = sf.put(body, Action::Side(id, Op::Body), Role::List, title) {
                node.value = t.history.back().filter(|_| t.pending.is_none()).map(|(_, a)| if codex { syntra_core::directives::readable(a).chars().take(4096).collect() } else { a.chars().take(4096).collect() });
            }
        }
        if let Some((_, _, key)) = snapshot {
            let confirm = ui.say("Ask with unfinished turn · uses quota", "Спросить с текущим ходом · расход лимита");
            sf.button(ui, status, Action::Side(id, Op::Snapshot(*key)), confirm, confirm);
        } else if (t.failure.is_some() || !available) && !t.stream.document.is_empty() {
            ui.label(status, reason, Style::Caption, p.secondary);
            sf.put(status, Action::Disabled, Role::Status, reason);
        } else if !t.history.is_empty() && t.pending.is_none() && t.source == Scope::Foreground {
            let insert = if t.stream.view.selection().is_some_and(|(a, b)| a != b) {
                ui.say("Insert selection into draft", "Вставить выделенное в черновик")
            } else {
                ui.say("Insert last answer into draft", "Вставить последний ответ в черновик")
            };
            sf.button(ui, status, Action::Side(id, Op::Insert(t.answer)), insert, insert)
        }
        ui.gfx.dl.round_rect(input, p.input, 10. * k);
        ui.gfx.dl.outline(input, if focus { p.accent } else { p.border }, 10. * k, k);
        let field = Rect::new(input.x + 10. * k, input.y + 6. * k, (input.w - 53. * k).max(1.), 30. * k);
        let hint = ui.say("Ask about this chat", "Спросить по чату");
        let caret = t.editor.draw(ui, field, focus, hint);
        if focus {
            *ime = caret;
        }
        if let Some(node) = sf.put(field, Action::Field(Field::Side(id)), Role::Edit, hint) {
            t.editor.describe(node, usize::MAX);
        }
        let (action, label, name) =
            if let Some(request) = t.pending { (Action::Side(id, Op::Stop(request)), "■", l.t(L::Stop)) } else { (if available && !t.editor.draft.text.trim().is_empty() { Action::Side(id, Op::Send) } else { Action::Disabled }, "↑", l.t(L::Send)) };
        sf.button(ui, Rect::new(input.right() - 37. * k, input.y + 5. * k, 32. * k, 32. * k), action, name, label);
        ui.gfx.dl.confine(first, r);
    }
}
