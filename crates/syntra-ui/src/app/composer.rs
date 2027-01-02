use super::*;
use super::paint::{center, notice_lines};
mod footer;
mod prompt;
mod attachments;
pub(super) use attachments::{Preview, Strip};
pub(super) use footer::{FooterMode, provider};
pub(super) use prompt::PromptSuggestion;
pub(super) const EXPOSED_DRAFT: usize = syntra_core::records::MAX_QUEUE_TEXT;
fn dot_rise(elapsed: Duration, index: usize) -> f32 {
    let ms = (elapsed.as_micros() % 960_000) as f32 * 0.001 - index as f32 * 120.;
    if !(0.0..360.).contains(&ms) {
        return 0.;
    }
    1.5 * (1. - (ms * std::f32::consts::TAU / 360.).cos())
}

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
        let recovery = c.status.stop_unconfirmed.then(|| c.live()).flatten();
        let status = if recovery.is_some() {
            ui.say("Stop unconfirmed", "Остановка не подтверждена").to_owned()
        } else if c.status.compacting && c.status.turn.is_none() {
            ui.say("Compacting context…", "Сжимаю контекст…").to_owned()
        } else if clearing {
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
        let pet = recovery.is_none() && self.settings.footer.pet && !clearing && !c.clear_failed && c.meta.provider == ProviderKind::Codex && c.scope == Scope::Foreground && matches!(self.settings.codex_ui.pet.as_str(), "cat" | "dog" | "owl");
        let retry = ui.say("Retry", "Повторить");
        let end = ui.say("Stop session…", "Остановить сеанс…");
        let recovery_row = (ui.line_height(Style::Control) + 8. * k).max(28. * k);
        let stacked = recovery.is_some() && ui.measure(retry, Style::Control) + ui.measure(end, Style::Control) + 28. * k > w;
        let status_height = if recovery.is_some() {
            recovery_row * if stacked { 3. } else { 2. }
        } else if status.is_empty() && !pet {
            0.
        } else {
            ui.line_height(Style::Caption).max(24. * k)
        };
        let startup = self.before_send(c);
        let account = self.account_line(c);
        let startup_height = if startup.is_some() || account.is_some() { (ui.line_height(Style::Caption) + 4. * k).max(22. * k) } else { 0. };
        let skills = self.skills_warning(c);
        let mut skill_lines = [""; 4];
        let skill_count = skills.as_ref().map_or(0, |(text, _)| notice_lines(ui, text, w - 12. * k, Style::Caption, &mut skill_lines));
        let skills_height = if skill_count > 0 { skill_count as f32 * ui.line_height(Style::Caption) + 6. * k } else { 0. };
        let show_prompt = self.prompt_suggestion_visible(id);
        let shared = self.shared_folder(c);
        let queue_steer = self.queue_steer(c);
        let queue_now = self.queue_now(c);
        let Some(c) = self.chats.get_mut(&id) else { return };
        c.footer_mode = toolbar.mode;
        let chip = c.strip.height(ui, &c.editor.draft.attachments);
        let footer = toolbar.height(k) + skills_height + status_height + startup_height;
        if c.scope != Scope::Foreground {
            let input = Rect::new(x, r.bottom() - toolbar.height(k) - 36. * k, w, 36. * k);
            self.surface.worker_space.insert(id, Rect::new(r.x, r.y, r.w, (input.y - r.y).max(0.)));
            workers::read_history(c, self.settings.enabled(c.meta.provider), &mut self.effects);
            let start = workers::inspector(ui, &mut self.surface, c, column, input, &self.zone);
            toolbar.draw(ui, &mut self.surface, self.popup.as_ref(), input, self.focused.as_ref().filter(|_| self.tabbed));
            let document = Rect::new(r.x, start, r.w, (input.y - start).max(0.));
            self.transcript_area(ui, id, document, input.y, focused, ime);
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
        let padding = 22. * k;
        let attachments = c.meta.provider.supports_file_references();
        let show_queue = live.is_some() && filled && w >= if steer { 212. } else { 162. } * k;
        let side = 12. * k;
        let edit_width = (w - side * 2.).max(1.);
        let first = if attachments { 30. * k } else { 0. };
        let last = (32. + if steer { 36. } else { 0. } + if show_queue { 36. } else { 0. }) * k;
        let inline = (edit_width - first - last).max(1.);
        let minimum = if spacious { 80. * k } else { (line + padding).max(46. * k) };
        let max_height = (r.h * 0.40).min(248. * k).min(r.h - footer - chip - 68. * k).max(minimum);
        let toolbar_padding = 58. * k;
        let limit = (max_height - toolbar_padding).max(line);
        let (content, mut measured) = if expansion >= 1. { (line, None) } else { c.editor.measure(ui, edit_width, limit, &mut self.surface.composer_layout) };
        let composing = !c.editor.preedit.text.is_empty();
        let occupied = measured.as_ref().is_some_and(|layout| layout.lines().len() > 1 || layout.lines().first().is_some_and(|row| row.width > inline));
        let toggle = expanded || expansion > 0. || measured.is_none() && content >= limit && (!c.editor.draft.text.is_empty() || composing) || measured.as_ref().is_some_and(|layout| layout.height() > limit);
        let separate = toggle || spacious || occupied || c.editor.draft.text.contains('\n');
        let minimum = if separate { minimum.max(toolbar_padding + line) } else { minimum };
        let padding = if separate { toolbar_padding } else { padding };
        let collapsed = (content + padding).min(max_height).max(minimum) + chip;
        let full = (r.h - footer - 14. * k - c.outbox.composer_clearance(k) - c.questions.clearance(k)).max((80. * k).max(minimum) + chip);
        let height = blend(collapsed, full);
        if toggle {
            measured = None;
        }
        let single = !separate;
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
            shared_folder::draw(ui, &mut self.surface, self.popup.as_ref(), review, Rect::new(x, top - greeting, w, greeting));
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
        let suggestion = c.prompt_suggestion.as_mut().filter(|_| show_prompt).and_then(|s| {
            let width = prompt::badge_width(ui);
            s.too_narrow = edit_width - width - 10. * k < 64. * k;
            s.text.as_deref().filter(|_| !s.too_narrow).map(|text| (text, width))
        });
        let field_index = self.surface.tree.nodes.len();
        let field = self.surface.put(input, Action::Field(Field::Composer(id)), Role::Edit, l.t(L::Prompt)).map(|node| {
            if let Some((text, _)) = suggestion {
                node.help = Some(format!("{text} · {}", ui.say("Tab to insert · Esc to dismiss", "Tab — вставить · Esc — скрыть")));
            } else if live.is_some() {
                node.help = Some(ui.say("Messages wait for the next turn", "Сообщения ждут следующего хода").into());
            }
            if c.editor.draft.text.len() > EXPOSED_DRAFT {
                let cut = l.t(L::DraftTooLong);
                node.help = Some(node.help.take().map_or_else(|| cut.into(), |help| format!("{help} · {cut}")));
            }
            field_index
        });
        if chip > 0. || !c.editor.draft.attachments.is_empty() {
            let mut strip = attachments::Renderer { surface: &mut self.surface, thumbnails: &mut self.thumbnails, info: &self.image_info, effects: &mut self.effects };
            strip.draw(ui, &mut c.strip, &c.editor.draft, id, input, chip);
        }
        let bottom = input.bottom() - if separate { 39. } else { 38. } * k;
        if attachments {
            let attach = Rect::new(x + 7. * k, bottom, 30. * k, 30. * k);
            if ui.hovered(attach) && folder.is_none() {
                ui.gfx.dl.circle(attach, p.track)
            }
            let color = if folder.is_some() { p.decoration } else { p.text };
            crate::ui::symbols::Symbol::Plus.draw(&mut ui.gfx.dl, attach, 16. * k, color);
            self.surface.put(attach, if folder.is_some() { Action::Disabled } else { Action::Attach(id) }, Role::Button, l.t(L::Attach));
        }
        let corner = Rect::new(input.right() - 34. * k, top + chip + 7. * k, 27. * k, 27. * k);
        c.editor.corner = toggle.then_some(corner.inset(-5. * k, -2. * k));
        let inset = if separate { 10. * k } else { (collapsed - chip - content) * 0.5 };
        let edit = Rect::new(x + side + if single { first } else { 0. }, top + inset + chip, if single { inline } else { edit_width }, height - padding - chip);
        let lifting = ui.animate && c.streams.get(&Scope::Foreground).is_some_and(|s| s.view.flights.iter().any(|f| f.progress(ui.now, true) < 0.6));
        let hint = if lifting {
            ""
        } else if let Some((text, width)) = suggestion {
            prompt::draw(ui, edit, text, width);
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
        self.surface.composer_paints.push((id, c.editor.draft.revision, c.editor.glyphs.clone()));
        if focused {
            self.surface.composer_metrics = c.editor.metrics();
        }
        if let Some(index) = field {
            c.editor.describe(&mut self.surface.tree.nodes[index], EXPOSED_DRAFT);
        }
        if let Some(layout) = measured.filter(|layout| layout.heap_bytes() <= 32 * 1024) {
            self.surface.composer_layout = Some(layout);
        }
        if toggle {
            expansion_button(ui, &mut self.surface, id, corner, expanded);
        }
        let send = Rect::new(input.right() - 38. * k, bottom, 30. * k, 30. * k);
        let interrupting = c.interrupt.is_some() || c.status.turn.as_ref().is_some_and(|t| t.interrupting);
        let delivery = c.delivery_wait();
        let waiting = delivery.is_some();
        let generating = live.is_some() || waiting;
        if show_queue {
            let b = Rect::new(send.x - if steer { 72. } else { 36. } * k, bottom, 30. * k, 30. * k);
            if ui.hovered(b) {
                ui.gfx.dl.circle(b, p.track);
            }
            for i in [9., 14., 19.] {
                ui.gfx.dl.round_rect(Rect::new(b.x + 7. * k, b.y + i * k, if i == 19. { 9. } else { 16. } * k, 1.7 * k), p.text, k);
            }
            if let Some(node) = self.surface.put(b, Action::Submit(id, None), Role::Button, l.t(L::QueueAdd)) {
                node.show_help = true;
                node.help = Some(
                    if c.status.ready.as_ref().is_some_and(|r| r.capabilities.steer) {
                        ui.say("Queue after the current turn", "В очередь после текущего хода")
                    } else {
                        ui.say("This provider cannot accept live input. Queue for the next turn.", "Провайдер не принимает ввод во время работы. Добавить в очередь на следующий ход.")
                    }
                    .into(),
                );
            }
        }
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
                    node.help = Some(
                        if c.meta.provider == ProviderKind::Claude {
                            ui.say("Send now. If the turn ends first, Claude starts a new turn.", "Отправить сразу. Если ход успеет завершиться, Claude начнёт новый.")
                        } else {
                            ui.say("Steer the active turn without stopping it", "Уточнить текущий ход без остановки")
                        }
                        .into(),
                    );
                }
            }
            if recovery.is_some() {
                (Action::Stop(id, conn, turn), L::Stop)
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
            (
                if c.detached_copy() {
                    Action::Open(Panel::Select(id, Selector::Project))
                } else if folder.is_none() && filled && self.settings.enabled(c.meta.provider) {
                    Action::Submit(id, None)
                } else {
                    Action::Disabled
                },
                hint,
            )
        };
        let enabled = a != Action::Disabled;
        let busy = if generating { interrupting && recovery.is_none() } else { sending || c.attaching > 0 };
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
        if !busy || !ui.animate || self.navigation.hidden {
            c.wait_since = None;
        }
        if busy {
            let time = if ui.animate && !self.navigation.hidden {
                let elapsed = ui.now.saturating_duration_since(*c.wait_since.get_or_insert(ui.now));
                let cycle = elapsed.as_micros() % 960_000;
                if cycle < 600_000 {
                    ui.animate();
                } else {
                    ui.wake_in(Duration::from_micros((960_000 - cycle) as u64));
                }
                elapsed
            } else {
                Duration::ZERO
            };
            for i in 0..3 {
                let x = send.x + send.w * 0.5 + (i as f32 - 1.) * 6. * k;
                let y = send.y + send.h * 0.5 - dot_rise(time, i) * k;
                ui.gfx.dl.circle(Rect::new(x - 1.5 * k, y - 1.5 * k, 3. * k, 3. * k), ink)
            }
        } else if generating {
            ui.gfx.dl.round_rect(send.inset(9.5 * k, 9.5 * k), ink, 1.5 * k)
        } else {
            let point = |(x, y): (f32, f32)| (send.x + send.w * 0.5 + x * k, send.y + send.h * 0.5 + y * k);
            ui.gfx.dl.polyline(&[(0., -6.5), (0., 6.5)].map(point), 2. * k, ink);
            ui.gfx.dl.polyline(&[(-6.5, 0.), (0., -6.5), (6.5, 0.)].map(point), 2. * k, ink)
        }
        if let Some(node) = self.surface.put(send, a, Role::Button, l.t(hint)) {
            if recovery.is_some() {
                node.help = Some(retry.into());
            } else if waiting {
                node.show_help = true;
                node.help = Some(ui.say("Stop waiting for delivery confirmation · The message may still be processed", "Перестать ждать подтверждения доставки · Сообщение ещё может быть обработано").into());
            } else if interrupting {
                node.help = Some(ui.say("Stopping…", "Остановка…").into());
            } else if generating && enabled {
                node.show_help = true;
                node.help = Some(ui.say("Stop the current conversation turn", "Остановить текущий ход чата").into());
            }
        }
        toolbar.draw(ui, &mut self.surface, self.popup.as_ref(), input, self.focused.as_ref().filter(|_| self.tabbed));
        if let Some((text, places)) = &skills {
            let row = Rect::new(x + 6. * k, input.bottom() + footer - status_height - startup_height - skills_height + 3. * k, w - 12. * k, skills_height - 6. * k);
            let line = row.h / skill_count.max(1) as f32;
            for (i, part) in skill_lines[..skill_count].iter().enumerate() {
                ui.label(Rect { y: row.y + i as f32 * line, h: line, ..row }, part, Style::Caption, p.amber);
            }
            if let Some(node) = self.surface.put(row, Action::Disabled, Role::Status, text) {
                node.help = Some(places.clone());
                node.show_help = true;
            }
        }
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
        if let Some((connection, turn)) = recovery {
            let at = Rect::new(x, input.bottom() + footer - status_height, w, recovery_row);
            ui.label(at, &status, Style::Control, p.amber);
            self.surface.put(at, Action::Disabled, Role::Status, &status);
            let retry_width = if stacked { w } else { ui.measure(retry, Style::Control) + 14. * k };
            let first = Rect::new(x, at.bottom(), retry_width, recovery_row);
            let second = if stacked { Rect { y: first.bottom(), ..first } } else { Rect::new(first.right(), first.y, w - retry_width, recovery_row) };
            self.surface.button(ui, first, Action::Stop(id, connection, turn.clone()), retry, retry);
            self.surface.button(ui, second, Action::Open(Panel::EndUnconfirmed(id, connection, turn)), end, end);
        } else if status_height > 0. {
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
        if let Some(s) = c.streams.get_mut(&Scope::Foreground) {
            s.view.flights.retain(|f| !ui.gfx.atlas_reset && f.progress(ui.now, ui.animate) < 1.);
            s.view.airborne.clear();
        }
        let room = Rect::new(x, r.y, w, top - r.y);
        let edge = questions::draw(ui, &mut self.surface, c, room, self.focused.as_ref().filter(|_| focused && self.popup.is_none()), ime);
        let queue = queue::Context { enabled: self.settings.enabled(c.meta.provider), steer: queue_steer, now: queue_now, focus: self.focused.as_ref().filter(|_| focused && self.popup.is_none()), capture: self.capture.as_ref(), ime };
        let mut y = queue::draw(ui, &mut self.surface, c, queue, Rect::new(x, r.y, w, edge - r.y));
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
                Some(ProviderSetup::Desktop { reason } | ProviderSetup::Incompatible { reason }) => l.pick(reason).into_owned(),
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
        if c.continuable_import() && self.settings.enabled(c.meta.provider) {
            let choices = [(ui.say("Continue the original…", "Продолжить исходную…"), Action::Open(Panel::ContinueOriginal(id))), (ui.say("Continue as a copy", "Продолжить как копию"), Action::ContinueImport(id, false))];
            let widths = choices.each_ref().map(|(label, _)| (ui.measure(label, Style::Control) + 20. * k).min(w));
            let row = widths[0] + widths[1] + 6. * k <= w;
            for (i, (label, action)) in choices.into_iter().enumerate() {
                if (i == 0 || !row) && y - r.y < 38. * k {
                    break;
                }
                if i == 0 || !row {
                    y -= 32. * k;
                }
                let left = if row && i == 0 { widths[1] + 6. * k } else { 0. };
                let button = Rect::new(x + left, y, widths[i], 26. * k);
                ui.gfx.dl.outline(button, if i == 1 { p.accent } else { p.track }, 6. * k, k);
                self.surface.button(ui, button, action, label, label);
            }
        }
        let y = self.limit_card(ui, id, Rect::new(x, r.y, w, (y - r.y).max(0.)));
        self.transcript_area(ui, id, r, y, focused, ime)
    }

    fn transcript_area<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: SessionId, r: Rect, mut y: f32, focused: bool, ime: &mut Option<Rect>) {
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
        let (doc, shift) = if self.splits.resizing_column { (viewport, 0.) } else { self.transitions.document(s.bounds, viewport) };
        let moving = self.autoscroll.as_mut().is_some_and(|scroll| scroll.advance(ui.now, id, viewport, k, s));
        s.shift = shift;
        let tab_focus = match self.focused {
            Some(Action::DocumentItem(owner, key)) if owner == id && self.popup.is_none() => Some(key),
            _ => None,
        };
        let changed = s.view.set_pane_height(r.h + 34. * k) | s.view.set_provider(c.meta.provider) | s.view.set_tab_focus(tab_focus);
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
                let context = doc::DocContext { root: &c.meta.root, status: &c.status, find, budget: &self.layout_budget, leaves: &s.leaves, images: &self.image_info, wheel: self.wheel_step };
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
            if focused && self.focus == Region::Document && self.popup.is_none() {
                if let Some((_, Some(mut caret))) = s.view.question_editor() {
                    caret.x += shift;
                    *ime = Some(caret);
                }
            }
            s.view.paint_progress(ui, doc, &s.document, &c.status);
            if shift != 0. {
                ui.gfx.dl.shift(first, shift, 0.);
            }
            if doc != viewport {
                ui.gfx.dl.confine(first, viewport);
            }
            if s.view.following() && doc == viewport {
                for f in &s.view.flights {
                    if let Some((range, target)) = &f.target {
                        f.show(ui, first + range.start..first + range.end, *target);
                        ui.gfx.dl.confine(first + range.start, r);
                    }
                }
            }
            if !s.view.airborne.is_empty() {
                let first = ui.gfx.dl.instances.len();
                ui.gfx.dl.instances.append(&mut s.view.airborne);
                ui.gfx.dl.confine(first, r);
            }
            for mut thumb in s.view.scroll_thumbs() {
                thumb.x += shift;
                self.surface.feedback.thumb(ui, thumb);
            }
            for source in s.view.nodes() {
                let mut node = Node { parent: source.parent.or(Some(doc_node)), name: self.surface.node_name(&source.name), value: source.value.clone(), text_carets: source.text_carets.clone(), help: source.help.clone(), ..*source };
                if viewport != doc {
                    node.bounds.x += shift;
                    node.bounds = overlap(node.bounds, viewport);
                }
                if let Some(pane) = self.surface.pane_clip {
                    node.bounds = overlap(node.bounds, pane);
                }
                if node.role == Role::Button && node.focusable && !c.status.approvals.is_empty() && s.view.approval_mode_button(node.id) {
                    let open = self.popup.as_ref().is_some_and(|p| p.kind == Panel::Select(id, Selector::Permission) && p.anchor == node.bounds);
                    node.expanded = Some(open);
                    let bounds = node.bounds;
                    if bounds.w >= 18. * k && bounds.h >= 10. * k {
                        let arrow = disclosure::Arrow { center: (bounds.right() - 12. * k, bounds.y + bounds.h * 0.5), size: 7., stroke: 1.25, color: p.secondary };
                        self.surface.disclosures.menu(ui, &Action::DocumentItem(id, node.id), open, arrow);
                    }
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
        let pending = c
            .status
            .approvals
            .iter()
            .find(|a| (a.worker.is_some() || !a.request.pinned_question()) && !a.answered && !c.answered.contains(&a.request.id) && (!doc::INLINE_APPROVALS || c.scope != Scope::Foreground || !s.visible.contains(&a.block.0) || s.document.block(a.block).is_none()));
        if let Some(a) = pending {
            let row = Rect::new(x, y - 30. * k, w, 28. * k);
            ui.gfx.dl.round_rect(row, p.input, 6. * k);
            ui.gfx.dl.outline(row, p.amber, 6. * k, k);
            let short = w < 440. * k;
            let button = Rect::new(x, row.y, if short { w * 0.56 } else { 150. * k }, row.h);
            self.surface.button(ui, button, Action::Reveal(id, Some(a.block)), l.t(L::Attention), l.t(L::Attention));
            let rest = Rect::new(button.right(), row.y, w - button.w, row.h);
            self.surface.button(ui, rest, Action::Open(Panel::Approval(id, a.request.id)), l.t(L::Review), l.t(L::Review));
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
    ui.gfx.dl.round_rect(area, if hover { p.track } else { p.pressed }, 6. * k);
    ui.gfx.dl.outline(area, if hover { p.focus } else { p.outline }, 6. * k, k);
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
