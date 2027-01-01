mod accounts;
mod continuation;
pub use continuation::*;
mod limits;
pub use limits::LimitState;
pub use accounts::*;
use crate::event::{BucketStatus, ProviderKind, QuotaAvailability, QuotaBucket, QuotaCoverage, QuotaObservation};
use crate::target::Target;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct QuotaScope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<u64>,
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
    pub state_at_ms: i64,
    pub account_since_ms: i64,
    #[serde(default)]
    full_since_ms: Option<i64>,
    #[serde(default)]
    blocked_at_ms: Option<i64>,
    #[serde(default)]
    failed_at_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    pub bucket: QuotaBucket,
    pub at_ms: i64,
    #[serde(default)]
    ordered_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredQuota")]
pub struct QuotaCache {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continuations: Vec<Interruption>,
    entries: Vec<QuotaEntry>,
}

#[derive(Deserialize)]
struct StoredQuota {
    #[serde(default)]
    continuations: Vec<Interruption>,
    entries: Vec<QuotaEntry>,
}

impl From<StoredQuota> for QuotaCache {
    fn from(stored: StoredQuota) -> Self {
        let mut cache = Self { entries: stored.entries, continuations: stored.continuations };
        cache.continuations.truncate(MAX_INTERRUPTED);
        for entry in &mut cache.entries {
            if entry.availability == QuotaAvailability::SignedOut {
                entry.buckets.clear();
                entry.account = None;
                entry.plan = None;
                entry.blocked = None;
            }
            limit_windows(&mut entry.buckets);
            if entry.blocked.is_some() && entry.blocked_at_ms.is_none() {
                entry.blocked_at_ms = Some(entry.state_at_ms);
            }
            if matches!(entry.availability, QuotaAvailability::Failed { .. }) && entry.failed_at_ms.is_none() {
                entry.failed_at_ms = Some(entry.state_at_ms);
            }
        }
        for index in 0..cache.entries.len() {
            cache.reconcile(index);
        }
        cache
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reading {
    Remaining { count: u64, stale: bool },
    Percent { used: f32, stale: bool },
    AwaitingReset,
    Threshold(BucketStatus),
    Unavailable,
}

pub const STALE_AFTER_MS: i64 = 15 * 60_000;
pub const REFRESH_FLOOR_MS: i64 = 60_000;
const MAX_WINDOWS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuotaProfile(Option<(i64, u64)>, Option<u64>);

impl QuotaCache {
    pub fn profile(&self, scope: &QuotaScope) -> QuotaProfile {
        use std::hash::{DefaultHasher, Hash, Hasher};
        QuotaProfile(
            self.entry(scope).map(|entry| {
                let mut identity = DefaultHasher::new();
                entry.account.hash(&mut identity);
                (entry.account_since_ms, identity.finish())
            }),
            scope.login,
        )
    }

    pub fn entry(&self, scope: &QuotaScope) -> Option<&QuotaEntry> {
        self.entries.iter().find(|entry| entry.scope == *scope)
    }

    pub fn entries(&self) -> &[QuotaEntry] {
        &self.entries
    }

    pub fn settle(&mut self, now_ms: i64, slack_ms: i64) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            changed |= entry.settle(now_ms, slack_ms);
        }
        changed
    }

    pub fn observe(&mut self, scope: QuotaScope, at_ms: i64, seen: QuotaObservation) -> bool {
        let at = self.entries.iter().position(|entry| entry.scope == scope).unwrap_or_else(|| {
            self.entries.push(QuotaEntry::empty(scope));
            self.entries.len() - 1
        });
        if !self.entries[at].observe(at_ms, seen) {
            return false;
        }
        self.reconcile(at);
        true
    }

    fn reconcile(&mut self, at: usize) {
        let (before, tail) = self.entries.split_at_mut(at);
        let (entry, after) = tail.split_at_mut(1);
        let entry = &mut entry[0];
        if entry.account.is_none() || entry.buckets.is_empty() {
            return;
        }
        for peer in before.iter().chain(after.iter()) {
            if entry.equivalent(peer) {
                entry.merge(peer);
            }
        }
        entry.recover_measurements();
        for peer in before.iter_mut().chain(after.iter_mut()) {
            if entry.equivalent(peer) {
                peer.buckets.clone_from(&entry.buckets);
                peer.observed_at_ms = entry.observed_at_ms;
                peer.blocked = entry.blocked;
                peer.blocked_at_ms = entry.blocked_at_ms;
                peer.failed_at_ms = entry.failed_at_ms;
                peer.recover_measurements();
            }
        }
    }
}

