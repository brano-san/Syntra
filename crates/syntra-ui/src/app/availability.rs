use super::*;

#[derive(Default)]
pub(super) struct State {
    generation: u64,
    stale: HashMap<QuotaScope, L>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Review {
    pub(super) id: SessionId,
    scope: QuotaScope,
    model: Option<String>,
    profile: QuotaProfile,
    generation: u64,
    reason: L,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Inspect,
    Connect,
    Check,
    Model,
}

impl State {
    pub(super) fn host_changed(&mut self, target: &Target, status: &HostStatus, profiles: &[SavedLogin]) {
        self.generation = token();
        if matches!(status, HostStatus::Lost { .. } | HostStatus::Idle) {
            for entry in profiles.iter().filter(|p| &p.scope.target == target) {
                self.stale.insert(entry.scope.clone(), L::StaleCatalogue);
            }
            for provider in ProviderKind::ALL.into_iter().chain(syntra_core::event::AcpAgent::ALL.iter().copied().map(ProviderKind::Acp)) {
                self.stale.insert(QuotaScope { login: None, provider, target: target.clone() }, L::StaleCatalogue);
            }
        }
    }

    pub(super) fn targets_changed(&mut self, targets: &[Target]) {
        self.generation = token();
        self.stale.retain(|scope, _| targets.contains(&scope.target));
    }

    pub(super) fn is_stale(&self, target: &Target, provider: ProviderKind) -> bool {
        self.stale.contains_key(&QuotaScope { login: None, provider, target: target.clone() })
    }

    pub(super) fn setup_changed(&mut self, target: &Target, provider: ProviderKind, login: Option<u64>) {
        self.generation = token();
        self.stale.remove(&QuotaScope { login, provider, target: target.clone() });
    }

    pub(super) fn accounts_changed(&mut self, old: &QuotaCache, next: &QuotaCache) {
        for entry in old.entries() {
            if entry.account.is_some() && old.profile(&entry.scope) != next.profile(&entry.scope) {
                self.stale.insert(entry.scope.clone(), L::AccountChanged);
            }
        }
    }
}

impl App {
    pub(super) fn before_send(&self, c: &Chat) -> Option<Arc<Review>> {
        let provider = c.meta.provider;
        if c.started || c.scope != Scope::Foreground || !self.settings.enabled(provider) {
            return None;
        }
        let original = &c.meta.root.target;
        let target = self.targets.iter().find(|t| *t == original);
        let scope = QuotaScope { login: c.meta.history.login, provider, target: target.unwrap_or(original).clone() };
        let reason = match (target, self.hosts.get(original)) {
            (None, _) => L::NoDistro,
            (_, Some(HostStatus::Lost { .. } | HostStatus::Idle)) => L::HostUnavailable,
            (_, Some(HostStatus::Connecting)) => return None,
            (Some(t), Some(HostStatus::Ready(f))) if t.accepts(c.meta.facts.as_deref(), f).is_err() => L::HostMismatch,
            _ => match self.setup.get(&(provider, original.clone(), c.meta.history.login)) {
                Some(ProviderSetup::Desktop { .. }) => L::DesktopDetected,
                Some(ProviderSetup::Incompatible { .. }) => L::IncompatibleCli,
                Some(ProviderSetup::Missing { .. }) => L::CliMissing,
                Some(ProviderSetup::Foreign { .. }) => L::CliForeign,
                Some(ProviderSetup::SignedOut { .. }) => L::LoginRequired,
                Some(ProviderSetup::Failed { .. }) => L::CheckFailed,
                Some(ProviderSetup::Ready { models, .. }) => {
                    let settings = &c.meta.settings;
                    if provider.requires_model() && settings.model.is_none() {
                        L::UnverifiedModel
                    } else if let Some(reason) = self.availability.stale.get(&scope) {
                        *reason
                    } else if settings.awaiting_catalog || settings.model.is_some() && models.is_empty() || !models.is_empty() && !settings.available(models) {
                        match ModelInfo::lookup(models, settings.model.as_deref()) {
                            Some(model) if model.unavailable => L::UnavailableModel,
                            Some(_) if !settings.awaiting_catalog => L::ModelUnavailable,
                            _ => L::UnverifiedModel,
                        }
                    } else {
                        return None;
                    }
                }
                _ if provider.is_acp() => L::Setup,
                _ => return None,
            },
        };
        Some(Arc::new(Review { id: c.meta.id, model: c.meta.settings.model.clone(), profile: self.quota.profile(&scope), scope, generation: self.availability.generation, reason }))
    }

