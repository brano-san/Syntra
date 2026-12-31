use super::*;

pub(super) fn stage(phase: LimitPhase, l: Lang) -> &'static str {
    match phase {
        LimitPhase::Automatic | LimitPhase::Consented => {
            if l.0 {
                "Ждёт сброса"
            } else {
                "Waiting for reset"
            }
        }
        LimitPhase::Dispatching => {
            if l.0 {
                "Возобновление"
            } else {
                "Resuming"
            }
        }
        _ => l.t(L::UsageStopped),
    }
}

#[derive(Default)]
pub(super) struct CardText {
    pub(super) area: Rect,
    shown: Option<(NativeId, LimitPhase)>,
    pub(super) first: usize,
    pub(super) last: usize,
    page: usize,
}

impl CardText {
    pub(super) fn scroll(&mut self, x: f32, y: f32, down: bool) -> bool {
        let inside = self.last > 0 && self.area.contains(x, y);
        if inside {
            self.first = if down { (self.first + 1).min(self.last) } else { self.first.saturating_sub(1) };
        }
        inside
    }

    pub(super) fn turn(&mut self) {
        self.first = if self.first >= self.last { 0 } else { (self.first + self.page).min(self.last) };
    }
}

impl App {
    pub(super) fn sync_limits(&mut self, next: &QuotaCache, announce: bool) {
        if next.continuations == self.quota.continuations {
            return;
        }
        self.sidebar_dirty = true;
        for old in &self.quota.continuations {
            if let Some(c) = self.chats.get_mut(&old.session) {
                c.limit_phase = None;
            }
        }
        for w in &next.continuations {
            let previous = self.quota.continuations.iter().find(|p| p.generation == w.generation && w.session == p.session).map(|p| p.phase);
            let Some(chat) = self.chats.get_mut(&w.session) else { continue };
            if w.phase != LimitPhase::Running && !chat.meta.archived {
                chat.limit_phase = Some(w.phase);
            }
            if announce && previous != Some(w.phase) && (previous.is_none() || matches!(w.phase, LimitPhase::Running | LimitPhase::Review)) {
                self.limit_alert(w);
            }
        }
    }

    pub(super) fn limit_for(&self, id: SessionId) -> Option<&Interruption> {
        self.quota.continuations.iter().find(|w| w.session == id && w.phase != LimitPhase::Running)
    }

    pub(super) fn reset_time(&self, w: &Interruption, now: i64) -> String {
        let l = self.lang();
        let Some(reset) = w.limit.resets_at_ms else { return if l.0 { "Время сброса неизвестно" } else { "Reset time unknown" }.into() };
        let time = l.clock(self.zone.local(reset), self.zone.local(now));
        if w.phase.scheduled() && reset > now {
            let minutes = (reset.saturating_sub(now).saturating_add(59999) / 60000).min(u32::MAX as i64) as u32;
            let duration = if minutes < 60 { format!("{} {}", minutes, if l.0 { "мин" } else { "min" }) } else { quota::duration(l, minutes) };
            if l.0 {
                format!("На {time} · через {duration}")
            } else {
                format!("Scheduled for {time} · in {duration}")
            }
        } else if l.0 {
            format!("Сброс в {time}")
        } else {
            format!("Reset at {time}")
        }
    }

