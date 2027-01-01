use super::*;

impl RichFile {
    pub(super) fn event(&mut self, e: &Event, area: Rect, context: &doc::DocContext, effects: &mut Vec<Effect>) -> crate::transcript::Response {
        let mut response = self.view.event(e, area, &mut self.doc, context, effects);
        effects.retain(|effect| {
            let Effect::CopyRange { from, to, russian, root, activity, .. } = effect else { return true };
            if let Some(block) = self.doc.block(BlockId(0)) {
                let mut text = String::new();
                crate::transcript::copy::copy_text(std::slice::from_ref(block), *from, *to, &mut text, *russian, root, activity.as_deref());
                response.clipboard = Some(text);
                response.pending = None;
            }
            false
        });
        response
    }
}

impl Viewer {
    pub(in crate::app) fn can_follow(&self, request: u64, link: &ResolvedLink) -> bool {
        self.resolving == Some(request) && self.root.is_some() && matches!(link, ResolvedLink::File { outside: false, directory: false, .. })
    }

    pub(super) fn link(&mut self, link: String, effects: &mut Vec<Effect>) {
        let target = self.page.source.target.clone();
        let base = self.root.as_ref().map_or_else(|| self.page.source.path.to_string(), |p| p.path.to_string());
        self.anchor = None;
        self.resolving = None;
        let link = if link.contains("://") && !link.starts_with("file:") {
            link
        } else {
            let (path, line, fragment) = destination(&link);
            if path.is_empty() {
                if self.content.is_some() {
                    return;
                }
                self.visit(self.page.clone());
                if let Some(line) = line {
                    self.page.line = Some(line);
                    self.page.rendered = false;
                    self.reveal = Some(line.saturating_sub(1) as usize);
                } else if let Some(slug) = fragment {
                    self.jump_heading(&slug);
                } else {
                    self.seek(0);
                }
                return;
            }
            let mut path = if path.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
                path.to_owned()
            } else if self.content.is_some() && self.parent.is_none() {
                decoded(path)
            } else {
                path_from(&self.page.source.path, &decoded(path))
            };
            if let Some(line) = line {
                path.push_str(&format!(":{line}"));
            } else {
                self.anchor = fragment;
            }
            path
        };
        let request = token();
        self.resolving = Some(request);
        effects.push(Effect::ResolveLink { request, target, base, link });
    }
}

