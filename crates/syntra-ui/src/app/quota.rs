use super::*;
use crate::zone::Zone;
mod reminders;
#[cfg(test)]
mod tests;
pub(super) use reminders::{Reminders, Reset};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    Pending(u64, Instant),
    Done(Instant),
    Cooldown(Instant),
    Failed,
}

#[derive(Default)]
pub(super) struct Progress {
    pending: HashMap<QuotaScope, u64>,
    total: usize,
    failed: usize,
}

impl Progress {
    fn finish(&mut self, id: u64, success: bool) {
        let before = self.pending.len();
        self.pending.retain(|_, request| *request != id);
        self.failed += usize::from(!success && self.pending.len() != before);
    }
}

fn unmetered(provider: ProviderKind) -> bool {
    provider == ProviderKind::Kimi
}

pub(super) fn public_label(s: &str) -> bool {
    let s = s.trim();
    let digits = s.chars().filter(|c| c.is_ascii_hexdigit()).count();
    !s.is_empty() && s != "—" && s.chars().count() <= 24 && !s.contains(['@', '/', '\\']) && !s.chars().any(char::is_control) && digits < 16 && !s.starts_with("acct_") && !s.starts_with("user_")
}

pub(super) fn usage_status(app: &App, scope: &QuotaScope, q: Option<&QuotaEntry>, l: Lang) -> &'static str {
    let say = |en, ru| if l.0 { ru } else { en };
    if let Some(status) = app.sign_in.status(scope, l) {
        return status;
    }
    let setup = app.setup.get(&(scope.provider, scope.target.clone(), scope.login));
    let availability = q.map(|e| &e.availability);
    if matches!(app.hosts.get(&scope.target), Some(HostStatus::Lost { .. } | HostStatus::Idle)) || (matches!(scope.target, Target::Wsl(_)) && !app.hosts.contains_key(&scope.target)) {
        return say("Not connected", "Нет подключения");
    }
    if app.needs_model_provider(scope) {
        return l.t(L::ModelProviderNeeded);
    }
    if scope.provider == ProviderKind::ZCode && matches!(setup, Some(ProviderSetup::Ready { .. })) {
        return say("Ready, usage not provided", "Готов, лимиты не передаются");
    }
    if matches!(setup, Some(ProviderSetup::SignedOut { .. })) || matches!(availability, Some(QuotaAvailability::SignedOut)) {
        return l.t(L::SignedOut);
    }
    if matches!(setup, Some(ProviderSetup::Checking)) || matches!(app.hosts.get(&scope.target), Some(HostStatus::Connecting)) {
        return l.t(L::Checking);
    }
    if matches!(setup, Some(ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Incompatible { .. } | ProviderSetup::Failed { .. } | ProviderSetup::Foreign { .. }))
        || matches!(availability, Some(QuotaAvailability::Failed { .. } | QuotaAvailability::Unsupported))
    {
        return say("Unavailable", "Недоступно");
    }
    if matches!(availability, Some(QuotaAvailability::Unlimited)) {
        return l.t(L::Unlimited);
    }
    if q.is_none() {
        return say("Never checked", "Ещё не проверяли");
    }
    if q.is_some_and(|q| q.buckets.is_empty()) {
        return l.t(L::NoData);
    }
    ""
}

pub(super) fn duration(l: Lang, m: u32) -> String {
    let (main, unit, tail, small) = if m >= 1440 {
        (m / 1440, L::Day, m % 1440 / 60, L::Hour)
    } else if m >= 60 {
        (m / 60, L::Hour, m % 60, L::Minute)
    } else {
        return format!("{m}{}", l.t(L::Minute));
    };
    let mut s = format!("{main}{}", l.t(unit));
    if tail != 0 {
        s.push_str(&format!(" {tail}{}", l.t(small)))
    }
    s
}
pub(super) fn window(l: Lang, m: &Measured) -> String {
    if m.bucket.id == "extra_usage" {
        return if l.0 { "Кредиты" } else { "Credits" }.into();
    }
    let name = m.bucket.name.as_deref().filter(|name| public_label(name));
    match (m.bucket.window_minutes, name) {
        (Some(v), Some(label)) => format!("{} · {}", duration(l, v), l.pick(label)),
        (Some(v), None) => duration(l, v),
        (None, Some(label)) => l.pick(label).into_owned(),
        _ => l.t(L::Quota).into(),
    }
}
pub(super) fn percent(l: Lang, reading: Reading) -> String {
    match reading {
        Reading::Remaining { count, stale } => format!("{}{} {count}", if stale { "◷ " } else { "" }, l.t(L::Left)),
        Reading::Percent { used, stale } => format!("{}{used:.0}%", if stale { "◷ " } else { "" }),
        Reading::AwaitingReset => l.t(L::Reset).into(),
        Reading::Threshold(BucketStatus::Exhausted) => l.t(L::Blocked).into(),
        _ => "—".into(),
    }
}
fn reason(l: Lang, q: Option<&QuotaEntry>) -> &str {
    match q.map(|q| &q.availability) {
        Some(QuotaAvailability::Failed { reason }) => reason,
        Some(QuotaAvailability::SignedOut) => l.t(L::SignedOut),
        Some(QuotaAvailability::Unsupported) => l.t(L::Unsupported),
        Some(QuotaAvailability::Unlimited) => l.t(L::Unlimited),
        _ => l.t(L::NoData),
    }
}
fn details(l: Lang, q: &QuotaEntry, m: &Measured, now: i64, zone: &Zone) -> String {
    let value = match q.reading(m, now) {
        Reading::Percent { used, .. } => format!("{} {used:.0}%, {} {:.0}%", l.t(L::Used), l.t(L::Left), 100. - used),
        Reading::Unavailable => l.pick(reason(l, Some(q))).into_owned(),
        r => percent(l, r),
    };
    let reset = m
        .bucket
        .resets_at_ms
        .map(|t| {
            let exact = l.clock(zone.local(t), zone.local(now));
            if t > now {
                format!(" · {} {} · {exact}", l.t(L::ResetsIn), countdown(l, t, now))
            } else {
                format!(" · {} {exact}", l.t(L::Reset))
            }
        })
        .unwrap_or_default();
    format!("{} · {value}{reset}\n{} · {} {} · {}", window(l, m), updated(l, m.at_ms, now), l.t(L::Source), q.scope.provider.label(), l.target(&q.scope.target))
}
fn age_minutes(at: i64, now: i64) -> i64 {
    now.saturating_sub(at).max(0) / 60000
}