    pub(super) fn limit_card<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: SessionId, area: Rect) -> f32 {
        let mut text = self.chats.get_mut(&id).map(|c| std::mem::take(&mut c.limit_text)).unwrap_or_default();
        text.area = Rect::default();
        let top = self.draw_limit_card(ui, id, area, &mut text);
        if let Some(c) = self.chats.get_mut(&id) {
            c.limit_text = text;
        }
        top
    }

    fn draw_limit_card<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: SessionId, area: Rect, text: &mut CardText) -> f32 {
        let Some(wait) = self.limit_for(id) else { return area.bottom() };
        let k = ui.scale;
        if area.h < 40. * k || self.chats.get(&id).is_none_or(|c| c.clearing.is_some() || c.meta.archived) {
            return area.bottom();
        }
        let l = self.lang();
        let p = ui.palette;
        let phase = wait.phase;
        let key = wait.generation.clone();
        let known = wait.limit.resets_at_ms.is_some();
        let mut actions = Vec::new();
        let ask = phase == LimitPhase::Question && (known || !wait.limit.windows.is_empty());
        let passed = ask && wait.limit.resets_at_ms.is_some_and(|at| at <= ui.now_ms);
        let instruction = (wait.limit.resumable && phase != LimitPhase::Dispatching).then(|| format!("{} “{CONTINUE_INSTRUCTION}”", ui.say("Syntra will send:", "Syntra отправит:")));
        if ask {
            actions.push((LimitChoice::Schedule, if passed { ui.say("Check and continue", "Проверить и продолжить") } else { ui.say("Continue after reset", "Продолжить после сброса") }));
            actions.push((LimitChoice::Cancel, ui.say("Stay paused", "Оставить на паузе")));
        } else if phase.scheduled() {
            actions.push((LimitChoice::Cancel, ui.say("Cancel", "Отменить")));
            ui.wake_in(Duration::from_secs(15));
        }
        if phase != LimitPhase::Dispatching && (!known || !ask && !phase.scheduled()) {
            actions.push((LimitChoice::Refresh, ui.say("Refresh", "Обновить")));
            if wait.limit.resumable {
                actions.push((LimitChoice::Resume, ui.say("Continue now", "Продолжить сейчас")));
            }
        }
        let reset = self.reset_time(wait, ui.now_ms);
        let scope = match wait.limit.limit_id.as_str() {
            "five_hour" if wait.limit.windows.is_empty() => ui.say("5 hours", "5 часов"),
            "seven_day" if wait.limit.windows.is_empty() => ui.say("Weekly", "За неделю"),
            "seven_day_opus" => "Opus",
            "seven_day_sonnet" => "Sonnet",
            _ => wait.scope.provider.label(),
        };
        let windows = wait.limit.windows.iter().map(|m| quota::duration(l, *m)).collect::<Vec<_>>().join(" + ");
        let scope = if windows.is_empty() { scope.to_string() } else { format!("{scope} · {windows}") };
        let heading = if passed {
            ui.say("The reset time has passed. Continue this chat?", "Время сброса прошло. Продолжить этот чат?").to_owned()
        } else if ask {
            ui.say("Continue automatically when the limit resets?", "Продолжить автоматически после сброса лимита?").to_owned()
        } else if phase.scheduled() {
            reset.clone()
        } else {
            stage(phase, l).to_owned()
        };
        let detail = if phase.scheduled() && !known {
            format!("{} · {}", scope, ui.say("Will continue only after availability is confirmed. After reopening, Syntra asks first.", "Продолжим только после подтверждения доступности. После перезапуска Syntra сначала спросит."))
        } else if phase.scheduled() {
            format!("{} · {}", scope, ui.say("If Syntra is closed at reset time, it will ask before continuing.", "Если к сбросу Syntra будет закрыта, она спросит перед продолжением."))
        } else if phase == LimitPhase::Review {
            format!("{} · {}", reset, ui.say("Check the last action before continuing manually.", "Проверьте последнее действие и продолжите вручную."))
        } else if passed {
            format!("{} · {}", scope, ui.say("If you already continued this session elsewhere, stay paused.", "Если вы уже продолжили эту сессию в другом месте, оставьте паузу."))
        } else {
            format!("{scope} · {reset}")
        };
        let pad = 12. * k;
        let width = (area.w - 2. * pad).max(k);
        let button_h = ui.line_height(Style::Control).max(18. * k) + 10. * k;
        let line_h = ui.line_height(Style::Strong).max(18. * k);
        let sub_h = ui.line_height(Style::Caption).max(16. * k);
        let gap = 6. * k;
        let mut lines = [""; 8];
        let count = paint::notice_lines(ui, &heading, width, Style::Strong, &mut lines);
        let mut details = [""; 16];
        let n = paint::notice_lines(ui, &detail, width, Style::Caption, &mut details);
        let mut message = [""; 32];
        let m = instruction.as_deref().map_or(0, |text| paint::notice_lines(ui, text, width, Style::Caption, &mut message));
        let widths: Vec<_> = actions.iter().map(|(_, text)| ui.measure(text, Style::Control).ceil() + 20. * k).collect();
        let mut rows = Vec::new();
        let mut offset = 0.;
        let mut row = 0;
        for &w in &widths {
            if offset > 0. && offset + w > width {
                row += 1;
                offset = 0.;
            }
            rows.push((row, offset));
            offset += w + gap;
        }
        let buttons = if actions.is_empty() { 0. } else { (button_h + gap) * (row + 1) as f32 };
        let height = (2. * pad + line_h * count as f32 + sub_h * (n + m) as f32 + buttons).min(area.h - gap);
        let card = Rect::new(area.x, area.bottom() - gap - height, area.w, height);
        ui.gfx.dl.round_rect(card, p.input, 10. * k);
        ui.gfx.dl.outline(card, p.outline, 10. * k, k);
        let inner = card.inset(pad, 0.);
        let mut summary = format!("{heading} · {detail}");
        if let Some(text) = &instruction {
            summary.push_str(&format!("\n{text}"));
        }
        self.surface.put(card, Action::Disabled, Role::Status, &summary);
        let compact = height < buttons + line_h + 2. * pad;
        let block = match actions.len() {
            0 => 0.,
            _ if compact => button_h + gap,
            _ => buttons,
        };
        let edge = if height < block + line_h + 2. * pad { 4. * k } else { pad };
        let start = card.bottom() - edge - (block - gap).max(0.);
        let items = actions.len() as f32;
        let view = Rect::new(inner.x, card.y + edge, width, (card.bottom() - edge - block - card.y - edge).max(0.));
        let rows_of_text = || lines[..count].iter().map(|line| (*line, Style::Strong, line_h)).chain(details[..n].iter().chain(&message[..m]).map(|line| (*line, Style::Caption, sub_h)));
        let total = count + n + m;
        let fits = |rows: &mut dyn Iterator<Item = f32>| {
            let mut used = 0.;
            rows.take_while(|h| {
                used += h;
                used <= view.h + 0.5
            })
            .count()
        };
        let heights: Vec<_> = rows_of_text().map(|(_, _, h)| h).collect();
        text.last = total - fits(&mut heights.iter().rev().copied()).min(total);
        let shown = Some((key.clone(), phase));
        if text.shown != shown {
            text.shown = shown;
            text.first = 0;
        }
        text.first = text.first.min(text.last);
        let page = fits(&mut heights[text.first..].iter().copied());
        text.page = page.max(1);
        let mut y = view.y;
        for (line, style, h) in rows_of_text().skip(text.first).take(page) {
            ui.label(Rect::new(inner.x, y, width, h), line, style, if style == Style::Strong { p.text } else { p.secondary });
            y += h;
        }
        if text.last > 0 {
            text.area = view;
            let label = ui.say("Show more text", "Показать остальной текст");
            self.surface.put(view, Action::LimitText(id), Role::Button, label);
            let track = Rect::new(card.right() - 7. * k, view.y, 3. * k, view.h);
            let length = (track.h * page as f32 / total as f32).max(12. * k).min(track.h);
            let offset = (track.h - length) * text.first as f32 / text.last as f32;
            ui.gfx.dl.round_rect(Rect::new(track.x, track.y + offset, track.w, length), p.secondary.alpha(140), 1.5 * k);
        }
        for (i, (choice, label)) in actions.into_iter().enumerate() {
            let (line, offset) = rows[i];
            let w = if compact { ((width + gap) / items - gap).max(k) } else { widths[i].min(width) };
            let x = if compact { i as f32 * (w + gap) } else { offset };
            let y = if compact { 0. } else { line as f32 * (button_h + gap) };
            let row = Rect::new(inner.x + x, start + y, w, button_h);
            if choice == LimitChoice::Schedule {
                ui.gfx.dl.round_rect(row, p.accent.alpha(44), 6. * k);
            }
            ui.gfx.dl.outline(row, if choice == LimitChoice::Schedule { p.accent } else { p.track }, 6. * k, k);
            self.surface.button(ui, row, Action::LimitChoice(id, key.clone(), choice), label, label);
        }
        card.y - gap
    }
}
