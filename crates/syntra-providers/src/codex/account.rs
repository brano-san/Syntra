use super::*;
use crate::AccountCheck;
use syntra_core::phrase;

#[derive(Default)]
pub(super) struct Account {
    id: Option<String>,
    user: Option<String>,
    pub(super) checked: bool,
    pub(super) verified: bool,
    pub(super) tag: Option<u64>,
    pub(super) legacy_tag: Option<u64>,
    plan: Option<String>,
    published: bool,
    pub(super) signed_out: bool,
    pub(super) stale: bool,
    refresh_pending: bool,
    pub(super) deferred: Option<QuotaObservation>,
    patches: VecDeque<QuotaObservation>,
    pub(super) chatgpt: bool,
    windows: BTreeMap<String, Meter>,
}

struct Meter {
    model: Option<String>,
    restricted: bool,
    buckets: Vec<QuotaBucket>,
}

fn restricted(snapshot: &Value) -> bool {
    snapshot["spendControlReached"] == true || snapshot["rateLimitReachedType"].as_str().is_some_and(|kind| kind != "rate_limit_reached")
}

impl Account {
    fn track(&mut self, data: &Value, full: bool) {
        if full {
            self.windows.clear();
        }
        let all = data["rateLimitsByLimitId"].as_object();
        let single = &data["rateLimits"];
        let id = string(single, "limitId").unwrap_or("codex");
        let single = (single.is_object() && !all.is_some_and(|map| map.contains_key(id))).then_some((id, single));
        for (key, snapshot) in single.into_iter().chain(all.into_iter().flat_map(|map| map.iter().map(|(key, value)| (key.as_str(), value)))) {
            let id = string(snapshot, "limitId").unwrap_or(key);
            if id.is_empty() || id.len() > 128 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b':')) || self.windows.len() >= 64 && !self.windows.contains_key(id) {
                continue;
            }
            let mut buckets = quota(&json!({"rateLimits":snapshot}), QuotaCoverage::Patch).buckets;
            for bucket in &mut buckets {
                bucket.id = id.to_owned();
                bucket.name = None;
            }
            self.windows.insert(id.to_owned(), Meter { model: field(snapshot, "normalModelSlug").filter(|s| s.len() <= 256), restricted: restricted(snapshot), buckets });
        }
    }

    pub(super) fn interruption(&self, turn: &str, model: Option<&str>, error: &Value, now: i64) -> Option<UsageLimit> {
        if !self.chatgpt || self.stale || self.signed_out || !self.checked || error["codexErrorInfo"] != "usageLimitExceeded" || restricted(error) {
            return None;
        }
        let message = string(error, "message").unwrap_or_default().to_ascii_lowercase();
        if ["credits_required", "credits depleted", "spend limit", "out of credits", "billing_error"].iter().any(|label| message.contains(label)) {
            return None;
        }
        let mut aliases = self.windows.iter().filter(|(id, meter)| model.is_some_and(|model| model == *id || meter.model.as_deref() == Some(model)));
        let id = match string(error, "limitId").or_else(|| string(&error["data"], "limitId")) {
            Some(id) if self.windows.contains_key(id) => id,
            Some(_) => return None,
            None => match aliases.next() {
                Some((id, _)) if aliases.next().is_none() => id.as_str(),
                Some(_) => return None,
                None => "codex",
            },
        };
        let meter = self.windows.get(id);
        if meter.is_some_and(|m| m.restricted) {
            return None;
        }
        let mut limit = UsageLimit { turn: turn.into(), account: self.id.clone(), limit_id: id.into(), resets_at_ms: None, resumable: self.tag.is_some() && self.id.is_some(), windows: Vec::new(), blocking_ids: vec![] };
        if let Some(meter) = meter {
            let seen = QuotaObservation { account: self.id.clone(), plan: self.plan.clone(), availability: QuotaAvailability::Reported, buckets: meter.buckets.clone(), coverage: QuotaCoverage::Patch, blocked: Some(true) };
            limit.remember_windows(ProviderKind::Codex, model, &seen);
            if let syntra_core::quota::LimitState::Waiting(at) = limit.assess(ProviderKind::Codex, model, &seen, now) {
                limit.resets_at_ms = Some(at);
            }
        }
        Some(limit)
    }
}

