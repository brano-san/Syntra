use super::*;
use crate::app::paint::wrap_line;
use syntra_core::update::{Phase, Request as UpdateRequest};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cursor {
    Away,
    Pointer,
    Keyboard,
}

struct Card<'a> {
    name: Vec<&'a str>,
    hint: Vec<&'a str>,
    control: f32,
    top: f32,
    height: f32,
    stack: bool,
}
fn wrap<'a, B: TextBackend>(ui: &mut Ui<'_, B>, mut value: &'a str, w: f32, style: Style, limit: usize) -> Vec<&'a str> {
    let mut result = Vec::new();
    while !value.is_empty() && result.len() < limit {
        let (head, rest) = wrap_line(ui, value, w, style);
        result.push(head);
        value = rest;
    }
    result
}
fn geometry<'a, B: TextBackend>(ui: &mut Ui<'_, B>, item: &'a Item, width: f32, top: f32) -> Card<'a> {
    let k = ui.scale;
    let large = ui.text_scale.max(1.);
    if item.name == "Syntra" && item.action == A::Disabled {
        let stack = width < 340. * k * large;
        let size = ((width / k - 240.) * 0.52).clamp(96., 152.) * k;
        let w = (width - 32. * k - if stack { 0. } else { size + 20. * k }).max(40. * k);
        let hint = wrap(ui, &item.detail, w, Style::Control, 4);
        let text = ui.line_height(Style::Heading(2)) + ui.line_height(Style::Caption) + 12. * k + ui.line_height(Style::Control) * hint.len() as f32;
        let height = if stack { size + text + 32. * k } else { size.max(text) + 24. * k };
        return Card { name: vec![], hint, control: size, top, height: height.round(), stack };
    }
    let control = if matches!(item.decor, Decor::InstallCommand) {
        96.
    } else if item.checked.is_some() {
        60.
    } else if matches!(item.action, A::Setting(Setting::Menu(Select::LimitPolicy))) {
        Select::LimitPolicy.options(Lang(ui.russian)).iter().map(|name| (ui.measure(name, Style::Control) + 46. * k) / (k * large)).fold(220., f32::max)
    } else if item.value.is_some() {
        220.
    } else {
        0.
    };
    let stack = (width < 420. * k * large || matches!(item.action, A::Setting(Setting::Menu(Select::LimitPolicy))) && control * k * large > width * 0.45) && control > 90.;
    let control = (control * k * large).min(width * if stack { 0.94 } else { 0.45 }).round();
    let w = (width - 32. * k - item.indent as f32 * 14. * k - if !stack && control > 0. { control + 18. * k } else { 0. }).max(40. * k);
    let w = if matches!(item.decor, Decor::ProviderStatus(_)) { (w - 16. * k).max(k) } else { w };
    let name = wrap(ui, if matches!(item.action, A::Connect(_) | A::Check(_)) { item.value.as_deref().unwrap_or_default() } else { &item.name }, w, Style::Control, 4);
    let hint = wrap(ui, &item.detail, w, fonts::preview_style(item), if matches!(item.decor, Decor::Footnote | Decor::InstallCommand) { 640 } else { 4 });
    let content = ui.line_height(Style::Control) * name.len() as f32 + ui.line_height(fonts::preview_style(item)) * hint.len() as f32;
    let height = if matches!(item.decor, Decor::InstallRadio) {
        (content + 12. * k).max(46. * k)
    } else if matches!(item.decor, Decor::Heading) {
        34. * k * large
    } else if hint.is_empty() {
        (content + 22. * k).max(46. * k)
    } else {
        (content + 24. * k).max(64. * k)
    };
    Card { name, hint, control, top, height: height.round() + if stack { 40. * k * large } else { 0. }, stack }
}

#[derive(Clone, Copy)]
pub(super) struct ChoiceScroll {
    kind: Select,
    track: Rect,
    thumb: Rect,
    step: f32,
    start: usize,
    count: usize,
    max: usize,
    fractional: f32,
}

impl ChoiceScroll {
    fn position(&mut self, start: f32, cursor: &mut usize) {
        self.start = (start.round() as usize).min(self.max);
        *cursor = (*cursor).clamp(self.start, self.start + self.count.saturating_sub(1));
    }

    fn pointer_position(&self, y: f32, grip: f32) -> f32 {
        (y - self.track.y - grip) * self.max as f32 / (self.track.h - self.thumb.h).max(1.)
    }
}

