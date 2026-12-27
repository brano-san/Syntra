use super::*;
use super::paint::{center, wrap_line};

const PREVIEW_LINE: usize = 4096;

pub(super) fn filename(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if name.get(..37).is_some_and(|s| s.ends_with('-') && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')) {
        &name[37..]
    } else {
        name
    }
}
fn image_path(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ["png", "jpg", "jpeg", "ico", "gif", "webp"].iter().any(|e| ext.eq_ignore_ascii_case(e)))
}
pub(super) fn decode(key: u64, source: &TargetPath, max_side: u32) -> Effect {
    Effect::DecodeImage { key, target: source.target.clone(), base: source.path.to_string(), source: ImageSource::Path(source.path.to_string()), max_side }
}
pub(super) fn fit(images: &[doc::ImageInfo], key: u64, r: Rect) -> Option<Rect> {
    let info = images.iter().find(|i| i.key == key && i.width > 0 && i.height > 0)?;
    let scale = (r.w / info.width as f32).min(r.h / info.height as f32);
    let w = info.width as f32 * scale;
    let h = info.height as f32 * scale;
    Some(Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - h) * 0.5, w, h))
}
pub(super) fn preview_message<B: TextBackend>(ui: &mut Ui<'_, B>, body: Rect, message: &str, color: Color) {
    let line = ui.line_height(Style::Control).max(1.);
    let width = body.w.min(520. * ui.scale).max(1.);
    let mut rows = [""; 16];
    let mut rest = message.trim();
    let mut count = 0;
    while !rest.is_empty() && count < rows.len() {
        (rows[count], rest) = wrap_line(ui, rest, width, Style::Control);
        count += 1;
    }
    let top = body.y + (body.h - line * count as f32).max(0.) * 0.5;
    let first = ui.gfx.dl.instances.len();
    for (i, text) in rows[..count].iter().enumerate() {
        center(ui, Rect::new(body.x, top + i as f32 * line, body.w, line), text, Style::Control, color);
    }
    ui.gfx.dl.confine(first, body);
}

