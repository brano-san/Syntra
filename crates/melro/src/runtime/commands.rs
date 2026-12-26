use super::*;
use serde_json::Value;

#[cfg(test)]
mod tests;

fn reported(bytes: &[u8], external: &str, initializing: bool) -> Option<Vec<String>> {
    if bytes.len() > 512 << 10 {
        return None;
    }
    let line = std::str::from_utf8(bytes).ok()?;
    if !line.contains("commands\"") {
        return None;
    }
    let frame: Value = serde_json::from_str(line).ok()?;
    let list = match frame["type"].as_str()? {
        "control_response" if initializing && frame["response"]["request_id"] == "init" && frame["response"]["subtype"] == "success" => &frame["response"]["response"]["commands"],
        "system" if frame["session_id"] == external && matches!(frame["subtype"].as_str(), Some("init" | "commands_changed")) => frame.get("slash_commands").unwrap_or(&frame["commands"]),
        _ => return None,
    };
    let mut names = list
        .as_array()?
        .iter()
        .filter_map(|value| value.as_str().or_else(|| value["name"].as_str()))
        .filter(|name| !name.is_empty() && name.len() <= 96 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, ':' | '_' | '-' | '.')))
        .take(256)
        .map(String::from)
        .collect::<Vec<_>>();
    names.sort_unstable();
    names.dedup();
    Some(names)
}

impl Engine {
    pub(super) fn provider_line(&mut self, connection: ConnectionId, bytes: &[u8]) {
        let Some(process) = self.processes.get(&connection).filter(|p| p.executable.is_some()) else { return };
        let claude = process.scope.provider == ProviderKind::Claude;
        let initializing = !process.initialized;
        let now = self.ms;
        self.call(connection, |adapter, out| adapter.line(now, bytes, out));
        if !claude || bytes.len() > 512 << 10 || !initializing && bytes.starts_with(br#"{"type":"stream_event""#) {
            return;
        }
        let Some(&session) = self.processes.get(&connection).and_then(|p| p.members.iter().next()) else { return };
        let Some(slot) = self.sessions.get(&session).filter(|s| s.connection() == Some(connection)) else { return };
        let Some(ready) = &slot.state.status().ready else { return };
        if let Some(names) = reported(bytes, ready.external_id.as_str(), initializing) {
            self.emit(Update::ProviderCommands { session, connection, names });
        }
    }
}
