use super::*;
use crate::proto::QwenPage;
use std::collections::{HashSet, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::time::Instant;
use syntra_core::session::QwenCursor;

const INVALID: &str = "history_unverified";
const RECENT_PAGES: usize = 4096;
const RECENT_TIME: Duration = Duration::from_secs(20);

#[cfg(test)]
mod tests;

impl Opening {
    pub(super) fn checkpoint(&self, generation: &str, workspace: &str) -> Result<Option<&QwenCursor>> {
        if (self.probe && (self.resume.is_some() || self.branch.is_some())) || (self.resume.is_some() && self.branch.is_some()) || (self.legacy.is_some() && (self.resume.is_none() || self.cursor.is_some())) {
            return Err(INVALID);
        }
        let Some(c) = &self.cursor else { return Ok(None) };
        if self.resume.as_deref() != Some(c.external.as_str()) || c.workspace != workspace {
            return Err(INVALID);
        }
        let valid = |v: &str| !v.is_empty() && v.len() <= 256 && HeaderValue::from_str(v).is_ok();
        Ok((c.generation == generation && valid(&c.id) && c.epoch.as_deref().is_none_or(valid)).then_some(c))
    }
}

impl Http {
    pub(super) fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }

    pub(super) fn transcript(&self, id: &str) -> Result<Value> {
        let mut events = Vec::new();
        let mut budget = MAX_BODY;
        let mut page = self.pages(id, 128, None, |size, rows| {
            budget = budget.checked_sub(size).ok_or("history_limit")?;
            events.extend(rows);
            Ok(())
        })?;
        page["events"] = Value::Array(events);
        Ok(page)
    }

    pub(super) fn recent(&self, id: &str) -> Result<Value> {
        let mut window = VecDeque::new();
        let mut total = 0;
        let mut page = self.pages(id, RECENT_PAGES, Some(Instant::now() + RECENT_TIME), |size, rows| {
            total += size;
            window.push_back((size, rows));
            while total > MAX_BODY && window.len() > 1 {
                total -= window.pop_front().map_or(0, |(size, _)| size);
            }
            Ok(())
        })?;
        page["events"] = window.into_iter().flat_map(|(_, rows)| rows).collect();
        Ok(page)
    }

    fn pages(&self, id: &str, limit: usize, deadline: Option<Instant>, mut keep: impl FnMut(usize, Vec<Value>) -> Result<()>) -> Result<Value> {
        if !key(id) || !self.has("workspace_persisted_transcript") || !self.has("session_transcript_pagination") {
            return Err(INVALID);
        }
        let mut cursor = None;
        let hasher = RandomState::new();
        let mut seen = HashSet::new();
        for _ in 0..limit {
            let path = history::route(&self.workspace, &QwenPage::Transcript { id: id.into(), cursor }).map_err(|_| INVALID)?;
            let mut page = self.get(&path)?;
            if page["v"] != 1 || page["sessionId"] != id || page["partial"] == true || !page["replayError"].is_null() {
                return Err(INVALID);
            }
            let size = serde_json::to_vec(&page).map_err(|_| INVALID)?.len();
            let rows = page["events"].as_array_mut().ok_or(INVALID)?;
            if rows.iter().any(|e| [e.get("sessionId"), e["data"].get("sessionId")].into_iter().flatten().any(|s| s != id)) {
                return Err(INVALID);
            }
            let rows = std::mem::take(rows);
            keep(size, rows)?;
            if !page["hasMore"].as_bool().ok_or(INVALID)? {
                return Ok(page);
            }
            let next = page["nextCursor"].as_str().filter(|s| s.len() <= 65536 && !s.is_empty()).ok_or(INVALID)?;
            if !seen.insert(hasher.hash_one(next)) {
                return Err(INVALID);
            }
            if deadline.is_some_and(|at| Instant::now() >= at) {
                break;
            }
            cursor = Some(next.to_owned());
        }
        Err("history_limit")
    }

    pub(super) fn branch(&mut self, cwd: &str, branch: &Branch) -> Result<String> {
        if !self.has("session_branch") || !self.has("session_load") || !self.has("session_resume") || !key(&branch.source) || !key(&branch.turn) {
            return Err(INVALID);
        }
        let transcript = self.transcript(&branch.source)?;
        let record = branch_record(&transcript, &branch.turn)?;
        let path = format!("/session/{}", branch.source);
        let (status, parent) = self.call(&format!("{path}/load"), Some(&json!({"cwd":cwd,"historyPageSize":10})))?;
        if !(200..300).contains(&status) || parent["sessionId"] != branch.source || parent["workspaceCwd"] != cwd {
            return Err(INVALID);
        }
        self.client = parent["clientId"].as_str().filter(|s| key(s)).ok_or(INVALID)?.to_owned();
        self.session.clone_from(&branch.source);
        let result = (|| {
            let status = self.scoped("/status")?;
            if status["workspaceCwd"] != cwd || status["sessionId"] != self.session || status["hasActivePrompt"] != false || status["pendingPromptCount"] != 0 {
                return Err("restore_in_progress");
            }
            let (code, child) = self.call(&format!("{path}/branch"), Some(&json!({"atRecordId":record})))?;
            if code != 201 || child["forkedFrom"]["sessionId"] != branch.source {
                return Err(INVALID);
            }
            child["sessionId"].as_str().filter(|s| key(s) && *s != branch.source).map(String::from).ok_or(INVALID)
        })();
        let _ = self.call(&format!("{path}/detach"), Some(&json!({})));
        self.client.clear();
        self.session.clear();
        result
    }
}