impl App {
    pub(super) fn inspect_attachment(&mut self, session: SessionId, index: usize) {
        let Some(a) = self.chats.get(&session).and_then(|c| c.editor.draft.attachments.get(index)) else { return };
        let source = a.source.clone();
        if a.image || a.media_type.starts_with("text/") {
            self.preview_file(source, None);
        } else {
            self.show(Panel::Link(source.target, ResolvedLink::File { path: source.path.to_string(), line: None, column: None, directory: false, outside: false }), Rect::default());
        }
    }
    fn preview_file(&mut self, source: TargetPath, line: Option<u32>) {
        self.preview_text = None;
        if image_path(&source.path) {
            let picture = GalleryImage { location: ImageLocation { block: BlockId(0), index: 0 }, source: ImageSource::Path(source.path.to_string()), root: source, prefetched: None };
            self.open_gallery(picture, None);
            return;
        }
        let key = token();
        self.effects.push(Effect::OpenResource { target: source.target.clone(), path: source.path.to_string(), line: None, action: OpenAction::Preview(key) });
        self.show(Panel::Preview(key, source, line), Rect::default());
    }
    pub(super) fn resource_entries(&self, target: &Target, link: &ResolvedLink) -> Vec<Item> {
        let l = self.lang();
        let row = |k, a| Item::new(l.t(k), a);
        let mut rows = vec![];
        match link {
            ResolvedLink::Url(url) => {
                rows.push(Item::new(url, Action::Disabled).help(url));
                rows.push(row(L::CopyUrl, Action::CopyLocation));
                rows.push(row(L::Open, Action::Visit));
            }
            ResolvedLink::Missing { path } => {
                rows.push(Item::new(format!("{} · {path}", l.t(L::Missing)), Action::Disabled).help(path));
                rows.push(row(L::CopyPath, Action::CopyLocation));
            }
            ResolvedLink::File { path, line, column, directory, outside } => {
                if *outside {
                    rows.push(row(L::Outside, Action::Disabled))
                }
                let mut name = format!("{} · {}", l.target(target), filename(path));
                for number in [line, column].into_iter().flatten() {
                    name.push_str(&format!(":{number}"))
                }
                rows.push(Item::new(&name, Action::Disabled).help(path));
                rows.push(row(L::CopyPath, Action::CopyLocation));
                if !directory {
                    let label = if let Some(line) = line.filter(|_| !image_path(path)) {
                        if l.0 {
                            format!("Открыть на строке {line}")
                        } else {
                            format!("Open at line {line}")
                        }
                    } else {
                        l.t(L::Preview).into()
                    };
                    rows.push(Item::new(label, Action::Resource(OpenAction::Preview(0))))
                }
                rows.push(row(L::Open, Action::Resource(OpenAction::Open)));
                rows.push(row(L::Reveal, Action::Resource(OpenAction::Reveal)));
                if !directory {
                    rows.push(row(L::SaveAs, Action::Resource(OpenAction::Save)));
                    if image_path(path) {
                        rows.push(row(L::CopyImage, Action::Resource(OpenAction::CopyImage)))
                    }
                }
            }
            ResolvedLink::Blocked { .. } => {}
        }
        rows
    }
    pub(super) fn resource_action(&mut self, a: Action, cx: &mut dyn WindowCx) {
        let anchor = self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == a).map(|h| h.area);
        let Some(Panel::Link(target, link)) = self.popup.take().map(|p| p.kind) else { return };
        match (a, link) {
            (Action::CopyLocation, ResolvedLink::Url(path) | ResolvedLink::File { path, .. } | ResolvedLink::Missing { path }) => {
                self.copy = None;
                self.clipboard = None;
                if cx.set_clipboard_text(&path) {
                    self.copy_source = self.link_source.clone();
                    self.copied = anchor.map(|rect| (rect, Instant::now()));
                    cx.announce(self.lang().t(L::Copied), false)
                } else {
                    self.copied = None;
                    self.error(self.lang().t(L::Clipboard))
                }
            }
            (Action::Visit, ResolvedLink::Url(url)) => self.effects.push(Effect::OpenUrl { url }),
            (Action::Resource(OpenAction::Preview(_)), ResolvedLink::File { path, line, .. }) => self.preview_file(TargetPath { target, path: path.into() }, line),
            (Action::Resource(action), ResolvedLink::File { path, line, .. }) => self.effects.push(Effect::OpenResource { target, path, line, action }),
            _ => {}
        }
    }
    pub(super) fn draw_preview<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, key: u64, source: &TargetPath, line: Option<u32>, scroll: &mut f32, reveal: &mut bool) {
        let k = ui.scale;
        let l = self.lang();
        let p = ui.palette;
        let r = self.size.inset((self.size.w * 0.08).max((self.size.w - 1000. * k) * 0.5), self.size.h * 0.08);
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Dialog, l.t(L::Preview), r, Region::Menu, key);
        sf.put(self.size, Action::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, Action::Disabled, Role::Pane, &source.path);
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 16. * k);
        ui.gfx.dl.round_rect(r, p.input, 12. * k);
        ui.gfx.dl.outline(r, p.border, 12. * k, k);
        ui.label(Rect::new(r.x + 16. * k, r.y, r.w - 60. * k, 42. * k), filename(&source.path), Style::Strong, p.text);
        sf.button(ui, Rect::new(r.right() - 36. * k, r.y + 6. * k, 30. * k, 30. * k), Action::Dismiss, l.t(L::Close), "×");
        let body = Rect::new(r.x + 16. * k, r.y + 44. * k, r.w - 32. * k, r.h - 60. * k);
        let preview = self.preview_text.as_ref().filter(|(id, _)| *id == key).map(|(_, result)| result);
        if let Some(size) = fit(&self.image_info, key, body) {
            if ui.gfx.image(key, size) {
                sf.tree.nodes.push(Node::new(key ^ 1 << 62, Some(key), Role::Image, filename(&source.path), size));
                return;
            }
        } else if let Some(FilePreview::Text { text, truncated }) = preview {
            let h = ui.line_height(Style::Code);
            let lines = text.lines().count();
            let count = lines + usize::from(*truncated);
            if *reveal {
                if let Some(line) = line {
                    *scroll = (line.saturating_sub(1) as f32 - (body.h * 0.4 / h).floor()).max(0.) * h
                }
                *reveal = false;
            }
            *scroll = scroll.clamp(0., (count as f32 * h - body.h).max(0.));
            if count as f32 * h > body.h {
                let total = count as f32 * h;
                let thumb = (body.h * body.h / total).max(24. * k).min(body.h);
                let y = body.y + *scroll / (total - body.h) * (body.h - thumb);
                let thumb_bounds = Rect::new(body.right() + 6. * k, y, 3. * k, thumb);
                ui.gfx.dl.round_rect(thumb_bounds, p.track, 2. * k);
                sf.feedback.thumb(ui, thumb_bounds);
            }
            let skip = (*scroll / h) as usize;
            let first = ui.gfx.dl.instances.len();
            let digits = ui.measure(&"0".repeat(lines.max(1).to_string().len()), Style::Code);
            let gutter = digits + 14. * k;
            for (i, s) in text.lines().chain(truncated.then_some(l.t(L::Truncated))).enumerate().skip(skip).take((body.h / h).ceil() as usize + 1) {
                let row = Rect::new(body.x, body.y + i as f32 * h - *scroll, body.w, h);
                if line == Some(i as u32 + 1) && i < lines {
                    ui.gfx.dl.round_rect(row, p.selection, 3. * k)
                }
                let s = &s[..s.floor_char_boundary(PREVIEW_LINE)];
                if i < lines {
                    let number = (i + 1).to_string();
                    let w = ui.measure(&number, Style::Code);
                    ui.label(Rect::new(row.x + digits - w, row.y, w + 1., h), &number, Style::Code, p.secondary);
                }
                ui.label(Rect::new(row.x + gutter, row.y, (row.w - gutter).max(1.), h), s, Style::Code, p.text);
                sf.tree.nodes.push(Node::new(key.wrapping_add(i as u64 + 1) ^ 1 << 62, Some(key), Role::Text, s, overlap(row, body)));
            }
            ui.gfx.dl.confine(first, body);
            return;
        }
        let message = match preview {
            Some(FilePreview::Empty) => l.t(L::PreviewEmpty).into(),
            Some(FilePreview::Binary) => l.t(L::PreviewBinary).into(),
            Some(FilePreview::Failed(reason)) => format!("{}. {}", l.t(L::PreviewError), l.pick(reason)),
            _ => match self.image_info.iter().find(|i| i.key == key) {
                Some(info) => info.error.as_ref().map_or_else(|| l.t(L::ImageDisplayFailed).to_owned(), |error| l.image_reason(error).into_owned()),
                None => {
                    center(ui, body, "…", Style::Control, p.secondary);
                    return;
                }
            },
        };
        preview_message(ui, body, &message, p.secondary);
        sf.put(body, Action::Disabled, Role::Status, &message);
    }
}
