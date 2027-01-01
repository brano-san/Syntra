use super::*;
use crate::opencode::catalog;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(super) struct Telemetry {
    windows: HashMap<String, u64>,
    latest: Option<(u64, String)>,
    reading: Option<(String, ContextUsage)>,
    compaction: Option<String>,
    compacted: bool,
}

impl Telemetry {
    pub(super) fn begin(&mut self) {
        self.latest = None;
        self.compaction = None;
        self.compacted = false;
        self.reading = None;
    }
}

pub(super) fn retry_text(status: &Value, attempt: u64) -> String {
    let remaining = status["next"].as_u64().and_then(|next| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
        next.checked_sub(now).filter(|ms| (1..=86400000).contains(ms))
    });
    let label = phrase!("OpenCode will retry", "OpenCode повторит запрос");
    match remaining {
        Some(ms) => format!("{label} {} {} {} · #{attempt}", phrase!("in", "через"), ms.div_ceil(1000), phrase!("s", "с")),
        None => format!("{label} · #{attempt}"),
    }
}

fn route(info: &Value) -> Option<String> {
    let provider = info["providerID"].as_str().filter(|s| catalog::clean(s) && !s.contains('/'))?;
    let model = info["modelID"].as_str().filter(|s| catalog::clean(s))?;
    Some(format!("{provider}/{model}"))
}

fn occupancy(info: &Value) -> Option<u64> {
    let tokens = usage(info)?;
    tokens.input?.checked_add(tokens.output?).filter(|n| *n > 0)
}

fn exhausted(error: &Value) -> bool {
    if error["name"] != "APIError" || error["data"]["isRetryable"] != false {
        return false;
    }
    let data = &error["data"];
    let Some(raw) = data["responseBody"].as_str().filter(|s| s.len() <= 16384) else { return false };
    let Ok(body) = serde_json::from_str::<Value>(raw) else { return false };
    matches!(body["error"]["code"].as_str(), Some("insufficient_quota" | "usage_limit_reached" | "quota_exceeded" | "billing_hard_limit_reached")) || matches!(body["error"]["type"].as_str(), Some("insufficient_quota" | "usage_limit_reached"))
}

impl Feed {
    pub(in crate::opencode) fn set_models(&mut self, models: &[catalog::Model]) {
        self.telemetry.windows = models.iter().filter_map(|m| Some((m.info.id.clone(), m.context?))).collect();
    }

    fn report_context(&mut self, model: String, used_tokens: u64, out: &mut Outbox) {
        let Some(&window) = self.telemetry.windows.get(&model) else { return };
        let usage = ContextUsage { used_tokens, window_tokens: Some(window) };
        if self.telemetry.reading.as_ref().is_some_and(|(previous, reading)| *previous == model && *reading == usage) {
            return;
        }
        self.telemetry.reading = Some((model, usage));
        out.emit(self.session, Scope::Foreground, AgentEvent::Context(usage));
    }

    pub(super) fn measure(&mut self, info: &Value, out: &mut Outbox) {
        let Some(turn) = &mut self.turn else { return };
        if info["summary"] == true {
            return;
        }
        let created = info["time"]["created"].as_u64().unwrap_or_default();
        let id = field(info, "id");
        if self.telemetry.latest.as_ref().is_some_and(|(at, key)| (created, id) < (*at, key.as_str())) {
            return;
        }
        self.telemetry.latest = Some((created, id.to_owned()));
        turn.quota = exhausted(&info["error"]);
        let Some(model) = route(info) else { return };
        if turn.model.as_ref() != Some(&model) {
            turn.model = Some(model.clone());
            self.telemetry.reading = None;
            out.emit(self.session, Scope::Foreground, AgentEvent::EffectiveModel(model.clone()));
        }
        if !self.telemetry.compacted && self.telemetry.compaction.is_none() {
            if let Some(tokens) = occupancy(info) {
                self.report_context(model, tokens, out)
            }
        }
    }

