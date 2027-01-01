use super::*;
use super::super::paint::{center, wrap_line};

struct Row<'a> {
    index: usize,
    choice: Option<usize>,
    text: &'a str,
    lines: Vec<&'a str>,
    h: f32,
}

fn lines<'a, B: TextBackend>(ui: &mut Ui<'_, B>, mut text: &'a str, w: f32) -> Vec<&'a str> {
    let mut result = Vec::new();
    while !text.is_empty() {
        let (first, rest) = wrap_line(ui, text, w.max(1.), Style::Control);
        if rest.len() >= text.len() {
            break;
        }
        result.push(first);
        text = rest;
    }
    result
}

fn displayed(items: &[Question], form: bool, russian: bool) -> Vec<Question> {
    let show = |text: &str| crate::transcript::visible_controls(syntra_core::phrase::pick(text, russian).into_owned());
    items
        .iter()
        .map(|q| {
            let (header, text) = (show(&q.header), show(&q.text));
            let named = form && !header.trim().is_empty() && header.trim() != text.trim();
            let choices = q.choices.iter().map(|c| QuestionChoice { label: show(&c.label), description: show(&c.description) }).collect();
            Question { text: if named { format!("{header}\n{text}") } else { text }, choices, header, ..q.clone() }
        })
        .collect()
}

fn rows<'a, B: TextBackend>(ui: &mut Ui<'_, B>, items: &'a [Question], page: usize, live: bool, w: f32) -> Vec<Row<'a>> {
    let (k, line) = (ui.scale, ui.line_height(Style::Control));
    let mut rows = Vec::new();
    for (index, q) in items.iter().enumerate().skip(page).take(1) {
        let text = q.text.as_str();
        let body = lines(ui, text, w - 6. * k);
        let h = line * body.len() as f32 + 8. * k;
        rows.push(Row { index, choice: None, text, lines: body, h });
        let free = !live || q.free_text;
        for (j, option) in q.choices.iter().enumerate() {
            let text = option.label.as_str();
            if free && matches!(text.trim().trim_end_matches(['.', '…']).to_lowercase().as_str(), "other" | "другое" | "другой вариант") {
                continue;
            }
            let body = lines(ui, text, w - 38. * k);
            let h = (line * body.len() as f32 + 10. * k).max(32. * k);
            rows.push(Row { index, choice: Some(j), text, lines: body, h });
        }
        if free {
            rows.push(Row { index, choice: None, text: "", lines: vec![], h: ui.line_height(Style::Prose) + 14. * k });
        }
    }
    rows
}

