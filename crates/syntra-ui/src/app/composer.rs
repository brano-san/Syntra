use super::*;
use super::paint::{center, notice_lines};
mod footer;
mod prompt;
mod attachments;
pub(super) use attachments::{Preview, Strip};
pub(super) use footer::{FooterMode, provider};
pub(super) use prompt::PromptSuggestion;
impl App {
    pub(super) fn body<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: SessionId, r: Rect, focused: bool, ime: &mut Option<Rect>) {
        let folder = self.folder_status(id);
        let Some(chat) = self.chats.get_mut(&id) else { return };
        let expanded = chat.editor.expanded && chat.scope == Scope::Foreground;
        let expansion = chat.composer_expansion.follow(ui, f32::from(expanded), 195);
        let blend = |from: f32, to: f32| from + (to - from) * expansion;
        let c = &self.chats[&id];
        let p = ui.palette;
        let k = ui.scale;
        let l = Lang(ui.russian);
        let reading = ui.reading_column(r);
        let wide = r.inset((14. * k).min(r.w / 6.), 0.);
        let column = Rect { x: blend(reading.x, wide.x), w: blend(reading.w, wide.w), ..r };
        let (x, w) = (column.x, column.w);

        self.surface.region = Some(Region::Composer);
        let mut r = r;
        if c.scope == Scope::Foreground && r.h >= 260. * k {
            if let Some(parent) = self.review_parent(c) {
                let to = parent.meta.id;
                let label = format!("{} · {}", ui.say("Back to source chat", "К исходному чату"), parent.title(l));
                let row = Rect::new(x, r.y, w, 30. * k);
                ui.label(row, &label, Style::Control, p.blue);
                self.surface.put(row, Action::Reveal(to, None), Role::Button, &label);
                r.y += row.h;
                r.h -= row.h;
            }
        }
        let new = !c.started;
        let project = if c.meta.projectless() { l.t(L::Projectless) } else { self.projects.iter().find(|p| p.id == c.meta.project).map_or(l.t(L::Project), |p| &p.name) };
        let toolbar = footer::Footer::new(ui, self, c, project, column);
        let clearing = c.clearing.is_some();
        let wakeup = c.status.connection.zip(c.status.wakeup_ms);
        let api = self.api_key_billing(&c.meta.quota_scope(), Some(c));
        let status = if clearing {
            l.t(if c.pending.is_some() { L::ClearQueued } else { L::ClearWaiting }).to_owned()
        } else if c.clear_failed {
            l.t(L::ClearRetry).to_owned()
        } else if let Some((_, at)) = wakeup {
            let clock = l.clock(self.zone.local(at), self.zone.local(now_ms()));
            format!("{} {clock} · {}", ui.say("Wake at", "Пробуждение в"), ui.say("Stop waiting", "Отменить ожидание"))
        } else if api {
            ui.say("API key, pay per use", "API-ключ, оплата по расходу").to_owned()
        } else {
            self.codex_status(c, l)
        };
        let pet = self.settings.footer.pet && !clearing && !c.clear_failed && c.meta.provider == ProviderKind::Codex && c.scope == Scope::Foreground && matches!(self.settings.codex_ui.pet.as_str(), "cat" | "dog" | "owl");
        let status_height = if status.is_empty() && !pet { 0. } else { ui.line_height(Style::Caption).max(24. * k) };
        let startup = self.before_send(c);
        let account = self.account_line(c);
        let startup_height = if startup.is_some() || account.is_some() { (ui.line_height(Style::Caption) + 4. * k).max(22. * k) } else { 0. };
        let show_prompt = self.prompt_suggestion_visible(id);
        let shared = self.shared_folder(c);
        let queue_steer = self.queue_steer(c);
        let Some(c) = self.chats.get_mut(&id) else { return };
        c.footer_mode = toolbar.mode;
        let chip = c.strip.height(ui, &c.editor.draft.attachments);
        let footer = toolbar.height(k) + status_height + startup_height;
        if c.scope != Scope::Foreground {
            let input = Rect::new(x, r.bottom() - toolbar.height(k) - 36. * k, w, 36. * k);
            self.surface.worker_space.insert(id, Rect::new(r.x, r.y, r.w, (input.y - r.y).max(0.)));
            workers::read_history(c, self.settings.enabled(c.meta.provider), &mut self.effects);
            let start = workers::inspector(ui, &mut self.surface, c, column, input, &self.zone);
            toolbar.draw(ui, &mut self.surface, self.popup.as_ref(), input, self.focused.as_ref().filter(|_| self.tabbed));
            let document = Rect::new(r.x, start, r.w, (input.y - start).max(0.));
            self.transcript_area(ui, id, document, input.y);
            return;
        }
        let suggesting = self.suggestions.as_ref().is_some_and(|s| s.session == id);
        let compact = r.h < 240. * k || self.settings.appearance.compact;
        let line = ui.line_height(Style::Prose);
        let spacious = new && r.h >= footer + chip + (if suggesting { 186. } else { 124. }) * k;
        let live = c.live();
        let sending = c.pending.is_some() || c.outbox.adding.is_some() || c.outbox.taking.is_some();
        let filled = !sending && c.attaching == 0 && (!c.editor.draft.text.trim().is_empty() || !c.editor.draft.attachments.is_empty());
        let steer = live.is_some() && c.can_steer() && filled;
        let padding = if spacious { 60. } else { 22. } * k;
        let attachments = c.meta.provider.supports_file_references();
        let mut edit_width = (reading.w
            - if spacious {
                28.
            } else if !attachments {
                58.
            } else if steer {
                126.
            } else {
                86.
            } * k)
            .max(1.);
        let minimum = if spacious { 80. * k } else { (line + padding).max(46. * k) };
        let max_height = (r.h * 0.40).min(248. * k).min(r.h - footer - chip - 68. * k).max(minimum);
        let limit = max_height - padding;
        let (content, mut measured) = if expansion >= 1. { (line, None) } else { c.editor.measure(ui, edit_width, limit, &mut self.surface.composer_layout) };
        let toggle = expanded || expansion > 0. || (content >= limit && (!c.editor.draft.text.is_empty() || !c.editor.preedit.text.is_empty()) && measured.as_ref().is_none_or(|layout| layout.height() > limit));
        let collapsed = (content + padding).max(minimum) + chip;
        let full = (r.h - footer - 14. * k - c.outbox.composer_clearance(k)).max(80. * k + chip);
        let height = blend(collapsed, full);
        let mut left = if spacious || !attachments { 14. } else { 42. } * k;
        if toggle && (spacious || !attachments || collapsed - chip < 72. * k) {
            left += 28. * k;
            edit_width = (edit_width - 28. * k).max(1.);
            measured = None;
        }
        if expansion > 0. {
            left = blend(left, 42. * k);
            edit_width = blend(edit_width, (wide.w - 56. * k).max(1.));
            measured = None;
        }
        let greeting = if shared.is_some() && !suggesting {
            (r.h - collapsed - footer).clamp(0., 66. * k)
        } else if spacious && r.h - collapsed - footer > 68. * k {
            66. * k
        } else {
            0.
        };
        let available = (r.h - collapsed - footer).max(0.);
        let top = if new { blend(r.y + ((available + greeting) * 0.5).max(if suggesting { 70. * k } else { 0. }).min(available), r.bottom() - full - footer) } else { r.bottom() - height - footer };
        let greeting = greeting.min((top - r.y).max(0.));
        let input = Rect::new(x, top, w, height);
        self.surface.worker_space.insert(id, Rect::new(r.x, r.y, r.w, (top - r.y).max(0.)));
        if let Some(review) = shared.filter(|_| !suggesting && greeting >= 22. * k) {
            shared_folder::draw(ui, &mut self.surface, review, Rect::new(x, top - greeting, w, greeting));
        } else if greeting >= 44. * k && !suggesting {
            let rect = Rect::new(x, (top - greeting).max(r.y), w, 44. * k);
            let scale = ui.text_scale;
            let natural = ui.measure(l.t(L::Greeting), Style::Greeting);
            ui.text_scale *= ((w - 3. * k) / natural).clamp(0.55, 1.);
            center(ui, rect, l.t(L::Greeting), Style::Greeting, p.text);
            ui.text_scale = scale;
            self.surface.node(id.0 ^ 0x2000000000000000, Some(self.surface.parent), Role::Heading, l.t(L::Greeting), rect);
        }
        let focus = focused && self.focus == Region::Composer && self.popup.is_none() && self.focused.as_ref().is_none_or(|a| matches!(a, Action::Field(Field::Composer(_))));
        ui.gfx.dl.round_rect(input, p.input, 14. * k);
        ui.gfx.dl.outline(
            input,
            if self.drop == Some(id) {
                p.accent
            } else if focus {
                p.focus.alpha(180)
            } else {
                p.outline
            },
            14. * k,
            k,
        );
        let suggestion = c.prompt_suggestion.as_ref().filter(|_| show_prompt).and_then(|s| s.text.as_deref());
        if let Some(node) = self.surface.put(input, Action::Field(Field::Composer(id)), Role::Edit, l.t(L::Prompt)) {
            c.editor.describe(node, 4096);
            if let Some(text) = suggestion {
                node.help = Some(format!("{text} · {}", ui.say("Tab to insert · Esc to dismiss", "Tab — вставить · Esc — скрыть")));
            } else if live.is_some() {
                node.help = Some(ui.say("Messages wait for the next turn", "Сообщения ждут следующего хода").into());
            }
        }
        if chip > 0. || !c.editor.draft.attachments.is_empty() {
            let mut strip = attachments::Renderer { surface: &mut self.surface, thumbnails: &mut self.thumbnails, info: &self.image_info, effects: &mut self.effects };
            strip.draw(ui, &mut c.strip, &c.editor.draft, id, input, chip);
        }
        let bottom = input.bottom() - 38. * k;
        if attachments {
            let attach = Rect::new(x + 7. * k, bottom, 30. * k, 30. * k);
            if ui.hovered(attach) && folder.is_none() {
                ui.gfx.dl.circle(attach, p.track)
            }
            let color = if folder.is_some() { p.decoration } else { p.text };
            for (dx, dy) in [(8., 14.2), (14.2, 8.)] {
                ui.gfx.dl.round_rect(Rect::new(attach.x + dx * k, attach.y + dy * k, (30. - 2. * dx) * k, (30. - 2. * dy) * k), color, k)
            }
            self.surface.put(attach, if folder.is_some() { Action::Disabled } else { Action::Attach(id) }, Role::Button, l.t(L::Attach));
        }
        if toggle {
            let b = Rect::new(x + if left > 42. * k { 40. } else { 8. } * k, top + chip + 7. * k, 26. * k, 26. * k);
            expansion_button(ui, &mut self.surface, id, b, expanded);
        }
        let inset = if spacious { 12. * k } else { (collapsed - chip - content) * 0.5 };
        let edit = Rect::new(x + left, top + blend(inset, 12. * k) + chip, edit_width, height - blend(padding, 60. * k) - chip);
        let hint = if let Some(text) = suggestion {
            prompt::draw(ui, edit, text);
            ""
        } else if let Some(status) = folder {
            l.t(status)
        } else if c.attaching > 0 {
            l.t(L::Attaching)
        } else if ui.measure(l.t(L::Prompt), Style::Prose) > edit.w {
            l.t(L::ShortPrompt)
        } else {
            l.t(L::Prompt)
        };
        if let Some(caret) = c.editor.draw_measured(ui, edit, focus, hint, measured.as_ref()) {
            *ime = Some(caret)
        }
        if let Some(layout) = measured.filter(|layout| layout.heap_bytes() <= 32 * 1024) {
            self.surface.composer_layout = Some(layout);
        }
        let send = Rect::new(input.right() - 38. * k, bottom, 30. * k, 30. * k);
        let interrupting = c.interrupt.is_some() || c.status.turn.as_ref().is_some_and(|t| t.interrupting);
        let delivery = c.delivery_wait();
        let waiting = delivery.is_some();
        let generating = live.is_some() || waiting;
        let (a, hint) = if let Some((conn, turn)) = live {
            if steer && !interrupting {
                let b = Rect::new(send.x - 36. * k, bottom, 30. * k, 30. * k);
                if ui.hovered(b) {
                    ui.gfx.dl.circle(b, p.track)
                }
                let pt = |(x, y): (f32, f32)| (b.x + x * k, b.y + y * k);
                ui.gfx.dl.polyline(&[(9., 21.), (21., 9.)].map(pt), 1.7 * k, p.text);
                ui.gfx.dl.polyline(&[(11., 9.), (21., 9.), (21., 19.)].map(pt), 1.7 * k, p.text);
                if let Some(node) = self.surface.put(b, Action::Submit(id, Some((conn, turn.clone()))), Role::Button, l.t(L::Steer)) {
                    node.show_help = true;
                    let help = if c.meta.provider == ProviderKind::Claude {
                        ui.say("Claude may read this after a tool call or in the next turn", "Claude может прочитать уточнение после вызова инструмента или в следующем ходе")
                    } else {
                        ui.say("Steer the active turn without stopping it", "Уточнить текущий ход без остановки")
                    };
                    node.help = Some(help.into());
                }
            }
            if c.status.force_stop_available {
                (Action::Open(Panel::ForceStop(id, conn, turn)), L::Stop)
            } else if interrupting {
                (Action::Disabled, L::Stop)
            } else if c.status.ready.as_ref().is_some_and(|r| r.capabilities.interrupt) {
                (Action::Stop(id, conn, turn), L::Stop)
            } else {
                (Action::Disabled, L::UnsupportedStop)
            }
        } else if let Some((conn, key)) = delivery {
            (Action::StopDeliveryWait(id, conn, key), L::Stop)
        } else {
            let hint = if let Some(status) = folder {
                status
            } else if c.attaching > 0 {
                L::Attaching
            } else if sending {
                L::Waiting
            } else if !self.settings.enabled(c.meta.provider) {
                L::Disabled
            } else if c.meta.root.path.is_empty() {
                L::Choose
            } else if !c.outbox.state.items.is_empty() {
                L::QueueAdd
            } else {
                L::Send
            };
            (if folder.is_none() && filled && self.settings.enabled(c.meta.provider) { Action::Submit(id, None) } else { Action::Disabled }, hint)
        };
        let enabled = a != Action::Disabled;
        let busy = if generating { interrupting && !enabled } else { sending || c.attaching > 0 };
        let failed = matches!(c.status.link, Link::Lost { .. }) && !generating;
        let (fill, ink) = if !enabled {
            (p.track, p.secondary)
        } else if failed {
            (p.red, p.on_accent)
        } else if generating {
            (p.text, p.background)
        } else {
            (p.accent, p.on_accent)
        };
        ui.gfx.dl.circle(send, fill);
        if enabled && ui.hovered(send) {
            ui.gfx.dl.ring(send, p.glow.alpha(100), 1.6 * k)
        }
        if busy {
            for dx in [7., 13., 19.] {
                ui.gfx.dl.circle(Rect::new(send.x + dx * k, send.y + 13. * k, 4. * k, 4. * k), ink)
            }
        } else if generating {
            ui.gfx.dl.round_rect(send.inset(9.5 * k, 9.5 * k), ink, 1.5 * k)
        } else {
            ui.gfx.dl.round_rect(Rect::new(send.x + 14. * k, send.y + 8.5 * k, 2. * k, 14. * k), ink, k);
            ui.gfx.dl.polyline(&[(8.5, 15.), (15., 8.5), (21.5, 15.)].map(|(x, y)| (send.x + x * k, send.y + y * k)), 2. * k, ink)
        }
        if let Some(node) = self.surface.put(send, a, Role::Button, l.t(hint)) {
            if c.status.force_stop_available {
                node.show_help = true;
                node.name = ui.say("Stop chat process", "Остановить процесс чата").into();
                node.help = Some(node.name.clone());
            } else if waiting {
                node.show_help = true;
                node.help = Some(ui.say("Stop waiting for delivery confirmation · The message may still be processed", "Перестать ждать подтверждения доставки · Сообщение ещё может быть обработано").into());
            } else if interrupting {
                node.help = Some(ui.say("Stopping…", "Остановка…").into());
            } else if generating && enabled {
                node.show_help = true;
                node.help = Some(ui.say("Stop the current conversation turn · Esc in the composer", "Остановить текущий ход чата · Esc в поле ввода").into());
            }
        }
        toolbar.draw(ui, &mut self.surface, self.popup.as_ref(), input, self.focused.as_ref().filter(|_| self.tabbed));
        let mut startup_row = Rect::new(x, input.bottom() + footer - status_height - startup_height, w, startup_height);
        if let Some(account) = &account {
            let limit = if startup.is_some() { w * 0.5 } else { w };
            let row = Rect { w: (ui.measure(account, Style::Caption).ceil() + 12. * k).min(limit), ..startup_row };
            ui.label(row.inset(6. * k, 0.), account, Style::Caption, p.secondary);
            if let Some(node) = self.surface.put(row, Action::Open(Panel::Accounts(Some(id))), Role::Button, account) {
                node.show_help = ui.measure(account, Style::Caption) > row.w - 12. * k;
            }
            startup_row.x += row.w;
            startup_row.w -= row.w;
        }
        if let Some(startup) = startup {
            availability::draw(ui, &mut self.surface, startup, startup_row);
        }
        if status_height > 0. {
            let mut row = Rect::new(x, input.bottom() + footer - status_height, w, status_height);
            if pet {
                let icon = Rect::new(row.x, row.y, (28. * k).min(row.w), row.h);
                codex_extra::draw_pet(ui, icon, &self.settings.codex_ui.pet, c.status.turn.is_some());
                self.surface.put(icon, Action::Open(Panel::CodexExtra(id, L::CodexPet)), Role::Button, l.t(L::CodexPet));
                row.x += icon.w;
                row.w -= icon.w;
            }
            if c.clear_failed {
                let keep = l.t(L::KeepContext);
                let width = (ui.measure(keep, Style::Caption) + 8. * k).min(row.w * 0.49);
                let keep_area = Rect::new(row.right() - width, row.y, width, row.h);
                row.w = (row.w - width - 6. * k).max(0.);
                ui.label(row, &status, Style::Caption, p.red);
                self.surface.put(row, Action::Open(Panel::Clear(id)), Role::Button, &status);
                ui.label(keep_area, keep, Style::Caption, p.blue);
                self.surface.put(keep_area, Action::KeepContext(id), Role::Button, keep);
            } else {
                ui.label(
                    row,
                    &status,
                    Style::Caption,
                    if api {
                        p.amber
                    } else if clearing {
                        p.blue
                    } else {
                        p.secondary
                    },
                );
            }
            if clearing {
                self.surface.put(row, Action::Disabled, Role::Status, &status);
            } else if let Some((conn, at)) = wakeup {
                if let Some(node) = self.surface.put(row, Action::CancelWakeupWait(id, conn, at), Role::Button, &status) {
                    node.help = Some(ui.say("Resume the idle timeout. Claude may still wake up.", "Вернуть таймер простоя. Claude всё ещё может проснуться.").into());
                    node.show_help = true;
                }
            } else if api {
                self.surface.put(row, Action::Open(Panel::Accounts(Some(id))), Role::Status, &status);
            } else if !c.clear_failed && !status.is_empty() {
                self.surface.put(row, Action::Open(Panel::CodexExtra(id, L::CodexStatusline)), Role::Status, &status);
            }
        }
        let queue = queue::Context { enabled: self.settings.enabled(c.meta.provider), steer: queue_steer, focus: self.focused.as_ref().filter(|_| focused && self.popup.is_none()), capture: self.capture.as_ref(), ime };
        let mut y = queue::draw(ui, &mut self.surface, c, queue, Rect::new(x, r.y, w, top - r.y));
        if new || expansion >= 1. || y - r.y < 18. * k {
            if !new {
                if let Some(stream) = c.current_mut() {
                    stream.bounds = Rect::default();
                }
            }
            return;
        }
        let target = &c.meta.root.target;
        let setup = self.setup.get(&(c.meta.provider, target.clone(), c.meta.history.login));
        let login = !target.is_local() && matches!(setup, Some(ProviderSetup::SignedOut { .. }));
        let recovery = c.meta.history.issue.filter(|_| c.status.connection.is_none() && self.settings.enabled(c.meta.provider));
        let paused = c.outbox.state.pause == Some(QueuePause::Unanswered) && c.status.turn.is_none();
        let unanswered = !login && (c.outbox.state.waiting || paused) && matches!(c.status.link, Link::Ready);
        if self.settings.enabled(c.meta.provider) && (recovery.is_some() || login || unanswered || matches!(c.status.link, Link::Lost { .. })) {
            let (lost, detail) = match &c.status.link {
                Link::Lost { reason: DisconnectReason::SignedOut, .. } if matches!(setup, Some(ProviderSetup::Ready { .. })) => (None, ""),
                Link::Lost { reason, detail, .. } => (Some(*reason), detail.as_str()),
                _ => (None, ""),
            };
            let reason = l.pick(detail);
            let mut msg = match setup {
                Some(ProviderSetup::SignedOut { .. }) if c.meta.history.login.is_some() => {
                    if l.0 { "Войдите в профиль через Настройки → Провайдеры → Аккаунты" } else { "Sign in via Settings → Providers → Accounts" }.into()
                }
                Some(ProviderSetup::SignedOut { command, .. }) if login => {
                    let current = self.targets.iter().find(|t| *t == target).unwrap_or(target);
                    format!("{} · {} · {command}", l.t(L::SignedOut), l.target(current))
                }
                Some(ProviderSetup::SignedOut { command, .. }) => format!("{} · {command}.", l.t(L::Login)),
                Some(ProviderSetup::Foreign { .. }) => l.t(L::Foreign).to_owned(),
                Some(ProviderSetup::Missing { .. }) => l.t(L::Install).to_owned(),
                _ => l
                    .t(match lost {
                        Some(DisconnectReason::SignedOut) => L::Login,
                        Some(DisconnectReason::ExecutableMissing) => L::Install,
                        _ => L::Disconnected,
                    })
                    .to_owned(),
            };
            if lost == Some(DisconnectReason::ExecutableMissing) && !reason.trim().is_empty() && !matches!(setup, Some(ProviderSetup::SignedOut { .. })) {
                msg.clear();
                msg.push_str(reason.trim());
            } else if !reason.trim().is_empty() {
                if !msg.ends_with(['.', '!', '?', '…']) {
                    msg.push('.')
                }
                msg.push(' ');
                msg.push_str(reason.trim());
                if !msg.ends_with(['.', '!', '?', '…']) {
                    msg.push('.')
                }
            }
            if unanswered {
                msg = if paused {
                    ui.say("Codex did not confirm the previous message. Check the chat, then continue the queue or reconnect.", "Codex не подтвердил предыдущее сообщение. Проверьте чат, затем продолжите очередь или подключитесь заново.")
                } else {
                    ui.say("The turn is over, but Codex has not confirmed the message. The queue will pause if there is no reply.", "Ход завершён, но Codex не подтвердил сообщение. Если ответа не будет, очередь встанет на паузу.")
                }
                .to_owned();
            }
            let (action, label) = if let Some(issue) = recovery {
                msg = recovery::explanation(l, issue).to_owned();
                (Action::Open(Panel::Recover(id)), l.t(L::Recover))
            } else if login {
                (Action::Open(Panel::Setup(id)), l.t(L::SignIn))
            } else {
                (Action::Reconnect(id), l.t(L::Reconnect))
            };
            let bw = (ui.measure(label, Style::Control) + 20. * k).min(w);
            let stack = w - bw < 100. * k;
            let mw = if stack { w } else { w - bw - 10. * k };
            let notice_style = if compact { Style::Caption } else { Style::Control };
            let line = ui.line_height(notice_style);
            let mut lines = [""; 6];
            let space = y - r.y - if stack { 42. * k } else { 10. * k };
            let limit = ((space / line) as usize).clamp(1, lines.len());
            let count = notice_lines(ui, &msg, mw, notice_style, &mut lines[..limit]);
            let text_h = line * count.max(1) as f32;
            let bh = (line + 6. * k).max(26. * k);
            let row_h = if stack { text_h + bh + 4. * k } else { text_h.max(bh) };
            y -= row_h + 6. * k;
            let alert = Rect::new(x, y + (if stack { 0. } else { (row_h - text_h) / 2. }), mw, text_h);
            self.surface.put(alert, Action::Disabled, Role::Alert, &msg);
            for (i, text) in lines[..count].iter().enumerate() {
                ui.label(Rect::new(x, alert.y + i as f32 * line, mw, line), text, notice_style, if unanswered { p.amber } else { p.red });
            }
            let b = Rect::new(if stack { x } else { x + w - bw }, y + if stack { text_h + 4. * k } else { (row_h - bh) / 2. }, bw, bh);
            ui.gfx.dl.round_rect(b, p.input, 6. * k);
            ui.gfx.dl.outline(b, p.track, 6. * k, k);
            self.surface.button(ui, b, action, label, label);
        }
        if c.imported_copy() && self.settings.enabled(c.meta.provider) && y - r.y >= 38. * k {
            let label = l.t(L::ImportMessages);
            let short = ui.say("Add messages…", "Добавить реплики…");
            let text = if ui.measure(label, Style::Control) + 20. * k <= w { label } else { short };
            let width = (ui.measure(text, Style::Control) + 20. * k).min(w);
            y -= 32. * k;
            let button = Rect::new(x, y, width, 26. * k);
            ui.gfx.dl.outline(button, p.track, 6. * k, k);
            self.surface.button(ui, button, Action::Open(Panel::Context(id)), label, text);
        }
        let y = self.limit_card(ui, id, Rect::new(x, r.y, w, (y - r.y).max(0.)));
        self.transcript_area(ui, id, r, y)
    }

    fn transcript_area<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: SessionId, r: Rect, mut y: f32) {
        let Some(c) = self.chats.get_mut(&id) else { return };
        let p = ui.palette;
        let k = ui.scale;
        let l = Lang(ui.russian);
        let column = ui.reading_column(r);
        let (x, w) = (column.x, column.w);
        self.surface.region = Some(Region::Document);
        let Some(s) = c.streams.get_mut(&c.scope) else {
            self.surface.button(ui, Rect::new(x, r.y + 12. * k, w, 32. * k), Action::Reload(id), l.t(L::Reload), l.t(L::Reload));
            return;
        };
        let approval = c.status.approvals.iter().any(|a| !a.answered && !c.answered.contains(&a.request.id));
        let threshold = if s.latest.shown { 12. } else { 42. };
        let can_jump = y - r.y >= if approval { 118. } else { 88. } * k;
        let approval_space = if approval && (c.scope != Scope::Foreground || !s.view.following()) { 30. * k } else { 0. };
        let viewport = Rect::new(r.x, r.y + 8. * k, r.w, (y - r.y - 18. * k - approval_space).max(0.));
        let (doc, shift) = if let Some(width) = self.splits.column {
            let current = ui.reading_column(viewport);
            let target = ui.reading_column(Rect { w: width, ..viewport });
            let reflow = s.bounds.w <= 0. || (current.w - target.w).abs() <= 24. * k;
            let doc = Rect { x: if s.bounds.w > 0. { s.bounds.x } else { viewport.x }, w: if reflow { width } else { s.bounds.w }, ..viewport };
            (doc, current.x - ui.reading_column(doc).x)
        } else {
            self.transitions.document(s.bounds, viewport)
        };
        let moving = self.autoscroll.as_mut().is_some_and(|scroll| scroll.advance(ui.now, id, viewport, s));
        s.shift = shift;
        let tab_focus = match self.focused {
            Some(Action::DocumentItem(owner, key)) if owner == id && self.popup.is_none() => Some(key),
            _ => None,
        };
        let changed = s.view.set_provider(c.meta.provider) | s.view.set_tab_focus(tab_focus);
        let reuse = !changed && !self.refresh_docs && s.bounds == doc && !s.draw.is_empty() && s.view.hidden == self.navigation.hidden;
        s.view.hidden = self.navigation.hidden;
        s.bounds = doc;
        let title = match &c.scope {
            Scope::Foreground if c.meta.title.is_empty() => l.t(L::Main),
            Scope::Foreground => &c.meta.title,
            Scope::Worker(worker) => c.workers.get(worker).map_or(l.t(L::Workers), |w| w.title.as_str()),
        };
        let doc_node = self.surface.put(viewport, Action::Doc(id), Role::List, &l.pick(title)).map(|n| n.id).unwrap_or(self.surface.parent);
        let mut effects = vec![];
        if s.loading {
            center(ui, viewport, l.t(L::Loading), Style::Control, p.secondary)
        } else if doc.h > 0. {
            let first = ui.gfx.dl.instances.len();
            if reuse {
                ui.gfx.dl.instances.extend_from_slice(&s.draw);
            } else {
                let find = self.popup.as_ref().filter(|p| p.kind == Panel::Find(id)).map_or("", |p| p.editor.draft.text.as_str());
                let context = doc::DocContext { root: &c.meta.root, status: &c.status, find, budget: &self.layout_budget, leaves: &s.leaves, images: &self.image_info };
                let previous = ui.next_frame.take();
                let pointer = ui.pointer;
                ui.pointer = pointer.filter(|&(x, y)| viewport.contains(x, y)).map(|(x, y)| (x - shift, y));
                s.view.zone.clone_from(&self.zone);
                let stats = s.view.content_frame(ui, doc, &mut s.document, &context, &mut effects);
                if self.navigation.hidden {
                    ui.next_frame = None;
                }
                ui.pointer = pointer;
                let idle = !moving && ui.next_frame.is_none() && !stats.pending;
                if let Some(delay) = previous {
                    ui.wake_in(delay)
                }
                ui.gfx.dl.confine(first, doc);
                if stats.pending {
                    ui.animate()
                }
                s.visible = stats.visible;
                s.document.touch(stats.keep);
                let instances = &ui.gfx.dl.instances[first..];
                let cap = 32768 / self.solved.panes.len().max(1);
                s.draw.clear();
                if s.draw.capacity() > cap {
                    s.draw = Vec::new()
                }
                if idle && instances.len() <= cap && !instances.iter().any(|i| i.texture_id().is_some()) {
                    s.draw.reserve_exact(instances.len());
                    s.draw.extend_from_slice(instances)
                }
            }
            s.view.paint_progress(ui, doc, &s.document, &c.status);
            if shift != 0. {
                ui.gfx.dl.shift(first, shift, 0.);
            }
            if doc != viewport {
                ui.gfx.dl.confine(first, viewport);
            }
            for mut thumb in s.view.scroll_thumbs() {
                thumb.x += shift;
                self.surface.feedback.thumb(ui, thumb);
            }
            for source in s.view.nodes() {
                let mut node = Node { parent: source.parent.or(Some(doc_node)), name: self.surface.node_name(&source.name), value: source.value.clone(), help: source.help.clone(), ..*source };
                if viewport != doc {
                    node.bounds.x += shift;
                    node.bounds = overlap(node.bounds, viewport);
                }
                if let Some(pane) = self.surface.pane_clip {
                    node.bounds = overlap(node.bounds, pane);
                }
                for text in std::iter::once(&mut node.name).chain(node.value.iter_mut()).chain(node.help.iter_mut()) {
                    if let std::borrow::Cow::Owned(chosen) = l.pick(text) {
                        *text = chosen
                    }
                }
                if node.focusable && node.enabled && matches!(node.role, Role::Button | Role::ToggleButton | Role::Link | Role::Edit) {
                    self.surface.actions.push((node.id, Action::DocumentItem(id, node.id), Region::Document));
                }
                self.doc_nodes.insert(node.id, id);
                self.surface.tree.nodes.push(node);
            }
        }
        let pending = c.status.approvals.iter().find(|a| !a.answered && !c.answered.contains(&a.request.id) && (!doc::INLINE_APPROVALS || c.scope != Scope::Foreground || !s.visible.contains(&a.block.0) || s.document.block(a.block).is_none()));
        if let Some(a) = pending {
            let row = Rect::new(x, y - 30. * k, w, 28. * k);
            ui.gfx.dl.round_rect(row, p.input, 6. * k);
            ui.gfx.dl.outline(row, p.amber, 6. * k, k);
            let short = w < 440. * k;
            let button = Rect::new(x, row.y, if short { w * 0.56 } else { 150. * k }, row.h);
            self.surface.button(ui, button, Action::Reveal(id, Some(a.block)), l.t(L::Attention), l.t(L::Attention));
            let rest = Rect::new(button.right(), row.y, w - button.w, row.h);
            let choices = &a.request.options;
            let summary = match &a.request.subject {
                ApprovalSubject::Command { command, kind: CommandRequest::Run, extra, cwd: None } if extra.is_empty() && !command.contains(['\n', '\r']) => Some(crate::transcript::visible_controls(l.pick(command).into_owned())),
                _ => None,
            };
            let option_width = choices.iter().map(|o| ui.measure(&l.option(o), Style::Control) + 24. * k).sum::<f32>();
            if let Some(command) = summary.filter(|command| {
                a.worker.is_none()
                    && a.request.reason.is_none()
                    && !choices.is_empty()
                    && choices.iter().all(|o| o.detail.is_none() && matches!(o.kind, ApprovalChoice::AllowOnce | ApprovalChoice::Deny | ApprovalChoice::DenyAndStop | ApprovalChoice::AllowSession))
                    && ui.measure(command, Style::Code) + option_width + 16. * k < rest.w
            }) {
                ui.label(Rect::new(rest.x, rest.y, rest.w - option_width, rest.h), &command, Style::Code, p.text);
                let mut left = rest.right() - option_width;
                for o in choices {
                    let label = l.option(o);
                    let width = ui.measure(&label, Style::Control) + 24. * k;
                    self.surface.button(ui, Rect::new(left, row.y, width, row.h), Action::Answer(id, a.request.id, o.id.clone()), &format!("{label} · {command}"), &label);
                    left += width
                }
            } else {
                self.surface.button(ui, rest, Action::Open(Panel::Approval(id, a.request.id)), l.t(L::Review), l.t(L::Review));
            }
            y -= 30. * k;
        }
        s.latest.shown = can_jump && !s.view.following() && s.view.remaining() > threshold;
        let opacity = s.latest.opacity.follow(ui, f32::from(s.latest.shown), 155);
        if opacity > 0. && can_jump {
            let first = ui.gfx.dl.instances.len();
            let jump = Rect::new(x + w - 44. * k, y - 42. * k, 32. * k, 32. * k);
            let pressed = s.latest.pressed.is_some_and(|at| ui.now.saturating_duration_since(at) < Duration::from_millis(100));
            let hit = jump.inset(-6. * k, -5. * k);
            ui.gfx.dl.circle(jump, p.raised.alpha(255));
            if let Some(hover) = self.surface.feedback.hover(ui, jump, ui.hovered(hit)) {
                ui.gfx.dl.circle(jump, hover);
            }
            if pressed {
                ui.gfx.dl.circle(jump, p.selected);
            }
            ui.gfx.dl.ring(jump, p.outline, k);
            ui.gfx.dl.round_rect(Rect::new(jump.x + 15.2 * k, jump.y + 9. * k, 1.6 * k, 14. * k), p.text, k);
            ui.gfx.dl.polyline(&[(10., 17.), (16., 23.), (22., 17.)].map(|(x, y)| (jump.x + x * k, jump.y + y * k)), 1.6 * k, p.text);
            let n = s.view.unread_below();
            let mut label = l.t(L::Latest).to_string();
            if n > 0 {
                let text = if n > 99 { "99+".to_string() } else { n.to_string() };
                let width = (ui.measure(&text, Style::Caption).ceil() + 7. * k).max(17. * k);
                let badge = Rect::new((jump.right() + 8. * k - width).round(), (jump.y - 5. * k).round(), width, 17. * k);
                ui.gfx.dl.round_rect(badge.inset(-1.5 * k, -1.5 * k), p.background.alpha(255), 10. * k);
                ui.gfx.dl.round_rect(badge, p.blue, 8.5 * k);
                center(ui, badge, &text, Style::Caption, p.background.alpha(255));
                let noun = if ui.russian {
                    ["новое сообщение", "новых сообщения", "новых сообщений"][l.plural(n)]
                } else if n == 1 {
                    "new message"
                } else {
                    "new messages"
                };
                label = format!("{label} · {n} {noun}");
            }
            ui.gfx.dl.fade(first, opacity);
            if s.latest.shown {
                self.surface.put(hit, Action::Latest(id), Role::Button, &label);
            }
        }
        for e in effects {
            self.route(e)
        }
    }
}

