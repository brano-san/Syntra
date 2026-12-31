use super::*;
use paint::{ButtonTone, dialog_button};
use syntra_core::update::{Phase, Release, Request};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(super) enum Op {
    Later,
    Notes,
    Run(Request),
}

#[derive(Default)]
pub(super) struct Notice {
    pub bounds: Option<Rect>,
    dismissed: Option<String>,
    expanded: bool,
    wrap: Option<(f32, f32, f32, u32)>,
    lines: Vec<String>,
    offset: f32,
    limit: f32,
    entry: Tween,
    details: Tween,
}

impl Notice {
    pub fn release_changed(&mut self, release: Option<&Release>) {
        let dismissed = self.dismissed.take().filter(|v| release.is_none_or(|r| r.version == *v));
        *self = Self { dismissed, ..Self::default() };
    }

    pub fn scroll(&mut self, delta: f32) {
        self.offset = (self.offset + delta).clamp(0., self.limit);
    }

    fn wrap_notes<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, text: &str, width: f32) {
        let key = (width, ui.scale, ui.text_scale, ui.gfx.font_revision());
        if self.wrap == Some(key) {
            return;
        }
        self.wrap = Some(key);
        self.lines.clear();
        for raw in text.trim().lines() {
            let line = raw.trim().trim_start_matches('#').trim();
            let clean = line.replace("**", "").replace('`', "");
            let bullet = clean.strip_prefix("- ").or_else(|| clean.strip_prefix("* "));
            let line = bullet.map_or_else(|| clean.clone(), |item| format!("•  {item}"));
            let mut rest = line.as_str();
            while !rest.is_empty() {
                let sample = &rest[..rest.floor_char_boundary(512.min(rest.len()))];
                let (head, _) = paint::wrap_line(ui, sample, width, Style::Control);
                if head.is_empty() {
                    break;
                }
                self.lines.push(head.to_owned());
                rest = rest[head.len()..].trim_start();
            }
        }
    }
}

impl App {
    fn notice_release(&self) -> Option<&Release> {
        if self.closing || self.done || self.popup.is_some() || self.gallery.visible() || self.overlay || !self.auto_updates() || self.toast.is_some() {
            return None;
        }
        let release = self.updates.release.as_ref()?;
        if self.update_notice.dismissed.as_ref() == Some(&release.version) || matches!(self.updates.phase, Phase::Idle | Phase::Current | Phase::Checking) {
            return None;
        }
        Some(release)
    }

    fn notice_request(&self) -> Option<Request> {
        match self.updates.phase {
            Phase::Available => Some(Request::Install),
            Phase::Downloading { .. } => Some(Request::Cancel),
            Phase::Preparing | Phase::Verifying => None,
            _ => match self.update_primary().action {
                Action::Setting(Setting::Update(request)) => Some(request),
                _ => None,
            },
        }
    }

    pub(super) fn notice_contains(&self, x: f32, y: f32) -> bool {
        self.update_notice.bounds.is_some_and(|r| r.contains(x, y)) && self.notice_release().is_some()
    }

    pub(super) fn notice_action(&mut self, version: &str, op: Op) {
        let Some(release) = self.notice_release().filter(|r| r.version == version && self.update_notice.bounds.is_some()) else { return };
        match op {
            Op::Later => {
                self.update_notice.dismissed = Some(version.to_owned());
                self.update_notice.bounds = None;
            }
            Op::Notes if !release.notes.trim().is_empty() => {
                self.update_notice.expanded ^= true;
                self.update_notice.offset = 0.;
                return;
            }
            Op::Run(request) if self.notice_request() == Some(request) && !self.effects.iter().any(|e| matches!(e, Effect::Update(_))) => {
                self.update_notice.expanded = false;
                self.execute_update(request);
            }
            _ => return,
        }
        if matches!(self.focused, Some(Action::UpdateNotice(..))) {
            self.focused = None;
            self.focus_node = None;
            if let Some(id) = self.current() {
                self.focus_field(Field::Composer(id));
            }
        }
    }

