use super::*;

pub(super) struct EditMenu {
    id: u64,
    field: Field,
    at: Rect,
    selected: usize,
}

impl App {
    pub(super) fn edit_items(&self, field: Field) -> Vec<Item> {
        let l = self.lang();
        [(L::Undo, 'z'), (L::Redo, 'y'), (L::Cut, 'x'), (L::Copy, 'c'), (L::Paste, 'v'), (L::All, 'a')]
            .into_iter()
            .map(|(label, key)| {
                let enabled = match field {
                    Field::Composer(id) => self.chats.get(&id).is_some_and(|c| c.editor.can_edit(key)),
                    Field::Question(id, block, i) => self.chats.get(&id).and_then(|c| c.questions.input(block, i)).is_some_and(|e| e.can_edit(key)),
                    Field::Queue(id, generation) => self.chats.get(&id).is_some_and(|c| c.outbox.can_edit(generation, key)),
                    Field::AutoCompact(id, generation) => self.chats.get(&id).and_then(|c| c.claude_field(generation)).is_some_and(|e| e.can_edit(key)),
                    Field::Side(id) => self.sides.get(&id).is_some_and(|s| s.visible && s.editor.can_edit(key)),
                    Field::Dialog(id) if self.importing.owns(id) => self.importing.input(id).can_edit(key),
                    Field::Dialog(id) => self.popup.as_ref().is_some_and(|p| p.field == id && p.editor.can_edit(key)),
                };
                Item::new(l.t(label), if enabled { Action::Edit(field, Key::Char(key)) } else { Action::Disabled })
            })
            .collect()
    }

    pub(super) fn open_edit_menu(&mut self, field: Field, at: Rect) {
        self.focus_field(field);
        let selected = self.edit_items(field).iter().position(|item| item.action != Action::Disabled).unwrap_or_default();
        self.hover = None;
        self.hover_id = None;
        self.edit_menu = Some(EditMenu { id: token(), field, at, selected });
    }

    fn edit_menu_open(&self) -> bool {
        self.edit_menu.as_ref().is_some_and(|menu| self.popup.as_ref().is_some_and(|p| Field::Dialog(p.field) == menu.field) || self.import_active() && self.importing.field() == Some(menu.field))
    }

    pub(super) fn edit_menu_choice(&self) -> Option<Action> {
        let menu = self.edit_menu.as_ref().filter(|_| self.edit_menu_open())?;
        self.edit_items(menu.field).get(menu.selected).map(|item| item.action.clone())
    }

    pub(super) fn edit_menu_event(&mut self, event: &Event, cx: &mut dyn WindowCx) -> bool {
        if !self.edit_menu_open() {
            self.edit_menu = None;
            return false;
        }
        let Some(mut menu) = self.edit_menu.take() else { return false };
        let items = self.edit_items(menu.field);
        let mut chosen = None;
        match *event {
            Event::MouseMove { x, y, .. } => {
                self.pointer = Some((x, y));
                let hit = self.surface.at(x, y);
                cx.set_cursor(hit.as_ref().map_or(CursorIcon::Default, |hit| hit.2));
                if let Some(index) = hit.and_then(|hit| items.iter().position(|item| item.action != Action::Disabled && item.action == hit.0)) {
                    menu.selected = index;
                }
                self.edit_menu = Some(menu);
                return true;
            }
            Event::MouseDown { button: MouseButton::Back | MouseButton::Forward | MouseButton::Middle, .. } => {
                self.edit_menu = Some(menu);
                return true;
            }
            Event::MouseDown { x, y, button, .. } => {
                self.pointer = Some((x, y));
                if button == MouseButton::Right && self.surface.at(x, y).is_some_and(|hit| hit.1 != self.size && items.iter().any(|item| item.action == hit.0)) {
                    self.edit_menu = Some(menu);
                    return true;
                }
                chosen = self.surface.at(x, y).map(|hit| hit.0).filter(|action| *action != Action::Disabled && items.iter().any(|item| item.action == *action));
            }
            Event::Key { key: Key::Escape, pressed: true, .. } => {}
            Event::Key { key: key @ (Key::Up | Key::Down | Key::Tab), mods, pressed: true, .. } => {
                let back = key == Key::Up || key == Key::Tab && mods.shift;
                let count = items.len();
                let step = |index: usize| (index + if back { count - 1 } else { 1 }) % count;
                let mut next = step(menu.selected);
                while next != menu.selected && items[next].action == Action::Disabled {
                    next = step(next);
                }
                menu.selected = next;
                self.edit_menu = Some(menu);
                return true;
            }
            Event::Key { key: Key::Enter | Key::Space, pressed: true, repeat, .. } => {
                if repeat {
                    self.edit_menu = Some(menu);
                    return true;
                }
                chosen = items.get(menu.selected).map(|item| item.action.clone());
            }
            Event::Key { pressed: true, .. } | Event::Text(_) | Event::Wheel { .. } | Event::A11yInvoke(_) | Event::Focus(false) | Event::Visible(false) | Event::Resized { .. } | Event::ScaleChanged(_) => return false,
            _ => {
                self.edit_menu = Some(menu);
                return false;
            }
        }
        if let Some(action) = chosen {
            self.run(action, Rect::default(), cx);
        }
        true
    }

    pub(super) fn draw_edit_menu<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        if !self.edit_menu_open() {
            self.edit_menu = None;
            return;
        }
        let Some(menu) = &self.edit_menu else { return };
        let items = self.edit_items(menu.field);
        let (k, p) = (ui.scale, ui.palette);
        let line = (30. * k).max(ui.line_height(Style::Control) + 8. * k);
        let width = (200. * k * ui.text_scale.max(1.)).min((self.size.w - 12. * k).max(1.));
        let height = line * items.len() as f32 + 12. * k;
        let x = menu.at.x.min(self.size.w - width - 6. * k).max(6. * k);
        let y = menu.at.y.min(self.size.h - height - 6. * k).max(36. * k);
        let area = Rect::new(x, y, width, height);
        let name = self.lang().t(L::Context);
        let (parent, region) = (self.surface.parent, self.surface.region);
        let surface = &mut self.surface;
        surface.hits.set_layer(4);
        surface.group(Role::Menu, name, area, Region::Menu, menu.id);
        surface.put(self.size, Action::Disabled, Role::Pane, name);
        ui.gfx.dl.shadow(area, p.shadow, 12. * k, 16. * k);
        ui.gfx.dl.round_rect(area, p.input, 12. * k);
        ui.gfx.dl.outline(area, p.border, 12. * k, k);
        for (i, item) in items.into_iter().enumerate() {
            let row = Rect::new(area.x + 6. * k, area.y + 6. * k + i as f32 * line, area.w - 12. * k, line);
            let enabled = item.action != Action::Disabled;
            let selected = enabled && i == menu.selected;
            if selected {
                ui.gfx.dl.round_rect(row, if ui.hovered(row) { p.pressed } else { p.hover }, 6. * k);
            }
            ui.label(row.inset(12. * k, 0.), &item.name, Style::Control, if enabled { p.text } else { p.secondary });
            if let Some(node) = surface.put(row, item.action, if enabled { Role::MenuItem } else { Role::Text }, &item.name) {
                node.selected = Some(selected);
            }
        }
        (surface.parent, surface.region) = (parent, region);
    }
}