fn quota(value: &Value, coverage: QuotaCoverage) -> QuotaObservation {
    let mut snapshots = BTreeMap::new();
    if let Some(map) = value["rateLimitsByLimitId"].as_object() {
        for (key, snapshot) in map.iter().filter(|(_, v)| v.is_object()) {
            snapshots.insert(string(snapshot, "limitId").unwrap_or(key), snapshot);
        }
    }
    let single = &value["rateLimits"];
    if single.is_object() && (snapshots.is_empty() || string(single, "limitId").is_some()) {
        snapshots.entry(string(single, "limitId").unwrap_or("codex")).or_insert(single);
    }
    let mut buckets = Vec::new();
    let mut unlimited = false;
    let mut blocked = value["ordinaryUsageAllowed"].as_bool().map(|allowed| !allowed);
    let mut plan = field(single, "planType");
    for (id, snapshot) in snapshots {
        plan = plan.or_else(|| field(snapshot, "planType"));
        unlimited |= snapshot["credits"]["unlimited"] == true;
        if restricted(snapshot) {
            blocked = Some(true);
        } else if let Some(reached) = snapshot["spendControlReached"].as_bool() {
            blocked = Some(reached || blocked == Some(true));
        }
        for window in [&snapshot["primary"], &snapshot["secondary"]].into_iter().filter(|v| v.is_object()) {
            let used_percent = window["usedPercent"].as_f64().filter(|v| (0.0..=100.0).contains(v)).map(|v| v as f32);
            buckets.push(QuotaBucket {
                id: id.to_owned(),
                name: (id != "codex").then(|| string(snapshot, "limitName").unwrap_or(id).to_owned()),
                used_percent,
                window_minutes: window["windowDurationMins"].as_u64().and_then(|v| v.try_into().ok()),
                resets_at_ms: window["resetsAt"].as_i64().and_then(|s| s.checked_mul(1000)),
                status: match used_percent {
                    Some(v) if v >= 100. => BucketStatus::Exhausted,
                    Some(v) if v >= 80. => BucketStatus::Warning,
                    _ => BucketStatus::Normal,
                },
            });
        }
    }
    let availability = if unlimited && buckets.is_empty() { QuotaAvailability::Unlimited } else { QuotaAvailability::Reported };
    QuotaObservation { account: field(value, "accountId").filter(|s| !s.starts_with("verified:")), plan, availability, buckets, coverage, blocked }
}

pub(super) fn exhausted(message: &str) -> bool {
    syntra_core::failure::FailureKind::classify(message) == syntra_core::failure::FailureKind::Quota
}

pub(super) fn fast_tier(tier: &str) -> bool {
    matches!(tier, "priority" | "fast")
}

impl CodexAdapter {
    pub(super) fn models_ready(&mut self, out: &mut Outbox) {
        let waiting: Vec<_> = self.sessions.iter_mut().filter_map(|(&id, s)| Some((id, s.thread.clone()?, s.queued.take()?))).collect();
        for (session, thread, command) in waiting {
            self.dispatch(session, thread, *command, out);
        }
    }

    pub(super) fn models(&mut self, mut models: Vec<ModelInfo>, page: u16, result: &Value, out: &mut Outbox) {
        for model in array(result, "data").iter().filter(|m| m["hidden"] != true).take(1024 - models.len()) {
            let Some(id) = string(model, "id").or_else(|| string(model, "model")) else { continue };
            models.push(ModelInfo {
                id: id.into(),
                aliases: string(model, "model").map(str::to_owned).into_iter().collect(),
                unavailable: model["available"] == false,
                label: string(model, "displayName").unwrap_or(id).into(),
                description: field(model, "description").unwrap_or_default(),
                efforts: array(model, "supportedReasoningEfforts").iter().filter_map(|v| field(v, "reasoningEffort")).collect(),
                default_effort: field(model, "defaultReasoningEffort").filter(|level| !level.is_empty() && level != "default"),
                supports_fast: array(model, "serviceTiers").iter().any(|tier| string(tier, "id").is_some_and(fast_tier)) || array(model, "additionalSpeedTiers").iter().any(|tier| tier.as_str().is_some_and(fast_tier)),
                is_default: model["isDefault"] == true,
            });
        }
        if let Some(cursor) = string(result, "nextCursor").filter(|_| page < 64 && models.len() < 1024) {
            self.call(Pending::Models(models, page + 1), "model/list", json!({"cursor":cursor}), out);
        } else {
            let models = ModelInfo::normalize(models);
            self.models = models.iter().filter(|m| !m.unavailable).map(|m| ModelDefaults { id: m.id.clone(), is_default: m.is_default, effort: m.default_effort.clone(), supports_fast: m.supports_fast }).collect();
            out.account.push(AgentEvent::ModelsListed { models });
            self.models_ready(out);
        }
    }