    pub(super) fn checking_install(&self, target: &Target) -> bool {
        self.installation.iter().any(|((_, t), at)| t == target && at.is_some())
    }
    pub(super) fn check_install(&mut self, target: Target) {
        if self.checking_install(&target) || !self.targets.contains(&target) {
            return;
        }
        let until = Instant::now() + Duration::from_secs(45);
        for provider in self.settings.enabled_providers() {
            self.installation.insert((provider, target.clone()), Some(until));
            if provider.is_acp() {
                self.effects.push(Effect::CheckProfile(QuotaScope { provider, target: target.clone(), login: None }));
            }
        }
        if self.settings.quota_providers().next().is_some() {
            self.effects.push(Effect::RefreshSetup { target });
        }
    }

    pub(super) fn diagnose(&mut self, review: Arc<Review>, step: Step) {
        let id = review.id;
        if self.current() != Some(id) || self.chats.get(&id).and_then(|c| self.before_send(c)).as_ref() != Some(&review) {
            return;
        }
        if step == Step::Inspect {
            if self.popup.is_none() {
                self.show(Panel::Setup(id), Rect::default());
            }
            return;
        }
        let Some(p) = self.popup.as_ref().filter(|p| p.kind == Panel::Setup(id)) else { return };
        let target = review.scope.target.clone();
        if !self.targets.contains(&target) || !p.entries.iter().any(|i| i.action == Action::Diagnose(review.clone(), step)) {
            return;
        }
        match step {
            Step::Connect => self.effects.push(Effect::ConnectTarget { target }),
            Step::Check if matches!(review.reason, L::DesktopDetected | L::IncompatibleCli | L::CliMissing | L::CliForeign | L::CheckFailed) => self.recheck_provider(review.scope.provider, target),
            Step::Check if review.scope.provider.is_acp() => self.check_login(review.scope.clone()),
            Step::Check => self.check_install(target),
            Step::Model => self.show(Panel::Select(id, Selector::Model), Rect::default()),
            Step::Inspect => {}
        }
    }

