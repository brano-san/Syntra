use super::*;

impl Viewer {
    fn control_at(&self, x: f32, y: f32) -> Option<(Control, bool)> {
        self.controls.iter().rev().find(|(_, r, _)| r.contains(x, y)).map(|(a, _, enabled)| (*a, *enabled))
    }

    fn cycle(&mut self, reverse: bool) {
        let options: Vec<_> = self.controls.iter().filter(|(_, _, enabled)| *enabled).map(|(a, _, _)| *a).collect();
        if options.is_empty() {
            return;
        }
        let current = options.iter().position(|a| Some(*a) == self.focus);
        let index = if reverse { current.unwrap_or(0) + options.len() - 1 } else { current.map_or(0, |i| i + 1) };
        self.focus = Some(options[index % options.len()]);
    }
}

impl App {
    pub(in crate::app) fn close_gallery(&mut self, cx: &mut dyn WindowCx) {
        if let Some(viewer) = self.gallery.viewer.take() {
            if viewer.drag.is_some() {
                cx.capture_pointer(false);
            }
            self.gallery.release(viewer.key, true, &mut self.effects);
            self.retry_unfitted_images();
            self.refresh_docs = true;
        }
    }

    fn retry_unfitted_images(&mut self) {
        let unfitted = self.image_info.iter().filter(|info| info.error.as_deref() == Some(IMAGE_MEMORY)).map(|info| info.key).collect::<Vec<_>>();
        if unfitted.is_empty() {
            return;
        }
        self.image_info.retain(|info| !unfitted.contains(&info.key));
        self.thumbnails.retain(|_, key| !unfitted.contains(key));
        for stream in self.chats.values_mut().flat_map(|chat| chat.streams.values_mut()) {
            for &key in &unfitted {
                stream.view.image_changed(key);
            }
        }
    }

    pub(in crate::app) fn gallery_event(&mut self, e: &Event, cx: &mut dyn WindowCx) -> bool {
        let Some(v) = &mut self.gallery.viewer else { return false };
        let mut action = None;
        match *e {
            Event::MouseMove { x, y, .. } => {
                self.pointer = Some((x, y));
                let cursor = if let Some((old_x, old_y)) = v.drag {
                    v.pan.0 += x - old_x;
                    v.pan.1 += y - old_y;
                    v.drag = Some((x, y));
                    v.layout();
                    CursorIcon::Grabbing
                } else if v.control_at(x, y).is_some_and(|(_, enabled)| enabled) {
                    CursorIcon::Hand
                } else {
                    CursorIcon::Default
                };
                cx.set_cursor(cursor);
            }
            Event::MouseLeave => self.pointer = None,
            Event::MouseDown { button: MouseButton::Back, .. } => action = Some(Control::Previous),
            Event::MouseDown { button: MouseButton::Forward, .. } => action = Some(Control::Next),
            Event::MouseDown { x, y, button: MouseButton::Left, clicks, .. } => {
                self.pointer = Some((x, y));
                if matches!(self.surface.at(x, y), Some((Action::Window(_), ..))) {
                    return false;
                }
                v.focus = None;
                if let Some((control, enabled)) = v.control_at(x, y) {
                    if enabled {
                        action = Some(control);
                    }
                } else if v.menu {
                    v.menu = false;
                } else if v.rect.contains(x, y) && v.body.contains(x, y) {
                    if clicks == 2 {
                        if v.zoom.is_some() {
                            action = Some(Control::Fit);
                        } else {
                            v.magnify(if v.scale() == 1. { 2. } else { 1. / v.scale() }, x, y)
                        }
                    } else if v.rect.w > v.body.w || v.rect.h > v.body.h {
                        v.drag = Some((x, y));
                        cx.capture_pointer(true);
                    }
                } else if !v.bar.contains(x, y) {
                    action = Some(Control::Close);
                }
            }
            Event::MouseUp { button: MouseButton::Left, .. } | Event::CaptureLost | Event::Focus(false) | Event::Visible(false) => {
                if v.drag.take().is_some() {
                    cx.capture_pointer(false)
                }
                if !matches!(e, Event::MouseUp { .. }) {
                    return false;
                }
            }
            Event::Wheel { x, y, dy, .. } if !v.menu => v.magnify(1.25f32.powf(dy.clamp(-4., 4.)), x, y),
            Event::Key { key, mods, pressed: true, repeat } => {
                action = match key {
                    Key::Escape if v.menu => Some(Control::More),
                    Key::Escape => Some(Control::Close),
                    Key::Left => Some(Control::Previous),
                    Key::Right => Some(Control::Next),
                    Key::Char('+' | '=') => Some(Control::Plus),
                    Key::Char('-') => Some(Control::Minus),
                    Key::Char('0') => Some(Control::Fit),
                    Key::Char('1') => Some(Control::Actual),
                    Key::Char('c' | 'C') if mods.ctrl && !repeat => Some(Control::Copy),
                    Key::Char('s' | 'S') if mods.ctrl && !repeat => Some(Control::Save),
                    Key::Tab => {
                        v.cycle(mods.shift);
                        None
                    }
                    Key::Enter | Key::Space if !repeat => v.focus.filter(|a| v.controls.iter().any(|(shown, _, enabled)| shown == a && *enabled)),
                    _ => None,
                }
            }
            Event::A11yReveal(_) => {}
            Event::A11yFocus(id) | Event::A11yInvoke(id) => {
                if let Some((a, _, _)) = v.controls.iter().find(|(a, _, enabled)| *enabled && v.control_id(*a) == id) {
                    if matches!(e, Event::A11yInvoke(_)) {
                        action = Some(*a)
                    } else {
                        v.focus = Some(*a)
                    }
                } else if self.surface.actions.iter().any(|(node, a, _)| *node == id && matches!(a, Action::Window(_))) {
                    return false;
                }
            }
            Event::DeviceLost => {
                v.decode(&mut self.effects);
                return false;
            }
            Event::MouseUp { .. } | Event::MouseDown { .. } | Event::Wheel { .. } | Event::Files { .. } | Event::Text(_) | Event::Preedit(_) | Event::Key { .. } | Event::A11ySetValue { .. } | Event::Clipboard { .. } => {}
            _ => return false,
        }
        let Some(a) = action else { return true };
        if v.drag.take().is_some() {
            cx.capture_pointer(false)
        }
        if a != Control::More {
            v.menu = false;
        }
        match a {
            Control::Close => self.close_gallery(cx),
            Control::Next | Control::Previous => self.gallery.change(a == Control::Next, &mut self.effects),
            Control::More => v.menu = !v.menu,
            Control::Plus | Control::Minus => v.magnify(if a == Control::Plus { 1.25 } else { 0.8 }, v.body.x + v.body.w * 0.5, v.body.y + v.body.h * 0.5),
            Control::Fit | Control::Actual => {
                v.zoom = (a == Control::Actual).then_some(1.);
                v.pan = (0., 0.);
                v.layout()
            }
            Control::Save | Control::Open | Control::Copy | Control::Reveal => {
                let op = match a {
                    Control::Save => OpenAction::Save,
                    Control::Open => OpenAction::Open,
                    Control::Copy => OpenAction::CopyImage,
                    _ => OpenAction::Reveal,
                };
                if let Some(effect) = v.picture().filter(|_| v.original.is_some()).and_then(|pic| pic.action(op)) {
                    self.effects.push(effect);
                }
            }
        }
        true
    }
}