    pub(super) fn notice_key(&mut self, key: Key, mods: Mods, repeat: bool) -> bool {
        if mods != Mods::NONE || self.update_notice.bounds.is_none() || self.notice_release().is_none() {
            return false;
        }
        let Some(Action::UpdateNotice(version, op)) = self.focused.clone() else { return false };
        match key {
            Key::Escape if self.update_notice.expanded => self.update_notice.expanded = false,
            Key::Escape if !repeat => self.notice_action(&version, Op::Later),
            Key::Space | Key::Enter if !repeat => self.notice_action(&version, op),
            Key::Up | Key::Down | Key::PageUp | Key::PageDown if self.update_notice.expanded => {
                let delta = if matches!(key, Key::PageUp | Key::PageDown) { 100. } else { 22. } * self.scale;
                self.update_notice.scroll(if matches!(key, Key::Up | Key::PageUp) { -delta } else { delta });
            }
            Key::Space | Key::Enter | Key::Escape => {}
            _ => return false,
        }
        true
    }

    fn notice_text(&self, version: &str) -> (String, String) {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let current = env!("CARGO_PKG_VERSION");
        let title = format!("Syntra {version}");
        let detail = match self.updates.phase {
            Phase::Available => {
                let title = if l.0 { format!("Доступна Syntra {version}") } else { format!("Syntra {version} is available") };
                let detail = if l.0 {
                    format!("Сейчас установлена версия {current}. Syntra дождётся завершения задач и восстановит вкладки после перезапуска.")
                } else {
                    format!("You’re using Syntra {current}. Syntra will wait for tasks to finish and reopen your tabs after restarting.")
                };
                return (title, detail);
            }
            Phase::Downloading { received, total } => format!("{} · {}", say("Downloading", "Загрузка"), preferences::update_progress(received, total, l)),
            Phase::Verifying => say("Verifying signature…", "Проверка подписи…").into(),
            Phase::Preparing => say("Preparing update…", "Подготовка обновления…").into(),
            Phase::Retry(_, error) | Phase::Failed(error) => {
                let message = preferences::update_failure(error, l);
                let help = preferences::update_recovery(error, l);
                return (title, format!("{message} · {help}"));
            }
            Phase::Scheduled => say("Syntra will restart 10 seconds after your tasks finish.", "Syntra перезапустится через 10 секунд после завершения задач.").into(),
            Phase::RolledBack => say("Installation failed. The previous version was restored.", "Установка не удалась. Восстановлена предыдущая версия.").into(),
            _ if self.update_busy() => say("Ready to install once your tasks finish.", "Обновление готово. Его можно установить после завершения задач.").into(),
            _ => say("Ready to install. Syntra will reopen your tabs.", "Обновление готово. После перезапуска вкладки восстановятся.").into(),
        };
        (title, detail)
    }
}

