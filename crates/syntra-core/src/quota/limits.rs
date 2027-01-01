use crate::event::{BucketStatus, ProviderKind, QuotaAvailability, QuotaCoverage, QuotaObservation, UsageLimit};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LimitState {
    Available,
    Waiting(i64),
    Unknown,
    Unsafe,
}

impl UsageLimit {
    pub fn matches_window(&self, provider: ProviderKind, model: Option<&str>, id: &str) -> bool {
        let matches_model = id.strip_prefix("seven_day_").is_some_and(|scope| !scope.is_empty() && model.is_some_and(|m| m.to_ascii_lowercase().contains(&scope.to_ascii_lowercase())));
        id == self.limit_id || provider == ProviderKind::Claude && (matches!(id, "five_hour" | "seven_day") || matches_model)
    }

    pub fn remember_windows(&mut self, provider: ProviderKind, model: Option<&str>, snapshot: &QuotaObservation) {
        for bucket in &snapshot.buckets {
            if !(bucket.status == BucketStatus::Exhausted || bucket.used_percent == Some(100.)) || !self.matches_window(provider, model, &bucket.id) {
                continue;
            }
            if !self.blocking_ids.contains(&bucket.id) {
                if self.blocking_ids.len() >= 16 || bucket.id.len() > 96 {
                    self.resumable = false;
                    return;
                }
                self.blocking_ids.push(bucket.id.clone());
            }
            if let Some(duration) = bucket.window_minutes.filter(|n| !self.windows.contains(n)) {
                if self.windows.len() >= 16 {
                    self.resumable = false;
                    return;
                }
                self.windows.push(duration);
            }
        }
    }

    pub fn assess(&self, provider: ProviderKind, model: Option<&str>, snapshot: &QuotaObservation, now_ms: i64) -> LimitState {
        if !self.resumable || self.account.is_none() || self.account != snapshot.account || matches!(snapshot.availability, QuotaAvailability::SignedOut | QuotaAvailability::Unsupported) || provider.uses_acp() {
            return LimitState::Unsafe;
        }
        if snapshot.availability != QuotaAvailability::Reported {
            return LimitState::Unknown;
        }
        let affected = |id: &str| self.matches_window(provider, model, id);
        let mut reset = None;
        let mut missing = false;
        for bucket in snapshot.buckets.iter().filter(|b| affected(&b.id)) {
            if bucket.status == BucketStatus::Exhausted || bucket.used_percent == Some(100.) {
                let Some(at) = bucket.resets_at_ms.filter(|at| *at > now_ms && *at <= now_ms.saturating_add(366 * 86_400_000)) else { return LimitState::Unknown };
                reset = Some(reset.map_or(at, |other: i64| other.max(at)));
            } else if bucket.used_percent.is_none() {
                missing = true;
            }
        }
        if let Some(at) = reset {
            return LimitState::Waiting(at);
        }
        let has_window = |window: &u32| snapshot.buckets.iter().any(|b| affected(&b.id) && b.window_minutes == Some(*window));
        if !matches!(snapshot.coverage, QuotaCoverage::Full { .. })
            || snapshot.blocked == Some(true)
            || missing
            || !snapshot.buckets.iter().any(|b| b.id == self.limit_id)
            || !self.windows.iter().all(has_window)
            || self.blocking_ids.iter().any(|id| !snapshot.buckets.iter().any(|b| &b.id == id))
        {
            return LimitState::Unknown;
        }
        LimitState::Available
    }
}
