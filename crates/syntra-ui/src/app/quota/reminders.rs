use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct Reset {
    scope: QuotaScope,
    profile: QuotaProfile,
    id: String,
    minutes: Option<u32>,
    deadline: i64,
}

impl Reset {
    fn current<'a>(&self, cache: &'a QuotaCache) -> Option<(&'a QuotaEntry, &'a Measured)> {
        let entry = cache.entry(&self.scope)?;
        if cache.profile(&self.scope) != self.profile || matches!(entry.availability, QuotaAvailability::SignedOut | QuotaAvailability::Unsupported) {
            return None;
        }
        Some((entry, entry.buckets.iter().find(|m| m.bucket.id == self.id && m.bucket.window_minutes == self.minutes && (m.bucket.resets_at_ms == Some(self.deadline) || entry.observed_at_ms >= self.deadline))?))
    }
}

#[derive(Default)]
pub(in crate::app) struct Reminders {
    pending: Vec<Arc<Reset>>,
    shown: Vec<Arc<Reset>>,
    alerted: Vec<Arc<Reset>>,
    notice: Option<(Arc<Reset>, Instant)>,
}

impl App {
    fn valid_reset(&self, key: &Reset) -> bool {
        self.settings.enabled(key.scope.provider)
            && self.settings.accepts_login(&key.scope)
            && !self.settings.hidden_logins.contains(&key.scope)
            && !matches!(self.setup.get(&(key.scope.provider, key.scope.target.clone(), key.scope.login)), Some(ProviderSetup::SignedOut { .. }))
            && key.current(&self.quota).is_some()
    }

    pub(super) fn reminder_row(&self, e: &QuotaEntry, m: &Measured, detail: String, now: i64, failed: bool) -> Item {
        let mut item = Item::new(detail.lines().next().unwrap_or_default(), Action::Disabled).help(detail);
        let Some(deadline) = m.bucket.resets_at_ms.filter(|d| *d > now) else { return item };
        let reset = Arc::new(Reset { scope: e.scope.clone(), profile: self.quota.profile(&e.scope), id: m.bucket.id.clone(), minutes: m.bucket.window_minutes, deadline });
        let enable = !self.resets.pending.contains(&reset);
        if !self.valid_reset(&reset) || self.resets.shown.contains(&reset) || (enable && (failed || !fresh(e, m, now))) {
            return item;
        }
        let label = match (self.lang().0, enable) {
            (false, true) => "Remind me at reset while Syntra is open",
            (false, false) => "Cancel reset reminder",
            (true, true) => "Напомнить о сбросе, пока Syntra открыта",
            (true, false) => "Отменить напоминание о сбросе",
        };
        item.detail = format!("{label}\n{}", item.detail);
        item.name = format!("{label} · {}", item.name);
        item.action = Action::QuotaReminder(reset, enable);
        item
    }

    pub(in crate::app) fn set_reminder(&mut self, reset: Arc<Reset>, enable: bool, now: i64) {
        if !enable {
            self.resets.pending.retain(|entry| entry != &reset);
            return;
        }
        let Some((e, m)) = reset.current(&self.quota) else { return };
        if !self.valid_reset(&reset) || m.bucket.resets_at_ms != Some(reset.deadline) || !fresh(e, m, now) || matches!(self.checks.get(&reset.scope), Some(Check::Failed | Check::Cooldown(_))) || self.resets.pending.contains(&reset) || self.resets.shown.contains(&reset)
        {
            return;
        }
        if self.resets.pending.len() + self.resets.shown.len() >= 64 {
            self.error(if self.lang().0 { "Достигнут лимит в 64 напоминания. Отключите ненужное напоминание." } else { "Limit of 64 reminders reached. Turn off an unused reminder." });
            return;
        }
        self.resets.pending.push(reset);
    }

    pub(in crate::app) fn check_reset(&mut self, reset: Arc<Reset>) {
        if self.resets.notice.as_ref().is_some_and(|(key, until)| key == &reset && *until > Instant::now()) && self.valid_reset(&reset) && self.usage_ready(&reset.scope, Instant::now()) {
            self.resets.notice = None;
            self.request_scope(reset.scope.clone());
        }
    }

    pub(in crate::app) fn prune_reminders(&mut self) {
        let mut r = std::mem::take(&mut self.resets);
        r.pending.retain(|k| self.valid_reset(k));
        r.shown.retain(|k| self.valid_reset(k) && k.current(&self.quota).is_some_and(|(_, m)| m.bucket.resets_at_ms == Some(k.deadline)));
        if r.notice.as_ref().is_some_and(|(key, _)| !self.valid_reset(key)) {
            r.notice = None;
        }
        r.alerted.retain(|k| r.pending.contains(k));
        self.resets = r;
    }

