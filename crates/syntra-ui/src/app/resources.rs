use super::*;
use super::paint::{center, wrap_line};

#[derive(Default)]
pub(super) struct ImageFiles {
    files: HashMap<u64, (Arc<ImageFile>, Instant)>,
    visible: HashSet<u64>,
}

impl ImageFiles {
    const INTERVAL: Duration = Duration::from_secs(5);

    pub(super) fn insert(&mut self, key: u64, file: Arc<ImageFile>) {
        self.files.insert(key, (file, Instant::now() + Self::INTERVAL));
        self.visible.insert(key);
    }

    pub(super) fn forget(&mut self, key: u64) {
        self.files.remove(&key);
        self.visible.remove(&key);
    }

    pub(super) fn tracks(&self, key: u64) -> bool {
        self.files.contains_key(&key)
    }

    pub(super) fn invalidate(&mut self) {
        for (_, due) in self.files.values_mut() {
            *due = Instant::now();
        }
    }

    pub(super) fn visible(&self, key: u64) -> bool {
        self.visible.contains(&key)
    }

    pub(super) fn check<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, effects: &mut Vec<Effect>) {
        let mut next = None;
        let mut sent = 0;
        for key in ui.gfx.textures.visible_keys() {
            let Some((file, due)) = self.files.get_mut(&key) else { continue };
            if !self.visible.contains(&key) || ui.now >= *due {
                if sent == 8 {
                    *due = ui.now;
                    next = Some(Duration::from_millis(250));
                    continue;
                }
                effects.push(Effect::CheckImage { key, file: file.clone() });
                *due = ui.now + Self::INTERVAL;
                sent += 1;
            }
            let delay = due.saturating_duration_since(ui.now);
            next = Some(next.map_or(delay, |d: Duration| d.min(delay)));
        }
        self.visible.clear();
        self.visible.extend(ui.gfx.textures.visible_keys());
        if let Some(delay) = next {
            ui.wake_in(delay);
        }
    }
}

pub(super) fn filename(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if name.get(..37).is_some_and(|s| s.ends_with('-') && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')) {
        &name[37..]
    } else {
        name
    }
}
pub(super) use crate::effect::image_path;
pub(super) fn decode(key: u64, source: &TargetPath, max_side: u32) -> Effect {
    Effect::DecodeImage { key, target: source.target.clone(), base: source.path.to_string(), source: ImageSource::Path(source.path.to_string()), max_side }
}

mod project;
pub(super) use project::{ProjectIcon, ICON_EXTENSIONS};

fn fit_rect(width: u32, height: u32, r: Rect) -> Rect {
    let scale = (r.w / width as f32).min(r.h / height as f32);
    let w = width as f32 * scale;
    let h = height as f32 * scale;
    Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - h) * 0.5, w, h)
}

