use crate::event::{BucketStatus, ProviderKind, QuotaAvailability, QuotaBucket, QuotaCoverage, QuotaObservation};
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
    pub blocked: Option<bool>,
    pub buckets: Vec<Measured>,
    pub observed_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    pub bucket: QuotaBucket,
    pub at_ms: i64,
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

    pub fn observe(&mut self, scope: QuotaScope, at_ms: i64, seen: QuotaObservation) {
        let at = self.entries.iter().position(|entry| entry.scope == scope).unwrap_or_else(|| {
            self.entries.push(QuotaEntry { scope, account: None, plan: None, availability: QuotaAvailability::Reported, blocked: None, buckets: Vec::new(), observed_at_ms: i64::MIN });
            self.entries.len() - 1
        });
        self.entries[at].observe(at_ms, seen);
    }
}

impl QuotaEntry {
    fn observe(&mut self, at_ms: i64, seen: QuotaObservation) {
        if seen.account.is_some() && self.account.is_some() && seen.account != self.account {
            self.buckets.clear();
            self.plan = None;
            self.blocked = None;
        }
        self.account = seen.account.or(self.account.take());
        match seen.availability {
            QuotaAvailability::Failed { .. } => {
                self.availability = seen.availability;
                return;
            }
            QuotaAvailability::SignedOut => {
                *self = Self { account: None, plan: None, availability: seen.availability, blocked: None, buckets: Vec::new(), observed_at_ms: at_ms, ..self.clone() };
                return;
            }
            _ => self.availability = seen.availability,
        }
        let mut incoming: Vec<Measured> = seen.buckets.into_iter().map(|bucket| Measured { bucket, at_ms }).collect();
        if let QuotaCoverage::Full { asked_ms } = seen.coverage {
            for known in self.buckets.drain(..).filter(|known| known.at_ms > asked_ms) {
                match incoming.iter_mut().find(|new| same_window(&new.bucket, &known.bucket)) {
                    Some(new) => *new = known,
                    None => incoming.push(known),
                }
            }
            self.buckets = incoming;
            self.blocked = seen.blocked;
        } else {
            for new in incoming {
                match self.buckets.iter_mut().find(|known| same_window(&known.bucket, &new.bucket)) {
                    Some(known) => {
                        let before = &mut known.bucket;
                        let bucket = QuotaBucket { name: new.bucket.name.or(before.name.take()), used_percent: new.bucket.used_percent.or(before.used_percent), resets_at_ms: new.bucket.resets_at_ms.or(before.resets_at_ms), ..new.bucket };
                        *known = Measured { bucket, at_ms };
                    }
                    None => self.buckets.push(new),
                }
            }
            self.blocked = seen.blocked.or(self.blocked);
        }
        self.plan = seen.plan.or(self.plan.take());
        self.observed_at_ms = self.observed_at_ms.max(at_ms);
    }

    pub fn reading(&self, measured: &Measured, now_ms: i64) -> Reading {
        let bucket = &measured.bucket;
        if bucket.resets_at_ms.is_some_and(|reset| reset <= now_ms) {
            return Reading::AwaitingReset;
        }
        match bucket.used_percent {
            Some(used) if used.is_finite() => Reading::Percent { used: used.clamp(0.0, 100.0), stale: now_ms - measured.at_ms > STALE_AFTER_MS || matches!(self.availability, QuotaAvailability::Failed { .. }) },
            _ if bucket.status != BucketStatus::Normal => Reading::Threshold(bucket.status),
            _ => Reading::Unavailable,
        }
    }

    pub fn ordered(&self) -> Vec<&Measured> {
        let mut buckets: Vec<_> = self.buckets.iter().collect();
        buckets.sort_by_key(|known| (known.bucket.name.is_some(), known.bucket.window_minutes.unwrap_or(u32::MAX)));
        buckets
    }
}

fn same_window(a: &QuotaBucket, b: &QuotaBucket) -> bool {
    a.id == b.id && a.window_minutes == b.window_minutes
}

#[cfg(test)]
mod tests;
