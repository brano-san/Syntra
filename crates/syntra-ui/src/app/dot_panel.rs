use super::*;
use crate::dot::{self, State};
use paint::{center, wrap_line};

pub(super) struct Panel {
    pub connection: ConnectionId,
    suspended: bool,
    root: TargetPath,
    state: Option<State>,
    dimensions: Option<(u16, u16)>,
    area: Rect,
    paste: Option<u64>,
    button: Option<MouseButton>,
    preedit: String,
    opening: Option<Opening>,
    refusal: Option<L>,
    pub(super) restore_command: Option<(SessionId, u64, String)>,
}

enum Opening {
    Prompt(Instant),
    Command(Instant),
    Submitted(Instant),
}

fn refused(frame: &dot::Frame) -> Option<L> {
    let text = frame.plain_text();
    if !text.contains("› Ask Codex to do anything") || !text.contains(">_ OpenAI Codex (v") {
        return None;
    }
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.contains("Sign in with ChatGPT to open your Dot") {
        return Some(L::DotSignIn);
    }
    let (_, reason) = normalized.rsplit_once("Could not open your Dot: ")?;
    Some(if ["The room belongs to another viewer", "The viewer is missing from the room", "Dot conversation requires a matching local ChatGPT login"].iter().any(|message| reason.starts_with(message)) { L::DotWrongOwner } else { L::DotDenied })
}

