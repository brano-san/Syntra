use super::*;

pub(super) enum Step {
    Source,
    Idle(String),
    Boundary(String),
    Created(String),
    Restricted(String, String),
    Verified(String, String),
}

fn ask() -> Value {
    json!({"permission":[{"permission":"*","pattern":"*","action":"ask"}]})
}

fn boundary(rows: &Value, source: &str, through: &str) -> Option<Value> {
    let rows = rows.as_array()?;
    if rows.len() > 32768 || rows.iter().any(|r| r["info"]["sessionID"] != source) {
        return None;
    }
    let at = rows.iter().position(|r| r["info"]["role"] == "user" && r["info"]["id"] == through)?;
    let later = &rows[at + 1..];
    let end = later.iter().position(|r| r["info"]["role"] == "user").unwrap_or(later.len());
    let last = later[..end].iter().rev().map(|r| &r["info"]).find(|i| i["role"] == "assistant" && i["parentID"] == through)?;
    if !last["time"]["completed"].is_number() || !last["error"].is_null() || matches!(last["finish"].as_str(), None | Some("tool-calls" | "unknown")) {
        return None;
    }
    match later.get(end) {
        Some(next) => Some(json!({"messageID":next["info"]["id"].as_str().filter(|id|session::valid(id,"msg_"))?})),
        None => Some(json!({})),
    }
}

impl Chat {
    pub(super) fn branch(&mut self, step: Step, status: u16, body: Value, w: &mut Channel<'_>) {
        let Open::Fork { source, last_turn } = &self.spec.open else { return };
        let source = source.as_str();
        let same_folder = || body["parentID"].is_null() && body["directory"].as_str().is_some_and(|d| self.matches_dir(d)) && body["workspaceID"].is_null() && body["revert"].is_null() && body["time"]["archived"].is_null();
        let verified = |id: &str, project: &str| same_folder() && body["id"] == id && body["projectID"] == project && body["permission"] == ask()["permission"];
        if status != 200 {
            w.fail(
                DisconnectReason::HistoryUnverified,
                phrase!("OpenCode could not confirm the fork. Check the original and the list of sessions before trying again.", "OpenCode не подтвердил создание ветки. Проверьте исходный чат и список сессий перед повторной попыткой."),
            );
            return;
        }
        let base = format!("/session/{source}");
        match step {
            Step::Source => {
                let Some(project) = body["projectID"].as_str().filter(|id| catalog::clean(id) && verified(source, id)) else { return w.fail(DisconnectReason::HistoryUnverified, HISTORY) };
                w.get(Request::Fork(Step::Idle(project.into())), "/session/status");
            }
            Step::Idle(project) if body.is_object() && body.get(source).is_none_or(|v| v["type"] == "idle") => {
                if last_turn.is_some() {
                    w.get(Request::Fork(Step::Boundary(project)), &format!("{base}/message"));
                } else {
                    w.post(Request::Fork(Step::Created(project)), &format!("{base}/fork"), json!({}));
                }
            }
            Step::Boundary(project) => {
                let Some(cut) = last_turn.as_ref().and_then(|turn| boundary(&body, source, turn.as_str())) else { return w.fail(DisconnectReason::HistoryUnverified, HISTORY) };
                w.post(Request::Fork(Step::Created(project)), &format!("{base}/fork"), cut);
            }
            Step::Created(project) if same_folder() && body["projectID"] == project && body["parentID"].is_null() => {
                let Some(id) = body["id"].as_str().filter(|id| *id != source && session::valid(id, "ses_")) else { return w.fail(DisconnectReason::HistoryUnverified, HISTORY) };
                w.patch(Request::Fork(Step::Restricted(project, id.into())), &format!("/session/{id}"), ask());
            }
            Step::Restricted(project, id) if verified(&id, &project) => {
                let path = format!("/session/{id}");
                w.get(Request::Fork(Step::Verified(project, id)), &path);
            }
            Step::Verified(project, id) if verified(&id, &project) => self.bind(body, false, w),
            _ => w.fail(DisconnectReason::HistoryUnverified, HISTORY),
        }
    }
}