    pub(super) fn setup_items(&self, chat: &Chat) -> Vec<Item> {
        let l = self.lang();
        let row = |key, action| Item::new(l.t(key), action);
        let provider = chat.meta.provider;
        let original = &chat.meta.root.target;
        let target = self.targets.iter().find(|t| *t == original).unwrap_or(original);
        let mut rows = vec![Item::new(format!("{} · {}", provider.label(), l.target(target)), Action::Disabled).decor(Decor::Heading)];
        if !self.settings.enabled(provider) {
            rows.push(row(L::EnableProvider, Action::ManageProviders));
            return rows;
        }
        if !chat.started && matches!(self.hosts.get(target), Some(HostStatus::Connecting)) {
            rows.push(row(L::Connecting, Action::Disabled));
            return rows;
        }
        let review = self.before_send(chat);
        if chat.meta.history.login.is_none() && !review.as_ref().is_some_and(|r| matches!(r.reason, L::HostUnavailable | L::HostMismatch | L::NoDistro)) {
            let setup = self.setup.get(&(provider, target.clone(), None));
            let current = if matches!(setup, Some(ProviderSetup::Checking)) && self.checking_install(target) { self.maintenance.last_setup(provider, target) } else { setup };
            let diagnosis = match current {
                Some(ProviderSetup::Desktop { reason } | ProviderSetup::Incompatible { reason } | ProviderSetup::Failed { reason }) => Some(reason.as_str()),
                Some(ProviderSetup::Missing { searched }) => Some(searched.as_str()),
                Some(ProviderSetup::Foreign { found }) => Some(found.as_str()),
                _ => None,
            };
            if let Some(reason) = diagnosis {
                rows.push(Item::new(l.pick(reason), Action::Disabled).decor(Decor::Diagnostic));
                let check = if self.checking_install(target) { Action::Disabled } else { review.map_or_else(|| Action::Check(target.clone()), |r| Action::Diagnose(r, Step::Check)) };
                rows.push(Item::new(
                    if self.checking_install(target) {
                        l.t(L::Checking)
                    } else if l.0 {
                        "Проверить снова"
                    } else {
                        "Check again"
                    },
                    check,
                ));
                rows.push(Item::new(if l.0 { "Настроить провайдера" } else { "Configure provider" }, Action::Setting(Setting::Inspect(provider))));
                return rows;
            }
        }
        if self.checking_install(target) {
            rows.push(row(L::Checking, Action::Disabled));
            rows.push(row(L::Settings, Action::Open(Panel::Settings)));
            return rows;
        }
        let mut check = L::Setup;
        if let Some(r) = &review {
            if matches!(r.reason, L::HostUnavailable | L::HostMismatch | L::NoDistro) {
                rows.push(row(r.reason, Action::Disabled));
                if r.reason == L::HostUnavailable {
                    if let Some(HostStatus::Lost { reason }) = self.hosts.get(target) {
                        if !reason.trim().is_empty() {
                            rows.push(Item::new(l.pick(reason), Action::Disabled).decor(Decor::Footnote));
                        }
                    }
                    rows.push(row(L::Connect, Action::Diagnose(r.clone(), Step::Connect)));
                }
                rows.push(row(L::Settings, Action::Open(Panel::Settings)));
                return rows;
            }
        }
        if chat.meta.history.login.is_some() {
            let scope = chat.meta.quota_scope();
            rows.push(Item::new(self.login_name(&scope), Action::Open(Panel::Login(scope.clone()))));
            rows.extend(self.login_rows(&scope).into_iter().filter(|row| matches!(row.action, Action::LoginRefresh(_) | Action::CopyCommand(_))));
            return rows;
        }
        match self.setup.get(&(provider, target.clone(), None)) {
            Some(ProviderSetup::SignedOut { executable, command, .. }) => {
                rows.extend(self.sign_in_rows(&chat.meta.quota_scope()));
                let login = self.login_item(target, provider, executable, command);
                if target.is_local() {
                    rows.push(row(L::Login, Action::Disabled));
                } else if login.action != Action::Disabled {
                    rows.push(row(L::PowerShellLogin, Action::Disabled));
                }
                rows.push(login);
                check = L::CheckLogin;
            }
            Some(ProviderSetup::Desktop { reason }) => rows.push(row(L::Install, Action::Setting(Setting::Inspect(provider))).help(l.pick(reason))),
            Some(ProviderSetup::Incompatible { reason }) => rows.push(row(L::IncompatibleCli, Action::Setting(Setting::Inspect(provider))).help(l.pick(reason))),
            Some(ProviderSetup::Missing { searched }) => rows.push(row(L::Install, Action::Setting(Setting::Inspect(provider))).help(l.pick(searched))),
            Some(ProviderSetup::Foreign { found }) => rows.push(row(L::Foreign, Action::Disabled).help(l.pick(found))),
            Some(ProviderSetup::Ready { .. }) => {
                if let Some(r) = &review {
                    rows.push(row(r.reason, Action::Disabled).value(&self.model_names(chat).0));
                    if matches!(r.reason, L::UnavailableModel | L::UnverifiedModel | L::ModelUnavailable) {
                        rows.push(row(L::ChooseModel, Action::Diagnose(r.clone(), Step::Model)));
                    }
                } else {
                    rows.push(row(L::Ready, Action::Setting(Setting::Inspect(provider))));
                }
            }
            Some(ProviderSetup::Failed { reason }) => rows.push(Item::new(l.pick(reason), Action::Disabled).decor(Decor::Footnote)),
            _ => rows.push(row(L::Checking, Action::Disabled)),
        }
        rows.push(row(check, review.map_or_else(|| if provider.is_acp() { Action::LoginRefresh(chat.meta.quota_scope()) } else { Action::Check(target.clone()) }, |r| Action::Diagnose(r, Step::Check))));
        rows.push(row(L::Settings, Action::Open(Panel::Settings)));
        rows
    }
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, review: Arc<Review>, area: Rect) {
    let l = Lang(ui.russian);
    let k = ui.scale;
    let reason = l.t(review.reason);
    let provider = review.scope.provider.label();
    let target = l.target(&review.scope.target);
    let name = format!("{provider} · {target} · {reason}");
    let full = format!("{name} · {}", ui.say("Details", "Подробнее"));
    let label = if ui.measure(&full, Style::Caption) + 32. * k <= area.w { &full } else { reason };
    let width = (ui.measure(label, Style::Caption) + 30. * k).min(area.w);
    let r = Rect::new(area.right() - width, area.y, width, area.h);
    if ui.hovered(r) {
        ui.gfx.dl.round_rect(r, ui.palette.hover, 5. * k);
    }
    let text = Rect::new(r.x + 6. * k, r.y, (r.w - 24. * k).max(0.), r.h);
    ui.label(text, label, Style::Caption, ui.palette.amber);
    ui.gfx.dl.chevron((r.right() - 9. * k, r.y + r.h * 0.5), 7. * k, 0., 1.3 * k, ui.palette.amber);
    if let Some(node) = surface.put(r, Action::Diagnose(review, Step::Inspect), Role::Button, &full) {
        node.show_help = label != full || ui.measure(label, Style::Caption) > text.w;
        node.help = Some(full);
    }
}

#[derive(Default)]
pub(super) struct ProviderText {
    text: String,
    bounds: Rect,
    dragging: bool,
    focus: bool,
    anchor: Option<(f32, f32)>,
    pointer: Option<(f32, f32)>,
    start: usize,
    end: usize,
}

impl ProviderText {
    pub(super) fn clear_bounds(&mut self) {
        self.bounds = Rect::default();
    }
    fn range(&self) -> std::ops::Range<usize> {
        self.start.min(self.end)..self.start.max(self.end)
    }
    pub(super) fn draw<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, line: Rect, clip: Rect, text: &str, lines: &[&str], role: Style) {
        if self.text != text {
            *self = Self { text: text.to_owned(), ..Default::default() };
        }
        self.bounds = overlap(Rect { h: line.h * lines.len() as f32, ..line }, clip);
        let at = |ui: &mut Ui<'_, B>, (x, y): (f32, f32)| {
            let index = ((y - line.y) / line.h).floor().max(0.) as usize;
            let Some(part) = lines.get(index) else { return text.len() };
            if part.is_empty() {
                return text.len();
            }
            let start = (part.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
            let byte = ui.gfx.hit(part, ui.style(role), (x - line.x).max(0.)).min(part.len());
            start.saturating_add(part.floor_char_boundary(byte)).min(text.len())
        };
        if let Some(pt) = self.anchor.take() {
            self.start = at(ui, pt);
            self.end = self.start;
        }
        if let Some(pt) = self.pointer.take() {
            self.end = at(ui, pt);
        }
        let range = self.range();
        if self.focus && !range.is_empty() {
            for (i, &part) in lines.iter().enumerate() {
                if part.is_empty() {
                    continue;
                }
                let offset = (part.as_ptr() as usize).saturating_sub(text.as_ptr() as usize);
                let start = range.start.saturating_sub(offset).min(part.len());
                let end = range.end.saturating_sub(offset).min(part.len());
                if start < end {
                    let x = ui.measure(&part[..start], role);
                    let width = ui.measure(&part[..end], role) - x;
                    ui.gfx.dl.rect(Rect::new(line.x + x, line.y + line.h * i as f32, width, line.h), ui.palette.selected);
                }
            }
        }
    }
}