impl App {
    pub(in crate::app) fn follow_viewer_link(&mut self, key: u64, link: String, after: Option<Instant>) {
        let Some(v) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()).filter(|v| v.page.key == key && v.page.rendered) else { return };
        if let Some(parent) = v.parent.take() {
            self.popup = Some(*parent);
        }
        let Some(v) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()) else { return };
        let mut effects = vec![];
        v.link(link.clone(), &mut effects);
        v.navigate_after = after;
        if let Some(Effect::ResolveLink { request, target, base, link: destination }) = effects.pop() {
            self.begin_link(request, target, base, destination, Some(link));
        }
    }

    pub(in crate::app) fn viewer_link(&mut self, request: u64, link: &ResolvedLink) -> bool {
        let Some(p) = self.popup.as_mut() else { return false };
        let Some(v) = p.viewer.as_mut().filter(|v| v.resolving == Some(request)) else { return false };
        v.resolving = None;
        let target = v.page.source.target.clone();
        match link {
            ResolvedLink::File { path, line, outside: false, directory: false, .. } if v.root.is_some() => {
                if resources::image_path(path) {
                    let picture = GalleryImage { location: ImageLocation { block: BlockId(0), index: 0 }, source: ImageSource::Path(path.clone()), root: TargetPath { target, path: path.as_str().into() }, prefetched: None };
                    let popup = self.popup.take();
                    self.open_gallery(picture, None);
                    self.popup = popup;
                } else {
                    let key = token();
                    if v.content.take().is_some() {
                        v.page.result = None;
                    }
                    let anchor = v.anchor.take();
                    v.visit(Page::new(key, TargetPath { target: target.clone(), path: path.as_str().into() }, *line));
                    v.anchor = anchor;
                    p.kind = v.panel();
                    self.effects.push(Effect::OpenResource { target, path: path.clone(), line: None, action: OpenAction::Preview(key) });
                }
            }
            ResolvedLink::Missing { path } => self.error(format!("{} · {path}", self.lang().t(L::Missing))),
            ResolvedLink::Blocked { reason } => self.error(reason.clone()),
            _ => self.show(Panel::Link(target, link.clone()), Rect::default()),
        }
        true
    }

    pub(in crate::app) fn viewer_step(&mut self, key: u64, step: Step, cx: &mut dyn WindowCx) {
        let Some(p) = self.popup.as_mut() else { return };
        let Some(v) = p.viewer.as_mut().filter(|v| v.page.key == key) else { return };
        v.more = step == Step::More && !v.more;
        match step {
            Step::Content(command) => {
                self.content_command(command, cx);
            }
            Step::Back | Step::Forward => {
                v.travel(step == Step::Back);
                p.kind = v.panel();
            }
            Step::Mode(rendered) => v.mode(rendered),
            Step::More => {}
            Step::Find => {
                v.find = !v.find;
                if v.find {
                    p.editor.select_all();
                }
            }
            Step::Next(forward) => v.next(forward),
            Step::Copy => {
                if cx.set_clipboard_text(&v.page.source.path) {
                    cx.announce(self.lang().t(L::Copied), false)
                } else {
                    self.error(self.lang().t(L::Clipboard))
                }
            }
            Step::Open | Step::Reveal => self.effects.push(Effect::OpenResource { target: v.page.source.target.clone(), path: v.page.source.path.to_string(), line: v.page.line, action: if step == Step::Open { OpenAction::Open } else { OpenAction::Reveal } }),
        }
    }

    pub(in crate::app) fn viewer_event(&mut self, e: &Event, cx: &mut dyn WindowCx) -> bool {
        let Some(p) = self.popup.as_mut() else { return false };
        let Some(v) = p.viewer.as_mut() else { return false };
        if v.content.as_ref().is_some_and(|content| content.closing.is_some()) && matches!(e, Event::MouseDown { .. } | Event::MouseUp { .. } | Event::Wheel { .. } | Event::Key { .. } | Event::Text(_) | Event::A11yInvoke(_)) {
            return true;
        }
        let key = v.page.key;
        if !v.page.rendered && self.capture.is_none() {
            if let Some(result) = v.source_event(e, cx) {
                if let Err(reason) = result {
                    self.error(self.lang().t(reason));
                }
                return true;
            }
        }
        if let Some(expanded) = &mut v.content {
            match *e {
                Event::Key { key: Key::Tab, mods, pressed: true, .. } if !v.find && !mods.ctrl && !mods.alt => {
                    let mut controls = self
                        .surface
                        .actions
                        .iter()
                        .filter_map(|(id, action, _)| {
                            let Action::Viewer(owner, step) = action else { return None };
                            if *owner != key {
                                return None;
                            }
                            let node = self.surface.tree.nodes.iter().find(|n| n.id == *id && n.role == Role::Button)?;
                            Some((node.bounds.y, node.bounds.x, *step))
                        })
                        .collect::<Vec<_>>();
                    if !controls.is_empty() {
                        controls.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
                        let len = controls.len();
                        let previous = controls.iter().position(|(_, _, step)| Some(*step) == expanded.focused);
                        let index = if mods.shift { (previous.unwrap_or(0) + len - 1) % len } else { previous.map_or(0, |i| (i + 1) % len) };
                        expanded.focused = Some(controls[index].2);
                    }
                    return true;
                }
                Event::Key { key: Key::Enter | Key::Space, pressed: true, repeat: false, .. } if !v.find => {
                    let inner = v.rich.as_ref().is_some_and(|rich| rich.view.focused_node().is_some());
                    let step = expanded.focused.or((!inner).then_some(Step::Content(content::Command::Close)));
                    if let Some(step) = step.filter(|step| self.surface.actions.iter().any(|(_, action, _)| *action == Action::Viewer(key, *step))) {
                        self.run(Action::Viewer(key, step), Rect::default(), cx);
                        return true;
                    }
                }
                Event::MouseDown { .. } | Event::Key { key: Key::Left | Key::Right | Key::Up | Key::Down | Key::Escape, pressed: true, .. } => expanded.focused = None,
                _ => {}
            }
        }
        let mut wheel = None;
        match *e {
            Event::Key { key: k, mods, pressed: true, repeat } => {
                let step = match k {
                    Key::Escape if v.content.is_some() && !v.find && !v.more => Some(Step::Content(content::Command::Close)),
                    Key::Char('+' | '=') if mods.ctrl && v.content.is_some() => Some(Step::Content(content::Command::Zoom(1))),
                    Key::Char('-') if mods.ctrl && v.content.is_some() => Some(Step::Content(content::Command::Zoom(-1))),
                    Key::Char('0') if mods.ctrl && v.content.is_some() => Some(Step::Content(content::Command::Zoom(0))),
                    Key::Left | Key::Right if mods.alt => Some(if k == Key::Left { Step::Back } else { Step::Forward }),
                    Key::Char('f' | 'F') if mods.ctrl => {
                        v.find = false;
                        Some(Step::Find)
                    }
                    Key::Escape if v.more => Some(Step::More),
                    Key::Escape if v.find => Some(Step::Find),
                    Key::Enter | Key::F(3) if v.find && p.editor.preedit.text.is_empty() => Some(Step::Next(!mods.shift)),
                    _ => None,
                };
                if let Some(step) = step {
                    if !repeat {
                        self.viewer_step(key, step, cx);
                    }
                    return true;
                }
                if k == Key::Escape || v.find && !matches!(k, Key::PageUp | Key::PageDown) {
                    return false;
                }
                if !v.page.rendered {
                    match k {
                        Key::Home => v.page.scroll.jump(0.),
                        Key::End => v.page.scroll.jump_to_end(),
                        Key::Up | Key::Down => {
                            v.page.scroll.nudge(if k == Key::Up { -v.step } else { v.step });
                        }
                        Key::PageDown | Key::PageUp => {
                            v.page.scroll.page(k == Key::PageDown);
                        }
                        _ => return false,
                    }
                    return true;
                }
                if matches!(k, Key::Up | Key::Down) {
                    wheel = Some(Event::Wheel { x: v.body.x, y: v.body.y, dx: 0., dy: if k == Key::Up { 1. } else { -1. }, mods, precise: false });
                }
            }
            Event::Wheel { x, y, dy, mods, .. } if mods.ctrl && v.content.as_ref().is_some_and(|c| c.block.kind == crate::transcript::ContentType::Table) => {
                if v.body.contains(x, y) && dy != 0. {
                    let step = if dy > 0. { 1 } else { -1 };
                    if let (Some(rich), Some(expanded)) = (&mut v.rich, &v.content) {
                        let ratio = (expanded.zoom + step * 10).clamp(70, 250) as f32 / expanded.zoom as f32;
                        rich.view.zoom_at(x, y, ratio);
                    }
                    self.content_command(content::Command::Zoom(step), cx);
                }
                return true;
            }
            Event::Wheel { x, y, dx, dy, precise, mods } => {
                if !v.page.rendered {
                    if let Some(wheel) = Wheel::new((dx, dy), precise, mods, self.wheel_step, self.scale) {
                        v.page.scroll.wheel(wheel);
                    }
                    return true;
                }
                if !v.body.contains(x, y) {
                    return true;
                }
            }
            Event::MouseDown { button: button @ (MouseButton::Back | MouseButton::Forward), .. } => {
                self.viewer_step(key, if button == MouseButton::Back { Step::Back } else { Step::Forward }, cx);
                return true;
            }
            Event::MouseUp { button: MouseButton::Back | MouseButton::Forward, .. } => return true,
            Event::MouseMove { x, y, .. } | Event::MouseDown { x, y, .. } | Event::MouseUp { x, y, .. } => {
                if !v.page.rendered || self.capture.is_some() || !v.captured && !v.body.contains(x, y) {
                    return false;
                }
                self.pointer = Some((x, y));
            }
            Event::A11yInvoke(_) | Event::A11yReveal(_) | Event::A11yFocus(_) if v.page.rendered => {}
            Event::CaptureLost | Event::Focus(false) if v.captured => {}
            Event::DeviceLost => {
                if let Some(rich) = v.rich.as_mut() {
                    rich.view.release_layout();
                }
                return false;
            }
            Event::Text(_) if !v.find => return true,
            _ => return false,
        }
        let Some(rich) = v.rich.as_mut() else { return false };
        let context = doc::DocContext { root: &v.page.source, status: &SessionStatus::default(), budget: &self.layout_budget, find: "", images: &self.image_info, leaves: &[], wheel: if wheel.is_some() { WheelStep::default() } else { self.wheel_step } };
        let mut effects = vec![];
        let response = rich.event(wheel.as_ref().unwrap_or(e), v.body, &context, &mut effects);
        if matches!(e, Event::MouseDown { .. } | Event::MouseMove { .. }) {
            cx.set_cursor(response.cursor);
        }
        if let Some(content) = v.content.as_mut().filter(|_| response.handled && matches!(e, Event::A11yFocus(_))) {
            content.focused = None;
        }
        if response.capture {
            cx.capture_pointer(true);
            v.captured = true;
        } else if v.captured && matches!(e, Event::MouseUp { .. } | Event::CaptureLost | Event::Focus(false)) {
            cx.capture_pointer(false);
            v.captured = false;
        }
        for effect in effects {
            if matches!(effect, Effect::DecodeImage { .. }) {
                self.effects.push(v.image(effect));
                continue;
            }
            if let Effect::ResolveLink { link, .. } = effect {
                if matches!(e, Event::MouseUp { button: MouseButton::Left, .. }) {
                    let after = Instant::now() + cx.double_click_time();
                    if link.starts_with('#') {
                        self.pending_link = Some((after, crate::app::input::PendingLink::Fragment(key, link)));
                    } else {
                        self.follow_viewer_link(key, link, Some(after));
                    }
                } else {
                    self.follow_viewer_link(key, link, None);
                }
                return true;
            }
        }
        if let Some(picture) = response.gallery {
            if let ImageSource::Path(path) = picture.source {
                let path = if path.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) { path } else { path.replace('%', "%25").replace('#', "%23") };
                v.link(path, &mut self.effects);
            }
        }
        if let Some(content) = response.content {
            let root = v.page.source.clone();
            self.open_content(content, root);
        }
        if let Some(text) = response.clipboard {
            if !cx.set_clipboard_text(&text) {
                self.error(self.lang().t(L::Clipboard));
            }
        }
        response.handled && !matches!(e, Event::CaptureLost | Event::Focus(false))
    }
}
