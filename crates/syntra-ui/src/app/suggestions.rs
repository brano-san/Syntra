use super::*;
mod slash;

#[cfg(test)]
mod tests;

pub(super) struct Suggestions {
    pub session: SessionId,
    root: TargetPath,
    start: usize,
    end: usize,
    revision: u64,
    request: u64,
    query: String,
    pending: bool,
    rows: Vec<String>,
    selected: usize,
    first: usize,
    status: Option<L>,
    bounds: Rect,
    commands: Vec<slash::Command>,
    navigated: bool,
}

impl Suggestions {
    fn new(session: SessionId, chat: &Chat, start: usize) -> Self {
        Self {
            session,
            root: chat.meta.root.clone(),
            start,
            end: chat.editor.draft.cursor,
            revision: chat.editor.draft.revision,
            request: token(),
            query: String::new(),
            pending: false,
            rows: Vec::new(),
            selected: 0,
            first: 0,
            status: None,
            bounds: Rect::default(),
            commands: Vec::new(),
            navigated: false,
        }
    }
    fn request(&mut self, query: &str, refresh: bool) -> Effect {
        self.query = query.into();
        self.request = token();
        self.pending = true;
        self.status = Some(L::MentionBusy);
        Effect::FileSuggestions { request: self.request, root: self.root.clone(), query: self.query.clone(), refresh }
    }
    fn valid(&self, chat: &Chat) -> bool {
        let draft = &chat.editor.draft;
        chat.meta.root == self.root && draft.revision == self.revision && draft.cursor == self.end && chat.editor.selection().is_empty()
    }
    fn step(&mut self, by: isize) {
        self.navigated = true;
        self.selected = self.selected.saturating_add_signed(by).min(self.rows.len().saturating_sub(1));
    }
}

impl App {
    pub(super) fn validate_suggestions(&mut self) {
        if let Some(s) = &self.suggestions {
            if self.field() != Some(Field::Composer(s.session)) || !self.chats.get(&s.session).is_some_and(|c| s.valid(c)) {
                self.suggestions = None;
            }
        }
    }

    pub(super) fn suggest(&mut self, session: SessionId, inserted: usize) {
        if self.field() != Some(Field::Composer(session)) {
            return;
        }
        let Some(chat) = self.chats.get(&session) else { return };
        let draft = &chat.editor.draft;
        let end = draft.cursor;
        let root = &chat.meta.root;
        let mut previous = self.suggestions.take().filter(|s| s.session == session && &s.root == root);
        if !self.settings.enabled(chat.meta.provider) || !chat.editor.selection().is_empty() {
            return;
        }
        let prefix = &draft.text[..end];
        if end == draft.text.len() && end <= 97 && prefix.starts_with('/') && !prefix.contains(char::is_whitespace) && (inserted >= end || previous.as_ref().is_some_and(|p| !p.commands.is_empty())) {
            let mut menu = Suggestions::new(session, chat, 0);
            menu.query = prefix[1..].to_lowercase();
            let l = self.lang();
            menu.commands = slash::choices(chat, self.layout.focused(), l, &menu.query);
            menu.rows = menu.commands.iter().map(|command| format!("/{} · {}", command.name(), command.detail(l, chat.meta.provider))).collect();
            if !menu.rows.is_empty() {
                self.suggestions = Some(menu)
            }
            return;
        }
        previous = previous.filter(|p| p.commands.is_empty());
        let from = prefix.ceil_char_boundary(end.saturating_sub(inserted.min(513)));
        let marker = prefix[from..].rfind('@').map(|i| i + from).filter(|&i| i == 0 || prefix[..i].ends_with(char::is_whitespace));
        if marker.is_some() {
            previous = None;
        }
        let Some(start) = marker.or_else(|| previous.as_ref().map(|s| s.start)) else { return };
        let Some(query) = prefix.get(start..).and_then(|text| text.strip_prefix('@')) else { return };
        if query.len() > 512 || query.contains(['\n', '\r', '\t']) {
            return;
        }
        let refresh = previous.is_none();
        let mut popup = previous.unwrap_or_else(|| Suggestions::new(session, chat, start));
        popup.revision = draft.revision;
        popup.end = end;
        popup.rows.clear();
        popup.first = 0;
        popup.selected = 0;
        if root.path.is_empty() {
            popup.status = Some(L::Choose);
        } else if !popup.pending && popup.status != Some(L::MentionFailed) {
            self.effects.push(popup.request(query, refresh));
        }
        self.suggestions = Some(popup);
    }

