use super::{bounded, key, Http, Value};
use super::super::Registry;
use crate::proto::{HostError, HostErrorKind, Payload, QwenHistory, QwenPage, QwenWorkspace, Reply, MAX_FRAME};
use std::sync::atomic::{AtomicBool, Ordering};

fn unavailable() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "qwen history unavailable")
}

fn response(value: &impl serde::Serialize) -> Result<Reply, HostError> {
    let bytes = serde_json::to_vec(value).map_err(|_| unavailable())?;
    if bytes.len() > MAX_FRAME - 4096 {
        return Err(HostError::new(HostErrorKind::TooLarge, "qwen history page too large"));
    }
    Ok(Reply::Bytes { total: bytes.len() as u64, bytes: Payload(bytes) })
}

pub(super) fn route(workspace: &str, query: &QwenPage) -> Result<String, HostError> {
    if !key(workspace) {
        return Err(unavailable());
    }
    let (path, name, cursor) = match query {
        QwenPage::Sessions { cursor, archived } => (format!("sessions?size=50&archiveState={}", if *archived { "archived" } else { "active" }), "cursor", cursor),
        QwenPage::Transcript { id, cursor } if key(id) => (format!("session/{id}/transcript?limit=32"), "cursor", cursor),
        QwenPage::Turns { id, snapshot, start } if key(id) && (*start == 0 || snapshot.is_some()) => {
            let mut path = format!("session/{id}/turn-index?limit=50");
            if snapshot.is_some() {
                path.push_str(&format!("&start={start}"));
            }
            (path, "snapshot", snapshot)
        }
        _ => return Err(unavailable()),
    };
    let mut path = format!("/workspaces/{workspace}/{path}");
    if let Some(cursor) = cursor {
        if cursor.is_empty() || cursor.len() > 65536 || cursor.chars().any(char::is_control) {
            return Err(unavailable());
        }
        path.push_str(&format!("&{name}="));
        for byte in cursor.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                path.push(char::from(byte));
            } else {
                path.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    Ok(path)
}

pub(super) fn scopes(caps: &Value, generation: &str, roots: &[(String, String)]) -> Vec<QwenWorkspace> {
    let has = |feature: &str| caps["features"].as_array().is_some_and(|a| a.iter().any(|f| f == feature));
    if caps["v"] != 1 || !["session_turn_navigation", "session_transcript_pagination", "workspace_persisted_transcript"].into_iter().all(has) {
        return vec![];
    }
    caps["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let cwd = row["cwd"].as_str()?;
            let workspace = row["id"].as_str().filter(|s| key(s))?;
            let epoch = row["workspaceGeneration"].as_str().filter(|s| key(s))?;
            (row["trusted"] == true && row["ssh"].is_null() && roots.iter().any(|(root, id)| root == cwd && id == workspace)).then(|| QwenWorkspace { generation: format!("{generation}/{epoch}"), workspace: workspace.into(), cwd: cwd.into() })
        })
        .collect()
}

impl Registry {
    pub(crate) fn history(&self, query: QwenHistory, stop: &AtomicBool) -> Result<Reply, HostError> {
        let daemons = {
            let mut registry = self.0.lock().unwrap_or_else(|e| e.into_inner());
            registry
                .iter_mut()
                .filter_map(|daemon| {
                    let matches = match &query {
                        QwenHistory::Workspaces { launcher } => daemon.principal.env.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case("SYNTRA_QWEN_PATH")).and_then(|(_, v)| v.as_ref()) == launcher.as_ref(),
                        QwenHistory::Page { scope, .. } => scope.generation.split_once('/').is_some_and(|(generation, _)| generation == daemon.endpoint.generation),
                    };
                    if !matches || daemon.endpoint.port == 0 || !daemon.alive() || daemon.principal.env.iter().any(|(k, _)| matches!(k.as_str(), "QWEN_HOME" | "QWEN_RUNTIME_DIR")) {
                        return None;
                    }
                    Some((daemon.endpoint.clone(), daemon.confirmed_workspaces()))
                })
                .collect::<Vec<_>>()
        };
        let mut workspaces = Vec::new();
        for (endpoint, roots) in daemons {
            if stop.load(Ordering::Acquire) {
                return Err(HostError::cancelled());
            }
            let (_hold, rx) = bounded(0);
            let http = Http::new(&endpoint, rx).map_err(|_| unavailable())?;
            let Ok(caps) = http.get("/capabilities") else { continue };
            let current = scopes(&caps, &endpoint.generation, &roots);
            if let QwenHistory::Page { scope, query } = &query {
                if !current.contains(scope) {
                    return Err(unavailable());
                }
                let page = http.get(&route(&scope.workspace, query)?).map_err(|_| unavailable())?;
                return response(&page);
            }
            workspaces.extend(current);
        }
        match query {
            QwenHistory::Workspaces { .. } => response(&workspaces),
            _ => Err(unavailable()),
        }
    }
}
