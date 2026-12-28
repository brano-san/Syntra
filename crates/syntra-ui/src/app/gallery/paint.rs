use super::*;
use crate::app::paint::center;

const PANEL: Color = Color::rgb(0x282a30);
const HOVER: Color = Color::rgb(0x41444d);
const TEXT: Color = Color::rgb(0xf0f1f3);
const MUTED: Color = Color::rgb(0x878a92);

impl Viewer {
    fn button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, tree: &mut Tree, a: Control, r: Rect, enabled: bool) {
        let k = ui.scale;
        let x = r.x + r.w * 0.5;
        let y = r.y + r.h * 0.5;
        let hovered = ui.hovered(r) && enabled;
        let color = if enabled { TEXT } else { MUTED };
        let round = matches!(a, Control::Save | Control::More | Control::Close | Control::Previous | Control::Next);
        let radius = if round { r.w * 0.5 } else { 6. * k };
        if round || hovered {
            ui.gfx.dl.round_rect(r, if hovered { HOVER } else { PANEL }, radius);
        }
        let label = match a {
            Control::Previous => ui.say("Previous image", "Предыдущее изображение"),
            Control::Next => ui.say("Next image", "Следующее изображение"),
            Control::More => ui.say("More actions", "Другие действия"),
            Control::Close => ui.say("Close", "Закрыть"),
            Control::Save => ui.say("Save as…", "Сохранить как…"),
            Control::Minus => ui.say("Zoom out", "Уменьшить"),
            Control::Plus => ui.say("Zoom in", "Увеличить"),
            Control::Fit => ui.say("Fit", "Вписать"),
            Control::Actual => ui.say("Actual size", "Исходный размер"),
            Control::Open => ui.say("Open", "Открыть"),
            Control::Reveal => ui.say("Show in folder", "Показать в папке"),
            Control::Copy => ui.say("Copy image", "Копировать изображение"),
        };
        let point = |dx: f32, dy: f32| (x + dx * k, y + dy * k);
        let stroke = 1.65 * k;
        match a {
            Control::Previous | Control::Next => ui.gfx.dl.chevron((x, y), 12. * k, if a == Control::Previous { 180. } else { 0. }, stroke, color),
            Control::Close => {
                ui.gfx.dl.polyline(&[point(-5., -5.), point(5., 5.)], stroke, color);
                ui.gfx.dl.polyline(&[point(5., -5.), point(-5., 5.)], stroke, color)
            }
            Control::Save => {
                ui.gfx.dl.polyline(&[point(0., -7.), point(0., 3.)], stroke, color);
                ui.gfx.dl.polyline(&[point(-4., -1.), point(0., 3.), point(4., -1.)], stroke, color);
                ui.gfx.dl.polyline(&[point(-7., 3.), point(-7., 7.), point(7., 7.), point(7., 3.)], stroke, color);
            }
            Control::More => {
                for dx in [-5., 0., 5.] {
                    let (x, y) = point(dx - 1.25, -1.25);
                    ui.gfx.dl.circle(Rect::new(x, y, 2.5 * k, 2.5 * k), color);
                }
            }
            Control::Minus | Control::Plus => {
                use crate::transcript::icons::Glyph;
                let glyph = if a == Control::Minus { Glyph::ZoomOut } else { Glyph::ZoomIn };
                glyph.draw(ui, r, color, false);
            }
            Control::Fit | Control::Actual => {
                let active = if a == Control::Fit { self.zoom.is_none() } else { self.zoom == Some(1.) };
                if active {
                    ui.gfx.dl.round_rect(r, HOVER, 8. * k);
                }
                center(ui, r, if a == Control::Fit { label } else { "1:1" }, Style::Control, color);
            }
            _ => {
                ui.label(r.inset(10. * k, 0.), label, Style::Control, color);
            }
        }
        let id = self.control_id(a);
        let mut node = Node::new(id, Some(self.id), Role::Button, label, r);
        node.focusable = enabled;
        node.enabled = enabled;
        tree.nodes.push(node);
        self.controls.push((a, r, enabled));
        if self.focus == Some(a) && enabled {
            tree.focus = Some(id);
            ui.gfx.dl.outline(r, TEXT, radius, k);
        }
    }

    fn draw<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, tree: &mut Tree, bounds: Rect) {
        self.controls.clear();
        self.bar = Rect::default();
        let k = ui.scale;
        let many = self.entries.len() > 1;
        let pad = (56. * k).min(bounds.w * 0.2);
        let top = (82. * k).min(bounds.h * 0.28);
        let bottom = top;
        self.body = Rect::new(pad, top, (bounds.w - 2. * pad).max(1.), (bounds.h - top - bottom).max(1.));
        self.layout();
        let label = ui.say("Image viewer", "Просмотр изображений");
        tree.nodes.push(Node::new(self.id, Some(1), Role::Dialog, label, bounds));
        tree.focus = Some(self.id);
        let ready = self.original.is_some();
        let first = ui.gfx.dl.instances.len();
        if ready && ui.gfx.image(self.key, self.rect) {
            let name = self
                .picture()
                .and_then(|pic| match &pic.source {
                    ImageSource::Path(p) | ImageSource::Stored { path: Some(p), .. } => Some(resources::filename(p)),
                    _ => None,
                })
                .unwrap_or(label);
            tree.nodes.push(Node::new(self.key, Some(self.id), Role::Image, name, overlap(self.rect, self.body)));
        } else if let Some(error) = &self.error {
            let title = ui.say("Cannot display this image", "Не удалось показать изображение");
            let reason = Lang(ui.russian).image_reason(error);
            let msg = format!("{title}. {reason}");
            resources::preview_message(ui, self.body, &msg, TEXT);
            tree.nodes.push(Node::new(self.key, Some(self.id), Role::Status, msg, self.body));
        } else {
            let msg = ui.say("Loading…", "Загрузка…");
            center(ui, self.body, msg, Style::Control, TEXT);
            tree.nodes.push(Node::new(self.key, Some(self.id), Role::Status, msg, self.body));
        }
        ui.gfx.dl.confine(first, self.body);
        for (index, control) in [Control::Close, Control::Save, Control::More].into_iter().enumerate() {
            let r = Rect::new(bounds.w - (52. + 44. * index as f32) * k, 40. * k, 36. * k, 36. * k);
            self.button(ui, tree, control, r, ready || control == Control::Close)
        }
        if many {
            let y = (bounds.h - 40. * k) * 0.5;
            self.button(ui, tree, Control::Previous, Rect::new(8. * k, y, 40. * k, 40. * k), self.position > 0);
            self.button(ui, tree, Control::Next, Rect::new(bounds.w - 48. * k, y, 40. * k, 40. * k), self.position + 1 < self.entries.len());
            let caption = format!("{} / {}", self.position + 1, self.entries.len());
            let r = Rect::new(20. * k, 40. * k, (bounds.w - 175. * k).max(1.), 36. * k);
            ui.label(r, &caption, Style::Control, TEXT);
            tree.nodes.push(Node::new(self.id ^ (1u64 << 61), Some(self.id), Role::Status, caption, r));
        }
        if ready {
            let fit = ui.say("Fit", "Вписать");
            let fw = ui.measure(fit, Style::Control) + 20. * k;
            let unit = (bounds.w - 16. * k).min(188. * k + fw) / (188. + fw / k);
            let width = unit * (188. + fw / k);
            let shell = Rect::new((bounds.w - width) * 0.5, bounds.h - 60. * k, width, 42. * k);
            self.bar = shell;
            ui.gfx.dl.round_rect(shell, PANEL, 21. * k);
            let row = |dx: f32, w: f32| Rect::new(shell.x + dx * unit, shell.y + 5. * k, w * unit, 32. * k);
            self.button(ui, tree, Control::Minus, row(5., 32.), self.scale() > self.fit().min(0.1));
            let percent = format!("{:.0}%", self.scale() * 100.);
            center(ui, row(37., 54.), &percent, Style::Control, TEXT);
            tree.nodes.push(Node::new(self.id ^ (1u64 << 61) ^ 1, Some(self.id), Role::Status, percent, row(37., 54.)));
            self.button(ui, tree, Control::Plus, row(91., 32.), self.scale() < 16.);
            ui.gfx.dl.rect(row(128., 1.).inset(0., 6. * k), HOVER);
            self.button(ui, tree, Control::Fit, row(136., fw / k), true);
            self.button(ui, tree, Control::Actual, row(138. + fw / k, 42.), true);
        }
        if self.menu {
            let file = self.picture().is_some_and(|p| matches!(p.source, ImageSource::Path(_)));
            let width = (ui.measure(ui.say("Copy image", "Копировать изображение"), Style::Control) + 36. * k).max(188. * k).min(bounds.w - 16. * k);
            let h = 34. * k;
            let r = Rect::new(bounds.w - width - 16. * k, 82. * k, width, h * if file { 3. } else { 1. } + 8. * k);
            ui.gfx.dl.shadow(r, Color::rgba(0x00000080), 10. * k, 10. * k);
            ui.gfx.dl.round_rect(r, PANEL, 10. * k);
            for (i, control) in [Control::Copy, Control::Open, Control::Reveal].into_iter().take(if file { 3 } else { 1 }).enumerate() {
                self.button(ui, tree, control, Rect::new(r.x + 4. * k, r.y + 4. * k + i as f32 * h, r.w - 8. * k, h), ready)
            }
        }
    }
}

impl App {
    pub(in crate::app) fn draw_gallery<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, maximized: bool) {
        let Some(v) = &mut self.gallery.viewer else { return };
        let tree = &mut self.surface.tree;
        let windows = self.surface.actions.iter().filter_map(|(id, action, _)| matches!(action, Action::Window(_)).then_some(*id)).collect::<Vec<_>>();
        tree.nodes.retain(|n| n.id == 1 || windows.contains(&n.id));
        ui.gfx.dl.rect(self.size, Color::rgba(0x06080ceb));
        for (i, label) in ["×", if maximized { "❐" } else { "□" }, "−"].into_iter().enumerate() {
            let r = Rect::new(self.size.w - 46. * (i as f32 + 1.) * ui.scale, 0., 46. * ui.scale, 36. * ui.scale);
            if ui.hovered(r) {
                ui.gfx.dl.rect(r, HOVER);
            }
            center(ui, r, label, Style::Control, TEXT);
        }
        v.draw(ui, tree, self.size);
    }
}
