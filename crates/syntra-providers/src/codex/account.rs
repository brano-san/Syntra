use super::*;
use syntra_core::phrase;

#[derive(Default)]
pub(super) struct Account {
    id: Option<String>,
    plan: Option<String>,
    published: bool,
    signed_out: bool,
    stale: bool,
    refresh_pending: bool,
    deferred: Option<QuotaObservation>,
    patches: VecDeque<QuotaObservation>,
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
        if let Some(reached) = snapshot["spendControlReached"].as_bool() {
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
    QuotaObservation { account: field(value, "accountId"), plan, availability, buckets, coverage, blocked }
}

impl CodexAdapter {
    pub(super) fn models(&mut self, mut models: Vec<ModelInfo>, page: u16, result: &Value, out: &mut Outbox) {
        for model in array(result, "data").iter().filter(|m| m["hidden"] != true).take(1024 - models.len()) {
            let Some(id) = string(model, "id").or_else(|| string(model, "model")) else { continue };
            models.push(ModelInfo {
                id: id.into(),
                label: string(model, "displayName").unwrap_or(id).into(),
                description: field(model, "description").unwrap_or_default(),
                efforts: array(model, "supportedReasoningEfforts").iter().filter_map(|v| field(v, "reasoningEffort")).collect(),
                default_effort: field(model, "defaultReasoningEffort"),
                is_default: model["isDefault"] == true,
            });
        }
        if let Some(cursor) = string(result, "nextCursor").filter(|_| page < 64 && models.len() < 1024) {
            self.call(Pending::Models(models, page + 1), "model/list", json!({"cursor":cursor}), out);
        } else {
            out.account.push(AgentEvent::ModelsListed { models });
        }
    }

    pub(super) fn read_account(&mut self, now: i64, out: &mut Outbox) {
        if self.pending.values().any(|p| matches!(p, Pending::Limits(_) | Pending::Account)) {
            if self.account.signed_out && self.account.stale {
                self.account.refresh_pending = true;
            }
            return;
        }
        self.account.stale = false;
        self.call(Pending::Account, "account/read", json!({"refreshToken":false}), out);
        self.call(Pending::Limits(now), "account/rateLimits/read", json!({}), out);
    }

    pub(super) fn account_followup(&mut self, now: i64, out: &mut Outbox) {
        if self.account.refresh_pending && !self.pending.values().any(|p| matches!(p, Pending::Account | Pending::Limits(_))) {
            self.account.refresh_pending = false;
            self.read_account(now, out);
        }
    }

    fn signed_out(&mut self, out: &mut Outbox) {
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
                self.account_unavailable(out);
            }
            return;
        }
        self.account.signed_out = false;
        self.account.plan = field(&value["account"], "planType");
        if let Some(observation) = self.account.deferred.take() {
            self.publish(observation, out);
        }
    }

    pub(super) fn limits(&mut self, asked_ms: i64, value: &Value, out: &mut Outbox) {
        self.publish(quota(value, QuotaCoverage::Full { asked_ms }), out);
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
        if observation.account.is_some() {
            self.account.id = observation.account.clone();
        }
        observation.account = self.account.id.clone();
        observation.plan = observation.plan.or_else(|| self.account.plan.clone());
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
            let mut observed = quota(&value, QuotaCoverage::Patch);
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
    }

    pub(super) fn account_error(&mut self, p: Pending, error: &Value, out: &mut Outbox) {
        if let Pending::Limits(asked_ms) = p {
            let availability = if error["code"] == -32601 || error["data"]["reason"] == "usageUnavailable" { QuotaAvailability::Unsupported } else { QuotaAvailability::Failed { reason: "account/rateLimits/read".into() } };
            self.publish(QuotaObservation { availability, ..quota(&Value::Null, QuotaCoverage::Full { asked_ms }) }, out);
        } else {
            self.account_unavailable(out);
        }
    }

    fn account_unavailable(&mut self, out: &mut Outbox) {
        if self.account.stale {
            return;
        }
        if self.sessions.is_empty() {
            self.account.stale = true;
            out.account.push(AgentEvent::Disconnected { reason: DisconnectReason::ProtocolError, detail: phrase!("Could not check Codex sign-in", "Не удалось проверить вход в Codex").into(), resumable: false });
        } else if self.account.signed_out {
            self.signed_out(out);
        } else if let Some(observed) = self.account.deferred.take() {
            self.publish(observed, out);
        }
    }
}