    fn refreshing(&self) -> bool {
        !self.refresh_abandoned && self.pending.values().any(|p| matches!(p, Pending::Limits(_) | Pending::Account))
    }

    pub(super) fn read_account(&mut self, now: i64, out: &mut Outbox) {
        if self.refreshing() {
            if self.account.signed_out && self.account.stale {
                self.account.refresh_pending = true;
            }
            return;
        }
        self.pending.retain(|_, p| !matches!(p, Pending::Account));
        self.refresh_abandoned = false;
        self.account.refresh_pending = false;
        self.account.stale = false;
        self.account.verified = false;
        self.call(Pending::Account, "account/read", json!({"refreshToken":false}), out);
        self.call(Pending::Limits(now), "account/rateLimits/read", json!({}), out);
    }

    pub(super) fn account_followup(&mut self, now: i64, out: &mut Outbox) {
        if self.account.refresh_pending && !self.refreshing() {
            self.account.refresh_pending = false;
            self.read_account(now, out);
        }
    }

    fn invalidate_models(&mut self) {
        self.pending.retain(|_, request| !matches!(request, Pending::Models(..)));
        self.models.clear();
    }

    fn signed_out(&mut self, out: &mut Outbox) {
        out.account_check = Some(AccountCheck::Invalidated(DisconnectReason::SignedOut));
        self.invalidate_models();
        self.owner_epoch = self.owner_epoch.wrapping_add(1);
        self.clear_skills(out);
        self.account = Account { signed_out: true, stale: true, ..Default::default() };
        out.account.push(AgentEvent::Quota(QuotaObservation { availability: QuotaAvailability::SignedOut, ..quota(&Value::Null, QuotaCoverage::Patch) }));
    }

    pub(super) fn account_read(&mut self, _now: i64, value: &Value, out: &mut Outbox) {
        if self.account.stale {
            return;
        }
        if !value["account"].is_object() && value["requiresOpenaiAuth"] != false {
            if value.get("account") == Some(&Value::Null) {
                self.signed_out(out);
            } else {
                self.account_unavailable(None, out);
            }
            return;
        }
        out.account_required = Some(value["requiresOpenaiAuth"] != false || value["account"].is_object());
        let owner = self.account.tag;
        let switched = self.account.signed_out || self.owner_epoch != 0 && !self.account.published;
        self.account.signed_out = false;
        let user = field(value, "userId").filter(|s| !s.trim().is_empty());
        self.account.legacy_tag = account_tag(&value["account"], None);
        self.account.tag = account_tag(&value["account"], user.as_deref());
        let changed = self.account.checked && (owner != self.account.tag || self.account.user.is_some() && self.account.user != user);
        out.account_check = Some(if changed { AccountCheck::Invalidated(if self.account.tag.is_some() { DisconnectReason::AccountMismatch } else { DisconnectReason::HistoryUnverified }) } else { AccountCheck::Verified });
        self.account.checked = true;
        self.account.verified = true;
        self.account.chatgpt = value["account"]["type"] == "chatgpt";
        if changed {
            self.account.windows.clear();
        }
        if switched || changed {
            self.invalidate_models();
            self.call(Pending::Models(Vec::new(), 0), "model/list", json!({}), out);
        }
        if user != self.account.user || owner != self.account.tag {
            self.account.id = None;
        }
        self.account.user = user;
        self.account.plan = field(&value["account"], "planType");
        if let Some(observation) = self.account.deferred.take() {
            self.publish(observation, out);
        }
    }

    pub(super) fn limits(&mut self, asked_ms: i64, value: &Value, out: &mut Outbox) {
        if !self.account.stale && !self.account.signed_out {
            self.account.track(value, true);
        }
        self.publish(quota(value, QuotaCoverage::Full { asked_ms }), out);
    }

    pub(super) fn quota_exhausted(&mut self, out: &mut Outbox) {
        if !self.account.signed_out && !self.account.stale {
            self.patch_quota(QuotaObservation { blocked: Some(true), ..quota(&Value::Null, QuotaCoverage::Patch) }, out);
        }
    }

