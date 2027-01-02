use super::*;
use super::Destination as D;
use paint::{ButtonTone, dialog_button, center};
use super::Choice as C;
struct OptionRow(String, String, Choice);
struct Details {
    rows: Vec<(String, Color)>,
    height: f32,
    recover: bool,
}
fn bytes(size: u64, ru: bool) -> String {
    match size {
        0 => "—".into(),
        1..=1023 => format!("{size} {}", if ru { "Б" } else { "B" }),
        _ => {
            let mb = size >= 1 << 20;
            let n = size as f64 / if mb { 1048576. } else { 1024. };
            let unit = match (ru, mb) {
                (true, true) => "МБ",
                (false, true) => "MB",
                (true, false) => "КБ",
                _ => "KB",
            };
            let label = format!("{n:.1} {unit}");
            if ru {
                label.replace('.', ",")
            } else {
                label
            }
        }
    }
}
impl App {
    pub(in crate::app) fn import_focus(&self) -> Option<Action> {
        let s = &self.importing;
        let row = s.menu.filter(|_| s.field().is_none()).and_then(|menu| self.import_options(menu).into_iter().nth(s.cursor));
        row.map_or_else(|| s.focus.clone(), |row| Some(A::Import(row.2)))
    }
    pub(in crate::app) fn focus_import(&mut self, action: Action) {
        if let Some(menu) = self.importing.menu {
            match self.import_options(menu).iter().position(|row| matches!(&action, A::Import(choice) if *choice == row.2)) {
                Some(row) => self.importing.cursor = row,
                None if action == A::Import(C::Close) => return,
                None => self.importing.menu = None,
            }
        }
        self.importing.focus_control(action);
    }
    fn destination_label(&self, d: D) -> String {
        let l = self.lang();
        match d {
            D::Automatic => if l.0 { "Автоматически по папке" } else { "Automatic by folder" }.into(),
            D::None => l.t(L::NoProject).to_owned(),
            D::Ambiguous => if l.0 { "Выберите проект" } else { "Choose a project" }.into(),
            D::Folder(id, _) => self.projects.iter().find(|p| p.id == id && !p.archived).map_or_else(|| if l.0 { "Замените проект" } else { "Replace project" }.into(), |p| if p.name.is_empty() { self.project_label(p) } else { p.name.clone() }),
        }
    }
    fn destination_counts(&self) -> HashMap<D, usize> {
        let mut counts = HashMap::new();
        for &i in &self.importing.selected {
            *counts.entry(self.importing.destination(i)).or_default() += 1;
        }
        counts
    }
    fn import_options(&self, m: Menu) -> Vec<OptionRow> {
        let s = &self.importing;
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let mut out = Vec::new();
        match m {
            Menu::Source => {
                for target in &self.targets {
                    let state = if target.is_local() || matches!(self.hosts.get(target), Some(HostStatus::Ready(_))) {
                        say("Connected", "Подключено")
                    } else if matches!(self.hosts.get(target), Some(HostStatus::Connecting)) {
                        say("Connecting…", "Подключение…")
                    } else {
                        say("Disconnected", "Нет подключения")
                    };
                    out.push(OptionRow(l.target(target), state.into(), C::Source(target.clone())));
                }
            }
            Menu::Provider => {
                for p in self.settings.enabled_providers().filter(|p| p.has_local_history()) {
                    out.push(OptionRow(p.display_name().into(), String::new(), C::Provider(p)));
                }
            }
            Menu::Sort => {
                for (old, name) in [(false, say("Latest first", "Сначала новые")), (true, say("Oldest first", "Сначала старые"))] {
                    out.push(OptionRow(name.into(), String::new(), C::Sort(old)));
                }
            }
            Menu::Destination(i) => {
                let q = s.filter.text().to_lowercase();
                let mut add = |d, detail: String| {
                    let name = self.destination_label(d);
                    if q.is_empty() || name.to_lowercase().contains(&q) || detail.to_lowercase().contains(&q) {
                        out.push(OptionRow(name, detail, C::Set(i, d)));
                    }
                };
                add(D::Automatic, String::new());
                add(D::None, String::new());
                for p in self.projects.iter().filter(|p| !p.archived) {
                    for w in p.workspaces.iter().filter(|w| &w.root.target == s.target() && !w.root.path.is_empty()) {
                        add(D::Folder(p.id, w.id), format!("{} · {}", l.target(&w.root.target), w.root.path));
                    }
                }
            }
            Menu::Breakdown => {
                for (d, count) in self.destination_counts() {
                    out.push(OptionRow(format!("{} · {count}", self.destination_label(d)), String::new(), C::Close));
                }
                out.sort_by(|a, b| a.0.cmp(&b.0));
            }
            Menu::Discovered => {
                for (i, group) in self.discovered.groups.iter().enumerate() {
                    if self.discovery_project(group).is_some() {
                        out.push(OptionRow(group.workspace.root.path.to_string(), format!("{} · {}", group.provider.label(), group.listing.rows.len()), C::Discovered(i)));
                    }
                }
            }
            Menu::Results => {
                for id in &s.added {
                    if let Some(c) = self.chats.get(id) {
                        out.push(OptionRow(c.title(l).into(), String::new(), C::Open(*id)));
                    }
                }
            }
        }
        out
    }
    pub(in crate::app) fn import_key(&mut self, k: Key, m: Mods, repeat: bool) -> bool {
        if !self.import_active() || self.preferences.query || m.alt || m.ctrl && matches!(k, Key::PageUp | Key::PageDown) {
            return false;
        }
        if let Some(menu) = self.importing.menu {
            match k {
                Key::Escape => self.choose_import(C::Close),
                Key::Down | Key::Up | Key::Tab | Key::Enter => {
                    let options = self.import_options(menu);
                    let n = options.len().max(1);
                    let at = self.importing.cursor.min(n - 1);
                    if k == Key::Enter {
                        if !repeat {
                            if let Some(row) = options.get(at) {
                                self.choose_import(row.2.clone());
                            }
                        }
                    } else {
                        self.importing.cursor = (at + if k == Key::Up || m.shift { n - 1 } else { 1 }) % n;
                    }
                }
                _ => return false,
            }
            return true;
        }
        let s = &mut self.importing;
        let field = s.field();
        match k {
            Key::Char('f') if m.ctrl => {
                s.focus_field(s.search.id);
                s.search.editor.select_all();
            }
            Key::Escape if !s.search.text().is_empty() => self.choose_import(C::ClearSearch),
            Key::PageUp | Key::PageDown => {
                s.position(s.page.saturating_add_signed(if k == Key::PageUp { -1 } else { 1 }));
                s.focus_field(s.search.id);
            }
            Key::Tab | Key::Down | Key::Up if !s.order.is_empty() => {
                let back = m.shift || k == Key::Up;
                let n = s.order.len();
                let at = s.order.iter().position(|a| Some(a) == s.focus.as_ref()).unwrap_or_default();
                s.focus = Some(s.order[(at + if back { n - 1 } else { 1 }) % n].clone());
                if let Some(A::Import(C::Expand(i) | C::Select(_, i) | C::Menu(Menu::Destination(Some(i))))) = s.focus {
                    s.reveal = Some(i);
                }
                self.tabbed = true;
            }
            Key::Enter if field == Some(Field::Dialog(s.jump.id)) => {
                let jump = s.jump.id;
                if self.refuse_paste_commit(PasteTarget::Dialog(jump)) {
                    return true;
                }
                let s = &mut self.importing;
                if let Ok(n) = s.jump.text().parse::<usize>() {
                    s.position(n.saturating_sub(1));
                }
                s.focus_field(s.search.id);
            }
            Key::Space if field.is_some() => return false,
            Key::Enter | Key::Space => {
                if !repeat {
                    if let Some(A::Import(c)) = s.focus.clone() {
                        self.choose_import(c);
                    }
                }
            }
            _ => return false,
        }
        true
    }
    fn import_field<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, id: u64, hint: &str, ime: &mut Option<Rect>) {
        let (p, k) = (ui.palette, ui.scale);
        let s = &mut self.importing;
        let f = Field::Dialog(id);
        let active = !self.preferences.query && s.field() == Some(f);
        s.order.push(A::Field(f));
        ui.gfx.dl.round_rect(r, p.input, 7. * k);
        ui.gfx.dl.outline(r, if active { p.focus } else { p.outline }, 7. * k, k);
        let page = (id == s.jump.id).then(|| (s.page + 1).to_string());
        let e = s.editor(id);
        let caret = e.draw(ui, r.inset(8. * k, 5. * k), active, page.as_deref().unwrap_or(hint));
        if active {
            *ime = caret;
        }
        if let Some(n) = self.surface.put(r, A::Field(f), Role::Edit, hint) {
            e.describe(n, usize::MAX);
        }
    }
    fn import_button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, c: Choice, label: &str, enabled: bool) {
        let k = ui.scale;
        let a = if enabled { A::Import(c.clone()) } else { A::Disabled };
        if enabled {
            self.importing.order.push(a.clone());
        }
        let focused = self.importing.focus.as_ref() == Some(&a) && self.tabbed;
        let pressed = self.attention.pressed.is_some_and(|(x, y)| r.contains(x, y)) && ui.hovered(r);
        let tone = if !enabled {
            ButtonTone::Busy
        } else if pressed {
            ButtonTone::Warning(ui.palette.accent)
        } else if c == C::Import {
            ButtonTone::Primary
        } else {
            ButtonTone::Secondary
        };
        let icon = matches!(c, C::Refresh | C::RetryListing | C::Import | C::Retry | C::Clear | C::ClearSearch | C::SelectAll | C::Details);
        dialog_button(ui, r, if icon { "" } else { label }, tone, focused);
        if icon {
            let paint = if enabled && c == C::Import && !pressed {
                ui.palette.on_accent
            } else if enabled {
                ui.palette.text
            } else {
                ui.palette.secondary
            };
            let icon = Rect::new(r.x + if label.is_empty() { (r.w - 16. * k) / 2. } else { 12. * k }, r.y + (r.h - 16. * k) / 2., 16. * k, 16. * k);
            match c {
                C::Refresh | C::RetryListing | C::Retry => rows::refresh(ui, icon, self.importing.request.zip(self.importing.since).map(|(r, t)| quota::Check::Pending(r, t))),
                C::Clear | C::ClearSearch => crate::ui::symbols::Symbol::Close.draw(&mut ui.gfx.dl, icon, 16. * k, paint),
                C::Details => {
                    let angle = self.surface.disclosures.angle(ui, &a, if self.importing.details { 90. } else { 0. });
                    crate::ui::symbols::disclosure(&mut ui.gfx.dl, icon.x + 8. * k, icon.y + 8. * k, k, angle, paint);
                }
                C::Import => {
                    let x = icon.x;
                    let y = icon.y;
                    ui.gfx.dl.polyline(&[(x + 8. * k, y + k), (x + 8. * k, y + 11. * k)], 1.5 * k, paint);
                    ui.gfx.dl.chevron((x + 8. * k, y + 9. * k), 9. * k, 90., 1.5 * k, paint);
                    ui.gfx.dl.rect(Rect::new(x + k, y + 14. * k, 14. * k, 1.5 * k), paint);
                }
                _ => ui.gfx.dl.check(icon, paint),
            }
            ui.label(Rect::new(icon.right() + 6. * k, r.y, (r.w - 42. * k).max(0.), r.h), label, Style::Control, paint);
        }
        let name = if c == C::ClearSearch {
            ui.say("Clear search", "Очистить поиск")
        } else if c == C::Refresh && label.is_empty() {
            self.lang().t(L::Refresh)
        } else {
            label
        };
        self.surface.put(r, a, Role::Button, name);
    }
    fn import_dropdown<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, m: Menu, name: &str, icon: Option<D>) {
        let k = ui.scale;
        let enabled = self.importing.current.is_none() && (!matches!(m, Menu::Destination(_)) || self.importing.request.is_none());
        let action = if enabled { A::Import(C::Menu(m)) } else { A::Disabled };
        let open = self.importing.menu == Some(m);
        if open {
            self.importing.anchor = Some(r);
        }
        let leading = icon.is_some() || m == Menu::Provider;
        if enabled {
            self.importing.order.push(action.clone());
        }
        if let Menu::Destination(Some(i)) = m {
            let p = ui.palette;
            let focus = self.importing.focus.as_ref() == Some(&action) && self.tabbed;
            if open || ui.hovered(r) || focus {
                ui.gfx.dl.round_rect(r, p.hover, 6. * k);
            }
            if focus {
                ui.gfx.dl.outline(r, p.focus, 6. * k, k);
            }
            ui.label(Rect::new(r.x + 31. * k, r.y, (r.w - 54. * k).max(k), r.h), name, Style::Control, p.text);
            let arrow = disclosure::Arrow { center: (r.right() - 11. * k, r.y + r.h * 0.5), size: 8., stroke: 1.4, color: p.secondary };
            self.surface.disclosures.menu(ui, &action, open, arrow);
            let mode = if self.importing.manual.get(&i).copied().unwrap_or(self.importing.batch) == D::Automatic { ui.say("Automatic", "Автоматически") } else { ui.say("Manual", "Вручную") };
            let label = format!("{name} · {mode}");
            if let Some(node) = self.surface.put(r, action, Role::Button, &label) {
                node.help = Some(label);
                node.show_help = true;
                node.expanded = Some(open);
            }
        } else {
            self.dropdown_icon_button(ui, r, action, name, open, leading);
            ui.gfx.dl.outline(r, ui.palette.outline, 6. * k, k);
        }
        if let Some(dest) = icon {
            self.icon(ui, if let D::Folder(id, _) = dest { id } else { ProjectId(0) }, Rect::new(r.x + 9. * k, r.y + r.h / 2. - 8. * k, 16. * k, 16. * k));
        } else if m == Menu::Provider {
            if let Some(p) = self.importing.provider {
                composer::provider(ui, p, r.x + 17. * k, r.y + r.h / 2.);
            }
        }
    }
    fn import_menu<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, view: Rect, ime: &mut Option<Rect>) {
        let (Some(m), Some(a)) = (self.importing.menu, self.importing.anchor) else { return };
        let (p, k) = (ui.palette, ui.scale);
        let options = self.import_options(m);
        let search = matches!(m, Menu::Destination(_));
        let head = if search { 42. * k } else { 0. };
        let step = if matches!(m, Menu::Destination(_) | Menu::Source | Menu::Discovered) { 48. } else { 34. } * k * ui.text_scale.max(1.);
        let above = a.y - view.y > view.bottom() - a.bottom();
        self.surface.disclosures.place(ui, above);
        let space = if above { a.y - view.y } else { view.bottom() - a.bottom() };
        let n = (((space - head - 18. * k) / step) as usize).max(1).min(options.len().max(1)).min(9);
        let h = step * n as f32 + head + 12. * k;
        let w = if search { options.iter().map(|OptionRow(name, ..)| ui.measure(name, Style::Control) + 60. * k).fold(a.w.max(210. * k), f32::max).min(360. * k) } else { a.w.max(230. * k) }.min(view.w);
        let r = Rect::new(a.x.min(view.right() - w).max(view.x), if above { a.y - h - 4. * k } else { a.bottom() + 4. * k }, w, h);
        let s = &mut self.importing;
        s.cursor = s.cursor.min(options.len().saturating_sub(1));
        s.choices.layout(options.len() as f32 * step, n as f32 * step);
        if s.shown.is_none() {
            s.choices.jump(0.);
        }
        if s.shown.replace(s.cursor) != Some(s.cursor) {
            s.choices.reveal(s.cursor as f32 * step, (s.cursor + 1) as f32 * step);
        }
        s.choices.advance(ui);
        let scrolled = s.choices.offset();
        s.cursor = s.choices.within(s.cursor, step);
        s.shown = Some(s.cursor);
        let cursor = s.cursor;
        self.surface.put(view, A::Import(C::Close), Role::Pane, ui.say("Dismiss list", "Закрыть список"));
        ui.gfx.dl.shadow(r, p.shadow, 9. * k, 12. * k);
        ui.gfx.dl.round_rect(r, p.raised, 9. * k);
        ui.gfx.dl.outline(r, p.outline, 9. * k, k);
        if search {
            self.import_field(ui, Rect::new(r.x + 6. * k, r.y + 6. * k, w - 12. * k, 32. * k), self.importing.filter.id, ui.say("Search projects", "Поиск проектов"), ime);
        }
        if options.is_empty() {
            center(ui, Rect::new(r.x, r.y + head, w, step), ui.say("No matches", "Ничего не найдено"), Style::Control, p.secondary);
        }
        let list = Rect::new(r.x + 6. * k, r.y + head + 6. * k, w - 12. * k, n as f32 * step);
        self.surface.clip(Some(list));
        let start = ui.gfx.dl.instances.len();
        for (i, OptionRow(name, detail, c)) in options.into_iter().enumerate().skip((scrolled / step) as usize) {
            let row = Rect::new(list.x, list.y + i as f32 * step - scrolled, list.w, step);
            if row.y >= list.bottom() {
                break;
            }
            if i == cursor || ui.hovered(row) {
                ui.gfx.dl.round_rect(row, if ui.hovered(row) { p.hover } else { p.selected }, 6. * k);
            }
            let mut x = row.x + 10. * k;
            match &c {
                C::Set(_, D::Folder(id, _)) => {
                    self.icon(ui, *id, Rect::new(x, row.y + step / 2. - 8. * k, 16. * k, 16. * k));
                    x += 24. * k;
                }
                C::Provider(provider) => {
                    composer::provider(ui, *provider, x + 8. * k, row.y + step / 2.);
                    x += 24. * k;
                }
                _ => {}
            }
            let w = row.right() - x - 8. * k;
            ui.label(Rect::new(x, row.y, w, if detail.is_empty() { step } else { step * 0.55 }), &name, Style::Control, p.text);
            if !detail.is_empty() {
                let value = rows::middle(ui, &detail, w, Style::Caption);
                ui.label(Rect::new(x, row.y + step * 0.48, w, step * 0.47), &value, Style::Caption, p.secondary);
            }
            if let Some(node) = self.surface.put(row, A::Import(c), Role::MenuItem, &name) {
                node.value = Some(detail);
                node.selected = Some(i == cursor);
            }
        }
        self.surface.clip(None);
        ui.gfx.dl.confine(start, list);
    }
}