    pub(super) fn restore_context(&mut self, rows: &[Value], out: &mut Outbox) {
        if let Some(turn) = &self.turn {
            if self.telemetry.compacted {
                return;
            }
            let Some(prompt) = rows.iter().position(|row| row["info"]["sessionID"] == self.external.as_str() && row["info"]["role"] == "user" && row["info"]["id"] == turn.parent.as_str()) else { return };
            for entry in &rows[prompt + 1..] {
                let info = &entry["info"];
                if info["sessionID"] != self.external.as_str() {
                    continue;
                }
                if info["role"] == "user" {
                    let Some(part) = items(&entry["parts"]).iter().find(|p| p["type"] == "compaction" && p["auto"] == true && p["messageID"] == info["id"] && p["sessionID"] == info["sessionID"]) else { break };
                    self.start_compaction(part, out);
                } else if info["role"] == "assistant" && info["summary"] == true && info["time"]["completed"].is_number() && info["error"].is_null() {
                    self.finish_automatic_compaction(out);
                }
            }
            return;
        }
        if let Some((model, reading)) = self.history_context(rows) {
            if self.telemetry.reading.as_ref().is_none_or(|(last, _)| last != &model) {
                out.emit(self.session, Scope::Foreground, AgentEvent::EffectiveModel(model.clone()));
            }
            self.report_context(model, reading.used_tokens, out);
        }
    }

    fn history_context(&self, rows: &[Value]) -> Option<(String, ContextUsage)> {
        for row in rows.iter().rev() {
            let info = &row["info"];
            if info["sessionID"] != self.external.as_str() || info["role"] != "assistant" || key(&info["id"]).is_none() {
                continue;
            }
            if info["summary"] == true {
                return None;
            }
            let Some(used_tokens) = occupancy(info) else { continue };
            let model = route(info)?;
            let window_tokens = Some(*self.telemetry.windows.get(&model)?);
            return Some((model, ContextUsage { used_tokens, window_tokens }));
        }
        None
    }

    pub(in crate::opencode) fn cache_history_context(&mut self, rows: &[Value]) {
        self.telemetry.reading = self.history_context(rows);
    }

    pub(in crate::opencode) fn publish_history_context(&self, out: &mut Outbox) {
        if let Some((model, usage)) = &self.telemetry.reading {
            out.emit(self.session, Scope::Foreground, AgentEvent::EffectiveModel(model.clone()));
            out.emit(self.session, Scope::Foreground, AgentEvent::Context(*usage));
        } else {
            out.emit(self.session, Scope::Foreground, AgentEvent::ContextUnavailable);
        }
    }

    pub(super) fn start_compaction(&mut self, part: &Value, out: &mut Outbox) {
        let Some(id) = key(&part["id"]) else { return };
        if self.telemetry.compaction.as_deref() != Some(id) {
            self.telemetry.compaction = Some(id.into());
            self.telemetry.compacted = false;
            out.emit(self.session, Scope::Foreground, AgentEvent::Compacting(true));
        }
    }

    pub(in crate::opencode) fn manual_compaction(&mut self, out: &mut Outbox) {
        self.complete_compaction(false, out);
    }

    pub(super) fn finish_automatic_compaction(&mut self, out: &mut Outbox) {
        if self.telemetry.compaction.is_some() {
            self.complete_compaction(true, out)
        }
    }

    fn complete_compaction(&mut self, automatic: bool, out: &mut Outbox) {
        if automatic && self.telemetry.compacted {
            return;
        }
        self.telemetry.compacted = true;
        self.telemetry.reading = None;
        out.emit(self.session, Scope::Foreground, AgentEvent::HistoryBoundary { compacted: true, automatic });
    }

    pub(super) fn finish_telemetry(&mut self, out: &mut Outbox) {
        if self.telemetry.compaction.is_some() && !self.telemetry.compacted {
            out.emit(self.session, Scope::Foreground, AgentEvent::Compacting(false));
        }
        let Some(turn) = self.turn.as_ref().filter(|t| t.quota && !t.stopped && t.retry.is_none()) else { return };
        let limit = UsageLimit { turn: turn.id.clone(), account: None, limit_id: "opencode".into(), resets_at_ms: None, resumable: false, windows: vec![], blocking_ids: vec![] };
        out.emit(self.session, Scope::Foreground, AgentEvent::UsageLimit(limit));
    }
}