impl State {
    pub(in crate::app) fn move_choice_scrollbar(&mut self, y: f32, grip: f32) {
        if let (Some(scroll), Some((kind, cursor))) = (&mut self.choice_scroll, &mut self.menu) {
            if *kind == scroll.kind {
                scroll.position(scroll.pointer_position(y, grip), cursor);
                scroll.fractional = 0.;
            }
        }
    }
}

impl App {
    pub(in crate::app) fn grab_choice_scrollbar(&mut self, x: f32, y: f32) -> bool {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) || self.preferences.menu.is_none() {
            return false;
        }
        let Some(scroll) = self.preferences.choice_scroll.filter(|s| s.track.contains(x, y)) else { return false };
        let grip = if y >= scroll.thumb.y && y < scroll.thumb.bottom() { y - scroll.thumb.y } else { scroll.thumb.h * 0.5 };
        self.preferences.move_choice_scrollbar(y, grip);
        self.capture = Some(Capture::ChoiceScroll(grip));
        true
    }

    pub(in crate::app) fn settings_wheel(&mut self, by: f32) -> bool {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            return false;
        }
        let Some((kind, cursor)) = self.preferences.menu.as_mut() else { return false };
        if let Some(scroll) = self.preferences.choice_scroll.as_mut().filter(|s| s.kind == *kind) {
            let delta = scroll.fractional + by / scroll.step;
            scroll.fractional = delta.fract();
            scroll.position(scroll.start as f32 + delta.trunc(), cursor);
        } else if self.preferences.font_search.is_none() && by != 0. && (*cursor > 0 || by > 0.) {
            self.settings_key(if by < 0. { Key::Up } else { Key::Down }, Mods::NONE, false);
        }
        true
    }

    pub(in crate::app) fn draw_settings<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup, ime: &mut Option<Rect>) {
        let (k, p, l) = (ui.scale, ui.palette, self.lang());
        let w = (1160. * k).min(self.size.w - 24. * k).max(1.);
        let bar = 36. * k;
        let h = (864. * k).min(self.size.h - bar - 16. * k).max(1.);
        let r = Rect::new(((self.size.w - w) * 0.5).round(), ((self.size.h - h) * 0.5).round().max(bar), w, h);
        let large = ui.text_scale.max(1.);
        let importing = self.preferences.page == Page::Import && pop.editor.draft.text.trim().is_empty();
        let compact_sidebar = importing && w >= 620. * k && h >= (115. + 24. * Page::ALL.len() as f32 * large) * k;
        let narrow = !compact_sidebar && (w < 705. * k * large || h < (110. + 35. * Page::ALL.len() as f32 * large) * k);
        let nav = if narrow { 0. } else { (216. * k * large).min((w - 440. * k).max(170. * k)) };
        let pad = if narrow {
            14.
        } else if importing {
            20.
        } else {
            24.
        } * k;
        let x = r.x + nav + pad;
        let width = (w - nav - 2. * pad).max(0.);
        let page = self.preferences.page;
        let update_available = self.update_available();
        let field_id = self.popup_animation_key(pop);
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Dialog, l.t(L::Settings), r, Region::Menu, field_id);
        sf.put(self.size, A::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, A::Disabled, Role::Pane, l.t(L::Settings));
        ui.gfx.dl.shadow(r, p.shadow, 14. * k, 22. * k);
        ui.gfx.dl.round_rect(r, p.sidebar, 14. * k);
        if nav > 0. {
            ui.gfx.dl.round_rect(Rect::new(r.x + nav, r.y, w - nav, h), p.window, 14. * k);
            ui.gfx.dl.rect(Rect::new(r.x + nav, r.y, 16. * k, h), p.window);
            ui.gfx.dl.rect(Rect::new(r.x + nav, r.y, k, h), p.border);
        }
        ui.gfx.dl.outline(r, p.outline, 14. * k, k);
        let title = if narrow { x } else { r.x + 22. * k };
        ui.label(Rect::new(title, r.y + 8. * k, w - 66. * k, 42. * k), l.t(L::Settings), Style::Heading(1), p.text);
        sf.button(ui, Rect::new(r.right() - 45. * k, r.y + 10. * k, 32. * k, 32. * k), A::Dismiss, l.t(L::Close), "×");
        let fonts = self.preferences.font_search.is_some();
        let page_search = self.preferences.font_search.as_ref().map_or(self.preferences.query, |s| s.query_focus);
        let search = ui.say("Search settings", "Найти настройку");
        let field = if narrow { Rect::new(x, r.y + 52. * k, width, 36. * k * large) } else { Rect::new(r.x + 14. * k, r.y + 56. * k, nav - 28. * k, 36. * k * large) };
        ui.gfx.dl.round_rect(field, p.input, 7. * k);
        ui.gfx.dl.outline(field, if page_search { p.focus } else { p.outline }, 7. * k, k);
        let editor = self.preferences.font_search.as_mut().map_or(&mut pop.editor, |s| &mut s.editor);
        *ime = editor.draw(ui, field.inset(10. * k, 6. * k), self.preferences.query && !fonts, search);
        if !fonts {
            if let Some(node) = sf.put(field, A::Field(Field::Dialog(pop.field)), Role::Edit, search) {
                editor.describe(node, usize::MAX);
            }
        }
        let filter = !editor.draft.text.trim().is_empty();
        let screen = if filter {
            ui.say("Search results", "Результаты поиска")
        } else {
            match self.preferences.route {
                Route::Catalog => ui.say("Add provider", "Добавить провайдера"),
                Route::Provider(provider) => provider.display_name(),
                _ if importing => ui.say("Import conversations", "Импорт чатов"),
                _ => page.label(l),
            }
        };
        let mut menu_anchor = None;
        let header_y = if narrow { field.bottom() + (8. + 17. * large) * k } else { r.y + 31. * k };
        for (i, label, enabled, keys) in [(0., L::Back, !self.preferences.history.back.is_empty(), "Alt+←"), (1., L::Forward, !self.preferences.history.forward.is_empty(), "Alt+→")] {
            let target = Rect::new(x + i * 32. * k, header_y - 14. * k, 28. * k, 28. * k);
            let action = if enabled { A::Setting(Setting::History(label == L::Back)) } else { A::Disabled };
            sf.navigation_button(ui, target, action, label, Some(keys));
        }
        let title_x = x + 72. * k;
        let y = if narrow {
            let sel = Rect::new(title_x, field.bottom() + 8. * k, (width - 72. * k).max(k), 34. * k * large);
            draw_combo(ui, sel, screen);
            sf.put(sel, A::Setting(Setting::Menu(Select::Category)), Role::Button, screen);
            if matches!(self.preferences.menu, Some((Select::Category, _))) {
                menu_anchor = Some(sel);
            }
            sel.bottom() + 8. * k
        } else {
            let start = field.bottom() + 17. * k;
            let step = ((r.bottom() - start - 12. * k) / Page::ALL.len() as f32).min(39. * k * large);
            for (i, category) in Page::ALL.iter().copied().enumerate() {
                let row = Rect::new(r.x + 12. * k, start + i as f32 * step, nav - 24. * k, step - 3. * k);
                let label = category.label(l);
                let current = category == page && !filter;
                if current {
                    ui.gfx.dl.round_rect(row, p.selected, 7. * k)
                } else if let Some(color) = sf.feedback.hover(ui, row, ui.hovered(row)) {
                    ui.gfx.dl.round_rect(row, color, 7. * k)
                }
                ui.label(row.inset(11. * k, 0.), label, Style::Control, if current { p.text } else { p.secondary });
                let available = category == Page::About && update_available;
                if available {
                    ui.gfx.dl.circle(Rect::new(row.right() - 18. * k, row.y + row.h / 2. - 3. * k, 6. * k, 6. * k), p.accent);
                }
                if let Some(n) = sf.put(row, A::Setting(Setting::Page(category)), Role::Tab, label) {
                    if available {
                        n.show_help = true;
                        n.help = Some(ui.say("Update available", "Доступно обновление").into());
                    }
                    n.selected = Some(current);
                }
            }
            ui.label(Rect::new(title_x, r.y + 10. * k, (width - 102. * k).max(k), 42. * k), screen, Style::Heading(2), p.text);
            r.y + 61. * k
        };
        let view = Rect::new(x, y, width, (r.bottom() - y - pad).max(1.));
        if importing && self.preferences.menu.is_none() {
            self.draw_import(ui, view, ime);
            return;
        }
        let shown = pop.row_to_show();
        let mut total = 0.;
        let mut cards = Vec::with_capacity(pop.entries.len());
        for item in &pop.entries {
            let card = geometry(ui, item, view.w, total);
            total += card.height + (4. * k).round();
            cards.push(card)
        }
        if let Some(card) = shown.and_then(|row| cards.get(row)) {
            pop.scroll = pop.scroll.min(card.top).max(card.top + card.height - view.h)
        }
        pop.scroll = pop.scroll.clamp(0., (total - view.h).max(0.));
        sf.clip(Some(view));
        let start = ui.gfx.dl.instances.len();
        let mut drawn = 0..0;
        for (i, (card, item)) in cards.iter().zip(&pop.entries).enumerate() {
            let row = Rect::new(view.x, view.y + card.top - pop.scroll, view.w, card.height);
            if row.bottom() <= view.y || row.y >= view.bottom() {
                continue;
            }
            Popup::note_drawn(&mut drawn, i);
            let cursor = match i == pop.selected && !page_search {
                true if self.tabbed => Cursor::Keyboard,
                true => Cursor::Pointer,
                false => Cursor::Away,
            };
            let anchor = draw_card(ui, sf, row, card, item, cursor, &self.settings, &mut pop.provider_text, view);
            if let (A::Setting(Setting::Update(UpdateRequest::Cancel)), Phase::Downloading { received, total }) = (&item.action, self.updates.phase) {
                let bar = Rect::new(row.x + 16. * k, row.bottom() - 7. * k, (row.w - 32. * k).max(0.), 3. * k);
                ui.gfx.dl.round_rect(bar, p.track, 1.5 * k);
                if total > 0 {
                    let done = (received as f64 / total as f64).min(1.) as f32;
                    ui.gfx.dl.round_rect(Rect { w: bar.w * done, ..bar }, p.accent, 1.5 * k);
                }
                if let Some(node) = sf.put(bar, A::Disabled, Role::ProgressBar, &item.name) {
                    node.value = Some(item.detail.clone());
                }
            }
            if let A::Setting(Setting::Menu(kind)) = item.action {
                if self.preferences.menu.is_some_and(|(key, _)| key == kind) {
                    menu_anchor = Some(anchor)
                }
            }
        }
        pop.drawn = drawn;
        if !filter {
            sf.feedback.page(ui, field_id, page, start);
        }
        ui.gfx.dl.confine(start, view);
        sf.clip(None);
        if total > view.h {
            let thumb = (view.h * view.h / total).max(20. * k).min(view.h);
            let top = (view.h - thumb) * pop.scroll / (total - view.h);
            let thumb_bounds = Rect::new(view.right() + 5. * k, view.y + top, 4. * k, thumb);
            ui.gfx.dl.round_rect(thumb_bounds, p.outline, 2. * k);
            sf.feedback.scroll_thumb(ui, thumb_bounds, view.h, total - view.h, Some(pop.field));
        }
        if let Some((kind, selected)) = self.preferences.menu {
            if let Some(a) = menu_anchor {
                let first = ui.gfx.dl.instances.len();
                self.draw_choices(ui, a, kind, selected, pop, ime);
                self.surface.feedback.dropdown(ui, kind, first);
            } else if let Some(search) = self.preferences.font_search.take() {
                pop.field = search.field;
                pop.editor = search.editor;
                self.preferences.query = search.query_focus;
                self.preferences.menu = None;
            } else {
                self.preferences.menu = None;
            }
        }
    }

    fn draw_choices<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, a: Rect, kind: Select, selected: usize, pop: &mut Popup, ime: &mut Option<Rect>) {
        let (k, p) = (ui.scale, ui.palette);
        let fonts = self.preferences.font_search.as_ref();
        let (options, index) = match kind {
            _ if fonts.is_some() => (Vec::new(), self.preferences.selected.unwrap_or(usize::MAX)),
            Select::Provider(_) => (self.preferences.choices.iter().map(|(label, _)| label.as_str()).collect(), self.preferences.selected.unwrap_or(usize::MAX)),
            _ => (kind.options(self.lang()), kind.index(&self.settings, self.preferences.page)),
        };
        let length = fonts.map_or(options.len(), |search| search.matches.len());
        let hint = fonts.is_some() && (length == 0 || self.preferences.font_names.is_empty());
        let default = fonts::system(self.lang());
        let sf = &mut self.surface;
        sf.hits.set_layer(4);
        sf.put(self.size, A::Setting(Setting::Close), Role::Pane, ui.say("Close list", "Закрыть список"));
        let model = matches!(kind, Select::Provider(FieldKind::Model(_)));
        let head = if fonts.is_some() {
            44. * k * ui.text_scale.max(1.)
        } else if model {
            30. * k * ui.text_scale.max(1.)
        } else {
            0.
        };
        let step = 34. * k * ui.text_scale.max(1.);
        let above = a.y;
        let below = self.size.h - a.bottom();
        let space = if fonts.is_some() { above.max(below) } else { self.size.h };
        let count = (((space - head - 16. * k) / step).max(1.) as usize).min(length + usize::from(hint)).min(14);
        let max = length.saturating_sub(count);
        let old_scroll = self.preferences.choice_scroll.take().filter(|s| s.kind == kind && s.max == max && s.count == count);
        let start = old_scroll.map_or_else(|| selected.saturating_sub(count / 2), |s| s.start.min(selected).max((selected + 1).saturating_sub(count))).min(max);
        let h = step * count as f32 + 8. * k + head;
        let upwards = if fonts.is_some() { above > below } else { below < h + 8. * k };
        let y = if upwards { (a.y - h - 4. * k).max(4. * k) } else { a.bottom() + 4. * k };
        let bottom_search = fonts.is_some() && upwards;
        let rows_y = y + if bottom_search { 0. } else { head } + 4. * k;
        let desired = if model || fonts.is_some() {
            308. * k
        } else if kind == Select::LimitPolicy {
            options.iter().map(|option| ui.measure(option, Style::Control) + 46. * k).fold(0., f32::max)
        } else {
            0.
        };
        let w = a.w.max(desired).min((self.size.w - 8. * k).max(k));
        let b = Rect::new((a.right() - w).max(4. * k), y, w, h);
        ui.gfx.dl.shadow(b, p.shadow, 8. * k, 10. * k);
        ui.gfx.dl.round_rect(b, p.raised, 8. * k);
        ui.gfx.dl.outline(b, p.outline, 8. * k, k);
        if fonts.is_some() {
            let title = ui.say("Search installed fonts", "Найти установленный шрифт");
            let top = if bottom_search { b.bottom() - head + 2. * k } else { b.y + 6. * k };
            let r = Rect::new(b.x + 6. * k, top, w - 12. * k, head - 8. * k);
            ui.gfx.dl.round_rect(r, p.input, 6. * k);
            ui.gfx.dl.outline(r, p.focus, 6. * k, k);
            *ime = pop.editor.draw(ui, r.inset(9. * k, 5. * k), true, title);
            if let Some(node) = sf.put(r, A::Field(Field::Dialog(pop.field)), Role::Edit, title) {
                pop.editor.describe(node, usize::MAX);
            }
            if hint && length < count {
                let message = if self.preferences.font_request.is_some() {
                    ui.say("Loading fonts…", "Загрузка шрифтов…")
                } else if self.preferences.font_names.is_empty() {
                    ui.say("No fonts loaded. Reopen to retry.", "Шрифты не загружены. Откройте ещё раз.")
                } else {
                    ui.say("No matching fonts", "Шрифты не найдены")
                };
                let line = Rect::new(b.x + 12. * k, rows_y + step * length as f32, w - 24. * k, step);
                ui.label(line, message, Style::Caption, p.secondary);
                sf.put(line, A::Disabled, Role::Text, message);
            }
        } else if model {
            let title = ui.say("Model selection", "Выбор модели");
            let r = Rect::new(b.x + 12. * k, b.y + 3. * k, w - 24. * k, head);
            ui.label(r, title, Style::Strong, p.text);
            sf.put(r, A::Disabled, Role::Heading, title);
        }
        let gutter = if max > 0 { 14. * k } else { 0. };
        if max > 0 {
            let track = Rect::new(b.right() - gutter - 2. * k, rows_y, gutter, step * count as f32);
            let height = (track.h * count as f32 / length as f32).max(22. * k).min(track.h);
            let top = track.y + start as f32 / max as f32 * (track.h - height);
            let hot = ui.hovered(track) || matches!(self.capture, Some(Capture::ChoiceScroll(_)));
            let width = if hot { 6. * k } else { 4. * k };
            let thumb = Rect::new(track.x + (track.w - width) * 0.5, top, width, height);
            ui.gfx.dl.round_rect(thumb, if hot { p.secondary } else { p.outline }, width * 0.5);
            sf.put(track, A::Disabled, Role::Pane, ui.say("Scroll list", "Прокрутить список"));
            self.preferences.choice_scroll = Some(ChoiceScroll { kind, track, thumb, step, start, count, max, fractional: old_scroll.map_or(0., |s| s.fractional) });
        }
        let option = |i: usize| if let Some(search) = fonts { search.matches[i].checked_sub(1).map_or(default, |n| self.preferences.font_names[n].as_str()) } else { options[i] };
        for i in start..(start + count).min(length) {
            let value = option(i);
            let row = Rect::new(b.x + 4. * k, rows_y + step * (i - start) as f32, (b.w - 8. * k - gutter).max(k), step);
            if i == selected {
                ui.gfx.dl.round_rect(row, p.selected, 5. * k)
            } else if let Some(color) = sf.feedback.hover(ui, row, ui.hovered(row)) {
                ui.gfx.dl.round_rect(row, color, 5. * k)
            }
            let mut label = row.inset(8. * k, 0.);
            if kind == Select::Accent {
                let c = match (i, p.dark) {
                    (1, true) => 0x81B8EE,
                    (1, false) => 0x2267A7,
                    (2, true) => 0x74C9B2,
                    (2, false) => 0x20765B,
                    (3, true) => 0xBCABEF,
                    (3, false) => 0x7254AE,
                    (_, true) => 0xDC946F,
                    _ => 0xB0603B,
                };
                ui.gfx.dl.circle(Rect::new(label.x, row.y + step / 2. - 6. * k, 12. * k, 12. * k), Color::rgb(c));
                label.x += 22. * k;
                label.w -= 22. * k;
            }
            label.w -= 20. * k;
            ui.label(label, value, Style::Control, p.text);
            if i == index {
                ui.gfx.dl.check(Rect::new(row.right() - 21. * k, row.y + step / 2. - 7. * k, 14. * k, 14. * k), p.accent)
            }
            if let Some(n) = sf.put(row, A::Setting(Setting::Pick(kind, i)), Role::MenuItem, value) {
                n.selected = Some(i == selected);
                n.mark = Some(Mark::Choice(i == index));
                if kind == Select::Provider(FieldKind::Access) {
                    if let Some((_, Value::Access(mode))) = self.preferences.choices.get(i) {
                        n.show_help = true;
                        n.help = Some(Lang(ui.russian).permission_help((*mode).into()).into());
                    }
                } else if ui.hovered(row) && ui.measure(value, Style::Control) > label.w {
                    n.show_help = true;
                    n.help = Some(value.to_owned());
                }
                if model && self.preferences.choices.get(i).is_some_and(|(_, v)| matches!(v, Value::Retry(_))) {
                    n.show_help = true;
                    n.help = Some(ui.say("Check again", "Проверить снова").into());
                }
            }
        }
    }
}