fn visible(transcript: &Value) -> Result<Vec<&Value>> {
    let mut seen = std::collections::HashMap::new();
    let mut messages = Vec::new();
    for e in transcript["events"].as_array().ok_or(INVALID)? {
        let v = &e["data"];
        let m = &v["_meta"];
        if e["type"] != "session_update" || !m["parentToolCallId"].is_null() || !matches!(v["sessionUpdate"].as_str(), Some("user_message_chunk" | "agent_message_chunk")) {
            continue;
        }
        if v["content"]["type"] == "text" && v["content"]["text"] == "" {
            continue;
        }
        let id = m["qwenTranscript"]["segmentId"].as_str().filter(|id| !id.is_empty()).ok_or(INVALID)?;
        match seen.insert(id, v) {
            Some(previous) if previous != v => return Err(INVALID),
            Some(_) => {}
            None => messages.push(v),
        }
    }
    Ok(messages)
}

pub(super) fn verify(transcript: &Value, legacy: Option<&[String; 2]>) -> Result<()> {
    if !transcript["events"].as_array().is_some_and(|a| !a.is_empty()) {
        return Err(INVALID);
    }
    let Some(legacy) = legacy else { return Ok(()) };
    let mut last = [String::new(), String::new()];
    let mut eligible = false;
    for v in visible(transcript)? {
        let i = match v["sessionUpdate"].as_str() {
            Some("user_message_chunk") => {
                last = [String::new(), String::new()];
                eligible = true;
                0
            }
            Some("agent_message_chunk") => 1,
            _ => continue,
        };
        if v["content"]["type"] != "text" {
            eligible = false;
            continue;
        }
        last[i].push_str(v["content"]["text"].as_str().ok_or(INVALID)?);
    }
    if !eligible || last.iter().any(|s| s.trim().is_empty()) || &last != legacy {
        return Err(INVALID);
    }
    Ok(())
}

fn branch_record<'a>(transcript: &'a Value, turn: &str) -> Result<&'a str> {
    let mut selected = false;
    let mut found = false;
    let mut sources = None;
    let mut record = None;
    for v in visible(transcript)? {
        let m = &v["_meta"];
        if v["sessionUpdate"] == "user_message_chunk" {
            if m.get("promptId").is_none() && m["source"] == "mid_turn_message_injected" && m["qwenDiscreteMessage"] == true {
                sources = None;
                continue;
            }
            let ids = m["qwenTranscript"]["sourceRecordIds"].as_array().filter(|ids| !ids.is_empty() && ids.iter().all(|id| id.as_str().is_some_and(key)));
            if found && m["promptId"] == turn && (!selected || sources.is_none() || sources != ids) {
                return Err(INVALID);
            }
            selected = m["promptId"] == turn;
            found |= selected;
            sources = ids;
        } else if selected && v["sessionUpdate"] == "agent_message_chunk" {
            sources = None;
            record = m["qwenTranscript"]["branchRecordId"].as_str().filter(|s| key(s));
        }
    }
    record.ok_or(INVALID)
}