fn updated(l: Lang, at: i64, now: i64) -> String {
    let minutes = age_minutes(at, now);
    let ago = match (l.0, minutes) {
        (true, 0) => "только что".into(),
        (false, 0) => "just now".into(),
        (true, 1..60) => format!("{minutes} мин назад"),
        (false, 1..60) => format!("{minutes} min ago"),
        _ => format!("{} {}", duration(l, minutes.min(i64::from(u32::MAX)) as u32), l.t(L::Ago)),
    };
    format!("{} {ago}", l.t(L::Updated))
}

pub(super) fn still_blocked(q: &QuotaEntry, now: i64) -> bool {
    q.blocked == Some(true) && !q.block_lapsed(now)
}

fn antigravity_group(app: &App, scope: &QuotaScope) -> Option<&'static str> {
    if scope.provider != ProviderKind::Antigravity {
        return None;
    }
    let chat = app.chats.get(&app.current()?).filter(|c| c.meta.quota_scope() == *scope)?;
    let model = chat.status.effective_model.as_deref().or(chat.meta.settings.model.as_deref())?.to_ascii_lowercase();
    let prefix = if model.starts_with("gemini-") {
        "gemini-"
    } else if model.starts_with("claude-") || model.starts_with("gpt-") {
        "3p-"
    } else {
        return None;
    };
    app.quota.entry(scope)?.buckets.iter().any(|m| m.bucket.id.starts_with(prefix)).then_some(prefix)
}

fn leading(q: &QuotaEntry, shown: impl Fn(&Measured) -> bool) -> Vec<&Measured> {
    let mut windows: Vec<_> = q.ordered().into_iter().filter(|m| shown(m)).enumerate().collect();
    windows.sort_by_key(|(_, m)| !m.exhausted());
    windows.truncate(2);
    windows.sort_by_key(|(place, _)| *place);
    windows.into_iter().map(|(_, m)| m).collect()
}

fn effective_reading(reading: Reading, unavailable: bool) -> Reading {
    match reading {
        Reading::Remaining { count, .. } if unavailable => Reading::Remaining { count, stale: true },
        Reading::Percent { used, .. } if unavailable => Reading::Percent { used, stale: true },
        r => r,
    }
}

pub(super) fn meter_color(p: crate::theme::Palette, used: f32, stale: bool) -> Color {
    let color = if used >= 90. {
        p.red
    } else if used >= 70. {
        p.amber
    } else {
        p.green
    };
    if stale {
        navigation::mix(color, p.track, 0.35)
    } else {
        color
    }
}

pub(super) fn bar<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, reading: Reading) {
    let p = ui.palette;
    ui.gfx.dl.round_rect(r, p.track, r.h / 2.);
    if let Reading::Percent { used, stale } = reading {
        let color = meter_color(p, used, stale);
        if used > 0. {
            ui.gfx.dl.round_rect(Rect::new(r.x, r.y, r.w * used / 100., r.h), color, r.h / 2.)
        }
    }
}

fn remaining_minutes(reset: i64, now: i64) -> u32 {
    (reset.saturating_sub(now).saturating_add(59999) / 60000).clamp(0, i64::from(u32::MAX)) as u32
}

fn countdown(l: Lang, reset: i64, now: i64) -> String {
    duration(l, remaining_minutes(reset, now))
}

pub(super) struct Toolbar {
    pins: Vec<QuotaPin>,
    russian: bool,
    zone: Zone,
    at: i64,
    groups: Vec<Group>,
    help: String,
    ticking: bool,
}

impl Toolbar {
    fn setup(app: &App, scope: &QuotaScope) -> Option<L> {
        match app.setup.get(&(scope.provider, scope.target.clone(), scope.login)) {
            Some(ProviderSetup::Checking) => Some(L::Checking),
            Some(ProviderSetup::SignedOut { .. }) => Some(L::SignedOut),
            _ => None,
        }
    }