pub(in crate::app) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, sf: &mut Surface, c: &mut Chat, room: Rect, focus: Option<&Action>, ime: &mut Option<Rect>) -> f32 {
    let panel = &mut c.questions;
    panel.area = Rect::default();
    if let Some(stream) = c.streams.get_mut(&Scope::Foreground) {
        stream.view.set_dismissed_questions(&panel.dismissed);
    }
    let id = c.meta.id;
    let (p, k) = (ui.palette, ui.scale);
    let mut room = room;
    if let Some(pending) = c.status.approvals.iter().find(|a| a.worker.is_none() && !a.answered && a.request.pinned_question() && !panel.cards.iter().any(|q| q.request == Some(a.request.id))) {
        let r = Rect::new(room.x, room.bottom() - 30. * k, room.w, 28. * k);
        let full = panel.cards.len() >= 32;
        let label = if full { ui.say("Close a question to reopen the active one", "Закройте вопрос, чтобы вернуть активный") } else { ui.say("Reopen live question", "Вернуть активный вопрос") };
        sf.button(ui, r, if full { Action::Disabled } else { Action::Question(id, pending.block, Op::Reopen(pending.request.id)) }, label, label);
        room.h = (room.h - 32. * k).max(0.);
    }
    if panel.overflow {
        let r = Rect::new(room.x, room.bottom() - 26. * k, room.w, 24. * k);
        let text = ui.say("32 questions pinned · more in chat history", "Закреплено 32 вопроса · остальные в истории");
        ui.label(r, text, Style::Caption, p.amber);
        sf.put(r, Action::Disabled, Role::Status, text);
        room.h = (room.h - 26. * k).max(0.);
        panel.overflow = panel.cards.len() >= 32;
    }
    let count = panel.pages().count();
    let page = panel.page();
    let last = page + 1 == count;
    let busy = panel.cards.iter().any(|c| c.sending.is_some());
    let uncertain = panel.cards.iter().any(|c| c.data.uncertain);
    let all_follow = panel.cards.iter().all(|card| !card.data.form && card.live(&c.status).is_none());
    let expired = panel.cards.iter().any(|card| card.data.form && card.live(&c.status).is_none());
    let Some(card) = panel.cards.get_mut(panel.current) else { return room.bottom() };
    if room.h < 68. * k || room.w < 90. * k {
        return room.bottom();
    }
    let block = card.data.block;
    let action = |op| Action::Question(id, block, op);
    let live = card.live(&c.status);
    let sending = card.sending.is_some();
    let w = (room.w - 32. * k).max(1.);
    let head = 32. * k;
    let foot = 34. * k;
    let reserve = if c.outbox.state.items.is_empty() { 0. } else { 66. * k };
    let max = (room.h * 0.57).clamp(176. * k, 350. * k).min((room.h - reserve - 8. * k).max(122. * k)).min(room.h - 6. * k);
    let shown = displayed(&card.data.items, card.data.form, ui.russian);
    let mut rows = rows(ui, &shown, card.data.page, live.is_some(), w);
    let line = ui.line_height(Style::Prose);
    for row in rows.iter_mut().filter(|row| row.text.is_empty()) {
        let ed = &card.fields[row.index].editor;
        let (height, _) = ed.measure(ui, (w - 40. * k).max(1.), 3. * line, &mut None);
        row.h = row.h.max(height + 14. * k).min((max - head - foot - 4. * k).max(row.h));
    }
    let content = rows.iter().map(|r| r.h).sum::<f32>();
    let missing = panel.incomplete == Some((block, card.data.page));
    let closed = live.is_none() && card.data.structured && !card.data.form;
    card.closure_shown |= closed && !missing && !sending;
    let empty_other = card.empty_answer();
    let title = if empty_other && card.plain(card.data.page) {
        ui.say("Type an answer", "Введите ответ")
    } else if empty_other && (!closed || missing) {
        ui.say("Type an answer or choose an option", "Введите ответ или выберите вариант")
    } else if missing {
        ui.say("Answer required", "Заполните ответ")
    } else if sending {
        ui.say("Sending…", "Отправка…")
    } else if closed && card.data.uncertain {
        ui.say("Request closed · retry may duplicate", "Запрос закрыт · возможен повтор")
    } else if closed {
        ui.say("Request closed · send as follow-up", "Запрос закрыт · ответ отдельным сообщением")
    } else if card.data.uncertain {
        ui.say("Unconfirmed · retry may duplicate", "Нет подтверждения · возможен повтор")
    } else if card.failed {
        ui.say("Not sent · try again", "Не отправлено · повторите")
    } else if live.is_some() {
        ui.say("Answer requested", "Нужен ответ")
    } else if card.data.form {
        ui.say("Form closed", "Форма закрыта")
    } else {
        ui.say("Question", "Вопрос")
    };
    let optional = card.data.items.get(card.data.page).is_some_and(|q| q.optional);
    let header = if optional { format!("{title} · {}", ui.say("optional", "необязательно")) } else { title.to_owned() };
    let height = (head + content + foot + 6. * k).min(max);
    let area = Rect::new(room.x, room.bottom() - height - 5. * k, room.w, height);
    panel.area = area;
    ui.gfx.dl.round_rect(area, p.raised.alpha(255), 12. * k);
    ui.gfx.dl.outline(area, p.outline, 12. * k, k);
    let body = Rect::new(area.x + 12. * k, area.y + head, w, (height - head - foot - 4. * k).max(1.));
    let max_scroll = (content - body.h).max(0.);
    panel.max_scroll = max_scroll;
    panel.step = body.h * 0.75;
    let mut top = 0.;
    let mut active = None;
    for row in &rows {
        if row.text.is_empty() && focus == Some(&Action::Field(Field::Question(id, block, row.index))) && !sending {
            let cursor = card.fields[row.index].editor.draft.cursor;
            active = Some((block, row.index, cursor, top, row.h, body.h));
            if panel.active_field != active {
                card.scroll = card.scroll.max(top + row.h - body.h).min(top);
            }
            break;
        }
        top += row.h;
    }
    panel.active_field = active;
    card.scroll = card.scroll.clamp(0., max_scroll);
    let mut right = area.right() - 5. * k;
    for (op, label, symbol, visible) in [
        (Op::Dismiss, ui.say("Dismiss question", "Скрыть вопрос"), "×", true),
        (Op::Navigate(true), ui.say("Next question", "Следующий вопрос"), "›", count > 1),
        (Op::Navigate(false), ui.say("Previous question", "Предыдущий вопрос"), "‹", count > 1),
        (Op::Scroll(true), ui.say("Scroll question down", "Прокрутить вопрос вниз"), "↓", max_scroll > 0.),
        (Op::Scroll(false), ui.say("Scroll question up", "Прокрутить вопрос вверх"), "↑", max_scroll > 0.),
    ] {
        if !visible {
            continue;
        }
        let width = (if area.w < 260. * k { 22. } else { 27. }) * k;
        right -= width;
        let r = Rect::new(right, area.y + 2. * k, width, head - 4. * k);
        if let Op::Navigate(next) = op {
            let enabled = if next { !last } else { page > 0 };
            if enabled && (ui.hovered(r) || focus == Some(&action(op))) {
                ui.gfx.dl.round_rect(r, p.hover, 6. * k);
            }
            sf.put(r, if enabled { action(op) } else { Action::Disabled }, Role::Button, label);
            ui.gfx.dl.chevron((r.x + r.w * 0.5, r.y + r.h * 0.5), 8. * k, if next { 0. } else { 180. }, 1.4 * k, if enabled { p.text } else { p.decoration });
            if next {
                let counter = format!("{} {} {count}", page + 1, ui.say("of", "из"));
                let width = ui.measure(&counter, Style::Caption) + 4. * k;
                right -= width;
                let label = Rect::new(right, r.y, width, r.h);
                center(ui, label, &counter, Style::Caption, p.text);
                sf.put(label, Action::Disabled, Role::Heading, &counter);
            }
        } else {
            sf.button(ui, r, if sending && op == Op::Dismiss { Action::Disabled } else { action(op) }, label, symbol);
            if op == Op::Dismiss {
                right -= 6. * k;
            }
        }
    }
    let title_rect = Rect::new(body.x, area.y, (right - body.x - 2. * k).max(1.), head);
    ui.label(title_rect, &header, Style::Caption, if missing || card.failed || card.data.uncertain { p.amber } else { p.secondary });
    if let Some(n) = sf.put(title_rect, Action::Disabled, Role::Heading, &header) {
        n.help = Some(header.clone());
        n.show_help = true;
    }
    let old = sf.clip;
    sf.clip(Some(old.map_or(body, |prev| overlap(prev, body))));
    let start = ui.gfx.dl.instances.len();
    let line = ui.line_height(Style::Control);
    let mut y = body.y - card.scroll;
    for row in rows {
        let r = Rect::new(body.x, y, w, row.h);
        y += row.h;
        let plain = card.plain(row.index);
        let field = &mut card.fields[row.index];
        if r.bottom() <= body.y || r.y >= body.bottom() {
            if row.text.is_empty() {
                field.editor.viewport = Rect::default();
            }
            continue;
        }
        let mut x = r.x + 2. * k;
        if let Some(j) = row.choice {
            let selected = field.choice == Some(j) || field.choices.contains(&j);
            let rect = r.inset(k, 2. * k);
            let choice = action(Op::Choose(row.index, j));
            let hover = ui.hovered(rect) && ui.hovered(body) && !sending;
            let focused = focus == Some(&choice);
            let ink = if selected { p.accent } else { p.secondary };
            answer_row(ui, rect, selected, focused, hover);
            let mark = Rect::new(rect.x + 7. * k, rect.y + rect.h / 2. - 8. * k, 16. * k, 16. * k);
            crate::transcript::icons::Glyph::Choice { multiple: card.data.items[row.index].multiple, selected }.draw(ui, mark, ink, false);
            if let Some(n) = sf.put(rect, if sending { Action::Disabled } else { choice }, Role::ToggleButton, row.text) {
                n.selected = Some(selected);
                let desc = &shown[row.index].choices[j].description;
                if !desc.is_empty() {
                    n.help = Some(desc.clone());
                    n.show_help = true;
                }
            }
            x += 28. * k;
        } else if row.text.is_empty() {
            let bounds = r.inset(k, 2. * k);
            let f = Field::Question(id, block, row.index);
            let active = focus == Some(&Action::Field(f)) && !sending;
            let multiple = card.data.items[row.index].multiple;
            let toggle = action(Op::ToggleOther(row.index));
            answer_row(ui, bounds, field.other && !plain, active || focus == Some(&toggle), ui.hovered(bounds) && ui.hovered(body) && !sending);
            let mark = Rect::new(bounds.x + 7. * k, bounds.y + bounds.h / 2. - 8. * k, 16. * k, 16. * k);
            if !plain {
                crate::transcript::icons::Glyph::Choice { multiple: card.data.items[row.index].multiple, selected: field.other }.draw(ui, mark, if field.other { p.accent } else { p.secondary }, false);
            }
            let mut input = bounds;
            if multiple {
                let w = 29. * k;
                if let Some(n) = sf.put(Rect { w, ..bounds }, if sending { Action::Disabled } else { toggle }, Role::ToggleButton, ui.say("Include custom answer", "Включить свой ответ")) {
                    n.selected = Some(field.other);
                }
                input.x += w;
                input.w = (input.w - w).max(k);
            }
            let (hint, name, left) = if plain {
                let answer = ui.say("Your answer", "Ваш ответ");
                (answer, answer, 9. * k)
            } else {
                (ui.say("Other", "Другое"), ui.say("Your answer · Other", "Ваш ответ · Другое"), 29. * k)
            };
            if let Some(caret) = field.editor.draw(ui, Rect::new(bounds.x + left, bounds.y + 5. * k, (bounds.w - left - 9. * k).max(1.), bounds.h - 10. * k), active, hint) {
                *ime = Some(caret);
            }
            if let Some(n) = sf.put(input, if sending { Action::Disabled } else { Action::Field(f) }, Role::Edit, name) {
                field.editor.describe(n, composer::EXPOSED_DRAFT);
                n.selected = (!plain).then_some(field.other);
                n.help = Some(
                    if last {
                        ui.say("Enter to submit · Shift+Enter for a new line", "Enter — отправить · Shift+Enter — новая строка")
                    } else {
                        ui.say("Enter for next question · Shift+Enter for a new line", "Enter — дальше · Shift+Enter — новая строка")
                    }
                    .into(),
                );
            }
            continue;
        } else {
            sf.put(r, Action::Disabled, Role::Text, row.text);
        }
        let mut top = r.y + (r.h - line * row.lines.len() as f32) / 2.;
        for text in row.lines {
            ui.label(Rect::new(x, top, (r.right() - x - 2. * k).max(1.), line), text, Style::Control, p.text);
            top += line;
        }
    }
    ui.gfx.dl.confine(start, body);
    sf.clip(old);
    if max_scroll > 0. {
        let h = (body.h * body.h / content).max(12. * k).min(body.h);
        ui.gfx.dl.round_rect(Rect::new(area.right() - 9. * k, body.y + (body.h - h) * card.scroll / max_scroll, 3. * k, h), p.decoration, 2. * k);
    }
    let mut right = area.right() - 10. * k;
    let short = area.w < 352. * k;
    let send = if !last {
        ui.say("Next", "Далее")
    } else if uncertain {
        ui.say("Retry", "Повторить")
    } else {
        ui.say("Send", "Отправить")
    };
    let primary = if last { Op::Send(live) } else { Op::Next(page) };
    let mut controls = vec![(primary, send, send)];
    if let Some(request) = live {
        let skip = if card.data.items.len() > 1 { ui.say("Skip request", "Пропустить запрос") } else { ui.say("Skip", "Пропустить") };
        controls.push((Op::Skip(request), skip, skip));
    } else if last && all_follow {
        let queue = ui.say("Queue", "В очередь");
        let insert = ui.say("Insert into composer", "Вставить в поле ввода");
        controls.push((Op::Queue, queue, queue));
        controls.push((Op::Insert, insert, if short { ui.say("Insert", "Вставить") } else { insert }));
    }
    let cap = (area.w - 16. * k) / controls.len() as f32;
    for (op, label, text) in controls {
        let width = (ui.measure(text, Style::Control) + 20. * k).min(cap);
        right -= width;
        let r = Rect::new(right, area.bottom() - foot, (width - 2. * k).max(1.), foot - 6. * k);
        let enabled = (!empty_other || matches!(op, Op::Skip(_))) && (matches!(op, Op::Next(_)) || !busy && (!expired || matches!(op, Op::Skip(_))));
        let a = if enabled { action(op) } else { Action::Disabled };
        if op == primary && enabled {
            ui.gfx.dl.round_rect(r, if ui.hovered(r) { p.focus } else { p.accent }, 7. * k);
            center(ui, r, text, Style::Control, p.on_accent);
            sf.put(r, a, Role::Button, label);
        } else {
            sf.button(ui, r, a, label, text);
        }
    }
    area.y - 3. * k
}

fn answer_row<B: TextBackend>(ui: &mut Ui<'_, B>, area: Rect, selected: bool, focused: bool, hover: bool) {
    let (p, k) = (ui.palette, ui.scale);
    let fill = if selected {
        navigation::mix(p.input, p.accent, 0.12)
    } else if hover {
        p.hover
    } else {
        p.input
    };
    ui.gfx.dl.round_rect(area, fill, 7. * k);
    ui.gfx.dl.outline(area, if selected { p.accent } else { p.outline }, 7. * k, k);
    if focused {
        ui.gfx.dl.outline(area.inset(2. * k, 2. * k), p.focus, 5. * k, k);
    }
}
