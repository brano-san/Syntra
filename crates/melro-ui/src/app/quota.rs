use super::*;
fn duration(l: Lang, m: u32) -> String {
    if m >= 1440 && m.is_multiple_of(1440) {
        format!("{}{}", m / 1440, l.t(L::Day))
    } else if m >= 60 {
        let tail = if m.is_multiple_of(60) { String::new() } else { format!("{}{}", m % 60, l.t(L::Minute)) };
        format!("{}{}{tail}", m / 60, l.t(L::Hour))
    } else {
        format!("{m}{}", l.t(L::Minute))
    }
}
fn window(l: Lang, m: &Measured) -> String {
    m.bucket.window_minutes.map(|v| duration(l, v)).or_else(|| m.bucket.name.clone()).unwrap_or_else(|| m.bucket.id.clone())
}
fn percent(l: Lang, reading: Reading) -> String {
    match reading {
        Reading::Percent { used, stale } => format!("{}{used:.0}%", if stale { "◷" } else { "" }),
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
        Reading::Unavailable => reason(l, Some(q)).into(),
        r => percent(l, r),
    };
    let reset = m.bucket.resets_at_ms.map(|t| format!(" · {} {}", l.t(L::Reset), clock(t + offset, now + offset))).unwrap_or_default();
    let ago = now.saturating_sub(m.at_ms).max(0) / 60000;
    format!("{} · {value}{reset}\n{} {ago} {} {} · {} {} · {}", window(l, m), l.t(L::Updated), l.t(L::Minute), l.t(L::Ago), l.t(L::Source), q.scope.provider.label(), l.target(&q.scope.target))
}
pub(super) fn selected(q: &QuotaEntry, width: f32) -> Vec<&Measured> {
    let mut list = q.ordered();
    if width < 400. {
        list.sort_by(|a, b| b.bucket.used_percent.unwrap_or(-1.).total_cmp(&a.bucket.used_percent.unwrap_or(-1.)));
        list.truncate(1)
    } else {
        list.truncate(2)
    }
    list
}
pub(super) fn strip<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, cache: &QuotaCache, settings: &Settings, target: &Target, offset: i64, r: Rect) {
    let p = ui.palette;
    let k = ui.scale;
    let l = Lang(ui.russian);
    let now = ui.now_ms.div_euclid(60000) * 60000;
    let enabled = ProviderKind::ALL.into_iter().filter(|v| settings.enabled(*v));
    let width = r.w / enabled.clone().count().max(1) as f32;
    let logical = r.w / k;
    let time = logical >= 560.;
    let scale = ui.text_scale;
    ui.text_scale = scale.min(1.);
    for (i, provider) in enabled.enumerate() {
        let row = Rect::new(r.x + i as f32 * width, r.y, width, r.h);
        let first = ui.gfx.dl.instances.len();
        let scope = QuotaScope { provider, target: target.clone() };
        let q = cache.entry(&scope);
        let name = provider.label();
        let short = width < 116. * k;
        let label = if short { &name[..2] } else { name };
        let mut x = row.x + ui.label(row, label, Style::Caption, p.secondary) + 5. * k;
        let mut help = vec![];
        if let Some(q) = q.filter(|q| !q.buckets.is_empty()) {
            let buckets = selected(q, logical);
            let slot = (row.right() - x) / buckets.len() as f32;
            for m in buckets {
                let read = q.reading(m, now);
                let end = x + slot;
                let value = percent(l, read);
                let window = window(l, m);
                let countdown = m.bucket.resets_at_ms.filter(|t| *t > now && time).map(|t| duration(l, ((t - now) / 60000) as u32));
                let color = match read {
                    Reading::Percent { stale: true, .. } => p.secondary,
                    Reading::Percent { used, .. } if used >= 90. => p.red,
                    Reading::Percent { used, .. } if used >= 70. => p.amber,
                    _ => p.green,
                };
                let kept = ui.text_scale;
                let total = ui.measure(&window, Style::Caption) + ui.measure(&value, Style::Caption) + countdown.as_deref().map_or(0., |s| ui.measure(s, Style::Caption) + 3. * k);
                let ratio = ((slot - 36. * k) / total.max(1.)).clamp(0.7, 1.);
                ui.text_scale *= ratio;
                let bar_w = (slot - total * ratio - 9. * k).clamp(8. * k, 28. * k);
                x += ui.label(Rect::new(x, r.y, slot, r.h), &window, Style::Caption, p.secondary) + 3. * k;
                let bar = Rect::new(x, r.y + 9. * k, bar_w, 4. * k);
                ui.gfx.dl.round_rect(bar, p.track, 2. * k);
                if let Reading::Percent { used, .. } = read {
                    ui.gfx.dl.round_rect(Rect::new(x, bar.y, bar.w * used / 100., bar.h), color, 2. * k)
                }
                x += bar.w + 3. * k;
                x += ui.label(Rect::new(x, r.y, end - x, r.h), &value, Style::Caption, p.secondary) + 3. * k;
                if let Some(time) = countdown {
                    ui.label(Rect::new(x, r.y, end - x, r.h), &time, Style::Caption, p.secondary);
                }
                help.push(details(l, q, m, now, offset));
                ui.text_scale = kept;
                x = end;
                if m.bucket.resets_at_ms.is_some_and(|t| t > now) || matches!(read, Reading::Percent { stale: false, .. }) {
                    ui.wake_in(Duration::from_millis((60000 - ui.now_ms.rem_euclid(60000)) as u64))
                }
            }
        } else {
            ui.label(Rect::new(x, r.y, row.right() - x, r.h), "—", Style::Caption, p.secondary);
            help.push(reason(l, q).into())
        }
        ui.gfx.dl.confine(first, row);
        if let Some(n) = surface.put(row, Action::Open(Panel::Quota), Role::Button, &format!("{name} · {}", l.t(L::Quota))) {
            n.help = Some(help.join("\n"));
            n.value = n.help.clone()
        }
    }
    ui.text_scale = scale
}
impl App {
    pub(super) fn quotas(&self) -> Vec<Item> {
        let mut rows = vec![];
        let l = self.lang();
        let now = now_ms();
        let mut scopes = vec![];
        for target in &self.targets {
            for provider in ProviderKind::ALL.into_iter().filter(|v| self.settings.enabled(*v)) {
                scopes.push(QuotaScope { provider, target: target.clone() })
            }
        }
        for e in self.quota.entries() {
            if !scopes.contains(&e.scope) {
                scopes.push(e.scope.clone())
            }
        }
        for scope in scopes {
            let q = self.quota.entry(&scope);
            let provider = scope.provider;
            let target = scope.target;
            let name = format!("{} · {} · {} {}", provider.label(), l.target(&target), q.and_then(|e| e.account.as_deref()).unwrap_or("—"), q.and_then(|e| e.plan.as_deref()).unwrap_or(""));
            rows.push(Item::new(name, Action::Disabled));
            if let Some(e) = q.filter(|e| !e.buckets.is_empty()) {
                if e.blocked == Some(true) {
                    rows.push(Item::new(l.t(L::Blocked), Action::Disabled))
                }
                for m in e.ordered() {
                    let detail = details(l, e, m, now, self.utc_offset_ms);
                    let name = detail.lines().next().unwrap_or_default();
                    rows.push(Item::new(name, Action::Disabled).help(detail))
                }
            } else {
                rows.push(Item::new(reason(l, q), Action::Disabled))
            }
            rows.push(Item::new(l.t(L::Refresh), Action::Refresh(provider, target)))
        }
        rows
    }
}