    fn current(&self, app: &App, l: Lang, now: i64) -> bool {
        if self.russian != l.0 || self.zone != app.zone || self.pins != app.settings.quota_pins {
            return false;
        }
        let day = |t: i64| self.zone.local(t).div_euclid(86_400_000);
        let follow = !self.pins.iter().take(QUOTA_PIN_LIMIT).any(|p| app.settings.enabled(p.scope.provider));
        let unchanged = if follow { self.groups.iter().map(|g| g.provider).eq(app.bar_providers()) } else { self.groups.iter().filter_map(|g| g.pin.as_ref()).eq(self.pins.iter().take(QUOTA_PIN_LIMIT).filter(|p| app.settings.enabled(p.scope.provider))) };
        if day(self.at) != day(now) || !unchanged {
            return false;
        }
        self.groups.iter().all(|g| {
            let (scope, available) = app.bar_scope(g.provider, g.pin.as_ref());
            if g.scope != scope || g.agy_group != antigravity_group(app, &scope) || g.available != available || g.setup != Self::setup(app, &scope) || g.offline != app.quota_offline(&scope) || g.failed != app.quota_failed(&scope) {
                return false;
            }
            let Some(q) = app.quota.entry(&g.scope) else { return true };
            q.buckets.iter().all(|m| {
                let state = |t| (q.reading(m, t), age_minutes(m.at_ms, t), m.bucket.resets_at_ms.map(|r| remaining_minutes(r, t)));
                state(self.at) == state(now)
            })
        })
    }

    fn new(app: &App, l: Lang, now: i64) -> Self {
        let mut ticking = false;
        let mut help = String::new();
        let mut groups = Vec::with_capacity(2);
        let pins = &app.settings.quota_pins;
        let mut sources: Vec<_> = pins.iter().take(QUOTA_PIN_LIMIT).filter(|p| app.settings.enabled(p.scope.provider)).map(|p| (p.scope.provider, Some(p))).collect();
        if sources.is_empty() {
            sources.extend(app.bar_providers().map(|p| (p, None)));
        }
        for (provider, pin) in sources {
            if !groups.is_empty() {
                help.push('\n');
            }
            let (scope, available) = app.bar_scope(provider, pin);
            let target = &scope.target;
            let setup = Self::setup(app, &scope);
            let offline = app.quota_offline(&scope);
            let failed = app.quota_failed(&scope);
            let q = app.quota.entry(&scope).filter(|_| available && setup != Some(L::SignedOut));
            let alias = pin.map(QuotaPin::alias);
            if let Some(alias) = &alias {
                help.push_str(&format!("{} · {alias}\n", provider.label()));
            } else if scope.login.is_some() || !app.settings.logins.is_empty() {
                help.push_str(&format!("{} · {} · {}\n", provider.label(), app.login_name(&scope), l.target(target)));
            }
            if offline && q.is_some() {
                help.push_str(if l.0 { "Нет подключения\n" } else { "Not connected\n" });
            }
            if failed && q.is_some() {
                help.push_str(if l.0 { "Проверка не удалась · данные устарели\n" } else { "Check failed · stale data\n" });
            }
            let agy_group = antigravity_group(app, &scope);
            let applicable = |m: &Measured| agy_group.is_none_or(|prefix| m.bucket.id.starts_with(prefix));
            let mut gauges = vec![];
            if unmetered(provider) {
                help.push_str(&format!("{} · {}", provider.label(), if l.0 { "CLI не сообщает лимиты" } else { "limits are not provided by the CLI" }));
            } else if !available {
                help.push_str(if l.0 { "Аккаунт недоступен" } else { "Account unavailable" });
            } else if let Some(q) = q.filter(|e| still_blocked(e, now)) {
                help.push_str(&format!("{} · {}", provider.label(), l.t(L::Blocked)));
                for m in leading(q, |m| applicable(m) && m.bucket.resets_at_ms.map_or(m.exhausted(), |at| at > now)) {
                    ticking |= m.bucket.resets_at_ms.is_some();
                    help.push('\n');
                    help.push_str(&details(l, q, m, now, &app.zone));
                }
                gauges.push(Gauge { window: String::new(), reading: Reading::Threshold(BucketStatus::Exhausted), value: "!".into(), reset: String::new() });
            } else if let Some(q) = q.filter(|q| !q.buckets.is_empty()) {
                for m in leading(q, applicable) {
                    let reading = effective_reading(q.reading(m, now), offline || failed);
                    let reset = m.bucket.resets_at_ms.filter(|t| *t > now).map(|t| countdown(l, t, now)).unwrap_or_default();
                    if !reset.is_empty() || matches!(reading, Reading::Percent { stale: false, .. } | Reading::Remaining { stale: false, .. }) {
                        ticking = true;
                    }
                    let detail = details(l, q, m, now, &app.zone);
                    if !gauges.is_empty() {
                        help.push('\n')
                    }
                    help.push_str(&detail);
                    let value = match reading {
                        Reading::Threshold(BucketStatus::Exhausted) => "!".into(),
                        Reading::AwaitingReset => "↻".into(),
                        _ => percent(l, reading),
                    };
                    gauges.push(Gauge { window: window(l, m), reading, value, reset })
                }
            } else {
                let state = setup.filter(|s| *s != L::Checking || q.is_none()).map_or_else(|| reason(l, q), |s| l.t(s));
                help.push_str(&format!("{} · {} · {}", provider.label(), l.target(target), l.pick(state)));
            }
            groups.push(Group { agy_group, scope, provider, gauges, setup, pin: pin.cloned(), available, offline, failed, alias })
        }
        Self { pins: pins.clone(), at: now, zone: app.zone.clone(), russian: l.0, groups, help, ticking }
    }
}

struct Gauge {
    window: String,
    reading: Reading,
    value: String,
    reset: String,
}

struct Group {
    agy_group: Option<&'static str>,
    pin: Option<QuotaPin>,
    available: bool,
    offline: bool,
    failed: bool,
    alias: Option<String>,
    scope: QuotaScope,
    provider: ProviderKind,
    gauges: Vec<Gauge>,
    setup: Option<L>,
}