impl App {
    pub(super) fn dot_button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect) {
        let (p, k, l) = (ui.palette, ui.scale, self.lang());
        if let Some(color) = self.surface.feedback.hover(ui, r, ui.hovered(r)) {
            ui.gfx.dl.round_rect(r, color, 6. * k);
        }
        let x = r.x + 16. * k;
        let y = r.y + r.h / 2.;
        ui.gfx.dl.ring(Rect::new(x - 7. * k, y - 7. * k, 14. * k, 14. * k), p.accent, 1.4 * k);
        ui.gfx.dl.circle(Rect::new(x - 3. * k, y - 3. * k, 6. * k, 6. * k), p.accent);
        ui.label(Rect::new(x + 13. * k, r.y, (r.w - 30. * k).max(0.), r.h), "Dot", Style::Control, p.text);
        if let Some(node) = self.surface.put(r, Action::ConnectDot, Role::Button, l.t(L::CodexDot)) {
            node.help = Some(if let Some(dot) = self.dot.as_ref().filter(|dot| dot.suspended) {
                let resume = if l.0 { "Вернуться в Dot" } else { "Resume Dot" };
                format!("{resume} · {} · {}", l.target(&dot.root.target), dot.root.path)
            } else {
                l.t(L::DotConnect).into()
            });
        }
    }

    fn dot_root(&self, id: SessionId) -> Option<TargetPath> {
        let c = self.chats.get(&id)?;
        let m = &c.meta;
        if !self.settings.codex {
            return None;
        }
        if m.root.path.is_empty() {
            let HostStatus::Ready(facts) = self.hosts.get(&m.root.target)? else { return None };
            return (!facts.home.is_empty()).then(|| TargetPath { target: m.root.target.clone(), path: facts.home.as_str().into() });
        }
        self.projects.iter().find(|p| p.id == m.project && !p.archived)?.workspaces.iter().find(|w| w.id == m.workspace && w.root == m.root).map(|w| w.root.clone())
    }

    pub(super) fn dot_item(&self, id: SessionId) -> Option<Item> {
        let root = self.dot_root(id)?;
        let l = self.lang();
        Some(Item::new(l.t(L::CodexDot), Action::OpenDot(id, root.clone())).value(&l.target(&root.target)).help(l.t(L::DotConnect)))
    }

    pub(super) fn open_dot(&mut self, id: SessionId, cx: &mut dyn WindowCx) -> bool {
        if self.dot_visible() || self.closing {
            return false;
        }
        let Some(root) = self.dot_root(id) else {
            self.error(self.lang().t(L::Choose));
            return false;
        };
        if self.dot.as_ref().is_some_and(|panel| panel.root != root) {
            self.error(if self.lang().0 {
                "Dot уже открыт в другой папке или среде. Вернитесь через кнопку Dot и закройте текущий сеанс."
            } else {
                "Dot is open in another folder or environment. Use the Dot button to return and close that session first."
            });
            return false;
        }
        self.cancel_dictation(cx);
        self.popup = None;
        self.suggestions = None;
        self.links.clear();
        self.hover = None;
        if self.resume_dot() {
            return true;
        }
        let opening = Some(Opening::Prompt(Instant::now() + Duration::from_secs(40)));
        self.dot = Some(Panel { suspended: false, connection: ConnectionId::fresh(), root, state: None, dimensions: None, area: Rect::default(), paste: None, button: None, preedit: String::new(), opening, refusal: None, restore_command: None });
        true
    }

    pub(super) fn dot_visible(&self) -> bool {
        self.dot.as_ref().is_some_and(|panel| !panel.suspended)
    }

    pub(super) fn suspend_dot(&mut self, cx: &mut dyn WindowCx) {
        if let Some(panel) = &mut self.dot {
            if panel.button.take().is_some() {
                cx.capture_pointer(false);
            }
            panel.suspended = true;
        }
    }

    pub(super) fn resume_dot(&mut self) -> bool {
        if let Some(panel) = self.dot.as_mut().filter(|p| p.suspended) {
            panel.suspended = false;
            return true;
        }
        false
    }

    pub(super) fn close_dot(&mut self) {
        if let Some(panel) = self.dot.take() {
            if panel.dimensions.is_some() {
                self.effects.push(Effect::CloseDot { connection: panel.connection });
            }
            self.refresh_docs = true;
        }
    }

    pub(super) fn insert_dot(&mut self, connection: ConnectionId, command: &'static str) {
        let Some(panel) = self.dot.as_mut().filter(|p| p.connection == connection && p.preedit.is_empty()) else { return };
        panel.opening = None;
        let Some(State::Frame(frame)) = &panel.state else { return };
        if let Some(input) = frame.text(command).filter(|_| matches!(command, "/dot" | "/agents")) {
            self.effects.push(Effect::DotInput { connection, input });
        }
    }

    pub(super) fn dot_update(&mut self, connection: ConnectionId, mut state: State) {
        let Some(panel) = self.dot.as_mut().filter(|p| p.connection == connection && !matches!(p.state, Some(State::Error | State::Unavailable))) else { return };
        if matches!(state, State::Closed) {
            self.dot = None;
            self.refresh_docs = true;
        } else {
            if let State::Frame(frame) = &state {
                let input = match panel.opening {
                    Some(Opening::Prompt(end)) if Instant::now() <= end && frame.empty_codex_prompt() => {
                        panel.opening = Some(Opening::Command(Instant::now() + Duration::from_secs(3)));
                        frame.text("/dot")
                    }
                    Some(Opening::Command(end)) if Instant::now() <= end && frame.selected_dot_command() => {
                        panel.opening = Some(Opening::Submitted(Instant::now() + Duration::from_secs(40)));
                        frame.key(Key::Enter, Mods::NONE)
                    }
                    Some(Opening::Submitted(end)) if Instant::now() <= end => {
                        if let Some(reason) = refused(frame) {
                            panel.refusal = Some(reason);
                            state = State::Unavailable;
                            panel.opening = None;
                            panel.dimensions = None;
                            panel.paste = None;
                            panel.preedit.clear();
                            self.effects.push(Effect::CloseDot { connection });
                        }
                        None
                    }
                    _ => None,
                };
                if let Some(input) = input {
                    self.effects.push(Effect::DotInput { connection, input });
                }
            }
            if matches!(state, State::Error | State::Unavailable) {
                if let Some((id, revision, command)) = panel.restore_command.take() {
                    if let Some(c) = self.chats.get_mut(&id).filter(|c| c.editor.draft.revision == revision && c.editor.draft.text.is_empty() && c.meta.root.target == panel.root.target && c.meta.provider == ProviderKind::Codex) {
                        c.editor.insert(&command, false);
                    }
                }
            }
            panel.state = Some(state);
        }
    }

    pub(super) fn dot_event(&mut self, event: &Event, cx: &mut dyn WindowCx) -> bool {
        let Some(panel) = &mut self.dot else { return false };
        if !matches!(panel.opening, Some(Opening::Submitted(_))) && matches!(event, Event::Key { pressed: true, .. } | Event::Text(_) | Event::MouseDown { .. } | Event::Preedit(_) | Event::Focus(false) | Event::Visible(false) | Event::Wheel { .. }) {
            panel.opening = None;
        }
        let connection = panel.connection;
        let frame = match &panel.state {
            Some(State::Frame(frame)) => Some(frame),
            _ => None,
        };
        let area = panel.area;
        let input = match *event {
            Event::Key { key: Key::Char('w' | 'W'), mods: Mods::CTRL_SHIFT, pressed: true, .. } => {
                self.close_dot();
                return true;
            }
            Event::Key { key: Key::Char('v' | 'V'), mods: Mods::CTRL | Mods::CTRL_SHIFT, pressed: true, repeat } | Event::Key { key: Key::Insert, mods: Mods::SHIFT, pressed: true, repeat } => {
                if !repeat && frame.is_some() && panel.paste.is_none() {
                    let request = token();
                    panel.paste = Some(request);
                    cx.request_clipboard(request);
                }
                None
            }
            Event::Clipboard { token, ref content } if panel.paste == Some(token) => {
                panel.paste = None;
                let input = frame.and_then(|frame| frame.paste(content.text.as_deref()?));
                if input.is_none() {
                    let disconnected = frame.is_none();
                    let l = self.lang();
                    let reason = if disconnected {
                        if l.0 {
                            "Дождитесь подключения к терминалу и повторите вставку."
                        } else {
                            "Wait for the terminal to connect and paste again."
                        }
                    } else if content.text.as_deref().is_none_or(str::is_empty) {
                        if l.0 {
                            "В буфере обмена нет доступного текста. Скопируйте текст и повторите вставку."
                        } else {
                            "No text available on the clipboard. Copy some text and paste again."
                        }
                    } else {
                        if l.0 {
                            "Для вставки в терминал выберите текст короче 16 КиБ без управляющих символов."
                        } else {
                            "Paste less than 16 KiB of plain text without control characters into the terminal."
                        }
                    };
                    self.error(reason);
                }
                input
            }
            Event::Key { key, mods, pressed: true, .. } if panel.preedit.is_empty() => frame.and_then(|f| f.key(key, mods)),
            Event::Text(ref text) => {
                panel.preedit.clear();
                frame.and_then(|f| f.text(text))
            }
            Event::Preedit(ref preedit) => {
                panel.preedit.clone_from(&preedit.text);
                None
            }
            Event::MouseMove { x, y, mods } => {
                self.pointer = Some((x, y));
                cx.set_cursor(self.surface.at(x, y).map_or(CursorIcon::Default, |(_, _, cursor)| cursor));
                frame.and_then(|f| f.motion(area, x, y, panel.button, mods))
            }
            Event::MouseDown { x, y, button, mods, .. } => {
                if button == MouseButton::Left {
                    if let Some((action @ (Action::Window(_) | Action::CloseDot(_) | Action::InsertDot(..)), r, _)) = self.surface.at(x, y) {
                        self.run(action, r, cx);
                        return true;
                    }
                }
                panel.button = area.contains(x, y).then_some(button);
                frame.and_then(|f| f.mouse(area, x, y, button, true, mods))
            }
            Event::MouseUp { x, y, button, mods } => {
                let pressed = panel.button.take();
                frame.filter(|_| pressed == Some(button)).and_then(|f| f.mouse(area, x, y, button, false, mods))
            }
            Event::Wheel { x, y, dy, mods, .. } => frame.and_then(|f| f.scroll(area, x, y, dy, mods)),
            Event::MouseLeave | Event::Focus(false) | Event::Visible(false) | Event::CaptureLost => {
                self.pointer = None;
                panel.button = None;
                if matches!(event, Event::Focus(false) | Event::Visible(false)) {
                    panel.paste = None;
                    panel.preedit.clear();
                }
                return false;
            }
            Event::A11yInvoke(id) => {
                if let Some((_, action @ (Action::Window(_) | Action::CloseDot(_) | Action::InsertDot(..)), _)) = self.surface.actions.iter().find(|(node, ..)| *node == id) {
                    self.run(action.clone(), Rect::default(), cx);
                }
                return true;
            }
            Event::Files { .. } | Event::Key { .. } | Event::A11yFocus(_) | Event::A11yReveal(_) | Event::A11ySetValue { .. } => None,
            _ => return false,
        };
        if let Some(input) = input {
            self.effects.push(Effect::DotInput { connection, input });
        }
        true
    }

    pub(super) fn draw_dot<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) -> Option<Rect> {
        let l = self.lang();
        let panel = self.dot.as_mut()?;
        let connection = panel.connection;
        let (p, k, w) = (ui.palette, ui.scale, self.size.w);
        let title = l.t(if panel.refusal.is_some() { L::DotNotOpened } else { L::CodexDot });
        let id = (1 << 60) ^ connection.0;
        let bar = 36. * k;
        let inset = 14. * k;
        let end = (w - 144. * k).max(inset);
        let used = ui.label(Rect::new(inset, 0., end - inset, bar), title, Style::Strong, p.text) + 2. * inset;
        let location = format!("{} · {}", l.target(&panel.root.target), panel.root.path);
        ui.label(Rect::new(used, 0., (end - used).max(0.), bar), &location, Style::Caption, p.secondary);
        let mut dialog = Node::new(id, Some(1), Role::Dialog, title, self.size);
        dialog.help = Some(location);
        self.surface.tree.nodes.push(dialog);
        self.surface.parent = id;
        self.surface.region = Some(Region::Menu);
        let top = panel.toolbar(ui, &mut self.surface, self.size, bar, inset);
        let console = Rect::new(0., top, w, (self.size.h - top).max(0.));
        ui.gfx.dl.rect(console, p.code);
        ui.gfx.dl.rect(Rect::new(0., top, w, ui.px(1.).max(1.)), p.border);
        let area = dot::viewport(ui, console.inset(inset, 10. * k));
        panel.area = area;
        if area.h <= 0. || area.w <= 0. {
            return None;
        }
        let (rows, cols) = dot::size(ui, area);
        if !matches!(panel.state, Some(State::Error | State::Unavailable)) {
            match panel.dimensions.replace((rows, cols)) {
                None => self.effects.push(Effect::OpenDot { connection, root: panel.root.clone(), rows, cols }),
                Some(previous) if previous != (rows, cols) => self.effects.push(Effect::ResizeDot { connection, rows, cols }),
                _ => {}
            }
        }
        let content = id ^ (1 << 58);
        self.surface.tree.focus = Some(content);
        let status = match &panel.state {
            Some(State::Frame(frame)) => {
                dot::draw(ui, area, frame);
                let mut node = Node::new(content, Some(id), Role::Text, title, area);
                node.value = Some(frame.plain_text());
                node.focusable = true;
                self.surface.tree.nodes.push(node);
                let cursor = frame.cursor(area);
                if let Some(caret) = cursor.filter(|_| !panel.preedit.is_empty()) {
                    let width = (ui.measure(&panel.preedit, Style::Code) + 4. * k).min(area.w);
                    let r = Rect::new(caret.x.min(area.right() - width), caret.y, width, caret.h);
                    ui.gfx.dl.rect(r, p.input);
                    ui.gfx.dl.rect(Rect::new(r.x, r.bottom() - k, r.w, k), p.accent);
                    ui.label(r, &panel.preedit, Style::Code, p.text);
                }
                return cursor;
            }
            Some(State::Unavailable) => panel.refusal.unwrap_or(L::DotUnavailable),
            Some(State::Error | State::Closed) => L::DotError,
            None => L::DotOpening,
        };
        let message = l.t(status);
        let role = if panel.state.is_none() { Role::Status } else { Role::Alert };
        let mut node = Node::new(content, Some(id), role, message, area);
        node.focusable = true;
        self.surface.tree.nodes.push(node);
        let line = ui.line_height(Style::Control);
        let width = area.w;
        let mut rest = message;
        let mut lines = Vec::new();
        while !rest.is_empty() {
            let (head, next) = wrap_line(ui, rest, width, Style::Control);
            lines.push(head);
            rest = next;
        }
        let y = area.y + (area.h - line * lines.len() as f32).max(0.) * 0.5;
        for (i, text) in lines.into_iter().enumerate() {
            center(ui, Rect::new(inset, y + i as f32 * line, width, line), text, Style::Control, p.secondary);
        }
        None
    }
}

