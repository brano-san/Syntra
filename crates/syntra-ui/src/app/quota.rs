use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    Pending(u64, Instant),
    Done(Instant),
    Failed,
}

fn public_label(s: &str) -> bool {
    let s = s.trim();
    let digits = s.chars().filter(|c| c.is_ascii_hexdigit()).count();
    !s.is_empty() && s != "—" && s.chars().count() <= 24 && !s.contains(['@', '/', '\\']) && !s.chars().any(char::is_control) && digits < 16 && !s.starts_with("acct_") && !s.starts_with("user_")
}

fn usage_status(app: &App, scope: &QuotaScope, q: Option<&QuotaEntry>, l: Lang) -> &'static str {
    let say = |en, ru| if l.0 { ru } else { en };
    let setup = app.setup.get(&(scope.provider, scope.target.clone()));
    let availability = q.map(|e| &e.availability);
    if matches!(app.hosts.get(&scope.target), Some(HostStatus::Lost { .. } | HostStatus::Idle)) || (matches!(scope.target, Target::Wsl(_)) && !app.hosts.contains_key(&scope.target)) {
        return say("Not connected", "Нет подключения");
    }
    if matches!(setup, Some(ProviderSetup::SignedOut { .. })) || matches!(availability, Some(QuotaAvailability::SignedOut)) {
        return l.t(L::SignedOut);
    }
    if matches!(setup, Some(ProviderSetup::Checking)) || matches!(app.hosts.get(&scope.target), Some(HostStatus::Connecting)) {
        return l.t(L::Checking);
    }
    if matches!(setup, Some(ProviderSetup::Missing { .. } | ProviderSetup::Failed { .. } | ProviderSetup::Foreign { .. })) || matches!(availability, Some(QuotaAvailability::Failed { .. } | QuotaAvailability::Unsupported)) {
        return say("Unavailable", "Недоступно");
    }
    if matches!(availability, Some(QuotaAvailability::Unlimited)) {
        return l.t(L::Unlimited);
    }
    if q.is_none_or(|q| q.buckets.is_empty()) {
        return say("Check usage", "Проверить лимиты");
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
fn window(l: Lang, m: &Measured) -> String {
    m.bucket.window_minutes.map(|v| duration(l, v)).unwrap_or_else(|| l.pick(m.bucket.name.as_deref().unwrap_or(&m.bucket.id)).into_owned())
}
pub(super) fn percent(l: Lang, reading: Reading) -> String {
    match reading {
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
fn clock(at_ms: i64, now_ms: i64) -> String {
    const DAY_MS: i64 = 86_400_000;
    let time = format!("{:02}:{:02}", at_ms.div_euclid(3_600_000).rem_euclid(24), at_ms.div_euclid(60_000).rem_euclid(60));
    let day = at_ms.div_euclid(DAY_MS);
    if day == now_ms.div_euclid(DAY_MS) {
        return time;
    }
    let shifted = day + 719_468;
    let of_era = shifted.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted_month = (5 * of_year + 2) / 153;
    let date = of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
    format!("{date:02}.{month:02} {time}")
}
fn details(l: Lang, q: &QuotaEntry, m: &Measured, now: i64, offset: i64) -> String {
    let value = match q.reading(m, now) {
        Reading::Percent { used, .. } => format!("{} {used:.0}%, {} {:.0}%", l.t(L::Used), l.t(L::Left), 100. - used),
        Reading::Unavailable => l.pick(reason(l, Some(q))).into_owned(),
        r => percent(l, r),
    };
    let reset = m
        .bucket
        .resets_at_ms
        .map(|t| {
            let exact = clock(t.saturating_add(offset), now.saturating_add(offset));
            if t > now {
                format!(" · {} {} · {exact}", l.t(L::ResetsIn), countdown(l, t, now))
            } else {
                format!(" · {} {exact}", l.t(L::Reset))
            }
        })
        .unwrap_or_default();
    format!("{} · {value}{reset}\n{} · {} {} · {}", window(l, m), updated(l, m.at_ms, now), l.t(L::Source), q.scope.provider.label(), l.target(&q.scope.target))
}
fn updated(l: Lang, at: i64, now: i64) -> String {
    let minutes = now.saturating_sub(at).max(0) / 60000;
    let ago = match (l.0, minutes) {
        (true, 0) => "только что".into(),
        (false, 0) => "just now".into(),
        (true, 1..60) => format!("{minutes} мин назад"),
        (false, 1..60) => format!("{minutes} min ago"),
        _ => format!("{} {}", duration(l, minutes.min(i64::from(u32::MAX)) as u32), l.t(L::Ago)),
    };
    format!("{} {ago}", l.t(L::Updated))
}

pub(super) fn bar<B: TextBackend>(ui: &mut Ui<'_, B>, r: Rect, reading: Reading) {
    let p = ui.palette;
    ui.gfx.dl.round_rect(r, p.track, r.h / 2.);
    if let Reading::Percent { used, stale } = reading {
        let color = if stale {
            p.secondary
        } else if used >= 90. {
            p.red
        } else if used >= 70. {
            p.amber
        } else {
            p.green
        };
        if used > 0. {
            ui.gfx.dl.round_rect(Rect::new(r.x, r.y, r.w * used / 100., r.h), color, r.h / 2.)
        }
    }
}

fn countdown(l: Lang, reset: i64, now: i64) -> String {
    duration(l, (reset.saturating_sub(now).saturating_add(59999) / 60000).clamp(0, i64::from(u32::MAX)) as u32)
}
struct Gauge {
    window: String,
    reading: Reading,
    value: String,
    reset: String,
}

struct Group {
    provider: ProviderKind,
    gauges: Vec<Gauge>,
    help: String,
}

#[derive(Clone, Copy)]
struct Layout {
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
        if layout.names {
            w += ui.measure(self.provider.label(), Style::Control) + 6. * k;
        }
        if self.gauges.is_empty() {
            return w + ui.measure("—", Style::Caption);
        }
        for (i, g) in self.gauges.iter().enumerate() {
            if i > 0 {
                w += layout.gap;
            }
            if layout.windows {
                w += ui.measure(&g.window, Style::Caption) + 4. * k;
            }
            w += layout.bar + 4. * k + ui.measure(&g.value, Style::Caption);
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
        if self.gauges.is_empty() {
            label(ui, x, "—", Style::Caption, p.secondary);
        }
        for (i, g) in self.gauges.iter().enumerate() {
            if i > 0 {
                x += layout.gap;
            }
            if layout.windows {
                x += label(ui, x, &g.window, Style::Caption, p.secondary) + 4. * k
            }
            bar(ui, Rect::new(x, mid - 2. * k, layout.bar, 4. * k), g.reading);
            x += layout.bar + 4. * k;
            x += label(ui, x, &g.value, Style::Caption, p.text);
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
    pub(super) fn request_usage(&mut self, provider: ProviderKind, target: Target) {
        let now = Instant::now();
        let scope = QuotaScope { provider, target: target.clone() };
        if !self.settings.enabled(provider)
            || self.checks.get(&scope).is_some_and(|s| match *s {
                Check::Pending(_, since) => now.saturating_duration_since(since) < Duration::from_secs(16),
                Check::Done(since) => now.saturating_duration_since(since) < Duration::from_millis(900),
                Check::Failed => false,
            })
        {
            return;
        }
        let request = token();
        self.checks.insert(scope, Check::Pending(request, now));
        self.effects.push(Effect::RefreshQuota { provider, target, request })
    }
    pub(super) fn usage_checked(&mut self, request: u64, success: bool) {
        if let Some(check) = self.checks.values_mut().find(|s| matches!(s,Check::Pending(id,_) if *id==request)) {
            *check = if success { Check::Done(Instant::now()) } else { Check::Failed }
        }
    }
    pub(super) fn usage_tick(&mut self, now: Instant) {
        self.checks.retain(|scope, check| {
            if !self.settings.enabled(scope.provider) {
                return false;
            }
            match *check {
                Check::Pending(_, since) if now.saturating_duration_since(since) >= Duration::from_secs(16) => *check = Check::Failed,
                Check::Done(since) if now.saturating_duration_since(since) >= Duration::from_millis(1200) => return false,
                _ => {}
            }
            true
        });
    }
    fn quota_target(&self) -> &Target {
        self.current().and_then(|id| self.chats.get(&id)).map_or(&Target::Local, |c| &c.meta.root.target)
    }

    pub(super) fn quota_toolbar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect) {
        let k = ui.scale;
        let settings = &self.settings;
        let title = ui.measure("Syntra", Style::Control);
        if self.held.is_some() || !settings.show_limits || settings.enabled_providers().next().is_none() || area.w < 48. * k {
            if area.w >= title {
                let x = ((self.size.w - title) * 0.5).clamp(area.x, (area.right() - title).max(area.x));
                ui.label(Rect::new(x, area.y, title + k, area.h), "Syntra", Style::Control, ui.palette.secondary);
            }
            return;
        }
        let target = self.quota_target();
        let drag = (area.w - 48. * k).min(64. * k);
        let r = area.inset(drag * 0.5, 4. * k);
        let l = Lang(ui.russian);
        let p = ui.palette;
        let now = ui.now_ms;
        let mut groups = Vec::with_capacity(2);
        for provider in settings.enabled_providers() {
            let q = self.quota.entry(&QuotaScope { provider, target: target.clone() });
            let mut gauges = vec![];
            let mut help = String::new();
            if let Some(q) = q.filter(|q| !q.buckets.is_empty()) {
                for m in q.ordered().into_iter().take(2) {
                    let reading = q.reading(m, now);
                    let reset = m.bucket.resets_at_ms.filter(|t| *t > now).map(|t| countdown(l, t, now)).unwrap_or_default();
                    if !reset.is_empty() || matches!(reading, Reading::Percent { stale: false, .. }) {
                        ui.wake_in(Duration::from_millis((60000 - now.rem_euclid(60000)) as u64))
                    }
                    let detail = details(l, q, m, now, self.utc_offset_ms);
                    if !help.is_empty() {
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
                let state = match self.setup.get(&(provider, target.clone())) {
                    Some(ProviderSetup::Checking) if q.is_none() => l.t(L::Checking),
                    Some(ProviderSetup::SignedOut { .. }) => l.t(L::SignedOut),
                    _ => reason(l, q),
                };
                help = format!("{} · {} · {}", provider.label(), l.target(target), l.pick(state));
            }
            groups.push(Group { provider, gauges, help })
        }
        let old_scale = ui.text_scale;
        ui.text_scale = ui.text_scale.min((r.h / (18. * k)).max(1.));
        let pad = if r.w < 280. * k { 5. } else { 9. } * k;
        let gap = if r.w < 280. * k { 12. } else { 22. } * k;
        let available = (r.w - 2. * pad - gap * groups.len().saturating_sub(1) as f32).max(1.);
        let total = |ui: &mut Ui<'_, B>, groups: &[Group], layout| groups.iter().map(|g| g.width(ui, layout)).sum::<f32>();
        let mut layout = Layout { icons: true, names: true, clock: settings.reset_times, reset: settings.reset_times, windows: true, gap: 16. * k, bar: 24. * k };
        if layout.clock && total(ui, &groups, layout) > available {
            layout.clock = false;
            layout.gap = 12. * k;
        }
        if total(ui, &groups, layout) > available {
            layout.reset = false;
            layout.gap = 9. * k;
            layout.bar = 18. * k;
        }
        if total(ui, &groups, layout) > available {
            layout.icons = false;
        }
        if total(ui, &groups, layout) > available {
            for group in &mut groups {
                group.gauges.truncate(1);
            }
            layout.icons = total(ui, &groups, Layout { icons: true, ..layout }) <= available
        }
        if total(ui, &groups, layout) > available {
            layout.windows = false;
            layout.bar = 12. * k;
        }
        if total(ui, &groups, layout) > available {
            layout.icons = true;
            layout.names = false;
        }
        let count = groups.iter().map(|group| group.gauges.len()).sum::<usize>().max(1);
        layout.bar += ((available - total(ui, &groups, layout)).max(0.) / count as f32).min(24. * k);
        let content = total(ui, &groups, layout);
        let mini = content > available;
        let strip_w = if mini { 24. * k * groups.len() as f32 } else { content + 2. * pad + gap * groups.len().saturating_sub(1) as f32 };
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
            ui.label(Rect::new(area.x + 10. * k, area.y, title + k, area.h), "Syntra", Style::Control, p.secondary);
        }
        if let Some(n) = self.surface.put(strip, Action::Open(Panel::Quota), Role::Button, l.t(L::Quota)) {
            let help = groups.into_iter().map(|group| group.help).collect::<Vec<_>>().join("\n");
            n.value = Some(help.clone());
            n.help = Some(help);
            n.expanded = Some(open);
        }
    }

    pub(super) fn quotas(&self) -> Vec<Item> {
        let mut rows = vec![];
        let l = self.lang();
        let now = now_ms();
        let mut targets = self.targets.clone();
        let active = self.quota_target();
        targets.retain(|target| target != active);
        targets.insert(0, active.clone());
        for e in self.quota.entries() {
            if !targets.contains(&e.scope.target) {
                targets.push(e.scope.target.clone())
            }
        }
        for target in targets {
            for provider in self.settings.enabled_providers() {
                let scope = QuotaScope { provider, target: target.clone() };
                let q = self.quota.entry(&scope);
                let mut title = format!("{} · {}", provider.label(), l.target(&target));
                if let Some(e) = q {
                    if let Some(alias) = e.plan.as_deref().filter(|v| public_label(v)).or_else(|| e.account.as_deref().filter(|v| public_label(v))) {
                        title.push_str(" · ");
                        title.push_str(alias.trim());
                    }
                }
                let check = self.checks.get(&scope).copied();
                let failed = check == Some(Check::Failed) || matches!(q.map(|e| &e.availability), Some(QuotaAvailability::Failed { .. }));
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
                    Some(Check::Failed) => {
                        if l.0 {
                            "Повторить"
                        } else {
                            "Retry"
                        }
                    }
                    None => l.t(L::Refresh),
                };
                rows.push(Item::new(l.t(L::Refresh), Action::Refresh(provider, target.clone())).help(label).decor(Decor::Header(title)));
                if let Some(e) = q.filter(|q| !q.buckets.is_empty()) {
                    if e.blocked == Some(true) {
                        rows.push(Item::new(l.t(L::Blocked), Action::Disabled))
                    }
                    for m in e.ordered() {
                        let read = match e.reading(m, now) {
                            Reading::Percent { used, .. } if failed => Reading::Percent { used, stale: true },
                            read => read,
                        };
                        let reset = m.bucket.resets_at_ms.map(|t| format!("{} {}", l.t(L::Resets), clock(t.saturating_add(self.utc_offset_ms), now.saturating_add(self.utc_offset_ms)))).unwrap_or_else(|| "—".into());
                        let detail = details(l, e, m, now, self.utc_offset_ms);
                        rows.push(Item::new(detail.lines().next().unwrap_or_default(), Action::Disabled).help(detail).decor(Decor::Meter { window: window(l, m), reading: read, reset }));
                    }
                    let mut foot = updated(l, e.observed_at_ms, now);
                    let stale = failed || e.buckets.iter().any(|m| matches!(e.reading(m, now), Reading::Percent { stale: true, .. }));
                    let prefix = if failed {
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
                    rows.push(Item::new(foot, Action::Disabled).decor(Decor::Footnote));
                } else {
                    let hint = if matches!(check, Some(Check::Pending(..))) {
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
                    let action = match self.hosts.get(&target) {
                        Some(HostStatus::Lost { .. } | HostStatus::Idle) | None if matches!(target, Target::Wsl(_)) => Action::Connect(target.clone()),
                        _ if matches!(self.setup.get(&(provider, target.clone())), Some(ProviderSetup::SignedOut { .. } | ProviderSetup::Missing { .. } | ProviderSetup::Foreign { .. })) => Action::ManageProviders,
                        _ => Action::Refresh(provider, target.clone()),
                    };
                    rows.push(Item::new(hint, action))
                }
            }
        }
        rows
    }
}