impl App {
    pub(super) fn draw_update_notice<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let Some(release) = self.notice_release() else { return };
        let version = release.version.clone();
        let phase = self.updates.phase;
        let error = matches!(phase, Phase::Failed(_) | Phase::Retry(..) | Phase::RolledBack);
        let notes = !release.notes.trim().is_empty() && matches!(phase, Phase::Available | Phase::Ready | Phase::Deferred | Phase::Retry(..));
        let (title, detail) = self.notice_text(&version);
        let request = self.notice_request();
        let primary = match request {
            Some(Request::Install) => ui.say("Update and restart", "Обновить и перезапустить").to_owned(),
            Some(Request::Cancel) => ui.say("Cancel", "Отменить").to_owned(),
            Some(Request::WhenSafe) => ui.say("Update when safe", "После завершения задач").to_owned(),
            Some(_) => self.update_primary().name,
            None => String::new(),
        };
        let (p, k) = (ui.palette, ui.scale);
        let accent = if error { p.red } else { p.accent };
        let margin = 14. * k;
        let width = (self.size.w - 2. * margin).min(456. * k);
        let inner = width - 2. * margin;
        if inner < 140. * k {
            return;
        }
        let state = &mut self.update_notice;
        let sf = &mut self.surface;
        let action = |op| Action::UpdateNotice(version.clone(), op);
        let more = if state.expanded { ui.say("Hide notes", "Свернуть") } else { ui.say("What’s new", "Что нового") };
        let later = if matches!(phase, Phase::Scheduled | Phase::Downloading { .. } | Phase::Verifying | Phase::Preparing) { ui.say("Hide", "Скрыть") } else { ui.say("Later", "Позже") };
        let gap = 8. * k;
        let button = (ui.line_height(Style::Control) + 12. * k).max(32. * k);
        let primary_w = if request.is_some() { (ui.measure(&primary, Style::Control) + 26. * k).min(inner) } else { 0. };
        let later_w = ui.measure(later, Style::Control) + 20. * k;
        let more_w = if notes { ui.measure(more, Style::Control) + 25. * k } else { 0. };
        let stacked = primary_w + later_w + more_w + gap * 2. > inner;
        let buttons_h = if stacked { button * 2. + gap } else { button };
        let line = (ui.line_height(Style::Control) + 2. * k).max(19. * k);
        let title_h = (ui.line_height(Style::Strong) + 4. * k).max(23. * k);
        let mut lines = [""; 5];
        let count = paint::notice_lines(ui, &detail, inner, Style::Control, &mut lines);
        let bar = matches!(phase, Phase::Downloading { .. } | Phase::Verifying | Phase::Preparing);
        let content = title_h + 4. * k + line * count as f32 + if bar { 14. * k } else { 0. };
        let base = margin * 2. + content + 12. * k + buttons_h;
        let right = self.size.right() - margin;
        let top = 46. * k;
        let mut bottom = self.size.bottom() - margin;
        if bottom < top + base {
            return;
        }
        let mut available = bottom - top - base;
        let min_notes = 3. * gap + line * 2.;
        if let Some(editor) = sf.tree.nodes.iter().filter(|n| n.role == Role::Edit && n.name == Lang(ui.russian).t(L::Prompt) && n.bounds.right() > right - width).map(|n| n.bounds).max_by(|a, b| a.y.total_cmp(&b.y)) {
            let below = bottom - editor.bottom() - 48. * k - base;
            let above = editor.y - gap - top - base;
            if below < 0. && above >= 0. {
                bottom = editor.y - gap;
                if above >= min_notes {
                    available = above;
                }
            } else if below >= min_notes {
                available = below;
            }
        }
        let notes = notes && available >= line + 3. * gap;
        let open = notes && state.expanded;
        let fraction = state.details.follow(ui, f32::from(open), 160);
        let mut notes_h = 0.;
        if notes && fraction > 0. {
            if let Some(release) = &self.updates.release {
                state.wrap_notes(ui, &release.notes, inner - 24. * k);
            }
            notes_h = ((state.lines.len() as f32 * line + 3. * gap).min(available).min(8. * line + 3. * gap) * fraction).round();
        }
        let height = base + notes_h;
        let opacity = state.entry.step(ui, 1., 165, true);
        let r = Rect::new(right - width, (bottom - height).max(top) + ((1. - opacity) * 6. * k).round(), width, height);
        state.bounds = Some(r);
        let first = ui.gfx.dl.instances.len();
        sf.hits.set_layer(6);
        sf.clip(None);
        let parent = sf.parent;
        let region = sf.region;
        sf.group(Role::Alert, &title, r, Region::Title, 0x7fff_0001);
        sf.put(r, Action::Disabled, Role::Pane, &detail);
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 16. * k);
        ui.gfx.dl.round_rect(r, p.raised, 12. * k);
        ui.gfx.dl.outline(r, p.outline, 12. * k, k);
        let x = r.x + margin;
        let y = r.y + margin;
        let cx = x + 9. * k;
        let cy = y + title_h / 2.;
        if error {
            ui.gfx.dl.ring(Rect::new(cx - 8. * k, cy - 8. * k, 16. * k, 16. * k), accent, 1.5 * k);
            ui.gfx.dl.round_rect(Rect::new(cx - k, cy - 5. * k, 2. * k, 6. * k), accent, k);
            ui.gfx.dl.circle(Rect::new(cx - k, cy + 3. * k, 2. * k, 2. * k), accent);
        } else {
            ui.gfx.dl.polyline(&[(cx, cy - 8. * k), (cx, cy + 2. * k)], 1.6 * k, accent);
            ui.gfx.dl.chevron((cx, cy), 8. * k, 90., 1.6 * k, accent);
            ui.gfx.dl.polyline(&[(cx - 7. * k, cy + 3. * k), (cx - 7. * k, cy + 7. * k), (cx + 7. * k, cy + 7. * k), (cx + 7. * k, cy + 3. * k)], 1.6 * k, accent);
        }
        ui.label(Rect::new(x + 26. * k, y, inner - 26. * k, title_h), &title, Style::Strong, p.text);
        for (i, text) in lines[..count].iter().enumerate() {
            ui.label(Rect::new(x, y + title_h + 4. * k + i as f32 * line, inner, line), text, Style::Control, p.secondary);
        }
        if bar {
            let track = Rect::new(x, y + content - 5. * k, inner, 5. * k);
            ui.gfx.dl.round_rect(track, p.track, 3. * k);
            let amount = match phase {
                Phase::Downloading { received, total } if total > 0 => (received as f32 / total as f32).min(1.),
                Phase::Downloading { .. } => 0.,
                _ => 1.,
            };
            if amount > 0. {
                ui.gfx.dl.round_rect(Rect { w: amount * inner, ..track }, p.accent, 3. * k);
            }
            if let Some(n) = sf.put(track, Action::Disabled, Role::ProgressBar, &title) {
                n.value = Some(detail.clone());
            }
        }
        if notes_h > gap * 3. {
            let panel = Rect::new(x, y + content + gap, inner, notes_h - gap);
            ui.gfx.dl.round_rect(panel, p.input, 7. * k);
            let view = panel.inset(10. * k, gap);
            let total = state.lines.len() as f32 * line;
            state.limit = (total - view.h).max(0.);
            state.scroll(0.);
            let start = ui.gfx.dl.instances.len();
            let from = (state.offset / line) as usize;
            let to = (from + (view.h / line).ceil() as usize + 1).min(state.lines.len());
            for i in from..to {
                ui.label(Rect::new(view.x, view.y + line * i as f32 - state.offset, view.w, line), &state.lines[i], Style::Control, p.text);
            }
            ui.gfx.dl.confine(start, view);
            if state.limit > 0. {
                ui.gfx.dl.round_rect(Rect::new(panel.right() - 5. * k, view.y + state.offset * view.h / total, 3. * k, view.h * view.h / total), p.secondary, 2. * k);
            }
            sf.put(panel, Action::Disabled, Role::Text, &state.lines[from..to].join("\n"));
        }
        let row = r.bottom() - margin - buttons_h;
        if notes {
            let b = Rect::new(x, row, more_w.min((inner - later_w - gap).max(0.)), button);
            let a = action(Op::Notes);
            if ui.hovered(b) || self.focused.as_ref() == Some(&a) {
                ui.gfx.dl.round_rect(b, p.hover, 6. * k);
            }
            ui.gfx.dl.chevron((b.x + 8. * k, b.y + button / 2.), 7. * k, -90. * fraction, 1.3 * k, p.secondary);
            ui.label(Rect::new(b.x + 18. * k, b.y, b.w - 18. * k, button), more, Style::Control, p.text);
            if let Some(n) = sf.put(b, a, Role::Button, more) {
                n.expanded = Some(open);
            }
        }
        let later_x = x + inner - later_w - if stacked || request.is_none() { 0. } else { primary_w + gap };
        let b = Rect::new(later_x, row, later_w, button);
        let a = action(Op::Later);
        dialog_button(ui, b, later, ButtonTone::Secondary, self.focused.as_ref() == Some(&a));
        sf.put(b, a, Role::Button, later);
        if let Some(request) = request {
            let b = if stacked { Rect::new(x, row + button + gap, inner, button) } else { Rect::new(x + inner - primary_w, row, primary_w, button) };
            let a = action(Op::Run(request));
            let tone = if matches!(request, Request::Cancel | Request::CancelPlan) { ButtonTone::Secondary } else { ButtonTone::Primary };
            dialog_button(ui, b, &primary, tone, self.focused.as_ref() == Some(&a));
            sf.put(b, a, Role::Button, &primary);
        }
        sf.parent = parent;
        sf.region = region;
        sf.hits.set_layer(0);
        ui.gfx.dl.fade(first, opacity);
    }
}
