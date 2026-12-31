use super::*;

#[derive(Default)]
pub(in crate::app) struct Strip {
    height: Tween,
    tiles: Vec<Tile>,
    initialized: bool,
}

struct Tile {
    source: TargetPath,
    index: Option<usize>,
    image: bool,
    presence: Tween,
}

impl Strip {
    pub(super) fn height<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, files: &[Attachment]) -> f32 {
        let target = if files.is_empty() {
            0.
        } else if files.iter().any(|a| a.image) {
            60.
        } else {
            44.
        };
        let height = self.height.step(ui, target, 180, self.initialized);
        self.initialized = true;
        if height == 0. && files.is_empty() {
            self.tiles.clear();
        }
        height * ui.scale
    }

    fn sync(&mut self, files: &[Attachment]) {
        for tile in &mut self.tiles {
            tile.index = None;
        }
        let mut start = 0;
        for (i, a) in files.iter().enumerate() {
            if let Some(offset) = self.tiles[start..].iter().position(|t| t.source == a.source && t.image == a.image) {
                start += offset;
                self.tiles[start].index = Some(i);
            } else {
                self.tiles.insert(start, Tile { source: a.source.clone(), index: Some(i), image: a.image, presence: Tween::default() });
            }
            start += 1;
        }
        if self.tiles.len() > 128 {
            self.tiles.retain(|tile| tile.index.is_some());
        }
    }
}

pub(super) struct Renderer<'a> {
    pub surface: &'a mut Surface,
    pub thumbnails: &'a mut HashMap<TargetPath, u64>,
    pub info: &'a [doc::ImageInfo],
    pub effects: &'a mut Vec<Effect>,
}