    pub fn remind_resets(&mut self, now: i64) -> Option<i64> {
        if self.closing || self.resets.pending.is_empty() {
            return None;
        }
        if self.attention.background() {
            let due: Vec<_> = self.resets.pending.iter().filter(|key| key.deadline <= now && !self.resets.alerted.contains(key) && self.valid_reset(key)).cloned().collect();
            for key in due {
                self.attention.notify();
                self.alert_reset(&key);
                self.resets.alerted.push(key);
            }
        }
        self.resets.pending.iter().map(|key| key.deadline).filter(|deadline| *deadline > now).min()
    }

    fn alert_reset(&mut self, key: &Reset) {
        let prefs = self.settings.notifications;
        let Some((_, m)) = key.current(&self.quota).filter(|_| prefs.desktop) else { return };
        let l = self.lang();
        let title = format!("{} · {} · {}", key.scope.provider.label(), l.target(&key.scope.target), window(l, m));
        let body = if l.0 { "Расчётное время сброса лимита наступило. Доступность не проверялась." } else { "The estimated limit reset time has passed. Availability has not been checked." };
        self.desktop.push(notifications::Request::Show(notifications::Alert { destination: None, title, body: body.into(), sound: prefs.sounds, quiet: prefs.quiet }));
    }

    fn poll_resets(&mut self, ms: i64, now: Instant, available: bool) -> Option<Duration> {
        let r = &mut self.resets;
        r.pending.retain(|key| self.settings.enabled(key.scope.provider));
        if r.notice.as_ref().is_some_and(|(_, until)| now >= *until) {
            r.notice = None;
        }
        if let Some((_, until)) = r.notice.as_ref() {
            Some(until.saturating_duration_since(now))
        } else if let Some((index, next)) = r.pending.iter().enumerate().min_by_key(|(_, k)| k.deadline) {
            if next.deadline > ms {
                Some(Duration::from_millis(next.deadline.saturating_sub(ms).min(60_000) as u64))
            } else if self.attention.background() {
                self.attention.notify();
                self.remind_resets(ms).map(|deadline| Duration::from_millis(deadline.saturating_sub(ms).min(60_000) as u64))
            } else if available {
                let key = r.pending.remove(index);
                r.shown.push(key.clone());
                let duration = Duration::from_secs(12);
                r.notice = Some((key, now + duration));
                Some(duration)
            } else {
                None
            }
        } else {
            None
        }
    }

    pub(in crate::app) fn reset_notice<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        if self.resets.pending.is_empty() && self.resets.notice.is_none() {
            return;
        }
        let available = self.popup.is_none() && !self.gallery.visible() && self.toast.is_none();
        if let Some(delay) = self.poll_resets(ui.now_ms, ui.now, available) {
            ui.wake_in(delay);
        }
        if !available {
            return;
        }
        let Some((key, _)) = &self.resets.notice else { return };
        let Some((_, m)) = key.current(&self.quota) else { return };
        let l = self.lang();
        let k = ui.scale;
        let p = ui.palette;
        let scope = &key.scope;
        let title = format!("{} · {} · {}", scope.provider.label(), l.target(&scope.target), window(l, m));
        let hint = ui.say("Estimated reset time reached", "Расчётное время сброса прошло");
        let label = ui.say("Check usage", "Проверить лимит");
        let w = (self.size.w - 24. * k).min(480. * k);
        let r = Rect::new((self.size.w - w) * 0.5, 48. * k, w, 62. * k);
        ui.gfx.dl.shadow(r, p.shadow, 8. * k, 12. * k);
        ui.gfx.dl.round_rect(r, p.input, 8. * k);
        ui.gfx.dl.outline(r, p.border, 8. * k, k);
        let check = self.usage_ready(scope, ui.now);
        let action_w = if check { (ui.measure(label, Style::Control) + 18. * k).min(w * 0.44) } else { 0. };
        let text = Rect::new(r.x + 12. * k, r.y + 5. * k, (w - action_w - 28. * k).max(0.), 26. * k);
        ui.label(text, &title, Style::Control, p.text);
        ui.label(Rect::new(text.x, text.bottom(), text.w, text.h), hint, Style::Caption, p.secondary);
        self.surface.hits.set_layer(6);
        self.surface.put(r, Action::Disabled, Role::Alert, &format!("{title} · {hint}"));
        if check {
            let button = Rect::new(r.right() - action_w - 8. * k, r.y + 14. * k, action_w, 34. * k);
            self.surface.button(ui, button, Action::CheckReset(key.clone()), label, label);
        }
        self.surface.hits.set_layer(0);
    }
}

fn fresh(e: &QuotaEntry, m: &Measured, now: i64) -> bool {
    e.availability == QuotaAvailability::Reported && !matches!(e.reading(m, now), Reading::Percent { stale: true, .. }) && now.saturating_sub(m.at_ms) <= STALE_AFTER_MS && m.bucket.resets_at_ms.is_some_and(|t| t > now)
}

#[cfg(test)]
mod tests;