impl Panel {
    fn toolbar<B: TextBackend>(&self, ui: &mut Ui<'_, B>, surface: &mut Surface, bounds: Rect, bar: f32, inset: f32) -> f32 {
        let (p, k, l) = (ui.palette, ui.scale, Lang(ui.russian));
        let gap = 8. * k;
        let available = (bounds.w - 2. * inset).max(1.);
        let height = (ui.line_height(Style::Control) + 10. * k).max(30. * k);
        let names = [l.t(L::DotInsert), l.t(L::DotAgents), l.t(L::DotClose)];
        let shortcut = "Ctrl+Shift+W";
        let close = format!("{}   {shortcut}", names[2]);
        let mut labels = [names[0], names[1], close.as_str()];
        let mut measure = |labels: [&str; 3]| labels.map(|s| ui.measure(s, Style::Control) + 20. * k);
        let mut widths = measure(labels);
        for shorter in [names, ["/dot", "/agents", names[2]], ["/dot", "/agents", "×"]] {
            if widths.iter().sum::<f32>() + 2. * gap <= available {
                break;
            }
            labels = shorter;
            widths = measure(labels);
        }
        let total = widths.iter().sum::<f32>();
        let ratio = ((available - 2. * gap) / total).clamp(0., 1.);
        let widths = widths.map(|w| w * ratio);
        let row_width = widths.iter().sum::<f32>() + 2. * gap;
        let hint = l.t(if self.refusal.is_some() { L::DotReturn } else { L::DotHint });
        let line = ui.line_height(Style::Caption);
        let inline = ui.measure(hint, Style::Caption) + row_width + 2. * gap <= available;
        let mut lines = Vec::new();
        let mut rest = hint;
        let max_lines = ((bounds.h * 0.3 / line) as usize).clamp(1, 5);
        while !rest.is_empty() && lines.len() < max_lines {
            if lines.len() + 1 == max_lines {
                lines.push(rest);
                break;
            }
            let (head, next) = wrap_line(ui, rest, available, Style::Caption);
            lines.push(head);
            rest = next;
        }
        let text_height = line * lines.len() as f32;
        let text_y = bar + gap + if inline { (height - text_height) * 0.5 } else { 0. };
        let text_width = if inline { available - row_width - 2. * gap } else { available };
        let y = if inline { bar + gap } else { text_y + text_height + gap };
        let bottom = y + height + gap;
        ui.gfx.dl.rect(Rect::new(0., bar, bounds.w, bottom - bar), p.sidebar);
        for (i, text) in lines.into_iter().enumerate() {
            ui.label(Rect::new(inset, text_y + line * i as f32, text_width, line), text, Style::Caption, p.secondary);
        }
        surface.tree.nodes.push(Node::new(surface.parent ^ (1 << 59), Some(surface.parent), Role::Text, hint, Rect::new(inset, text_y, text_width, text_height)));
        let mut x = if inline { bounds.w - inset - row_width } else { inset };
        let actions = [Action::InsertDot(self.connection, "/dot"), Action::InsertDot(self.connection, "/agents"), Action::CloseDot(self.connection)];
        let ready = matches!(self.state, Some(State::Frame(_))) && self.preedit.is_empty();
        for (i, action) in actions.into_iter().enumerate() {
            let close = i == 2;
            let enabled = ready || close;
            let button = Rect::new(if close { bounds.w - inset - widths[i] } else { x }, y, widths[i], height);
            ui.gfx.dl.round_rect(button, if enabled && ui.hovered(button) { p.track } else { p.raised }, 6. * k);
            ui.gfx.dl.outline(button, p.outline, 6. * k, k);
            center(ui, button, labels[i], Style::Control, if enabled { p.text } else { p.decoration });
            if let Some(node) = surface.put(button, if enabled { action } else { Action::Disabled }, Role::Button, names[i]) {
                node.help = Some(if close { shortcut } else { hint }.to_owned());
            }
            x += widths[i] + gap;
        }
        bottom
    }
}