impl Renderer<'_> {
    pub(super) fn draw<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, strip: &mut Strip, draft: &Draft, id: SessionId, input: Rect, height: f32) {
        let (p, k, l) = (ui.palette, ui.scale, Lang(ui.russian));
        let files = &draft.attachments;
        let available = (input.w / k - 20.).max(1.);
        let width = |image| if image { 94. } else { 156. };
        let mut total = 0.;
        let mut visible = 0;
        for a in files {
            if total + width(a.image) > available && visible > 0 {
                break;
            }
            total += width(a.image);
            visible += 1;
        }
        if visible < files.len() && total + 54. > available {
            visible = visible.saturating_sub(1).max(1);
        }
        let overflow = visible < files.len();
        let limit = (available - if overflow { 54. } else { 0. }).max(1.);
        strip.sync(&files[..visible]);
        let mut x = input.x + 10. * k;
        let first = ui.gfx.dl.instances.len();
        strip.tiles.retain_mut(|tile| {
            let alpha = tile.presence.step(ui, f32::from(tile.index.is_some()), 170, true);
            if alpha == 0. && tile.index.is_none() {
                return false;
            }
            let start = ui.gfx.dl.instances.len();
            let step = width(tile.image).min(limit) * k;
            let h = if tile.image { 46. } else { 32. } * k;
            let r = Rect::new(x, input.y + (height - h) * 0.5, (step - 8. * k).max(1.), h);
            let name = resources::filename(&tile.source.path);
            let mut help = None;
            let remove = if tile.image {
                let key = if let Some(&key) = self.thumbnails.get(&tile.source) {
                    key
                } else {
                    if self.thumbnails.len() >= 256 {
                        self.thumbnails.clear();
                    }
                    let key = token();
                    self.thumbnails.insert(tile.source.clone(), key);
                    self.effects.push(resources::decode(key, &tile.source, 480));
                    key
                };
                let fit = resources::fit(self.info, key, r);
                if let Some(size) = fit {
                    if ui.gfx.image(key, size) {
                        corners(ui, size, p.input);
                        if let Some(i) = tile.index.filter(|_| alpha >= 1.) {
                            self.surface.node(key ^ id.0.rotate_left(20) ^ (i as u64) << 40, Some(self.surface.parent), Role::Image, name, size);
                        }
                    } else {
                        self.thumbnails.remove(&tile.source);
                        ui.wake_in(Duration::ZERO);
                    }
                } else {
                    ui.gfx.dl.round_rect(r, p.track, 6. * k);
                    if let Some(error) = self.info.iter().find(|i| i.key == key).and_then(|i| i.error.as_deref()) {
                        center(ui, r, "!", Style::Strong, p.red);
                        help = Some(l.image_reason(error).into_owned());
                    } else {
                        center(ui, r, "…", Style::Control, p.secondary);
                    }
                }
                let corner = fit.unwrap_or(r);
                let right = (corner.right() + 10. * k).min(r.right() + 4. * k);
                Rect::new(right - 24. * k, (corner.y - 10. * k).max(r.y - 4. * k), 24. * k, 24. * k)
            } else {
                ui.gfx.dl.round_rect(r, if ui.hovered(r) { p.hover } else { p.track }, 6. * k);
                ui.label(Rect::new(r.x + 8. * k, r.y, (r.w - 36. * k).max(1.), r.h), name, Style::Caption, p.text);
                Rect::new(r.right() - 28. * k, r.y, 28. * k, r.h)
            };
            if tile.image {
                let disk = remove.inset(3. * k, 3. * k);
                ui.gfx.dl.circle(disk, if ui.hovered(remove) { p.pressed } else { p.window });
                ui.gfx.dl.ring(disk, p.outline, k);
            }
            let cross = remove.inset((remove.w - 7. * k) * 0.5, (remove.h - 7. * k) * 0.5);
            for (a, b) in [(cross.x, cross.right()), (cross.right(), cross.x)] {
                ui.gfx.dl.polyline(&[(a, cross.y), (b, cross.bottom())], 1.4 * k, p.text);
            }
            if let Some(i) = tile.index.filter(|_| height >= h || !ui.animate) {
                let zone = if tile.image { r } else { Rect { w: (r.w - remove.w).max(1.), ..r } };
                if let Some(node) = self.surface.put(zone, Action::Inspect(id, i, draft.revision), Role::Button, &format!("{} · {name}", l.t(L::Preview))) {
                    node.show_help = true;
                    node.help = Some(help.unwrap_or_else(|| tile.source.path.to_string()));
                }
                self.surface.put(remove, Action::Remove(id, i, draft.revision), Role::Button, &format!("{} · {name}", l.t(L::Remove)));
            }
            ui.gfx.dl.fade(start, alpha);
            x += step * alpha;
            true
        });
        if overflow {
            let r = Rect::new(input.right() - 62. * k, input.y + (height - 32. * k) * 0.5, 52. * k, 32. * k);
            ui.gfx.dl.round_rect(r, p.track, 6. * k);
            self.surface.button(ui, r, Action::Open(Panel::Attachments(id)), &format!("{} · {}", l.t(L::Attachments), files.len()), &format!("+{}", files.len() - visible));
        }
        ui.gfx.dl.confine(first, Rect { h: height, ..input });
    }
}

fn corners<B: TextBackend>(ui: &mut Ui<'_, B>, rect: Rect, background: Color) {
    let radius = (5. * ui.scale).min(rect.w.min(rect.h) * 0.5);
    let first = ui.gfx.dl.instances.len();
    ui.gfx.dl.outline(rect.inset(-radius, -radius), background, radius * 2., radius);
    ui.gfx.dl.confine(first, rect);
}

#[derive(Default)]
pub(in crate::app) struct Preview {
    sizes: VecDeque<(u64, usize)>,
    card: Option<Card>,
    opacity: Tween,
}

struct Card {
    key: u64,
    name: String,
    detail: String,
    anchor: Rect,
    session: SessionId,
}

impl Preview {
    pub(in crate::app) fn record(&mut self, key: u64, bytes: usize) {
        if self.sizes.len() >= 256 {
            self.sizes.pop_front();
        }
        self.sizes.push_back((key, bytes));
    }
}