    fn publish(&mut self, mut observation: QuotaObservation, out: &mut Outbox) {
        if self.account.stale {
            return;
        }
        if self.pending.values().any(|p| matches!(p, Pending::Account)) {
            self.account.deferred = Some(observation);
            return;
        }
        if self.account.signed_out {
            return;
        }
        observation.plan = observation.plan.or_else(|| self.account.plan.clone());
        if observation.updates_owner() {
            self.account.id = observation.account.take().map(|id| self.account.user.as_deref().zip(observation.plan.as_deref()).and_then(|(user, plan)| syntra_core::quota::verified_scope(user, &id, plan)).unwrap_or(id));
        }
        observation.account = self.account.id.clone();
        self.account.published = true;
        out.account.push(AgentEvent::Quota(observation));
        for mut patch in self.account.patches.drain(..) {
            patch.account = self.account.id.clone();
            out.account.push(AgentEvent::Quota(patch));
        }
    }

    pub(super) fn account_update(&mut self, now: i64, method: &str, value: Value, out: &mut Outbox) {
        if method == "account/updated" {
            if value.get("authMode") == Some(&Value::Null) {
                self.signed_out(out);
            } else {
                let same_owner = value["reason"] == "workspaceRoutingReady";
                if !same_owner {
                    out.account_check = Some(AccountCheck::Invalidated(DisconnectReason::HistoryUnverified));
                    self.owner_epoch = self.owner_epoch.wrapping_add(1);
                    self.clear_skills(out);
                    self.invalidate_models();
                    let reset = self.account.published;
                    self.account = Account { stale: true, refresh_pending: true, ..Default::default() };
                    if reset {
                        let owner = format!("pending:{}:{}", self.connection.0, self.next_id);
                        out.account.push(AgentEvent::Quota(QuotaObservation { account: Some(owner), plan: field(&value, "planType"), ..quota(&Value::Null, QuotaCoverage::Patch) }));
                    }
                }
                self.account.plan = field(&value, "planType");
                if same_owner {
                    self.read_account(now, out);
                } else {
                    self.account_followup(now, out);
                }
            }
        } else if !self.account.signed_out && !self.account.stale {
            self.account.track(&value, false);
            self.patch_quota(quota(&value, QuotaCoverage::Patch), out);
        }
    }

    fn patch_quota(&mut self, mut observed: QuotaObservation, out: &mut Outbox) {
        observed.account = self.account.id.clone();
        if observed.account.is_none() && self.pending.values().any(|p| matches!(p, Pending::Limits(_) | Pending::Account)) {
            if self.account.patches.len() == 64 {
                self.account.patches.pop_front();
                self.diagnostics.dropped += 1;
            }
            self.account.patches.push_back(observed);
        } else {
            self.account.published = true;
            out.account.push(AgentEvent::Quota(observed));
        }
    }

    pub(super) fn account_error(&mut self, p: Pending, error: &Value, out: &mut Outbox) {
        if let Pending::Limits(asked_ms) = p {
            let availability = if error["code"] == -32601 || error["data"]["reason"] == "usageUnavailable" {
                QuotaAvailability::Unsupported
            } else {
                let reason =
                    rpc::cause(error, self.approvals.secret_sent).unwrap_or_else(|| phrase!("Codex could not read usage limits. Check your sign-in and refresh usage.", "Codex не смог получить лимиты. Проверьте вход в аккаунт и обновите данные о расходе.").into());
                QuotaAvailability::Failed { reason: reason.into() }
            };
            self.publish(QuotaObservation { availability, ..quota(&Value::Null, QuotaCoverage::Full { asked_ms }) }, out);
        } else {
            self.account_unavailable(rpc::cause(error, self.approvals.secret_sent).map(String::from), out);
        }
    }

    fn account_unavailable(&mut self, cause: Option<String>, out: &mut Outbox) {
        self.account.verified = false;
        if self.account.stale {
            return;
        }
        if self.sessions.is_empty() {
            self.account.stale = true;
            let detail = cause.unwrap_or_else(|| phrase!("Could not verify Codex sign-in. Check your account in the Codex CLI and retry.", "Не удалось проверить вход в Codex. Проверьте аккаунт в CLI Codex и повторите попытку.").into());
            out.account.push(AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, detail, resumable: false });
        } else if self.account.signed_out {
            self.signed_out(out);
        } else if let Some(observed) = self.account.deferred.take() {
            self.publish(observed, out);
        }
    }
}

fn account_tag(account: &Value, user: Option<&str>) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut tag = DefaultHasher::new();
    if let Some(id) = user {
        ("userId", id).hash(&mut tag);
    } else {
        string(account, "email").filter(|s| !s.trim().is_empty())?.hash(&mut tag);
    }
    Some(tag.finish())
}