#[derive(Default)]
pub(super) struct Latest {
    shown: bool,
    opacity: motion::Tween,
    pub(super) pressed: Option<Instant>,
}

fn expansion_button<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, id: SessionId, area: Rect, expanded: bool) {
    let (p, k) = (ui.palette, ui.scale);
    let name = if expanded { ui.say("Collapse composer · Esc", "Свернуть поле ввода · Esc") } else { ui.say("Expand composer", "Развернуть поле ввода") };
    if let Some(node) = surface.put(area, Action::ExpandComposer(id), Role::Button, name) {
        node.expanded = Some(expanded);
    }
    let hover = ui.hovered(area);
    if expanded || hover {
        ui.gfx.dl.round_rect(area, if expanded { p.pressed } else { p.track }, 6. * k);
    }
    let ink = if expanded || hover { p.text } else { p.secondary };
    let center = (area.x + area.w * 0.5, area.y + area.h * 0.5);
    for sign in [-1., 1.] {
        let map = |(x, y): (f32, f32)| (center.0 + sign * x * k, center.1 - sign * y * k);
        let corner = if expanded { [(2., 7.), (2., 2.), (7., 2.)] } else { [(1., 6.), (6., 6.), (6., 1.)] };
        ui.gfx.dl.polyline(&corner.map(map), 1.4 * k, ink);
        if !expanded {
            ui.gfx.dl.polyline(&[(1., 1.), (6., 6.)].map(map), 1.4 * k, ink);
        }
    }
}