impl App {
    fn preview_candidate<B: TextBackend>(&self, ui: &mut Ui<'_, B>) -> Option<Card> {
        let focused = self.focused.as_ref().filter(|a| matches!(a, Action::Inspect(..)));
        let action = focused.or(self.hover.as_ref())?;
        let Action::Inspect(id, index, revision) = action else { return None };
        let draft = &self.chats.get(id)?.editor.draft;
        let attachment = draft.attachments.get(*index).filter(|a| a.image && draft.revision == *revision)?;
        let key = *self.thumbnails.get(&attachment.source)?;
        let info = self.image_info.iter().find(|i| i.key == key && i.error.is_none())?;
        let node = self.surface.actions.iter().find(|(_, a, _)| a == action)?.0;
        let anchor = self.surface.tree.nodes.iter().find(|n| n.id == node)?.bounds;
        if focused.is_none() {
            if !ui.hovered(anchor) || self.hover_id != Some(node) {
                return None;
            }
            let delay = Duration::from_millis(330);
            let elapsed = ui.now.saturating_duration_since(self.hover_since);
            if elapsed < delay {
                ui.wake_in(delay - elapsed);
                return None;
            }
        }
        let name = resources::filename(&attachment.source.path).to_owned();
        let format = attachment.media_type.strip_prefix("image/").unwrap_or_default().to_uppercase();
        let mut detail = format!("{} × {}  ·  {format}", info.width, info.height);
        if let Some((_, bytes)) = self.attachment_preview.sizes.iter().rev().find(|(k, _)| *k == key) {
            let (unit, divisor) = if *bytes >= 1 << 20 { (ui.say("MiB", "МиБ"), 1048576.) } else { (ui.say("KiB", "КиБ"), 1024.) };
            detail.push_str(&format!("  ·  {} {unit}", Lang(ui.russian).fixed_decimal(*bytes as f64 / divisor)));
        }
        Some(Card { key, name, detail, anchor, session: *id })
    }

    pub(in crate::app) fn draw_attachment_preview<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) -> bool {
        if self.popup.is_some() || self.capture.is_some() {
            self.attachment_preview.card = None;
            return false;
        }
        let candidate = self.preview_candidate(ui);
        let active = candidate.is_some();
        let preview = &mut self.attachment_preview;
        if let Some(next) = candidate {
            preview.card = Some(next);
        }
        let Some(card) = &preview.card else { return false };
        let alpha = preview.opacity.step(ui, f32::from(active), 130, true);
        if (!active && alpha <= 0.) || !self.chats.get(&card.session).is_some_and(|c| c.editor.draft.attachments.iter().any(|a| self.thumbnails.get(&a.source) == Some(&card.key))) {
            preview.card = None;
            return false;
        }
        let anchor = card.anchor;
        let (p, k) = (ui.palette, ui.scale);
        let above = anchor.y - 18. * k;
        let below = self.size.h - anchor.bottom() - 18. * k;
        let max_width = (self.size.w - 32. * k).min(360. * k);
        let max_height = (above.max(below) - 62. * k).min(230. * k);
        if max_height < 24. * k || max_width < 70. * k {
            return false;
        }
        let Some(mut pic) = resources::fit(&self.image_info, card.key, Rect::new(0., 0., max_width, max_height)) else { return false };
        let w = pic.w.max(232. * k).min(max_width) + 16. * k;
        let h = pic.h + 62. * k;
        let x = (anchor.x + anchor.w * 0.5 - w * 0.5).clamp(8. * k, (self.size.w - w - 8. * k).max(8. * k));
        let y = if above >= below { anchor.y - h - 9. * k } else { anchor.bottom() + 9. * k };
        let r = Rect::new(x, y, w, h);
        pic.x = x + (w - pic.w) * 0.5;
        pic.y = y + 8. * k;
        let start = ui.gfx.dl.instances.len();
        ui.gfx.dl.shadow(r, p.shadow, 10. * k, 14. * k);
        ui.gfx.dl.round_rect(r, p.input, 10. * k);
        ui.gfx.dl.outline(r, p.outline, 10. * k, k);
        ui.gfx.image(card.key, pic);
        corners(ui, pic, p.input);
        let title = Rect::new(x + 10. * k, pic.bottom() + 4. * k, w - 20. * k, 22. * k);
        ui.label(title, &card.name, Style::Control, p.text);
        ui.label(Rect { y: title.bottom(), ..title }, &card.detail, Style::Caption, p.secondary);
        ui.gfx.dl.fade(start, alpha);
        self.surface.node(card.key ^ (1 << 61), Some(1), Role::Status, &format!("{} · {}", card.name, card.detail), r);
        true
    }
}