impl App {
    pub(super) fn provider_selection(&mut self, event: &Event, cx: &mut dyn WindowCx) -> bool {
        if self.ignore_settings_text() {
            return false;
        }
        let Some(popup) = self.popup.as_mut() else { return false };
        let text = &mut popup.provider_text;
        if !matches!(popup.kind, Panel::Setup(_) | Panel::Settings) || text.bounds.w <= 0. || text.bounds.h <= 0. {
            return false;
        }
        match *event {
            Event::MouseDown { x, y, button: MouseButton::Left, clicks, .. } if text.bounds.contains(x, y) => {
                text.focus = true;
                text.dragging = true;
                text.anchor = Some((x, y));
                if clicks > 1 {
                    text.anchor = None;
                    text.start = 0;
                    text.end = text.text.len();
                }
                cx.capture_pointer(true);
            }
            Event::MouseMove { x, y, .. } if text.dragging => {
                text.pointer = Some((x, y));
            }
            Event::MouseUp { x, y, button: MouseButton::Left, .. } if text.dragging => {
                text.dragging = false;
                text.pointer = Some((x, y));
                cx.capture_pointer(false);
            }
            Event::Key { key: Key::Char('a'), mods, pressed: true, .. } if text.focus && mods == Mods::CTRL => {
                text.start = 0;
                text.end = text.text.len();
            }
            Event::Key { key: Key::Char('c'), mods, pressed: true, .. } if text.focus && mods == Mods::CTRL => {
                if !text.range().is_empty() {
                    self.clipboard = Some(text.text[text.range()].into());
                }
            }
            Event::CaptureLost | Event::Focus(false) | Event::MouseDown { .. } | Event::Key { pressed: true, .. } => {
                text.focus = false;
                text.dragging = false;
                return false;
            }
            _ => return false,
        }
        true
    }