pub(super) fn fit(images: &[doc::ImageInfo], key: u64, r: Rect) -> Option<Rect> {
    let info = images.iter().find(|i| i.key == key && i.width > 0 && i.height > 0)?;
    Some(fit_rect(info.width, info.height, r))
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
        if a.image {
            self.open_draft_gallery(session, index);
        } else if a.media_type.starts_with("text/") {
            self.preview_file(source, None);
        } else {
            self.show(Panel::Link(source.target, ResolvedLink::File { path: source.path.to_string(), line: None, column: None, directory: false, outside: false }), Rect::default());
        }
    }
    fn preview_file(&mut self, source: TargetPath, line: Option<u32>) {
        if image_path(&source.path) {
            let picture = GalleryImage { location: ImageLocation { block: BlockId(0), index: 0 }, source: ImageSource::Path(source.path.to_string()), root: source, prefetched: None };
            self.open_gallery(picture, None);
            return;
        }
        let key = token();
        self.effects.push(Effect::OpenResource { target: source.target.clone(), path: source.path.to_string(), line: None, action: OpenAction::Preview(key) });
        self.show(Panel::Preview(key, source, line), Rect::default());
    }
    pub(super) fn begin_link(&mut self, request: u64, target: Target, base: String, mut link: String, viewer_href: Option<String>) {
        let anchor = self.pointer.map(|(x, y)| Rect::new(x, y, 1., 1.)).unwrap_or_default();
        let parent = viewer_href.as_ref().and_then(|_| self.popup.take()).map(Box::new);
        let mut target = target;
        let mut base = base;
        let (menu, raw, heading) = if web_link(&link) {
            (ResolvedLink::Url(link), None, None)
        } else {
            let raw = viewer_href.unwrap_or_else(|| link.clone());
            let heading = if parent.is_some() { None } else { viewer::document_link(&mut link) };
            if cfg!(windows) {
                let uri = link.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:"));
                let path = if uri {
                    let rest = &link[5..];
                    let local = if rest.get(..12).is_some_and(|s| s.eq_ignore_ascii_case("//localhost/")) { &rest[11..] } else { rest.strip_prefix("//").unwrap_or(rest) };
                    crate::markdown::decoded(local)
                } else {
                    link.clone()
                };
                let drive = path.strip_prefix('/').unwrap_or(&path);
                if matches!(drive.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic()) {
                    if !target.is_local() {
                        target = Target::Local;
                        base.clear();
                    }
                    if !uri {
                        link = drive.to_owned();
                    }
                } else if uri && (path.get(..14).is_some_and(|s| s.eq_ignore_ascii_case("wsl.localhost/")) || path.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("wsl$/"))) {
                    link = format!("//{path}");
                }
            }
            self.effects.push(Effect::ResolveLink { request, target: target.clone(), base, link });
            (ResolvedLink::Pending { request }, Some(raw), heading)
        };
        self.show(Panel::Link(target, menu), anchor);
        self.link_heading = heading;
        if let Some(p) = self.popup.as_mut() {
            p.link_parent = parent;
            p.link_text = raw;
            self.refresh_choices();
        }
    }

    pub(super) fn close_link(&mut self) -> bool {
        if !self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Link(..) | Panel::TableCopy(_))) {
            return false;
        }
        self.popup = self.popup.take().and_then(|p| p.link_parent).map(|p| *p);
        if let Some(v) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()) {
            v.resolving = None;
        }
        self.link_source = None;
        self.link_heading = None;
        true
    }

    pub(super) fn resolved_link(&mut self, request: u64, link: ResolvedLink) {
        let Some(p) = self.popup.as_mut().filter(|p| matches!(&p.kind,Panel::Link(_,ResolvedLink::Pending{request:key,..}) if *key==request)) else {
            self.viewer_link(request, &link);
            return;
        };
        if p.preview_image {
            if let (Panel::Link(target, _), ResolvedLink::File { path, line: None, directory: false, .. }) = (&p.kind, &link) {
                if image_path(path) && p.link_text.as_deref().is_some_and(image_path) {
                    let source = TargetPath { target: target.clone(), path: path.as_str().into() };
                    self.close_link();
                    self.preview_file(source, None);
                    return;
                }
            }
        }
        if p.link_parent.as_ref().and_then(|p| p.viewer.as_ref()).is_some_and(|v| v.can_follow(request, &link)) {
            self.popup = p.link_parent.take().map(|p| *p);
            if let Some(after) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()).and_then(|v| v.navigate_after.take()).filter(|after| *after > Instant::now()) {
                self.pending_link = Some((after, input::PendingLink::Preview(request, link)));
            } else {
                self.viewer_link(request, &link);
            }
            return;
        }
        if let Panel::Link(_, current) = &mut p.kind {
            *current = link;
        }
        self.refresh_choices();
    }

    pub(super) fn resource_entries(&self, target: &Target, link: &ResolvedLink, raw: Option<&str>) -> Vec<Item> {
        let l = self.lang();
        let row = |k, a| Item::new(l.t(k), a);
        let mut rows = vec![];
        match link {
            ResolvedLink::Pending { .. } => {
                let path = raw.unwrap_or_default();
                let checking = if l.0 { "Проверка пути…" } else { "Checking path…" };
                rows.push(Item::new(format!("{checking} · {path}"), Action::Disabled).help(path));
            }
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
                let mut name = format!("{} · {}", l.target(target), filename(path));
                for number in [line, column].into_iter().flatten() {
                    name.push_str(&format!(":{number}"))
                }
                rows.push(Item::new(&name, Action::Disabled).help(path));
                rows.push(row(L::CopyPath, Action::CopyLocation));
                if *outside {
                    rows.push(row(L::Outside, Action::Disabled))
                }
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
                if *directory || crate::effect::opens_directly(path) {
                    rows.push(row(L::Open, Action::Resource(OpenAction::Open)));
                }
                rows.push(row(L::Reveal, Action::Resource(OpenAction::Reveal)));
                if !directory {
                    rows.push(row(L::SaveAs, Action::Resource(OpenAction::Save)));
                    if image_path(path) {
                        rows.push(row(L::CopyImage, Action::Resource(OpenAction::CopyImage)))
                    }
                }
            }
            ResolvedLink::Blocked { reason } => rows.push(Item::new(reason, Action::Disabled).help(reason)),
        }
        rows
    }
    fn copy_location(&mut self, text: &str, anchor: Option<Rect>, cx: &mut dyn WindowCx) {
        self.copy = None;
        self.clipboard = None;
        if cx.set_clipboard_text(text) {
            self.copy_source = self.link_source.clone();
            self.copied = anchor.map(|rect| (rect, Instant::now()));
            cx.announce(self.lang().t(L::Copied), false)
        } else {
            self.copied = None;
            self.error(self.lang().t(L::Clipboard))
        }
    }
    pub(super) fn resource_action(&mut self, a: Action, cx: &mut dyn WindowCx) {
        let anchor = self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == a).map(|h| h.area);
        let Some(Popup { kind: Panel::Link(target, link), link_parent, link_text, .. }) = self.popup.take() else { return };
        self.popup = link_parent.map(|p| *p);
        if let Some(v) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()) {
            v.resolving = None;
        }
        match (a, link) {
            (Action::CopyLink, _) => {
                if let Some(text) = link_text {
                    self.copy_location(&text, anchor, cx);
                }
            }
            (Action::CopyLocation, ResolvedLink::Url(path) | ResolvedLink::File { path, .. } | ResolvedLink::Missing { path }) => self.copy_location(&path, anchor, cx),
            (Action::Visit, ResolvedLink::Url(url)) => self.effects.push(Effect::OpenUrl { url }),
            (Action::Resource(OpenAction::Preview(_)), ResolvedLink::File { path, line, .. }) => {
                let anchor = self.link_heading.take();
                self.preview_file(TargetPath { target, path: path.into() }, line);
                if let Some(v) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()) {
                    v.anchor = anchor;
                }
            }
            (Action::Resource(action), ResolvedLink::File { path, line, .. }) => self.effects.push(Effect::OpenResource { target, path, line, action }),
            _ => {}
        }
    }
}