#[derive(Clone, Copy)]
struct Layout {
    gauges: usize,
    icons: bool,
    names: bool,
    clock: bool,
    reset: bool,
    windows: bool,
    gap: f32,
    bar: f32,
}

impl Group {
    fn width<B: TextBackend>(&self, ui: &mut Ui<'_, B>, layout: Layout) -> f32 {
        let k = ui.scale;
        let mut w = if layout.icons { 20. * k } else { 0. };
        if let Some(alias) = &self.alias {
            w += ui.measure(alias, Style::Caption) + 5. * k;
        }
        if layout.names {
            w += ui.measure(self.provider.label(), Style::Control) + 6. * k;
        }
        if self.gauges.is_empty() {
            return w + ui.measure("—", Style::Caption);
        }
        for (i, g) in self.gauges.iter().take(layout.gauges).enumerate() {
            if i > 0 {
                w += layout.gap;
            }
            if layout.windows {
                w += ui.measure(&g.window, Style::Caption) + 4. * k;
            }
            w += layout.bar + 4. * k + ui.measure(&g.value, Style::Caption).max(ui.measure("100%", Style::Caption));
            if layout.reset && !g.reset.is_empty() {
                w += if layout.clock { 20. } else { 6. } * k + ui.measure(&g.reset, Style::Caption)
            }
        }
        w
    }
    fn draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, row: Rect, layout: Layout) {
        let k = ui.scale;
        let p = ui.palette;
        let mut x = row.x;
        let mid = row.y + row.h / 2.;
        if layout.icons {
            composer::provider(ui, self.provider, x + 7. * k, mid);
            x += 20. * k;
        }
        let label = |ui: &mut Ui<'_, B>, x: f32, text: &str, role, color| ui.label(Rect::new(x, row.y, (row.right() - x + 1.).max(0.), row.h), text, role, color);
        if layout.names {
            x += label(ui, x, self.provider.label(), Style::Control, p.text) + 6. * k;
        }
        if let Some(alias) = &self.alias {
            x += label(ui, x, alias, Style::Caption, p.secondary) + 5. * k;
        }
        if self.gauges.is_empty() {
            label(ui, x, "—", Style::Caption, p.secondary);
        }
        for (i, g) in self.gauges.iter().take(layout.gauges).enumerate() {
            if i > 0 {
                x += layout.gap;
            }
            if layout.windows {
                x += label(ui, x, &g.window, Style::Caption, p.secondary) + 4. * k
            }
            bar(ui, Rect::new(x, mid - 2. * k, layout.bar, 4. * k), g.reading);
            x += layout.bar + 4. * k;
            x += label(ui, x, &g.value, Style::Caption, p.text).max(ui.measure("100%", Style::Caption));
            if layout.reset && !g.reset.is_empty() {
                x += 6. * k;
                if layout.clock {
                    ui.gfx.dl.ring(Rect::new(x, mid - 5. * k, 10. * k, 10. * k), p.decoration, 1.1 * k);
                    ui.gfx.dl.polyline(&[(x + 5. * k, mid - 2.5 * k), (x + 5. * k, mid), (x + 7. * k, mid + k)], 1.1 * k, p.decoration);
                    x += 14. * k
                }
                x += label(ui, x, &g.reset, Style::Caption, p.secondary)
            }
        }
    }
}