    pub(super) fn provider_dialog<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, popup: &mut Popup) -> bool {
        if !matches!(popup.kind, Panel::Setup(_)) {
            return false;
        }
        let [title, reason, check, configure] = popup.entries.as_slice() else { return false };
        if !matches!(reason.decor, Decor::Diagnostic) {
            return false;
        }
        let (p, k, l) = (ui.palette, ui.scale, self.lang());
        let w = (536. * k * ui.text_scale.max(1.)).min(self.size.w - 24. * k).max(k);
        let width = (w - 40. * k).max(k);
        let mut lines = Vec::new();
        let mut remaining = reason.name.as_str();
        while !remaining.is_empty() && lines.len() < 256 {
            let (line, rest) = paint::wrap_line(ui, remaining, width, Style::Control);
            lines.push(line);
            remaining = rest;
        }
        let line = ui.line_height(Style::Control);
        let head = ui.line_height(Style::Heading(2)) + 22. * k;
        let check_width = ui.measure(&check.name, Style::Control) + 32. * k;
        let primary_width = ui.measure(&configure.name, Style::Control) + 32. * k;
        let stacked = check_width + primary_width + 8. * k > width;
        let button = line + 15. * k;
        let footer = (if stacked { 2. * button + 8. * k } else { button }) + 36. * k;
        let amount = line * lines.len() as f32;
        let h = (head + footer + amount + 20. * k).min(self.size.h - 16. * k);
        let r = Rect::new(((self.size.w - w) * 0.5).round(), ((self.size.h - h) * 0.5).round(), w, h);
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Dialog, &title.name, r, Region::Menu, popup.field);
        sf.put(self.size, Action::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, Action::Disabled, Role::Pane, &title.name);
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 22. * k);
        ui.gfx.dl.round_rect(r, p.window, 12. * k);
        ui.gfx.dl.outline(r, p.outline, 12. * k, k);
        let heading = Rect::new(r.x + 20. * k, r.y + 4. * k, width - 28. * k, head);
        ui.label(heading, &title.name, Style::Heading(2), p.text);
        sf.put(heading, Action::Disabled, Role::Heading, &title.name);
        sf.button(ui, Rect::new(r.right() - 42. * k, heading.y + (head - 32. * k) * 0.5, 32. * k, 32. * k), Action::Dismiss, l.t(L::Close), "×");
        let body = Rect::new(heading.x, heading.bottom() + 6. * k, width, (h - head - footer - 20. * k).max(k));
        popup.scroll = popup.scroll.min((amount - body.h).max(0.)).max(0.);
        let first = ui.gfx.dl.instances.len();
        let row = Rect::new(body.x, body.y - popup.scroll, width, line);
        popup.provider_text.draw(ui, row, body, &reason.name, &lines, Style::Control);
        for (i, part) in lines.iter().enumerate() {
            ui.label(Rect { y: row.y + i as f32 * line, ..row }, part, Style::Control, p.secondary);
        }
        ui.gfx.dl.confine(first, body);
        sf.put(body, Action::Disabled, Role::Text, &reason.name);
        let primary = Rect::new(if stacked { body.x } else { body.right() - primary_width }, r.bottom() - button - 16. * k, if stacked { body.w } else { primary_width }, button);
        let secondary = if stacked { Rect { y: primary.y - button - 8. * k, ..primary } } else { Rect::new(primary.x - check_width - 8. * k, primary.y, check_width, button) };
        for (index, item, rect, tone) in [(2, check, secondary, paint::ButtonTone::Secondary), (3, configure, primary, paint::ButtonTone::Primary)] {
            paint::dialog_button(ui, rect, &item.name, if item.action == Action::Disabled { paint::ButtonTone::Busy } else { tone }, self.tabbed && popup.selected == index);
            sf.put(rect, item.action.clone(), if item.action == Action::Disabled { Role::Text } else { Role::MenuItem }, &item.name);
        }
        true
    }
}
