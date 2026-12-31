use super::*;
use CodexOperation as Op;
use syntra_core::phrase;

pub(super) struct Query {
    pub session: SessionId,
    thread: NativeId,
    request: u64,
    op: Op,
    epoch: u64,
    cleared: bool,
    daybreak: Option<bool>,
}

impl CodexAdapter {
    pub(super) fn slash(&mut self, session: SessionId, thread: NativeId, input: (u64, Op, String), busy: bool, out: &mut Outbox) {
        let (request, op, args) = input;
        let q = Query { session, thread: thread.clone(), request, op, epoch: self.owner_epoch, cleared: op == Op::Goal && args == "clear", daybreak: (op == Op::Daybreak && !args.is_empty()).then_some(args == "on") };
        if op == Op::Feedback && !args.strip_prefix("--send ").is_some_and(|s| !s.trim().is_empty())
            || self.account.signed_out
            || self.account.stale
            || args.len() > 4096
            || (crate::credential(&args) || op == Op::Review && args.starts_with("--base ")) && !(op == Op::Review && syntra_core::command::review_target(&args))
            || self.pending.values().any(|p| matches!(p,Pending::Slash(old) if old.session==session))
            || (busy && (op == Op::Review || !args.is_empty()))
            || (!args.is_empty() && !matches!(op, Op::Review | Op::Goal | Op::Feedback) && !(op == Op::Daybreak && matches!(args.as_str(), "on" | "off")))
        {
            q.finish(self, &Value::Null, out);
            return;
        }
        let cwd = self.sessions.get(&session).map(|s| s.spec.cwd.path.to_string());
        let target = json!({"threadId":thread});
        let (method, params) = match op {
            Op::Feedback => ("feedback/upload", json!({"classification":"other","reason":args.trim_start_matches("--send ").trim(),"includeLogs":false})),
            Op::Daybreak if args.is_empty() => ("thread/read", json!({"threadId": thread,"includeTurns":false})),
            Op::Daybreak => ("thread/metadata/update", json!({"threadId":thread,"daybreakEnabled":q.daybreak})),
            Op::Goal if args.is_empty() => ("thread/goal/get", target),
            Op::Goal if q.cleared => ("thread/goal/clear", json!({"threadId":thread,"origin":"user"})),
            Op::Goal => {
                let mut p = json!({"threadId":thread,"origin":"user"});
                match args.as_str() {
                    "pause" => p["status"] = json!("paused"),
                    "resume" => p["status"] = json!("active"),
                    _ => p["objective"] = json!(args),
                }
                ("thread/goal/set", p)
            }
            Op::Memories => ("thread/memory/read", target),
            Op::Hooks => ("hooks/list", target),
            Op::Plugins => ("plugin/installed", json!({"cwds":[cwd]})),
            Op::Apps => ("app/installed", json!({"threadId":thread,"forceRefresh":false})),
            Op::Mcp => ("mcpServerStatus/list", json!({"threadId":thread,"limit":100,"detail":"toolsAndAuthOnly"})),
            Op::Experimental => ("experimentalFeature/list", json!({"threadId":thread,"limit":100})),
            Op::Remote => ("remoteControl/status/read", Value::Null),
            Op::Sandbox => ("windowsSandbox/readiness", Value::Null),
            Op::Review => {
                let target = if args.is_empty() {
                    json!({"type":"uncommittedChanges"})
                } else if let Some(branch) = args.strip_prefix("--base ").filter(|s| !s.trim().is_empty()) {
                    json!({"type":"baseBranch","branch":branch.trim()})
                } else if let Some(sha) = args.strip_prefix("--commit ").filter(|s| (7..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit())) {
                    json!({"type":"commit","sha":sha})
                } else if args.starts_with('-') {
                    q.finish(self, &Value::Null, out);
                    return;
                } else {
                    json!({"type":"custom","instructions":args})
                };
                ("review/start", json!({"threadId":thread,"target":target,"delivery":"inline"}))
            }
        };
        self.call(Pending::Slash(q), method, params, out)
    }
}

impl Query {
    pub(super) fn finish(self, adapter: &CodexAdapter, result: &Value, out: &mut Outbox) {
        let valid = self.epoch == adapter.owner_epoch && !adapter.account.signed_out && !adapter.account.stale && adapter.sessions.get(&self.session).and_then(|s| s.thread.as_ref()) == Some(&self.thread);
        let rows = if valid { self.rows(result) } else { None };
        out.emit(self.session, Scope::Foreground, AgentEvent::CommandResult { request: self.request, rows });
    }