fn draw_combo<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, value: &str) {
    let (k, p) = (ui.scale, ui.palette);
    ui.gfx.dl.round_rect(r, if ui.hovered(r) { p.selected } else { p.input }, 6. * k);
    ui.gfx.dl.outline(r, p.outline, 6. * k, k);
    ui.label(Rect::new(r.x + 11. * k, r.y, r.w - 37. * k, r.h), value, Style::Control, p.text);
    ui.gfx.dl.chevron((r.right() - 16. * k, r.y + r.h / 2.), 8. * k, 90., 1.4 * k, p.secondary)
}

#[allow(clippy::too_many_arguments)]
fn draw_card<B: TextBackend>(ui: &mut Ui<'_, B>, sf: &mut Surface, row: Rect, card: &Card<'_>, item: &Item, cursor: Cursor, v: &Settings, text: &mut availability::ProviderText, clip: Rect) -> Rect {
    let (k, p) = (ui.scale, ui.palette);
    let active = cursor != Cursor::Away;
    if matches!(item.decor, Decor::Heading) {
        ui.label(row, &item.name, Style::Heading(3), p.text);
        sf.put(row, A::Disabled, Role::Heading, &item.name);
        return row;
    }
    let enabled = item.action != A::Disabled && !(matches!(item.action, A::Check(_)) && item.name == Lang(ui.russian).t(L::Checking));
    let hovered = enabled && ui.hovered(row);
    let mut at = row.inset(16. * k, 0.);
    if item.name == "Syntra" && !enabled {
        let size = card.control;
        let icon = if card.stack { Rect::new((row.x + (row.w - size) * 0.5).round(), row.y + 12. * k, size, size) } else { Rect::new(at.x, (row.y + (row.h - size) / 2.).round(), size, size) };
        paint::brand(ui, icon);
        if !card.stack {
            at.x += size + 20. * k;
            at.w -= size + 20. * k;
        }
        let head = ui.line_height(Style::Heading(2));
        let sub = ui.line_height(Style::Caption);
        let line = ui.line_height(Style::Control);
        let h = head + sub + 12. * k + line * card.hint.len() as f32;
        let mut y = if card.stack { icon.bottom() + 8. * k } else { (row.y + (row.h - h) * 0.5).round() };
        let mut label = |ui: &mut Ui<'_, B>, s: &str, style, color, height| {
            let bounds = Rect::new(at.x, y, at.w, height);
            if card.stack {
                center(ui, bounds, s, style, color)
            } else {
                ui.label(bounds, s, style, color);
            }
            y += height;
        };
        label(ui, &item.name, Style::Heading(2), p.text, head);
        label(ui, env!("CARGO_PKG_VERSION"), Style::Caption, p.secondary, sub + 12. * k);
        for text in &card.hint {
            label(ui, text, Style::Control, p.secondary, line);
        }
        if let Some(node) = sf.put(row, A::Disabled, Role::Text, &item.name) {
            node.value.clone_from(&item.value);
        }
        return row;
    }
    let inset = item.indent as f32 * 14. * k + if matches!(item.decor, Decor::ProviderStatus(_)) { 16. * k } else { 0. };
    at.x += inset;
    at.w -= inset;
    let height = 32. * k * ui.text_scale.max(1.);
    if matches!(item.action, A::Setting(Setting::ConfirmInstall | Setting::DismissInstall | Setting::CancelInstall(..))) {
        let area = Rect::new(at.right() - card.control.min(at.w), row.y + (row.h - height) * 0.5, card.control.min(at.w), height);
        let tone = if matches!(item.action, A::Setting(Setting::ConfirmInstall)) { paint::ButtonTone::Primary } else { paint::ButtonTone::Secondary };
        paint::dialog_button(ui, area, &item.name, tone, active);
        sf.put(area, item.action.clone(), Role::MenuItem, &item.name);
        return area;
    }
    let mut button = if card.stack { Rect::new(at.x, row.bottom() - 10. * k - height, at.w, height) } else { Rect::new(at.right() - card.control, row.y + (row.h - height) / 2., card.control, height) };
    let width = if card.stack || card.control == 0. { at.w } else { button.x - at.x - 18. * k };
    let text_h = if card.stack { button.y - row.y - 5. * k } else { row.h };
    let heading = ui.line_height(Style::Control);
    let sub = ui.line_height(fonts::preview_style(item));
    let mut y = row.y + (text_h - heading * card.name.len() as f32 - sub * card.hint.len() as f32) * 0.5;
    ui.gfx.dl.round_rect(row, if p.dark { p.sidebar } else { p.input }, 7. * k);
    if let Some(color) = sf.feedback.hover(ui, row, hovered) {
        ui.gfx.dl.round_rect(row, color, 7. * k);
    }
    if let Decor::ProviderStatus(ready) = item.decor {
        let spot = Rect::new(at.x - 16. * k, row.y + row.h * 0.5 - 4. * k, 8. * k, 8. * k);
        ui.gfx.dl.circle(spot, if ready { p.accent } else { p.secondary });
    }
    if active && enabled {
        let (color, width) = if cursor == Cursor::Keyboard { (p.focus, 1.5 * k) } else { (p.outline, k) };
        ui.gfx.dl.outline(row, color, 7. * k, width);
    }
    for label in &card.name {
        ui.label(Rect::new(at.x, y, width, heading), label, Style::Control, p.text);
        y += heading;
    }
    if matches!(item.decor, Decor::InstallCommand) {
        text.draw(ui, Rect::new(at.x, y, width, sub), clip, &item.detail, &card.hint, Style::Code);
    }
    for hint in &card.hint {
        ui.label(Rect::new(at.x, y, width, sub), hint, fonts::preview_style(item), p.secondary);
        y += sub;
    }
    let value = if matches!(item.action, A::Connect(_) | A::Check(_)) { &item.name } else { item.value.as_deref().unwrap_or_default() };
    let slider = matches!(item.action, A::Setting(Setting::Slider(_)));
    if !slider {
        let hit = if matches!(item.decor, Decor::InstallCommand) { button } else { row };
        if let Some(n) = sf.put(hit, if enabled { item.action.clone() } else { A::Disabled }, if enabled { Role::MenuItem } else { Role::Text }, &item.name) {
            n.selected = Some(active);
            n.mark = item.checked.map(Mark::Toggle);
            n.value.clone_from(&item.value);
            if !item.detail.is_empty() {
                n.help = Some(item.detail.clone());
            }
            if hovered
                && item.checked.is_none()
                && !value.is_empty()
                && ui.measure(value, Style::Control)
                    > button.w
                        - if matches!(item.action, A::Setting(Setting::Inspect(_) | Setting::InspectHost(_, _))) {
                            56.
                        } else if matches!(item.action, A::Setting(Setting::Menu(_))) {
                            37.
                        } else {
                            12.
                        } * k
            {
                n.help = Some(value.to_owned());
                n.show_help = true;
            }
        }
    }
    let first = ui.gfx.dl.instances.len();
    if matches!(item.decor, Decor::InstallRadio) {
        let ring = Rect::new(button.x + (button.w - 16. * k) * 0.5, button.y + (button.h - 16. * k) * 0.5, 16. * k, 16. * k);
        ui.gfx.dl.outline(ring, if item.checked == Some(true) { p.accent } else { p.secondary }, 8. * k, k);
        if item.checked == Some(true) {
            ui.gfx.dl.circle(ring.inset(4. * k, 4. * k), p.accent);
        }
    } else if matches!(item.action, A::Setting(Setting::ConfirmInstall) | A::ConfigureProvider(_, true)) {
        paint::dialog_button(ui, button, value, paint::ButtonTone::Primary, active);
    } else if let Some(on) = item.checked {
        let position = if let A::Setting(key) = item.action { sf.feedback.switch(ui, key, on) } else { f32::from(on) };
        paint::toggle(ui, button, position);
    } else if let A::Setting(Setting::Slider(kind)) = item.action {
        let val = (55. * k * ui.text_scale.max(1.)).min(button.w * 0.4);
        let hit = Rect::new(button.x + 7. * k, button.y, (button.w - val - 18. * k).max(1.), height);
        let cy = hit.y + height / 2.;
        let sl = Rect::new(hit.x, cy - 2. * k, hit.w, 4. * k);
        let active = Rect::new(sl.x, sl.y, sl.w * kind.ratio(v), sl.h);
        ui.gfx.dl.round_rect(sl, p.track, 2. * k);
        ui.gfx.dl.round_rect(active, p.accent, 2. * k);
        ui.gfx.dl.circle(Rect::new(active.right() - 7. * k, cy - 7. * k, 14. * k, 14. * k), p.accent);
        center(ui, Rect::new(button.right() - val, button.y, val, height), value, Style::Control, p.text);
        if let Some(n) = sf.put(hit, item.action.clone(), Role::MenuItem, &item.name) {
            n.value.clone_from(&item.value);
            n.help = Some(format!("← {} · → {}", ui.say("decrease", "меньше"), ui.say("increase", "больше")));
            n.show_help = true;
        }
    } else if let A::Setting(Setting::Inspect(provider) | Setting::InspectHost(provider, _)) = item.action {
        let l = Lang(ui.russian);
        let ready = value == l.t(L::Ready) || value.strip_prefix(l.t(L::Ready)).is_some_and(|s| s.starts_with(" · "));
        let failed = [L::CheckFailed, L::Foreign, L::HostUnavailable].iter().any(|&key| value == l.t(key));
        let waiting = [L::Checking, L::Connecting].iter().any(|&key| value == l.t(key));
        let tone = if !v.enabled(provider) {
            p.secondary
        } else if ready {
            p.green
        } else if failed {
            p.red
        } else if waiting {
            p.blue
        } else {
            p.amber
        };
        ui.gfx.dl.round_rect(button, if hovered { p.selected } else { p.input }, 6. * k);
        ui.gfx.dl.outline(button, if active { p.focus } else { p.outline }, 6. * k, k);
        let cy = button.y + 0.5 * button.h;
        let icon = Rect::new(button.x + 10. * k, cy - 7. * k, 14. * k, 14. * k);
        if ready {
            ui.gfx.dl.check(icon, tone);
        } else if !v.enabled(provider) || waiting {
            center(ui, icon, if waiting { "…" } else { "+" }, Style::Control, tone);
        } else {
            center(ui, icon, "!", Style::Strong, tone);
        }
        ui.label(Rect::new(button.x + 32. * k, button.y, (button.w - 56. * k).max(k), button.h), value, Style::Control, p.text);
        ui.gfx.dl.chevron((button.right() - 13. * k, cy), 7. * k, 0., 1.4 * k, p.secondary);
    } else if matches!(item.action, A::Setting(Setting::Menu(_))) {
        draw_combo(ui, button, value);
    } else if matches!(item.action, A::Check(_) | A::Connect(_)) || !enabled && value == Lang(ui.russian).t(L::Checking) {
        paint::dialog_button(ui, button, value, if enabled { paint::ButtonTone::Primary } else { paint::ButtonTone::Busy }, active);
    } else if !value.is_empty() {
        if let A::Setting(Setting::Bind(id)) = item.action {
            let reset = Rect::new(button.right() - 32. * k, button.y, 32. * k, button.h);
            sf.button(ui, reset, A::Setting(Setting::Reset(id)), ui.say("Reset shortcut", "Сбросить сочетание"), "↺");
            button.w -= 38. * k;
        }
        if enabled {
            ui.gfx.dl.round_rect(button, if hovered { p.selected } else { p.input }, 6. * k);
            ui.gfx.dl.outline(button, p.outline, 6. * k, k);
        }
        center(ui, button.inset(6. * k, 0.), value, Style::Control, if enabled { p.text } else { p.secondary });
    }
    if !enabled && item.indent > 0 {
        ui.gfx.dl.fade(first, 0.5);
    }
    button
}