    pub(super) fn file_results(&mut self, request: u64, paths: Option<Vec<String>>, truncated: bool) {
        self.validate_suggestions();
        let Some(p) = self.suggestions.as_mut().filter(|s| s.pending && s.request == request) else { return };
        p.pending = false;
        let Some(paths) = paths else {
            p.status = Some(L::MentionFailed);
            return;
        };
        let latest = &self.chats[&p.session].editor.draft.text[p.start + 1..p.end];
        if p.query != latest {
            self.effects.push(p.request(latest, false));
            return;
        }
        p.status = if truncated {
            Some(L::MentionPartial)
        } else if paths.is_empty() {
            Some(L::Empty)
        } else {
            None
        };
        p.rows = paths;
    }

    pub(super) fn suggestion_key(&mut self, key: Key, mods: Mods, repeat: bool, cx: &mut dyn WindowCx) -> bool {
        self.validate_suggestions();
        let Some(p) = &mut self.suggestions else { return false };
        if mods != Mods::NONE || !self.chats[&p.session].editor.preedit.text.is_empty() {
            return false;
        }
        match key {
            Key::Escape => self.suggestions = None,
            Key::Down | Key::Up => {
                p.step(if key == Key::Down { 1 } else { -1 });
                if let Some(text) = p.rows.get(p.selected) {
                    cx.announce(text, false)
                }
            }
            Key::Tab | Key::Enter => {
                if key == Key::Enter && !p.navigated && p.commands.get(p.selected).is_some_and(|c| !c.name().eq_ignore_ascii_case(&p.query)) {
                    self.suggestions = None;
                    return false;
                }
                if !repeat && !p.rows.is_empty() {
                    let (id, row) = (p.request, p.selected);
                    self.complete(id, row, cx)
                } else if !p.pending {
                    self.suggestions = None;
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn suggestion_wheel(&mut self, x: f32, y: f32, by: f32) -> bool {
        let Some(p) = self.suggestions.as_mut().filter(|s| s.bounds.contains(x, y)) else { return false };
        p.step(by.signum() as isize);
        true
    }

    pub(super) fn select_suggestion(&mut self, id: u64, row: usize) {
        if let Some(p) = self.suggestions.as_mut().filter(|p| p.request == id && row < p.rows.len()) {
            p.selected = row;
            p.navigated = true;
        }
    }
    pub(super) fn complete(&mut self, id: u64, row: usize, cx: &mut dyn WindowCx) {
        self.validate_suggestions();
        if self.suggestions.as_ref().is_none_or(|s| s.request != id || row >= s.rows.len()) {
            return;
        }
        let Some(p) = self.suggestions.take() else { return };
        let l = self.lang();
        let Some(chat) = self.chats.get_mut(&p.session) else { return };
        if let Some(command) = p.commands.get(row) {
            if !slash::choices(chat, self.layout.focused(), l, &p.query).contains(command) {
                self.error(l.t(L::SlashExpired));
                return;
            }
            match command {
                slash::Command::Local(_, _, action) => {
                    chat.editor.complete(0, "");
                    self.run(action.clone(), Rect::default(), cx)
                }
                slash::Command::Provider(_, name) => chat.editor.complete(0, &format!("/{name} ")),
            }
            return;
        }
        let path = &p.rows[row];
        let mut text = String::new();
        if chat.meta.provider == ProviderKind::Claude {
            text.push('@')
        }
        if path.contains(char::is_whitespace) || path.contains('"') {
            text.push('"');
            text.push_str(&path.replace('\\', "\\\\").replace('"', "\\\""));
            text.push('"');
        } else {
            text.push_str(path);
        }
        if !chat.editor.draft.text[p.end..].starts_with(char::is_whitespace) {
            text.push(' ')
        }
        chat.editor.complete(p.start, &text);
    }

    pub(super) fn draw_suggestions<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, session: SessionId, pane: Rect) {
        self.validate_suggestions();
        let Some(s) = self.suggestions.as_mut().filter(|s| s.session == session) else { return };
        let Some(input) = self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == Action::Field(Field::Composer(session))).map(|h| h.area) else { return };
        let k = ui.scale;
        let l = Lang(ui.russian);
        let p = ui.palette;
        let row = (ui.line_height(Style::Control) + 8. * k).max(28. * k);
        let room = ((input.y - pane.y - 48. * k) / row).clamp(1., 11.) as usize;
        let footer = room > 1;
        let count = s.rows.len().min(room - usize::from(footer));
        let height = row * (count + usize::from(footer || count == 0)) as f32 + 8. * k;
        let rect = Rect::new(input.x, input.y - height - 5. * k, input.w, height);
        s.bounds = rect;
        ui.gfx.dl.shadow(rect, p.shadow, 10. * k, 10. * k);
        ui.gfx.dl.round_rect(rect, p.input, 10. * k);
        ui.gfx.dl.outline(rect, p.border, 10. * k, k);
        let (label, help) = if s.commands.is_empty() { (L::MentionFiles, L::MentionHelp) } else { (L::SlashCommands, L::SlashHelp) };
        let status = l.t(s.status.unwrap_or(help));
        self.surface.group(Role::List, l.t(label), rect, Region::Composer, s.request);
        self.surface.put(rect, Action::Disabled, Role::Status, status);
        s.first = s.first.min(s.selected).max((s.selected + 1).saturating_sub(count)).min(s.rows.len().saturating_sub(count));
        for (i, path) in s.rows.iter().enumerate().skip(s.first).take(count) {
            let r = Rect::new(rect.x + 4. * k, rect.y + 4. * k + row * (i - s.first) as f32, rect.w - 8. * k, row);
            let selected = i == s.selected;
            if selected || ui.hovered(r) {
                ui.gfx.dl.round_rect(r, if selected { p.selection } else { p.hover }, 6. * k)
            }
            let text = r.inset(9. * k, 0.);
            if let Some(command) = s.commands.get(i) {
                let column = (118. * k * ui.text_scale).min(text.w * 0.48);
                let name = &path[..1 + command.name().len()];
                let detail = command.detail(l, self.chats[&session].meta.provider);
                ui.label(Rect::new(text.x, text.y, column - 6. * k, text.h), name, Style::Control, p.text);
                ui.label(Rect::new(text.x + column, text.y, text.w - column, text.h), detail, Style::Control, if selected { p.text } else { p.secondary });
            } else if let Some((dir, name)) = path.rsplit_once('/') {
                let file_width = ui.measure(name, Style::Control).min(text.w);
                let folder_width = ui.measure(&path[..dir.len() + 1], Style::Control).min((text.w - file_width - 2. * k).max(0.));
                let dir_color = if selected { p.text } else { p.secondary };
                ui.label(Rect::new(text.x, text.y, folder_width, text.h), &path[..dir.len() + 1], Style::Control, dir_color);
                ui.label(Rect::new(text.x + folder_width, text.y, text.w - folder_width, text.h), name, Style::Control, p.text);
            } else {
                ui.label(text, path, Style::Control, p.text);
            }
            if let Some(n) = self.surface.put(r, Action::Complete(s.request, i), Role::ListItem, path) {
                n.selected = Some(selected);
                n.position = Some(syntra_gfx::a11y::SetPosition { index: i as u32, size: s.rows.len() as u32 });
            }
        }
        if footer || count == 0 {
            let r = Rect::new(rect.x + 12. * k, rect.bottom() - row - 4. * k, rect.w - 24. * k, row);
            let mut width = r.w;
            if count < s.rows.len() {
                let position = format!("{} / {}", s.selected + 1, s.rows.len());
                let w = ui.measure(&position, Style::Caption);
                width = (width - w - 8. * k).max(0.);
                ui.label(Rect::new(r.right() - w, r.y, w, r.h), &position, Style::Caption, p.secondary);
            }
            ui.label(Rect::new(r.x, r.y, width, r.h), status, Style::Caption, if s.status == Some(L::MentionFailed) { p.red } else { p.secondary });
        }
    }
}
