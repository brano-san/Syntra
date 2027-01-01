use super::*;

#[derive(Default)]
pub(in crate::server::running::opencode) struct Events {
    parents: HashMap<String, String>,
    tools: HashMap<(String, String), String>,
}

impl Events {
    pub(in crate::server::running::opencode) fn convert(&mut self, raw: &Value) -> Option<Value> {
        let d = &raw["data"];
        let name = raw["type"].as_str()?;
        let sid = d["sessionID"].as_str().or_else(|| d["form"]["sessionID"].as_str())?;
        let mid = &d["assistantMessageID"];
        let part = || Some(format!("prt_{}", d["ordinal"].as_u64()?));
        let (kind, p) = match name {
            "session.created" => ("session.created", json!({"info":{"id":sid,"parentID":d["parentID"],"projectID":d["projectID"],"directory":d["location"]["directory"],"title":d["title"],"time":{"created":raw["created"]}}})),
            "session.deleted" => ("session.deleted", json!({"sessionID":sid})),
            "session.inbox.delivered" => {
                let id = d["inboxID"].as_str()?;
                if self.parents.len() >= 1024 {
                    self.parents.clear()
                }
                self.parents.insert(sid.into(), id.into());
                ("message.updated", json!({"info":{"role":"user","id":id,"sessionID":sid}}))
            }
            "session.step.started" => {
                let mut info = json!({"id":mid,"sessionID":sid,"parentID":self.parents.get(sid),"role":"assistant","time":{"created":d["started"]},"path":{"cwd":raw["location"]["directory"]}});
                messages::model_fields(&mut info, &d["model"]);
                ("message.updated", json!({"info":info}))
            }
            "session.text.started" | "session.text.ended" => {
                let mut value = json!({"sessionID":sid,"messageID":mid,"id":part()?,"type":"text","text":d["text"].as_str().unwrap_or_default()});
                if name == "session.text.ended" {
                    value["time"] = json!({"end":raw["created"]})
                }
                ("message.part.updated", json!({"part":value}))
            }
            "session.text.delta" => ("message.part.delta", json!({"sessionID":sid,"messageID":mid,"partID":part()?,"field":"text","delta":d["delta"]})),
            "session.tool.input.started" => {
                if self.tools.len() >= 4096 {
                    self.tools.clear()
                }
                self.tools.insert((sid.into(), d["id"].as_str()?.into()), d["name"].as_str()?.into());
                return None;
            }
            "session.tool.called" => {
                let call = d["id"].as_str()?;
                let tool = self.tools.remove(&(sid.into(), call.into()))?;
                ("message.part.updated", json!({"part":{"sessionID":sid,"messageID":mid,"id":"prt_tool","type":"tool","tool":tool,"callID":call,"state":{"status":"running","input":d["input"]}}}))
            }
            "permission.asked" => ("permission.asked", request(d, false)),
            "permission.replied" => ("permission.replied", json!({"sessionID":sid,"requestID":d["requestID"],"reply":d["reply"]})),
            "form.created" => ("question.asked", request(&d["form"], true)),
            "form.cancelled" => ("question.rejected", json!({"sessionID":sid,"requestID":d["id"]})),
            "form.replied" => ("question.replied", json!({"sessionID":sid,"requestID":d["id"],"answer":d["answer"]})),
            "session.execution.started" => ("session.status", json!({"sessionID":sid,"status":{"type":"busy"}})),
            "session.retry.scheduled" => ("session.status", json!({"sessionID":sid,"status":{"type":"retry","next":d["at"],"attempt":d["attempt"]}})),
            "session.execution.failed" | "session.execution.succeeded" | "session.execution.interrupted" => {
                self.parents.remove(sid);
                self.tools.retain(|(session, _), _| session != sid);
                (if name == "session.execution.failed" { "session.error" } else { "session.idle" }, json!({"sessionID":sid}))
            }
            "session.compaction.started" if d["reason"] == "auto" => ("message.part.updated", json!({"part":{"sessionID":sid,"type":"compaction","id":raw["id"],"auto":true}})),
            "session.compaction.ended" => ("session.compacted", json!({"sessionID":sid})),
            _ => return None,
        };
        Some(json!({"event":{"id":raw["id"],"type":kind,"properties":p},"directory":raw["location"]["directory"],"workspace":raw["location"]["workspaceID"]}))
    }
}
