use crate::event::{BucketStatus, ProviderKind, QuotaAvailability, QuotaBucket, QuotaObservation};
use crate::target::Target;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct QuotaScope {
    pub provider: ProviderKind,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuotaEntry {
    pub scope: QuotaScope,
    pub account: Option<String>,
    pub plan: Option<String>,
    pub availability: QuotaAvailability,
    pub buckets: Vec<QuotaBucket>,
    pub observed_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QuotaCache {
    entries: Vec<QuotaEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    Percent { used: f32, stale: bool },
    AwaitingReset,
    Threshold(BucketStatus),
    Unavailable,
}

pub const STALE_AFTER_MS: i64 = 15 * 60_000;
pub const REFRESH_FLOOR_MS: i64 = 60_000;
pub const REFRESH_IDLE_MS: i64 = 5 * 60_000;

impl QuotaCache {
    pub fn entry(&self, scope: &QuotaScope) -> Option<&QuotaEntry> {
        self.entries.iter().find(|entry| entry.scope == *scope)
    }

    pub fn entries(&self) -> &[QuotaEntry] {
        &self.entries
    }

    pub fn observe(&mut self, scope: QuotaScope, at_ms: i64, observation: QuotaObservation) {
        let Some(at) = self.entries.iter().position(|entry| entry.scope == scope) else {
            self.entries.push(QuotaEntry { scope, account: observation.account, plan: observation.plan, availability: observation.availability, buckets: observation.buckets, observed_at: at_ms });
            return;
        };
        let entry = &mut self.entries[at];
        if at_ms < entry.observed_at {
            return;
        }
        let other_account = observation.account.is_some() && entry.account.is_some() && observation.account != entry.account;
        if let QuotaAvailability::Failed { .. } = observation.availability {
            if !entry.buckets.is_empty() && !other_account {
                entry.availability = observation.availability;
                return;
            }
        }
        if observation.partial && !other_account {
            for bucket in observation.buckets {
                match entry.buckets.iter_mut().find(|known| known.id == bucket.id && known.window_minutes == bucket.window_minutes) {
                    Some(known) => {
                        *known = QuotaBucket { name: bucket.name.or(known.name.take()), used_percent: bucket.used_percent.or(known.used_percent), resets_at: bucket.resets_at.or(known.resets_at), ..bucket };
                    }
                    None => entry.buckets.push(bucket),
                }
            }
        } else {
            entry.buckets = observation.buckets;
        }
        entry.account = observation.account.or(entry.account.take());
        entry.plan = observation.plan.or(entry.plan.take());
        entry.availability = observation.availability;
        entry.observed_at = at_ms;
    }
}

impl QuotaEntry {
    pub fn reading(&self, bucket: &QuotaBucket, now_ms: i64) -> Reading {
        if bucket.resets_at.is_some_and(|reset| reset * 1000 <= now_ms) {
            return Reading::AwaitingReset;
        }
        match bucket.used_percent {
            Some(used) if used.is_finite() => Reading::Percent { used: used.clamp(0.0, 100.0), stale: now_ms - self.observed_at > STALE_AFTER_MS || matches!(self.availability, QuotaAvailability::Failed { .. }) },
            _ if bucket.status != BucketStatus::Normal => Reading::Threshold(bucket.status),
            _ => Reading::Unavailable,
        }
    }

    pub fn ordered(&self) -> Vec<&QuotaBucket> {
        let mut buckets: Vec<_> = self.buckets.iter().collect();
        buckets.sort_by_key(|bucket| (bucket.name.is_some(), bucket.window_minutes.unwrap_or(u32::MAX)));
        buckets
    }
}

#[cfg(test)]
mod tests;