    fn rows(&self, v: &Value) -> Option<Vec<String>> {
        v.as_object()?;
        let mut rows = Vec::new();
        let mut push = |label: &str| {
            if rows.len() < 100 && !label.trim().is_empty() && !crate::credential(label) {
                rows.push(label.chars().filter(|c| !c.is_control()).take(256).collect());
            }
        };
        match self.op {
            Op::Feedback => {
                if string(v, "threadId")?.is_empty() {
                    return None;
                }
                push(phrase!("Feedback sent", "Отзыв отправлен"));
            }
            Op::Daybreak => {
                let t = &v["thread"];
                if t["id"] != self.thread.as_str() || self.daybreak.is_some_and(|expected| t["daybreakEnabled"] != expected) {
                    return None;
                }
                push(match t.get("daybreakEnabled")? {
                    Value::Bool(true) => phrase!("Daybreak preference · on", "Настройка Daybreak · включена"),
                    Value::Bool(false) => phrase!("Daybreak preference · off", "Настройка Daybreak · выключена"),
                    Value::Null => phrase!("Daybreak preference · default", "Настройка Daybreak · по умолчанию"),
                    _ => return None,
                });
                push("/daybreak on · /daybreak off");
                push(phrase!("This preference does not grant access or change the turn policy.", "Настройка не меняет права или режим запроса."));
            }
            Op::Goal if self.cleared => {
                if v["cleared"] != true {
                    return None;
                }
                push(phrase!("Goal cleared", "Цель удалена"));
            }
            Op::Goal => {
                let g = v.get("goal")?;
                if !g.is_null() {
                    if g["threadId"] != self.thread.as_str() {
                        return None;
                    }
                    push(string(g, "status")?);
                    for line in string(g, "objective")?.lines().take(32) {
                        push(line)
                    }
                }
            }
            Op::Review => {
                if v["reviewThreadId"] != self.thread.as_str() || string(&v["turn"], "id")?.is_empty() {
                    return None;
                }
                push(phrase!("Review started in this chat", "Проверка началась в этом чате"));
            }
            Op::Remote | Op::Sandbox => push(string(v, "status")?),
            Op::Memories => {
                let value = v.get("summary")?;
                if !value.is_null() {
                    for line in value.as_str()?.lines().take(100) {
                        push(line)
                    }
                }
            }
            Op::Mcp => {
                for entry in v["data"].as_array()?.iter().take(100) {
                    let Some(name) = string(entry, "name").filter(|s| !crate::credential(s)) else { continue };
                    let name: String = name.chars().filter(|c| !c.is_control()).take(96).collect();
                    let tools = &entry["tools"];
                    let browser = tools.get("browser_navigate").is_some() && tools.get("browser_snapshot").is_some();
                    let host = name == "cua_repl" && tools.get("js").is_some();
                    let status = match string(entry, "runtimeStatus") {
                        Some("failed") => phrase!("MCP startup failed", "Ошибка запуска MCP"),
                        Some("disabled") => phrase!("Disabled", "Отключён"),
                        Some("cancelled") => phrase!("Cancelled", "Запуск отменён"),
                        Some("authenticationRequired") => phrase!("Sign-in required", "Требуется вход"),
                        Some("starting") => phrase!("Starting", "Запускается"),
                        Some("notStarted") => phrase!("Not started", "Не запущен"),
                        _ if entry["toolsError"].is_string() => phrase!("Tool discovery failed", "Ошибка загрузки инструментов"),
                        Some("connected") if browser || host => phrase!("MCP connected · Browser untested", "MCP подключён · Браузер не проверен"),
                        Some("connected") => phrase!("MCP connected", "MCP подключён"),
                        _ if browser || host => phrase!("Tools listed · Browser untested", "Инструменты найдены · Браузер не проверен"),
                        _ => phrase!("Connection unknown", "Состояние неизвестно"),
                    };
                    let auth = match string(entry, "authStatus") {
                        Some("notLoggedIn") if entry["runtimeStatus"] != "authenticationRequired" => phrase!(" · Signed out", " · Вход не выполнен"),
                        Some("bearerToken") => phrase!(" · Token authentication", " · Вход по токену"),
                        Some("oAuth") => " · OAuth",
                        _ => "",
                    };
                    rows.push(format!("{name} · {status}{auth}"));
                }
                if v["nextCursor"].is_string() || v["data"].as_array()?.len() > 100 {
                    rows.push(phrase!("Partial list", "Показана часть списка").into());
                }
            }
            Op::Plugins | Op::Hooks | Op::Apps | Op::Experimental => {
                let key = match self.op {
                    Op::Plugins => "marketplaces",
                    Op::Apps => "apps",
                    _ => "data",
                };
                for group in v[key].as_array()?.iter().take(100) {
                    let entries = match self.op {
                        Op::Plugins => group["plugins"].as_array()?.as_slice(),
                        Op::Hooks => group["hooks"].as_array()?.as_slice(),
                        _ => std::slice::from_ref(group),
                    };
                    for entry in entries.iter().take(100) {
                        let name = match self.op {
                            Op::Hooks => string(entry, "eventName"),
                            Op::Apps => string(entry, "runtimeName").or_else(|| string(entry, "id")),
                            _ => string(entry, "name"),
                        }?;
                        let status = match entry["enabled"].as_bool() {
                            Some(true) => phrase!("on", "вкл."),
                            Some(false) => phrase!("off", "выкл."),
                            None => string(entry, "authStatus").unwrap_or_default(),
                        };
                        push(&format!("{name} · {status}"));
                    }
                }
                if v["nextCursor"].is_string() || rows.len() >= 100 {
                    rows.push(phrase!("Partial list", "Показана часть списка").into());
                }
            }
        }
        Some(rows)
    }
}