impl App {
    pub(super) fn bar_providers(&self) -> impl Iterator<Item = ProviderKind> + '_ {
        self.settings.quota_providers().chain(self.settings.enabled_providers().filter(|provider| unmetered(*provider)))
    }

    fn quota_failed(&self, scope: &QuotaScope) -> bool {
        matches!(self.checks.get(scope), Some(Check::Failed | Check::Cooldown(_))) || matches!(self.quota.entry(scope).map(|e| &e.availability), Some(QuotaAvailability::Failed { .. }))
    }

    fn quota_offline(&self, scope: &QuotaScope) -> bool {
        match self.hosts.get(&scope.target) {
            Some(HostStatus::Ready(_)) => false,
            None => !scope.target.is_local(),
            _ => true,
        }
    }

    fn bar_scope(&self, provider: ProviderKind, pin: Option<&QuotaPin>) -> (QuotaScope, bool) {
        let scope = pin.map_or_else(|| self.selected_scope(provider, self.quota_target()), |p| p.scope.clone());
        if self.settings.hidden_logins.contains(&scope) {
            return (scope, false);
        }
        let Some(entry) = self.quota.entry(&scope) else { return (scope, pin.is_none()) };
        if pin.is_some() && (entry.pin().as_ref() != pin || !self.settings.accepts_login(&scope)) {
            return (scope, false);
        }
        if Toolbar::setup(self, &scope) == Some(L::SignedOut) {
            return (scope, true);
        }
        let peer = self
            .quota
            .entries()
            .iter()
            .filter(|q| self.settings.accepts_login(&q.scope) && !self.settings.hidden_logins.contains(&q.scope) && entry.equivalent(q) && Toolbar::setup(self, &q.scope) != Some(L::SignedOut))
            .min_by_key(|q| (self.quota_offline(&q.scope), !q.scope.target.is_local(), q.scope.login));
        (peer.map_or(scope, |q| q.scope.clone()), true)
    }

    fn pinned_group(&self, group: &[QuotaScope]) -> Option<&QuotaPin> {
        self.settings.quota_pins.iter().find(|pin| group.contains(&pin.scope) && self.quota.entry(&pin.scope).and_then(QuotaEntry::pin).as_ref() == Some(*pin))
    }

    pub(super) fn toggle_quota_pin(&mut self, choice: Option<QuotaPin>) {
        let pins = &mut self.settings.quota_pins;
        if let Some(pin) = choice {
            if let Some(index) = pins.iter().position(|p| *p == pin) {
                pins.remove(index);
            } else if pins.len() < QUOTA_PIN_LIMIT && self.quota.entry(&pin.scope).and_then(QuotaEntry::pin).as_ref() == Some(&pin) {
                pins.push(pin);
            } else {
                return;
            }
        } else {
            pins.clear();
        }
        self.limits_bar = None;
        self.save_settings();
        self.refresh_choices();
    }

    pub(super) fn can_check_usage(&self, scope: &QuotaScope) -> bool {
        self.settings.quota_providers().any(|p| p == scope.provider)
            && !self.settings.hidden_logins.contains(scope)
            && !matches!(self.checks.get(scope), Some(Check::Cooldown(_)))
            && (scope.target.is_local() || matches!(self.hosts.get(&scope.target), Some(HostStatus::Ready(_))))
            && !matches!(self.setup.get(&(scope.provider, scope.target.clone(), scope.login)), Some(ProviderSetup::SignedOut { .. } | ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Incompatible { .. } | ProviderSetup::Foreign { .. }))
            && !self.quota.entry(scope).is_some_and(|q| matches!(q.availability, QuotaAvailability::SignedOut | QuotaAvailability::Unsupported))
    }

    pub(super) fn usage_targets(&self) -> Vec<Target> {
        let active = self.quota_target();
        let mut targets = vec![active.clone()];
        for target in self.targets.iter().chain(self.settings.logins.iter().map(|p| &p.scope.target)).chain(self.quota.entries().iter().filter(|q| self.settings.accepts_login(&q.scope)).map(|q| &q.scope.target)) {
            if !targets.contains(target) {
                targets.push(target.clone());
            }
        }
        targets
    }

    fn usage_groups(&self, provider: ProviderKind) -> Vec<Vec<QuotaScope>> {
        let mut groups: Vec<Vec<QuotaScope>> = Vec::new();
        let selected = self.selected_scope(provider, self.quota_target());
        for target in self.usage_targets() {
            for scope in self.login_scopes(provider, &target) {
                if let Some(q) = self.quota.entry(&scope) {
                    if let Some(group) = groups.iter_mut().find(|g| self.quota.entry(&g[0]).is_some_and(|old| q.equivalent(old))) {
                        group.push(scope);
                        continue;
                    }
                }
                groups.push(vec![scope]);
            }
        }
        for g in &mut groups {
            g.sort_by_key(|s| (!self.can_check_usage(s), s != &selected, std::cmp::Reverse(self.quota.entry(s).map(|q| q.observed_at_ms))));
        }
        groups.sort_by_key(|g| !g.contains(&selected));
        groups
    }

    pub(super) fn refresh_group(&mut self, filter: Option<ProviderKind>) {
        let mut progress = Progress::default();
        for provider in ProviderKind::ALL.into_iter().filter(|&p| filter.is_none_or(|f| f == p)) {
            for group in self.usage_groups(provider) {
                let scope = group[0].clone();
                if !self.can_check_usage(&scope) {
                    continue;
                }
                self.request_scope(scope.clone());
                progress.total += 1;
                if let Some(Check::Pending(id, _)) = self.checks.get(&scope) {
                    progress.pending.insert(scope, *id);
                }
            }
        }
        self.usage_batch = Some(progress);
    }

    pub(super) fn replace_quota(&mut self, next: QuotaCache) {
        self.checks.retain(|scope, check| {
            if matches!(check, Check::Failed | Check::Cooldown(_))
                && next.entry(scope).is_some_and(|q| matches!(q.availability, QuotaAvailability::Reported | QuotaAvailability::Unlimited) && self.quota.entry(scope).is_none_or(|old| q.observed_at_ms > old.observed_at_ms))
            {
                return false;
            }
            let changed = self.quota.entry(scope).is_some_and(|e| e.account.is_some() && self.quota.profile(scope) != next.profile(scope)) || next.entry(scope).is_some_and(|e| e.availability == QuotaAvailability::SignedOut);
            if let (true, Check::Pending(id, _), Some(progress)) = (changed, check, &mut self.usage_batch) {
                progress.finish(*id, false);
            }
            !changed
        });
        self.quota = next;
        self.limits_bar = None;
        self.prune_reminders();
    }

    fn usage_ready(&self, scope: &QuotaScope, now: Instant) -> bool {
        self.can_check_usage(scope)
            && !self.checks.get(scope).is_some_and(|s| match *s {
                Check::Pending(_, since) => now.saturating_duration_since(since) < Duration::from_secs(16),
                Check::Done(since) => now.saturating_duration_since(since) < Duration::from_millis(900),
                Check::Cooldown(_) => true,
                Check::Failed => false,
            })
    }

    pub(super) fn request_usage(&mut self, provider: ProviderKind, target: Target) {
        self.request_scope(QuotaScope { login: None, provider, target });
    }

    pub(super) fn request_scope(&mut self, scope: QuotaScope) {
        let now = Instant::now();
        if !self.usage_ready(&scope, now) {
            return;
        }
        let request = token();
        let profile = self.quota.profile(&scope);
        self.effects.push(Effect::RefreshQuota { login: scope.login, provider: scope.provider, target: scope.target.clone(), profile, request });
        self.checks.insert(scope, Check::Pending(request, now));
    }
    pub(super) fn usage_checked(&mut self, request: u64, success: bool) {
        if let Some(check) = self.checks.values_mut().find(|s| matches!(s,Check::Pending(id,_) if *id==request)) {
            if let Some(progress) = &mut self.usage_batch {
                progress.finish(request, success);
            }
            *check = if success { Check::Done(Instant::now()) } else { Check::Failed }
        }
    }
    pub(super) fn usage_tick(&mut self, now: Instant) {
        if self.popup.as_ref().is_none_or(|p| p.kind != Panel::Quota) && self.usage_batch.as_ref().is_some_and(|p| p.pending.is_empty()) {
            self.usage_batch = None;
        }
        self.checks.retain(|scope, check| {
            if let Check::Pending(id, since) = *check {
                if !self.settings.enabled(scope.provider) || now.saturating_duration_since(since) >= Duration::from_secs(16) {
                    if let Some(progress) = &mut self.usage_batch {
                        progress.finish(id, false);
                    }
                    *check = Check::Failed;
                }
            }
            if !self.settings.enabled(scope.provider) {
                return false;
            }
            if matches!(*check, Check::Cooldown(until) if now >= until) {
                *check = Check::Failed;
            }
            !matches!(*check, Check::Done(since) if now.saturating_duration_since(since) >= Duration::from_millis(1200))
        });
    }
    fn quota_target(&self) -> &Target {
        self.current().and_then(|id| self.chats.get(&id)).map_or(&Target::Local, |c| &c.meta.root.target)
    }

    pub(super) fn quota_toolbar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect) -> f32 {
        let k = ui.scale;
        let settings = &self.settings;
        let title = ui.measure("Syntra", Style::Control) + 24. * k;
        if self.held.is_some() || !settings.show_limits || self.bar_providers().next().is_none() || area.w < 24. * k {
            if area.w >= title {
                let x = area.x + 4. * k;
                paint::brand(ui, Rect::new(x, area.y + (area.h - 17. * k) / 2., 17. * k, 17. * k));
                ui.label(Rect::new(x + 24. * k, area.y, title - 23. * k, area.h), "Syntra", Style::Control, ui.palette.secondary);
                return area.x + title;
            }
            return area.x;
        }
        let centered = 2. * area.right() - self.size.w;
        let available = if centered >= 48. * k { centered.min(area.w) } else { area.w };
        let drag = (available - 48. * k).clamp(0., 64. * k);
        let r = Rect::new(area.right() - available, area.y, available, area.h).inset(drag * 0.5, 3. * k);
        let l = Lang(ui.russian);
        let p = ui.palette;
        let now = ui.now_ms;
        if self.limits_bar.as_ref().is_none_or(|bar| !bar.current(self, l, now)) {
            self.limits_bar = Some(Toolbar::new(self, l, now));
        }
        let Some(toolbar) = &self.limits_bar else { return area.x + title };
        let groups = &toolbar.groups;
        if toolbar.ticking {
            ui.wake_in(Duration::from_millis((60000 - now.rem_euclid(60000)) as u64))
        }
        let old_scale = ui.text_scale;
        ui.text_scale = ui.text_scale.min((r.h / (18. * k)).max(1.));
        let pad = if r.w < 280. * k { 5. } else { 9. } * k;
        let gap = if r.w < 280. * k { 12. } else { 22. } * k;
        let available = (r.w - 2. * pad - gap * groups.len().saturating_sub(1) as f32).max(1.);
        let total = |ui: &mut Ui<'_, B>, groups: &[Group], layout| groups.iter().map(|g| g.width(ui, layout)).sum::<f32>();
        let mut layout = Layout { gauges: 2, icons: true, names: true, clock: settings.reset_times, reset: settings.reset_times, windows: true, gap: 16. * k, bar: 24. * k };
        if layout.clock && total(ui, groups, layout) > available {
            layout.clock = false;
            layout.gap = 12. * k;
        }
        if total(ui, groups, layout) > available {
            layout.reset = false;
            layout.gap = 9. * k;
            layout.bar = 18. * k;
        }
        if total(ui, groups, layout) > available {
            layout.icons = false;
        }
        if total(ui, groups, layout) > available {
            layout.gauges = 1;
            layout.icons = total(ui, groups, Layout { icons: true, ..layout }) <= available
        }
        if total(ui, groups, layout) > available {
            layout.windows = false;
            layout.bar = 12. * k;
        }
        if total(ui, groups, layout) > available {
            layout.icons = true;
            layout.names = false;
        }
        let count = groups.iter().map(|group| group.gauges.len().min(layout.gauges)).sum::<usize>().max(1);
        layout.bar += ((available - total(ui, groups, layout)).max(0.) / count as f32).min(24. * k);
        let content = total(ui, groups, layout);
        let mini = content > available;
        let slots = ((r.w / (24. * k)).floor() as usize).max(1);
        let overflow = groups.len().saturating_sub(slots);
        let strip_w = if mini { 24. * k * groups.len().min(slots) as f32 } else { content + 2. * pad + gap * groups.len().saturating_sub(1) as f32 };
        let strip = Rect::new(((self.size.w - strip_w) * 0.5).clamp(r.x, (r.right() - strip_w).max(r.x)), r.y, strip_w, r.h);
        let open = self.popup.as_ref().is_some_and(|pop| pop.kind == Panel::Quota);
        let background = if open {
            p.pressed
        } else if ui.hovered(strip) {
            p.hover
        } else {
            p.sidebar
        };
        ui.gfx.dl.round_rect(strip, background, 8. * k);
        ui.gfx.dl.outline(strip, p.border, 8. * k, k);
        let mut x = strip.x + pad;
        for (i, group) in groups.iter().enumerate() {
            if mini {
                if overflow > 0 && i + 1 == slots {
                    ui.label(Rect::new(strip.right() - 23. * k, strip.y, 22. * k, strip.h), &format!("+{}", overflow + 1), Style::Caption, p.secondary);
                    break;
                }
                let mid = strip.x + (12. + i as f32 * 24.) * k;
                composer::provider(ui, group.provider, mid, strip.y + 11. * k);
                bar(ui, Rect::new(mid - 8. * k, strip.y + 21. * k, 16. * k, 3. * k), group.gauges.first().map_or(Reading::Unavailable, |g| g.reading));
                continue;
            }
            let row = Rect::new(x, r.y, group.width(ui, layout), r.h);
            group.draw(ui, row, layout);
            x = row.right() + gap;
        }
        ui.text_scale = old_scale;
        if strip.x - area.x >= title + 20. * k {
            paint::brand(ui, Rect::new(area.x + 10. * k, area.y + (area.h - 17. * k) / 2., 17. * k, 17. * k));
            ui.label(Rect::new(area.x + 34. * k, area.y, title - 23. * k, area.h), "Syntra", Style::Control, p.secondary);
        }
        if let Some(n) = self.surface.put(strip, Action::Open(Panel::Quota), Role::Button, l.t(L::Quota)) {
            n.value = Some(toolbar.help.clone());
            n.show_help = true;
            n.help = Some(toolbar.help.clone());
            n.expanded = Some(open);
        }
        strip.right()
    }

    pub(super) fn usage_header(&self) -> Item {
        let l = self.lang();
        let mut title = l.t(L::Quota).to_string();
        if let Some(progress) = &self.usage_batch {
            title.push_str(&format!(" · {}/{}", progress.total - progress.pending.len(), progress.total));
            if progress.failed > 0 {
                title.push_str(&format!(" · {} {}", if l.0 { "Ошибок" } else { "Failed" }, progress.failed));
            }
        }
        let active = self.settings.quota_providers().any(|provider| self.usage_groups(provider).iter().any(|g| self.can_check_usage(&g[0])));
        let action = if active { Action::RefreshGroup(None) } else { Action::Disabled };
        Item::new(if l.0 { "Обновить все" } else { "Refresh all" }, action).decor(Decor::Header(title))
    }

    pub(super) fn quotas(&self) -> Vec<Item> {
        let ru = self.lang().0;
        let mut follow = Item::new(if ru { "Следовать за активной вкладкой" } else { "Follow active tab" }, Action::PinQuota(None));
        if self.settings.quota_pins.is_empty() {
            follow.value = Some(if ru { "Включено" } else { "On" }.into());
        }
        let mut rows = self.quota_rows(None);
        for provider in self.settings.enabled_providers().filter(|provider| unmetered(*provider)) {
            rows.push(Item::new("", Action::Disabled).decor(Decor::Usage(provider, provider.display_name().into())));
            rows.extend(self.unmetered_rows());
        }
        rows.push(follow);
        for pin in &self.settings.quota_pins {
            if !self.settings.accepts_login(&pin.scope) || !self.settings.enabled(pin.scope.provider) || self.quota.entry(&pin.scope).filter(|q| !q.buckets.is_empty()).and_then(QuotaEntry::pin).as_ref() != Some(pin) {
                let label = if ru { "Открепить недоступный аккаунт" } else { "Unpin unavailable account" };
                rows.push(Item::new(format!("{label} · {} {}", pin.scope.provider.label(), pin.alias()), Action::PinQuota(Some(pin.clone()))));
            }
        }
        rows.push(self.account_link());
        rows
    }

    pub(super) fn quota_rows(&self, only: Option<&QuotaScope>) -> Vec<Item> {
        let mut rows = vec![];
        let l = self.lang();
        let now = now_ms();

        for provider in self.settings.quota_providers().filter(|p| only.is_none_or(|scope| scope.provider == *p)) {
            let groups = only.map_or_else(|| self.usage_groups(provider), |s| vec![vec![s.clone()]]);
            let eligible = groups.iter().filter(|g| self.can_check_usage(&g[0])).count();
            if eligible > 1 {
                let name = format!("{} {}", l.t(L::Refresh), provider.label());
                let title = if l.0 { "Все подключённые профили" } else { "All connected profiles" };
                rows.push(Item::new(name, Action::RefreshGroup(Some(provider))).decor(Decor::Header(title.into())));
            }
            for group in groups {
                let scope = group[0].clone();
                let target = &scope.target;
                let q = self.quota.entry(&scope);
                let active = self.current().and_then(|id| self.chats.get(&id)).is_some_and(|c| group.contains(&c.meta.quota_scope()));
                let mut title = format!("{} · {}", provider.label(), self.login_name(&scope));
                if active {
                    title.push_str(if l.0 { " · Выбран" } else { " · Selected" })
                }
                if self.pinned_group(&group).is_some() {
                    title.push_str(if l.0 { " · Закреплён" } else { " · Pinned" });
                }
                let mut environments = Vec::new();
                for s in &group {
                    let label = l.target(&s.target);
                    if !environments.contains(&label) {
                        environments.push(label);
                    }
                }
                title.push_str(&format!(" · {}", environments.join(", ")));
                if let Some(e) = q {
                    if let Some(alias) = e.plan.as_deref().filter(|v| public_label(v)) {
                        title.push_str(" · ");
                        title.push_str(alias.trim());
                    }
                }
                let check = self.checks.get(&scope).copied();
                let failed = self.quota_failed(&scope);
                let status = usage_status(self, &scope, q, l);
                let label = match check {
                    Some(Check::Pending(..)) => l.t(L::Checking),
                    Some(Check::Done(_)) => {
                        if l.0 {
                            "Проверено"
                        } else {
                            "Checked"
                        }
                    }
                    Some(Check::Cooldown(_)) => {
                        if l.0 {
                            "Повторить позже"
                        } else {
                            "Retry later"
                        }
                    }
                    Some(Check::Failed) => {
                        if l.0 {
                            "Повторить"
                        } else {
                            "Retry"
                        }
                    }
                    None => l.t(L::Refresh),
                };
                let action = if !self.can_check_usage(&scope) {
                    Action::Disabled
                } else if scope.login.is_some() {
                    Action::ProfileQuota(scope.clone())
                } else {
                    Action::Refresh(provider, target.clone())
                };
                rows.push(Item::new(l.t(L::Refresh), action.clone()).tip(format!("{label} · {title}")).decor(Decor::Usage(provider, title)));
                if provider == ProviderKind::Antigravity {
                    let manual = if l.0 {
                        "После сброса продолжите вручную. CLI не связывает лимит с конкретным запросом."
                    } else {
                        "Continue manually after reset. The CLI does not link a limit to an individual turn."
                    };
                    rows.push(Item::new(manual, Action::Disabled).decor(Decor::Footnote));
                }
                if q.is_some_and(|e| still_blocked(e, now)) {
                    rows.push(Item::new(l.t(L::Blocked), Action::Disabled));
                }
                if let Some(e) = q.filter(|q| !q.buckets.is_empty()) {
                    for m in e.ordered() {
                        let read = effective_reading(e.reading(m, now), failed || self.quota_offline(&scope));
                        let reset = m.bucket.resets_at_ms.map(|t| format!("{} {}", l.t(L::Resets), l.clock(self.zone.local(t), self.zone.local(now)))).unwrap_or_else(|| "—".into());
                        let detail = details(l, e, m, now, &self.zone);
                        let mut item = self.reminder_row(e, m, detail, now, failed);
                        if only.is_some() {
                            item.detail = item.detail.lines().last().unwrap_or_default().into();
                        }
                        rows.push(item.decor(Decor::Meter { window: window(l, m), reading: read, reset }));
                    }
                    let mut foot = updated(l, e.observed_at_ms, now);
                    let stale = failed || self.quota_offline(&scope) || e.buckets.iter().any(|m| matches!(e.reading(m, now), Reading::Percent { stale: true, .. } | Reading::Remaining { stale: true, .. }));
                    let prefix = if matches!(check, Some(Check::Cooldown(_))) {
                        if l.0 {
                            "Данные устарели. Повторите позже"
                        } else {
                            "Stale data. Retry later"
                        }
                    } else if failed {
                        if l.0 {
                            "Данные устарели. Повторите обновление"
                        } else {
                            "Stale data. Retry refresh"
                        }
                    } else if stale {
                        if l.0 {
                            "Устарело"
                        } else {
                            "Stale"
                        }
                    } else if check.is_some() {
                        label
                    } else {
                        status
                    };
                    if !prefix.is_empty() {
                        foot = format!("{prefix} · {foot}")
                    }
                    let mut row = Item::new(foot, Action::Disabled).decor(Decor::Footnote);
                    if only.is_none() {
                        let pinned = self.pinned_group(&group);
                        if let Some(pin) = pinned.cloned().or_else(|| e.pin()) {
                            let label = match (pinned.is_some(), l.0) {
                                (false, true) => "Закрепить",
                                (true, true) => "Открепить",
                                (false, false) => "Pin",
                                (true, false) => "Unpin",
                            };
                            let value = format!("{label} {}", pin.alias());
                            if pinned.is_some() || self.settings.quota_pins.len() < QUOTA_PIN_LIMIT {
                                row.action = Action::PinQuota(Some(pin));
                                row.detail = if l.0 { "Показывать в заголовке" } else { "Show in title bar" }.into();
                                row.value = Some(value);
                            }
                        }
                    }
                    rows.push(row);
                } else {
                    let hint = if matches!(check, Some(Check::Pending(..) | Check::Cooldown(_))) {
                        label
                    } else if failed && status.is_empty() {
                        if l.0 {
                            "Не удалось обновить"
                        } else {
                            "Could not refresh"
                        }
                    } else {
                        status
                    };
                    let action = match self.hosts.get(target) {
                        Some(HostStatus::Lost { .. } | HostStatus::Idle) | None if matches!(target, Target::Wsl(_)) => Action::Connect(target.clone()),
                        _ if matches!(
                            self.setup.get(&(provider, target.clone(), scope.login)),
                            Some(ProviderSetup::SignedOut { .. } | ProviderSetup::Missing { .. } | ProviderSetup::Desktop { .. } | ProviderSetup::Incompatible { .. } | ProviderSetup::Foreign { .. })
                        ) =>
                        {
                            Action::ManageProviders
                        }
                        _ => action,
                    };
                    let mut row = Item::new(hint, action);
                    if matches!(row.action, Action::Connect(_)) {
                        row = row.value(l.t(L::Connect));
                    }
                    rows.push(row)
                }
            }
        }
        rows
    }
}