impl App {
    fn import_text<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, name: &str, color: Color) {
        ui.label(r, name, Style::Caption, color);
        self.surface.put(r, A::Disabled, Role::Text, name);
    }
    fn import_check<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, choice: Choice, name: &str, on: bool) {
        let (p, k) = (ui.palette, ui.scale);
        let b = Rect::new(r.x + (r.w - 16. * k) / 2., r.y + (r.h - 16. * k) / 2., 16. * k, 16. * k);
        if on {
            ui.gfx.dl.round_rect(b, p.accent, 4. * k);
            ui.gfx.dl.check(b.inset(2. * k, 2. * k), p.on_accent);
        } else {
            ui.gfx.dl.outline(b, p.decoration, 4. * k, 1.3 * k);
        }
        let action = if self.importing.request.is_none() && self.importing.failed.is_none() {
            self.importing.order.push(A::Import(choice.clone()));
            A::Import(choice)
        } else {
            A::Disabled
        };
        if let Some(n) = self.surface.put(r, action, Role::ToggleButton, name) {
            n.selected = Some(on);
        }
    }
    pub(in crate::app) fn draw_import<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, ime: &mut Option<Rect>) {
        let (p, k, l) = (ui.palette, ui.scale, self.lang());
        let say = |en, ru| if l.0 { ru } else { en };
        let narrow = r.w < 670. * k * ui.text_scale.max(1.);
        let short = r.h < 600. * k;
        let gap = if short { 6. } else { 16. } * k;
        self.importing.order.clear();
        self.importing.anchor = None;
        let x = r.x;
        let w = r.w;
        let b = 32. * k;
        let s = &self.importing;
        let running = s.current.is_some();
        let loading = s.request.is_some() && !running;
        let offline = !self.targets.contains(s.target()) || !s.target().is_local() && !matches!(self.hosts.get(s.target()), Some(HostStatus::Ready(_)));
        let warning = s.listing.unreadable > 0 || s.listing.truncated;
        let details = s.details && warning;
        let summary = if loading {
            say("Scanning…", "Поиск…").into()
        } else if s.provider.is_none() {
            say("Enable a provider", "Включите провайдера").into()
        } else if offline {
            say("Disconnected", "Нет подключения").into()
        } else if let Some(error) = &s.failed {
            l.pick(error).into_owned()
        } else {
            format!("{} {}", s.listing.rows.len(), say("available", "доступно"))
        };
        let unreadable = format!("{} {}", s.listing.unreadable, say("unreadable", "не прочитано"));
        let wrap_warning = warning && w < 520. * k;
        let stack = narrow && !short;
        let source_h = if short {
            82.
        } else if stack {
            120.
        } else {
            100.
        } * k
            + if details { 34. * k } else { 0. }
            + if wrap_warning { 28. * k } else { 0. };
        let panel = Rect::new(x, r.y, w, source_h);
        ui.gfx.dl.round_rect(panel, p.raised, 10. * k);
        ui.gfx.dl.outline(panel, p.border, 10. * k, k);
        let mut y = panel.y + 4. * k;
        let head = say("Source", "Источник");
        ui.label(Rect::new(x + 12. * k, y, 82. * k, 28. * k), head, Style::Strong, p.text);
        let found = self.discovery_label().filter(|_| self.other_discovered());
        let found_width = found.as_ref().map_or(0., |label| (ui.measure(label, Style::Control) + 48. * k).min(w * 0.4));
        if let Some(label) = &found {
            self.import_dropdown(ui, Rect::new(panel.right() - found_width - 4. * k, y, found_width, 28. * k), Menu::Discovered, label, None);
        }
        let info = if self.importing.provider.is_some_and(ProviderKind::is_opencode) {
            say("Read-only copies from the local OpenCode server. Up to 1,000 recent sessions. Import never sends a prompt.", "Копии для чтения с локального сервера OpenCode. До 1000 последних сессий. Импорт не отправляет сообщения.")
        } else if self.importing.provider == Some(ProviderKind::Antigravity) {
            say(
                "Read-only copies of sessions listed by the Antigravity CLI. App and IDE history is unavailable. Loading a legacy CLI session may migrate it in the CLI.",
                "Копии сеансов из списка Antigravity CLI доступны для чтения. История App и IDE недоступна. При загрузке старого сеанса CLI может перенести его в новый формат.",
            )
        } else if self.importing.provider == Some(ProviderKind::Qwen) {
            say(
                "Read-only copies from connected Qwen Code workspaces and local CLI history. Import never starts a session or sends a prompt.",
                "Копии для чтения из подключённых папок Qwen Code и локальной истории CLI. Импорт не запускает сеансы и не отправляет сообщения.",
            )
        } else if self.importing.provider == Some(ProviderKind::Kimi) {
            say(
                "Read-only copies of local sessions from Kimi Code, Kimi Desktop and IDE clients. Import never sends a prompt. Continue a copy from its chat.",
                "Копии локальных сессий Kimi Code, Kimi Desktop и редакторов для чтения. Импорт не отправляет сообщения. Продолжить копию можно из её чата.",
            )
        } else if self.importing.provider.is_some_and(ProviderKind::uses_acp) {
            say("Only local CLI messages are available, without tools or attachments.", "Только локальные реплики CLI, без инструментов и вложений.")
        } else {
            say("Cloud chats without local CLI history are unavailable.", "Облачные чаты без локальной истории CLI недоступны.")
        };
        let icon = Rect::new(x + 16. * k + ui.measure(head, Style::Strong), y + 6. * k, 16. * k, 16. * k);
        ui.gfx.dl.outline(icon, p.secondary, 8. * k, k);
        center(ui, icon, "i", Style::Caption, p.secondary);
        if let Some(n) = self.surface.put(icon, A::Disabled, Role::Text, head) {
            n.help = Some(info.to_string());
            n.show_help = true;
        }
        let start = icon.right() + 14. * k;
        let summary_w = (ui.measure(&summary, Style::Caption) + 8. * k).min((panel.right() - start - found_width - 12. * k).max(k));
        let bounds = Rect::new(start, y, summary_w, 28. * k);
        ui.label(bounds, &summary, Style::Caption, if offline { p.amber } else { p.secondary });
        let status = if warning { format!("{summary} · {unreadable}") } else { summary };
        self.surface.put(bounds, A::Disabled, Role::Text, &status);
        if warning {
            let x = if wrap_warning {
                y += 28. * k;
                x + 12. * k
            } else {
                bounds.right() + 6. * k
            };
            let cy = y + 14. * k;
            ui.gfx.dl.polyline(&[(x, cy + 6. * k), (x + 7. * k, cy - 7. * k), (x + 14. * k, cy + 6. * k), (x, cy + 6. * k)], 1.35 * k, p.amber);
            center(ui, Rect::new(x, cy - 5. * k, 14. * k, 12. * k), "!", Style::Caption, p.amber);
            let width = ui.measure(&unreadable, Style::Caption) + 10. * k;
            ui.label(Rect::new(x + 20. * k, y, width, 28. * k), &unreadable, Style::Caption, p.amber);
            let label = if details { say("Hide", "Скрыть") } else { say("Details", "Подробнее") };
            let dx = x + 20. * k + width;
            self.import_button(ui, Rect::new(dx, y, (r.right() - dx - 8. * k).clamp(k, 126. * k), 28. * k), C::Details, label, true);
        }
        y += if short { 30. } else { 34. } * k;
        if details {
            let z = &self.importing.listing;
            let info = format!(
                "{} · {} {} · {} {} · {} {}",
                if z.truncated { say("Limit reached", "Достигнут лимит") } else { say("Skipped", "Пропущено") },
                z.unavailable,
                say("inaccessible", "недоступно"),
                z.oversized,
                say("too large", "слишком больших"),
                z.unreadable.saturating_sub(z.unavailable + z.oversized),
                say("invalid or incomplete", "повреждено")
            );
            let retry = say("Retry", "Повторить");
            let width = ui.measure(retry, Style::Control) + 46. * k;
            self.import_text(ui, Rect::new(x + 12. * k, y, w - 32. * k - width, 28. * k), &info, p.secondary);
            self.import_button(ui, Rect::new(r.right() - 12. * k - width, y, width, 28. * k), C::RetryListing, retry, !loading && !running);
            y += 34. * k;
        }
        let refresh = if offline {
            say("Connect", "Подключить")
        } else if self.importing.failed.is_some() {
            say("Retry", "Повторить")
        } else {
            l.t(L::Refresh)
        };
        let rw = if short && narrow { b } else { ui.measure(refresh, Style::Control) + 46. * k };
        let cw = if stack { w - 24. * k } else { (w - 40. * k - rw) * 0.52 };
        let mut first = Rect::new(x + 12. * k, y + if !short && !stack { 18. * k } else { 0. }, cw, b);
        let mut second = Rect::new(if stack { x + 12. * k } else { first.right() + 8. * k }, first.y + if stack { 40. * k } else { 0. }, if stack { w - 32. * k - rw } else { w - 40. * k - rw - cw }, b);
        if stack {
            let env = say("Environment", "Среда");
            let provider = say("Provider", "Провайдер");
            let label_width = ui.measure(env, Style::Caption).max(ui.measure(provider, Style::Caption)) + 8. * k;
            for (field, name) in [(&mut first, env), (&mut second, provider)] {
                ui.label(Rect { w: label_width, ..*field }, name, Style::Caption, p.secondary);
                field.x += label_width;
                field.w -= label_width;
            }
        } else if !short {
            ui.label(Rect::new(first.x, y, cw, 16. * k), say("Environment", "Среда"), Style::Caption, p.secondary);
            ui.label(Rect::new(second.x, y, second.w, 16. * k), say("Provider", "Провайдер"), Style::Caption, p.secondary);
        }
        let environment = format!("{} · {}", l.target(self.importing.target()), if offline { say("Offline", "Не в сети") } else { say("Connected", "Подключено") });
        self.import_dropdown(ui, first, Menu::Source, &environment, None);
        self.import_dropdown(ui, second, Menu::Provider, self.importing.provider.map_or("—", |p| p.display_name()), None);
        self.import_button(ui, Rect::new(panel.right() - 12. * k - rw, second.y, rw, b), C::Refresh, if rw == b { "" } else { refresh }, !running && !loading && self.importing.provider.is_some());
        y = panel.bottom() + gap;
        let count = self.importing.matches.len();
        let n = self.importing.selected.len();
        let sort = if self.importing.oldest { say("Oldest first", "Сначала старые") } else { say("Latest first", "Сначала новые") };
        let sw = (ui.measure(sort, Style::Control) + 48. * k).min(w * 0.36);
        let active = !self.importing.search.text().is_empty();
        let clear = if active { b + 4. * k } else { 0. };
        let field = Rect::new(x, y, (w - sw - clear - 8. * k).max(k), b);
        self.import_field(ui, field, self.importing.search.id, say("Search by title, project or date", "Поиск по названию, проекту или дате"), ime);
        if active {
            self.import_button(ui, Rect::new(field.right() + 4. * k, y, b, b), C::ClearSearch, "", true);
        }
        self.import_dropdown(ui, Rect::new(r.right() - sw, y, sw, b), Menu::Sort, sort, None);
        y += b + 8. * k;
        let all = format!("{} ({count})", say("Select all matching", "Выбрать все совпадения"));
        let clear = say("Clear selection", "Снять выделение");
        let aw = (ui.measure(&all, Style::Control) + 46. * k).min(w * 0.54);
        self.import_button(ui, Rect::new(x, y, aw, b), C::SelectAll, &all, count > 0 && !running);
        if n > 0 {
            let cw = (ui.measure(clear, Style::Control) + 46. * k).min(w * 0.46);
            let hidden = self.importing.hidden;
            let mut msg = format!("{} {n}", say("Selected", "Выбрано"));
            if hidden > 0 {
                msg.push_str(&format!(" · {hidden} {}", say("hidden by filters", "скрыто фильтром")));
            }
            let start = if w - aw - cw - 20. * k < ui.measure(&msg, Style::Caption) {
                y += b + 4. * k;
                x
            } else {
                x + aw + 12. * k
            };
            self.import_text(ui, Rect::new(start, y, (r.right() - cw - start - 6. * k).max(k), b), &msg, if hidden > 0 { p.amber } else { p.secondary });
            self.import_button(ui, Rect::new(r.right() - cw, y, cw, b), C::Clear, clear, !running);
        }
        y += b + 6. * k;
        let footer = self.import_footer(ui, r, n, running, offline, short);
        let paged = count > PAGE;
        let pager_y = footer - gap - if paged { b } else { 0. };
        if paged {
            self.import_pager(ui, Rect::new(x, pager_y, w, b), ime);
        }
        let area = Rect::new(x, y, w, (pager_y - y - 4. * k).max(0.));
        if area.h > 0. {
            if count == 0 {
                let empty = if loading || offline || self.importing.failed.is_some() {
                    status.as_str()
                } else if active {
                    say("No conversations match your search", "Нет чатов по вашему запросу")
                } else {
                    say("No local conversations found", "Локальные чаты не найдены")
                };
                self.import_text(ui, area, empty, p.secondary);
            } else {
                self.import_table(ui, area, narrow);
            }
        }
        self.import_menu(ui, r, ime);
    }
    fn import_pager<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, ime: &mut Option<Rect>) {
        let (p, k) = (ui.palette, ui.scale);
        let s = &self.importing;
        let page = s.page;
        let last = s.last();
        let count = s.matches.len();
        let range = format!("{}–{} / {count}", page * PAGE + 1, ((page + 1) * PAGE).min(count));
        let rw = ui.measure(&range, Style::Caption) + 10. * k;
        ui.label(Rect { w: rw, ..r }, &range, Style::Caption, p.secondary);
        let total = format!("/ {}", last + 1);
        let suffix = ui.measure(&total, Style::Caption).ceil() + 12. * k;
        let mut pages = statistics::page_numbers(page, last);
        let free = (r.w - rw - suffix - 60. * k).max(k);
        if free < (pages.len() + 2) as f32 * 30. * k {
            pages = vec![Some(page)];
        }
        let mut x = r.x + rw;
        let cell = (free / (pages.len() + 2) as f32).min(36. * k);
        let length = pages.len();
        for (index, number) in std::iter::once(page.checked_sub(1)).chain(pages).chain(std::iter::once((page < last).then_some(page + 1))).enumerate() {
            let b = Rect::new(x, r.y, (cell - 3. * k).max(k), r.h);
            if index == 0 || index == length + 1 {
                let name = if index == 0 { ui.say("Previous page", "Предыдущая страница") } else { ui.say("Next page", "Следующая страница") };
                let action = number.map_or(A::Disabled, |i| A::Import(C::AdjacentPage(i)));
                if number.is_some() {
                    self.importing.order.push(action.clone());
                    if ui.hovered(b) || self.importing.focus.as_ref() == Some(&action) {
                        ui.gfx.dl.round_rect(b, p.hover, 6. * k);
                    }
                }
                crate::ui::symbols::disclosure(&mut ui.gfx.dl, b.x + b.w * 0.5, b.y + b.h * 0.5, k, if index == 0 { 180. } else { 0. }, if number.is_some() { p.text } else { p.decoration });
                self.surface.put(b, action, Role::Button, name);
            } else if let Some(i) = number {
                let name = (i + 1).to_string();
                if i == page {
                    ui.gfx.dl.round_rect(b, p.accent, 6. * k);
                    center(ui, b, &name, Style::Control, p.on_accent);
                    if let Some(node) = self.surface.put(b, A::Disabled, Role::Button, &name) {
                        node.selected = Some(true);
                    }
                } else {
                    self.import_button(ui, b, C::Page(i), &name, true);
                }
            } else {
                center(ui, b, "…", Style::Control, p.secondary);
            }
            x += cell;
        }
        let jump = self.importing.jump.id;
        self.import_field(ui, Rect::new(x + 6. * k, r.y, 48. * k, r.h), jump, ui.say("Page", "Стр."), ime);
        ui.label(Rect::new(x + 60. * k, r.y, suffix, r.h), &total, Style::Caption, p.secondary);
    }
    fn import_footer<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, n: usize, running: bool, offline: bool, short: bool) -> f32 {
        let (p, k, l) = (ui.palette, ui.scale, self.lang());
        let say = |en, ru| if l.0 { ru } else { en };
        let s = &self.importing;
        let done = s.total > 0 && !running;
        let counts = self.destination_counts();
        let manual = s.batch != D::Automatic || s.selected.iter().any(|i| s.manual.get(i).is_some_and(|d| *d != D::Automatic));
        let single = if counts.len() == 1 { counts.keys().copied().next().unwrap_or_default() } else { s.batch };
        let name = if counts.len() > 1 {
            if manual {
                say("Mixed destinations", "Смешанные назначения").into()
            } else {
                format!(
                    "{} · {} {}",
                    say("By folder", "По папкам"),
                    counts.len(),
                    say(
                        "destinations",
                        match (counts.len() % 100, counts.len() % 10) {
                            (11..=14, _) => "назначений",
                            (_, 1) => "назначение",
                            (_, 2..=4) => "назначения",
                            _ => "назначений",
                        }
                    )
                )
            }
        } else {
            self.destination_label(single)
        };
        let errors = s.errors.len();
        let valid = !offline && s.provider.is_some_and(|provider| self.settings.enabled(provider)) && s.failed.is_none() && !s.blocks_restart();
        let compact = r.w < 640. * k * ui.text_scale.max(1.) || done && errors > 0 && r.w < 810. * k;
        let b = 32. * k;
        let mut y = r.bottom()
            - if short { 58. * k } else { 82. * k }
            - if done {
                if compact {
                    68. * k
                } else {
                    42. * k
                }
            } else {
                0.
            }
            - if compact && !short { 36. * k } else { 0. };
        let top = y;
        ui.gfx.dl.rect(Rect::new(r.x, y, r.w, k), p.border);
        if done {
            let mut report = format!("{} {} · {} {} · {} {}", s.added.len(), say("imported", "добавлено"), s.skipped, say("already present", "уже есть"), errors, say("failed", "ошибок"));
            if s.warnings > 0 {
                report.push_str(&format!(" · {} {}", s.warnings, say("warnings", "предупреждений")));
            }
            let added = s.added.len();
            let id = s.added.first().copied();
            let cancelled = s.cancelled;
            let name = if cancelled { format!("{} · {report}", say("Cancelled", "Отменено")) } else { report };
            self.import_text(ui, Rect::new(r.x, y, r.w, 30. * k), &name, if errors > 0 { p.amber } else { p.green });
            if compact {
                y += 30. * k;
            }
            let mut end = r.right();
            if errors != 0 {
                let retry = say("Retry failed", "Повторить ошибки");
                let w = ui.measure(retry, Style::Control) + 46. * k;
                end -= w;
                self.import_button(ui, Rect::new(end, y + 3. * k, w, b), C::Retry, retry, valid);
                end -= 8. * k;
            }
            if let Some(id) = id {
                let open = say("Open imported chats", "Открыть добавленные чаты");
                let w = (ui.measure(open, Style::Control) + 48. * k).min(end - r.x);
                let area = Rect::new(end - w, y + 3. * k, w, b);
                if added == 1 {
                    self.import_button(ui, area, C::Open(id), open, true);
                } else {
                    self.import_dropdown(ui, area, Menu::Results, open, None);
                }
            }
            y += 38. * k;
        }
        let title = say("Destination project", "Проект назначения");
        let primary =
            if running { format!("{} {}/{}", say("Importing", "Импорт"), self.importing.total - self.importing.remaining.len() - 1, self.importing.total) } else { format!("{} ({n})", say("Import selected", "Импортировать выбранные")) };
        let primary_w = (ui.measure(&primary, Style::Control) + 48. * k).min(r.w * if compact { 0.66 } else { 0.48 });
        let left = if compact && !short { r.w } else { r.w - primary_w - 18. * k };
        let label = if !manual && single != D::Automatic { format!("{title} · {}", say("Auto", "Авто")) } else { title.to_string() };
        ui.label(Rect::new(r.x, y + 2. * k, left, 20. * k), &label, Style::Caption, p.secondary);
        let mut area = Rect::new(r.x, y + 23. * k, left, b);
        let breakdown = (counts.len() > 1).then(|| (left * 0.34).min(134. * k));
        area.w = (left - breakdown.map_or(0., |w| w + 8. * k)).min((ui.measure(&name, Style::Control) + 76. * k).clamp(190. * k, 360. * k));
        if let Some(w) = breakdown {
            self.import_dropdown(ui, Rect::new(area.right() + 8. * k, area.y, w, b), Menu::Breakdown, say("Details", "Состав"), None);
        }
        self.import_dropdown(ui, area, Menu::Destination(None), &name, (counts.len() <= 1 && single != D::Automatic).then_some(single));
        let right = Rect::new(r.right() - primary_w, area.y + if compact && !short { 39. * k } else { 0. }, primary_w, b);
        if running {
            self.import_text(ui, Rect { w: right.w * 0.56, ..right }, &primary, p.text);
            self.import_button(ui, Rect::new(right.x + right.w * 0.56, right.y, right.w * 0.44, b), C::Cancel, l.t(L::Cancel), true);
        } else {
            self.import_button(ui, right, C::Import, &primary, valid && n > 0);
        }
        if !short {
            self.import_text(ui, Rect::new(r.x, r.bottom() - 21. * k, r.w, 21. * k), say("Local read-only copies. Originals stay unchanged.", "Локальные копии для чтения. Оригиналы не изменятся."), p.secondary);
        }
        top
    }
    fn import_table<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, narrow: bool) {
        let (p, k, l) = (ui.palette, ui.scale, self.lang());
        let say = |en, ru| if l.0 { ru } else { en };
        let check = 36. * k;
        let date = if narrow { 0. } else { 160. * k };
        let size = if narrow { 0. } else { 82. * k };
        let project = (r.w * if narrow { 0.43 } else { 0.25 }).min(240. * k);
        let px = r.right() - size - date - project;
        let tw = px - r.x - check - 8. * k;
        let bar = Rect { h: 30. * k, ..r };
        let listed = self.importing.listed;
        let rows = self.importing.visible().to_vec();
        let all = rows.iter().all(|i| self.importing.selected.contains(i));
        self.import_check(ui, Rect { w: check, ..bar }, C::SelectPage, say("Select page", "Выбрать страницу"), all);
        let counts = format!("{} {} {} {}", self.importing.matches.len(), say("of", "из"), self.importing.listing.rows.len(), say("conversations", "чатов"));
        for (x, w, label) in [(r.x + check, tw, counts.as_str()), (px, project, say("Project", "Проект")), (px + project, date, say("Last activity", "Активность")), (r.right() - size, size, say("Size", "Размер"))] {
            if w > 0. {
                let pad = if x > px { (w - ui.measure(label, Style::Caption) - 6. * k).max(0.) } else { 0. };
                let bounds = Rect::new(x + pad, bar.y, w - pad, bar.h);
                ui.label(bounds, label, Style::Caption, p.secondary);
                self.surface.put(bounds, A::Disabled, Role::Heading, label);
            }
        }
        ui.gfx.dl.rect(Rect::new(r.x, bar.bottom() - k, r.w, k), p.border);
        let area = Rect::new(r.x, bar.bottom(), r.w, (r.h - bar.h).max(0.));
        let height = if narrow { 56. } else { 48. } * k * ui.text_scale.max(1.);
        let details = self.importing.expanded.filter(|i| rows.contains(i)).map(|i| self.import_details(ui, i, r.w - check));
        let extra = details.as_ref().map_or(0., |d| d.height);
        let total = rows.len() as f32 * height + extra;
        let s = &mut self.importing;
        s.scroll.layout(total, area.h);
        if let Some(i) = s.reveal.take() {
            if let Some(idx) = rows.iter().position(|&id| id == i) {
                let y = idx as f32 * height + if rows[..idx].iter().any(|&v| Some(v) == s.expanded) { extra } else { 0. };
                s.scroll.reveal(y, y + height + if s.expanded == Some(i) { extra } else { 0. });
            }
        }
        s.scroll.advance(ui);
        let scrolled = s.scroll.offset();
        let mut y = area.y - scrolled;
        self.surface.clip(Some(area));
        let start = ui.gfx.dl.instances.len();
        for i in rows {
            let s = &self.importing;
            let e = s.listing.rows[i].clone();
            let selected = s.selected.contains(&i);
            let expanded = s.expanded == Some(i);
            let d = s.destination(i);
            let issue = !s.valid(d, &self.projects);
            let hint = if d == D::Ambiguous {
                Some(say("Several matches · choose project", "Несколько совпадений · выберите проект").to_string())
            } else if issue {
                Some(say("Choose another project", "Выберите другой проект").to_string())
            } else if let Some(msg) = s.errors.get(&i) {
                Some(l.pick(msg).into_owned())
            } else if s.existing.contains_key(&i) || s.results.contains_key(&i) {
                Some(say("Already present", "Уже есть").into())
            } else if e.lineage.forked_from.is_some() {
                Some(say("Fork", "Ветка").into())
            } else if !e.lineage.agents.is_empty() {
                Some(format!("{} {}", e.lineage.agents.len(), say("agents", "агентов")))
            } else {
                None
            };
            let origin = [e.lineage.client.as_deref(), e.lineage.archived.then(|| say("Archived", "В архиве"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let hint = match hint {
                _ if origin.is_empty() => hint,
                Some(hint) => Some(format!("{hint} · {origin}")),
                None => Some(origin),
            };
            let hint = if s.duplicates.contains(&i) {
                let folder = e.source.directory.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
                let id = e.source.session.as_str();
                let short = &id[id.floor_char_boundary(id.len().saturating_sub(8))..];
                Some(format!("{short} · {folder}{}", hint.map_or_else(String::new, |s| format!(" · {s}"))))
            } else {
                hint
            };
            let row = Rect::new(r.x, y, r.w, height);
            if selected || ui.hovered(row) {
                ui.gfx.dl.round_rect(row, if selected { p.accent.alpha(32) } else { p.hover }, 6. * k);
            }
            self.import_check(ui, Rect { w: check, ..row }, C::Select(listed, i), &e.title, selected);
            let title = Rect::new(r.x + check, y, tw, height);
            let multi = narrow || hint.is_some();
            ui.label(Rect { h: if multi { height * 0.56 } else { height }, ..title }, &e.title, Style::Control, p.text);
            let stamp = e.date.as_deref().unwrap_or("—");
            let amount = bytes(e.size, l.0);
            if multi {
                self.import_text(ui, Rect::new(title.x, y + height * 0.48, tw, height * 0.46), &hint.unwrap_or_else(|| format!("{stamp} · {amount}")), if issue || self.importing.errors.contains_key(&i) { p.amber } else { p.secondary });
            }
            let action = A::Import(C::Expand(i));
            self.importing.order.push(action.clone());
            if let Some(n) = self.surface.put(title, action, Role::ListItem, &e.title) {
                n.expanded = Some(expanded);
                n.selected = Some(selected);
            }
            let name = self.destination_label(d);
            self.import_dropdown(ui, Rect::new(px, y + height / 2. - 16. * k, project - 8. * k, 32. * k), Menu::Destination(Some(i)), &name, Some(d));
            if !narrow {
                for (right, width, label) in [(r.right() - size, date, stamp), (r.right(), size, amount.as_str())] {
                    let width = (ui.measure(label, Style::Caption) + k).min(width - 6. * k);
                    ui.label(Rect::new(right - width - 6. * k, y, width, height), label, Style::Caption, p.secondary);
                }
            }
            y += height;
            if let Some(details) = details.as_ref().filter(|_| expanded) {
                for (line, color) in &details.rows {
                    self.import_text(ui, Rect::new(title.x, y, r.right() - title.x, ui.line_height(Style::Caption)), line, *color);
                    y += ui.line_height(Style::Caption);
                }
                if details.recover {
                    let on = self.importing.recovery.contains(&i);
                    self.import_button(
                        ui,
                        Rect::new(title.x, y, (282. * k).min(r.right() - title.x), 32. * k),
                        C::Recover(listed, i),
                        if on { say("Cancel recovery", "Отменить восстановление") } else { say("Recover a separate copy", "Восстановить отдельную копию") },
                        true,
                    );
                    y += 36. * k;
                }
                y += 6. * k;
            }
            ui.gfx.dl.rect(Rect::new(r.x, y - k, r.w, k), p.border);
        }
        self.surface.clip(None);
        ui.gfx.dl.confine(start, area);
        if total > area.h {
            let h = (area.h * area.h / total).max(14. * k).min(area.h);
            ui.gfx.dl.round_rect(Rect::new(r.right() + 4. * k, area.y + (area.h - h) * scrolled / self.importing.scroll.max(), 3. * k, h), p.outline, 2. * k);
        }
    }
    fn import_details<B: TextBackend>(&self, ui: &mut Ui<'_, B>, i: usize, width: f32) -> Details {
        let (p, k) = (ui.palette, ui.scale);
        let s = &self.importing;
        let e = &s.listing.rows[i];
        let mut rows = Vec::new();
        let mut wrap = |mut text: &str, color| {
            while !text.is_empty() {
                let (line, rest) = paint::wrap_line(ui, text, width, Style::Caption);
                rows.push((line.to_owned(), color));
                if rest.len() >= text.len() {
                    break;
                }
                text = rest;
            }
        };
        let say = |en, ru| if self.lang().0 { ru } else { en };
        wrap(&e.title, p.text);
        wrap(&format!("{} · {}", say("Original folder", "Исходная папка"), if e.source.directory.is_empty() { "—" } else { &e.source.directory }), p.secondary);
        if e.provider == ProviderKind::Qwen && e.file.path.contains("/@qwen/") {
            wrap(say("Qwen Code · Read-only daemon history", "Qwen Code · История сервера только для чтения"), p.secondary);
        } else {
            wrap(&e.file.path, p.secondary);
        }
        wrap(&format!("{} · {} {}", e.source.session.as_str(), e.count.map_or_else(|| "—".into(), |n| n.to_string()), say("messages", "сообщений")), p.secondary);
        if let Some(client) = &e.lineage.client {
            wrap(&format!("{} · {client}", say("Created in", "Создано в")), p.secondary);
        }
        if e.lineage.archived {
            wrap(say("Archived in the source app", "В архиве исходного приложения"), p.secondary);
        }
        if let Some(parent) = &e.lineage.parent {
            wrap(&format!("{} · {}", say("Parent conversation", "Родительский чат"), parent.as_str()), p.secondary);
        }
        if let Some(id) = &e.lineage.forked_from {
            wrap(&format!("{} · {}", say("Fork of", "Ветка чата"), id.as_str()), p.secondary);
        }
        for agent in &e.lineage.agents {
            wrap(&format!("{} · {}", agent.source.agent.as_deref().unwrap_or(say("Agent", "Агент")), agent.source.session.as_str()), p.secondary);
        }
        if let Some(error) = s.errors.get(&i) {
            wrap(&self.lang().pick(error), p.amber);
        }
        if e.damaged || s.results.get(&i).is_some_and(|(_, n)| *n > 0) {
            wrap(say("Some records or attachments were unavailable.", "Некоторые записи или вложения недоступны."), p.amber);
        }
        let recover = s.existing.get(&i) == Some(&false);
        if recover {
            wrap(say("Recovery preserves local edits and reads only the remaining CLI history.", "Восстановление сохранит правки и прочитает только оставшуюся историю CLI."), p.secondary);
        }
        let height = rows.len() as f32 * ui.line_height(Style::Caption) + if recover { 42. * k } else { 6. * k };
        Details { rows, height, recover }
    }
}