impl QuotaObservation {
    pub fn updates_owner(&self) -> bool {
        self.account.is_some() || matches!(self.coverage, QuotaCoverage::Full { .. }) && matches!(self.availability, QuotaAvailability::Reported | QuotaAvailability::Unlimited)
    }
}

impl QuotaEntry {
    fn empty(scope: QuotaScope) -> Self {
        Self { scope, account: None, plan: None, availability: QuotaAvailability::Reported, blocked: None, buckets: Vec::new(), observed_at_ms: i64::MIN, state_at_ms: i64::MIN, account_since_ms: i64::MIN, full_since_ms: None, blocked_at_ms: None, failed_at_ms: None }
    }

    fn settle(&mut self, now_ms: i64, slack_ms: i64) -> bool {
        let latest = now_ms.saturating_add(slack_ms);
        let settled = now_ms.saturating_sub(1);
        let measured = self.buckets.iter().any(|m| m.at_ms > latest || m.order() > latest);
        let states = [&mut self.observed_at_ms, &mut self.state_at_ms];
        let events = [&mut self.full_since_ms, &mut self.blocked_at_ms, &mut self.failed_at_ms];
        let windows = self.buckets.iter_mut().flat_map(|m| std::iter::once(&mut m.at_ms).chain(m.ordered_at_ms.as_mut()));
        let mut changed = false;
        for mark in states.into_iter().chain(events.into_iter().flatten()).chain(windows).filter(|mark| **mark > latest) {
            *mark = settled;
            changed = true;
        }
        if measured {
            self.failed_at_ms = self.failed_at_ms.max(Some(settled));
        }
        changed
    }

    pub fn owner_since(&self, now_ms: i64) -> i64 {
        if self.account_since_ms > now_ms {
            i64::MIN
        } else {
            self.account_since_ms
        }
    }

    fn merge(&mut self, peer: &Self) {
        for known in &mut self.buckets {
            if let Some(newer) = peer.buckets.iter().find(|m| same_window(&m.bucket, &known.bucket) && m.order() > known.order()) {
                known.clone_from(newer);
            }
        }
        if peer.blocked_at_ms > self.blocked_at_ms {
            self.blocked = peer.blocked;
            self.blocked_at_ms = peer.blocked_at_ms;
        }
        self.observed_at_ms = self.observed_at_ms.max(peer.observed_at_ms);
        self.failed_at_ms = self.failed_at_ms.max(peer.failed_at_ms);
    }

    fn recover_measurements(&mut self) {
        if matches!(self.availability, QuotaAvailability::Failed { .. }) && self.failed_at_ms.is_some_and(|failed| self.buckets.iter().any(|m| m.order() > failed && m.at_ms > failed)) {
            self.availability = QuotaAvailability::Reported;
        }
    }

    fn observe(&mut self, at_ms: i64, seen: QuotaObservation) -> bool {
        let asked_ms = match seen.coverage {
            QuotaCoverage::Full { asked_ms } => asked_ms,
            QuotaCoverage::Patch => at_ms,
        };
        let full = matches!(seen.coverage, QuotaCoverage::Full { .. });
        let changed = seen.updates_owner() && seen.account != self.account;
        let signed_out = seen.availability == QuotaAvailability::SignedOut;
        let current = asked_ms >= self.state_at_ms;
        if self.full_since_ms.is_some_and(|since| asked_ms < since)
            || asked_ms < self.owner_since(at_ms) && (seen.account.is_none() || changed)
            || !current && (signed_out || changed || !full)
            || self.availability == QuotaAvailability::SignedOut && !signed_out && seen.account.is_none() && (!full || matches!(seen.availability, QuotaAvailability::Failed { .. }))
        {
            return false;
        }
        if signed_out {
            *self = Self { availability: seen.availability, observed_at_ms: at_ms, state_at_ms: at_ms, account_since_ms: at_ms, full_since_ms: Some(at_ms), ..Self::empty(self.scope.clone()) };
            return true;
        }
        if changed {
            let boundary = (self.state_at_ms != i64::MIN).then_some(asked_ms);
            *self = Self { account_since_ms: asked_ms, full_since_ms: boundary, ..Self::empty(self.scope.clone()) };
        }
        if seen.updates_owner() {
            self.account = seen.account;
        }
        if current {
            self.availability = seen.availability.clone();
            self.state_at_ms = asked_ms;
        }
        if full {
            self.full_since_ms = Some(asked_ms);
        }
        if matches!(seen.availability, QuotaAvailability::Failed { .. }) {
            self.failed_at_ms = self.failed_at_ms.max(Some(asked_ms));
            return true;
        }
        if (full || seen.blocked.is_some()) && Some(asked_ms) >= self.blocked_at_ms {
            self.blocked = seen.blocked;
            self.blocked_at_ms = Some(asked_ms);
        }
        if current {
            self.plan = seen.plan.or(self.plan.take());
        }
        let mut incoming: Vec<Measured> = seen.buckets.into_iter().map(|bucket| Measured { bucket, at_ms, ordered_at_ms: Some(asked_ms) }).collect();
        limit_windows(&mut incoming);
        if let QuotaCoverage::Full { asked_ms } = seen.coverage {
            for known in self.buckets.drain(..).filter(|known| known.order() >= asked_ms) {
                match incoming.iter_mut().find(|new| same_window(&new.bucket, &known.bucket)) {
                    Some(new) => *new = known,
                    None => incoming.push(known),
                }
            }
            self.buckets = incoming;
        } else {
            for new in incoming {
                match self.buckets.iter_mut().find(|known| same_window(&known.bucket, &new.bucket)) {
                    Some(known) => known.patch(new),
                    None => self.buckets.push(new),
                }
            }
        }
        limit_windows(&mut self.buckets);
        self.observed_at_ms = self.observed_at_ms.max(at_ms);
        true
    }

