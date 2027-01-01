use super::*;
use tables::number;

pub(in crate::app) fn page_numbers(page: usize, last: usize) -> Vec<Option<usize>> {
    let mut result = Vec::new();
    let first = page.saturating_sub(1).min(last.saturating_sub(3)).max(1);
    result.push(Some(0));
    if first > 1 {
        result.push(None);
    }
    result.extend((first..(first + 3).min(last)).map(Some));
    if first + 3 < last {
        result.push(None);
    }
    if last > 0 {
        result.push(Some(last));
    }
    result
}

impl App {
    fn pager<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32, bottom: bool) -> f32 {
        let (p, k) = (ui.palette, ui.scale);
        let q = &self.stats.query;
        let count = r.history_count;
        let last = count.saturating_sub(1) / q.limit();
        let page = q.page.min(last);
        let start = page * q.limit();
        let limit = q.limit();
        let visible = format!("{}–{} {} {}", start + 1, (start + limit).min(count), ui.say("of", "из"), count);
        let mut left = area.x;
        ui.label(Rect::new(left, y, area.w, 28. * k), &visible, Style::Control, p.secondary);
        left += ui.measure(&visible, Style::Control) + 14. * k;
        self.stats_button(ui, Rect::new(left, y, 74. * k, 30. * k), Op::Menu(Menu::Size), &limit.to_string());
        left += 84. * k;
        if last == 0 {
            return y + 34. * k;
        }
        let jump = format!("{} {} / {}", ui.say("Page", "Стр."), page + 1, last + 1);
        let jw = ui.measure(&jump, Style::Control) + 20. * k;
        if left + jw > area.right() {
            left = area.x;
            y += 34. * k;
        }
        self.stats_button(ui, Rect::new(left, y, jw, 28. * k), Op::Menu(Menu::Page), &jump);
        left += jw + 14. * k;
        let mut buttons = vec![("«".to_string(), Some(0)), ("‹".into(), Some(page.saturating_sub(1)))];
        for n in page_numbers(page, last) {
            buttons.push((n.map_or_else(|| "…".into(), |n| (n + 1).to_string()), n));
        }
        buttons.extend([("›".into(), Some((page + 1).min(last))), ("»".into(), Some(last))]);
        let widths = buttons.iter().map(|(text, _)| (ui.measure(text, Style::Control) + 12. * k).max(26. * k) + 4. * k).collect::<Vec<_>>();
        if left + widths.iter().sum::<f32>() > area.right() {
            left = area.x;
            y += 34. * k;
        }
        for (index, ((text, n), width)) in buttons.into_iter().zip(widths).enumerate() {
            if left + width > area.right() + 4. * k {
                left = area.x;
                y += 32. * k;
            }
            let bounds = Rect::new(left, y, width - 4. * k, 28. * k);
            if let Some(target) = n.filter(|n| *n != page) {
                self.stats_button(ui, bounds, Op::PageButton { target, index, bottom }, &text);
            } else {
                let selected = text == (page + 1).to_string();
                if selected {
                    ui.gfx.dl.round_rect(bounds, p.selected, 6. * k);
                }
                paint::center(ui, bounds, &text, Style::Control, if selected { p.text } else { p.secondary });
            }
            left += width;
        }
        y + 36. * k
    }

    pub(super) fn stats_history<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: &Report, area: Rect, mut y: f32) -> f32 {
        let (p, k, ru) = (ui.palette, ui.scale, ui.russian);
        let (x, w) = (area.x, area.w);
        self.stats.history_top = (y + self.stats.scroll.offset() - area.y - 16. * k).max(0.);
        let chat = self.stats.query.history_chat;
        if let Some(id) = chat {
            self.stats_button(ui, Rect::new(x, y, 104. * k, 28. * k), Op::History(None), ui.say("‹   Chats", "‹   Чаты"));
            let title = format!("{}  ·  {}", ui.say("Turns", "Ходы"), self.stats_name(Dim::Conversation, &id.to_string()));
            self.stats_heading(ui, Rect::new(x + 118. * k, y, w - 118. * k, 28. * k), &title);
        } else {
            self.stats_heading(ui, Rect::new(x, y, w, 28. * k), ui.say("Chat history", "История чатов"));
        }
        y += 34. * k;
        if self.stats.loading && !self.stats.busy {
            ui.label(Rect::new(x, y, w, 28. * k), ui.say("Updating…", "Обновление…"), Style::Control, p.secondary);
            return (y + 30. * k).max(area.bottom() + self.stats.scroll.max() - self.stats.scroll.offset() - 32. * k);
        }
        if r.history_count == 0 {
            ui.label(Rect::new(x, y, w, 28. * k), ui.say("No matching turns", "Нет подходящих ходов"), Style::Control, p.secondary);
            return y + 30. * k;
        }
        y = self.pager(ui, r, area, y, false);
        let wide = w >= 680. * k;
        let header = Rect::new(x, y, w, 30. * k);
        ui.gfx.dl.rect(header, p.input);
        let row_h = if wide { 36. } else { 57. } * k;
        let pad = if wide { 6. } else { 2. } * k;
        let col = |start: f32, end: f32, y: f32| Rect::new(x + start * w + pad, y, w * (end - start) - 2. * pad, 30. * k);
        if chat.is_none() {
            let tokens_start = if wide { 0.81 } else { 0.68 };
            ui.label(col(0., 0.4, y), dimension(Dim::Conversation, ru), Style::Control, p.secondary);
            if wide {
                ui.label(col(0.4, 0.68, y), ui.say("Latest turn", "Последний ход"), Style::Control, p.secondary);
            }
            number(ui, col(if wide { 0.68 } else { 0.4 }, tokens_start, y), metric(Metric::Turns, ru), p.secondary);
            number(ui, col(tokens_start, 1., y), metric(Metric::Tokens, ru), p.secondary);
            y += 30. * k;
            for summary in &r.chats {
                let row = Rect::new(x, y, w, row_h);
                y += row_h;
                if row.bottom() < area.y || row.y > area.bottom() {
                    continue;
                }
                let name = self.stats_name(Dim::Conversation, &summary.session.to_string());
                let action = Action::Stats(Op::History(Some(summary.session)));
                let time = summary.date.get(..16).unwrap_or(&summary.date);
                if ui.hovered(row) || self.focused.as_ref() == Some(&action) {
                    ui.gfx.dl.rect(row, p.hover);
                    self.stats.tooltip = Some(format!("{name}\n{}\n{}  {} / {}", summary.date, ui.say("Token coverage", "С токенами"), summary.measured, summary.turns));
                }
                ui.label(col(0., if wide { 0.4 } else { 1. }, row.y), &format!("›   {name}"), Style::Control, p.text);
                let top = row.y + if wide { 0. } else { 24. * k };
                ui.label(col(if wide { 0.4 } else { 0. }, if wide { 0.68 } else { 0.51 }, top), time, Style::Control, p.secondary);
                number(ui, col(if wide { 0.68 } else { 0.51 }, tokens_start, top), &summary.turns.to_string(), p.text);
                number(ui, col(tokens_start, 1., top), &display(Metric::Tokens, summary.tokens.map(|n| n as f64), ru, false), p.text);
                self.surface.put(row, action, Role::Button, &name);
                ui.gfx.dl.rect(Rect::new(x, y - k, w, k), p.border);
            }
        } else {
            let button_start = if wide { 0.85 } else { (1. - 88. * k / w).max(0.55) };
            let time_end = if wide { 0.7 } else { (button_start - 76. * k / w).max(0.28) };
            ui.label(col(0., if wide { 0.3 } else { time_end }, y), ui.say("Turn time", "Время хода"), Style::Control, p.secondary);
            if wide {
                ui.label(col(0.3, 0.54, y), dimension(Dim::Model, ru), Style::Control, p.secondary);
                ui.label(col(0.54, 0.7, y), dimension(Dim::Status, ru), Style::Control, p.secondary);
            }
            number(ui, col(time_end, button_start, y), metric(Metric::Tokens, ru), p.secondary);
            y += 30. * k;
            for (i, e) in r.history.iter().enumerate() {
                let row = Rect::new(x, y, w, row_h);
                y += row_h;
                if row.bottom() < area.y || row.y > area.bottom() {
                    continue;
                }
                let model = self.stats_name(Dim::Model, e.summary.model.as_deref().unwrap_or_default());
                let status = self.stats_name(Dim::Status, &e.status);
                let text = format!("{}   ·   {}   ·   {status}", e.date, model);
                let action = Action::Reveal(SessionId(e.session), Some(BlockId(e.block)));
                if ui.hovered(row) || self.focused.as_ref() == Some(&action) {
                    ui.gfx.dl.rect(row, p.hover);
                    self.stats.tooltip = Some(format!("{text}\n{}  ·  {}", e.provider.label(), e.environment));
                }
                let time = if time_end * w < 132. * k { e.date.get(11..19) } else { e.date.get(..19) }.unwrap_or(&e.date);
                ui.label(col(0., if wide { 0.3 } else { time_end }, row.y), time, Style::Control, p.text);
                let top = row.y + if wide { 0. } else { 24. * k };
                ui.label(col(if wide { 0.3 } else { 0. }, if wide { 0.54 } else { 0.58 }, top), &model, Style::Control, p.secondary);
                ui.label(col(if wide { 0.54 } else { 0.58 }, if wide { 0.7 } else { 1. }, top), &status, Style::Control, if e.status == "failed" { p.red } else { p.secondary });
                let tokens = e.summary.usage.filter(|u| !u.partial).and_then(|u| u.token_count()).map(|n| n as f64);
                number(ui, col(time_end, button_start, row.y), &display(Metric::Tokens, tokens, ru, false), p.text);
                self.surface.put(row, action, Role::Button, &text);
                if e.activity_known {
                    self.stats_button(ui, Rect::new(area.right() - 85. * k, row.y + 2. * k, 81. * k, 28. * k), Op::Detail(i), ui.say("Metrics", "Метрики"));
                }
                ui.gfx.dl.rect(Rect::new(x, y - k, w, k), p.border);
            }
        }
        if r.history_count > self.stats.query.limit() {
            y = self.pager(ui, r, area, y + 6. * k, true);
        }
        y
    }
}