    pub fn block_lapsed(&self, now_ms: i64) -> bool {
        let known = self.buckets.iter().any(Measured::exhausted);
        let latest = self.buckets.iter().filter(|m| !known || m.exhausted()).filter_map(|m| m.bucket.resets_at_ms).max();
        self.blocked == Some(true) && latest.is_some_and(|reset| reset <= now_ms && self.blocked_at_ms.is_none_or(|at| reset > at))
    }

    pub fn reading(&self, measured: &Measured, now_ms: i64) -> Reading {
        let bucket = &measured.bucket;
        if bucket.resets_at_ms.is_some_and(|reset| reset <= now_ms) {
            return Reading::AwaitingReset;
        }
        let stale = now_ms.saturating_sub(measured.at_ms) > STALE_AFTER_MS
            || self.failed_at_ms.is_some_and(|at| measured.order().min(measured.at_ms) <= at)
            || self.blocked == Some(true) && self.blocked_at_ms.is_some_and(|at| measured.order().min(measured.at_ms) < at)
            || matches!(self.availability, QuotaAvailability::Failed { .. });
        if let BucketStatus::Remaining(count) = bucket.status {
            return Reading::Remaining { count, stale };
        }
        match bucket.used_percent {
            Some(used) if (0.0..=100.0).contains(&used) => Reading::Percent { used, stale },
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

impl Measured {
    pub fn exhausted(&self) -> bool {
        matches!(self.bucket.status, BucketStatus::Exhausted | BucketStatus::Remaining(0)) || self.bucket.used_percent.is_some_and(|used| used >= 100.)
    }

    fn order(&self) -> i64 {
        self.ordered_at_ms.unwrap_or(self.at_ms)
    }

    fn patch(&mut self, mut new: Self) {
        if self.order() > new.order() {
            return;
        }
        let before = &mut self.bucket;
        let after = &mut new.bucket;
        let expired = before.resets_at_ms.is_some_and(|reset| reset <= new.at_ms);
        let changed = before.resets_at_ms.zip(after.resets_at_ms).is_some_and(|(old, next)| old != next);
        after.name = after.name.take().or(before.name.take());
        if !expired && !changed {
            after.resets_at_ms = after.resets_at_ms.or(before.resets_at_ms);
            if after.used_percent.is_none() && after.status == BucketStatus::Normal {
                after.used_percent = before.used_percent;
                after.status = before.status;
                new.at_ms = self.at_ms;
            }
        }
        *self = new;
    }
}

fn limit_windows(windows: &mut Vec<Measured>) {
    if windows.len() > MAX_WINDOWS {
        windows.sort_by_key(|m| (m.bucket.name.is_some(), std::cmp::Reverse(m.at_ms)));
        windows.truncate(MAX_WINDOWS);
        windows.shrink_to(2 * MAX_WINDOWS);
    }
}

fn same_window(a: &QuotaBucket, b: &QuotaBucket) -> bool {
    a.id == b.id && a.window_minutes == b.window_minutes
}

#[cfg(test)]
mod tests;
