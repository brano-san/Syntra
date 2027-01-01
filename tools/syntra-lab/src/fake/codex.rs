use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::BTreeMap;

const MODEL: &str = "gpt-6-luna";
fn notify(method: &str, params: Value) -> io::Result<()> {
    send(json!({"method":method,"params":params,"emittedAtMs":millis()}))
}
fn reply(rpc: &Value, result: Value) -> io::Result<()> {
    send(json!({"id":rpc,"result":result}))
}
fn error(rpc: &Value, message: &str) -> io::Result<()> {
    send(json!({"id":rpc,"error":{"code":if message=="unknown method"{-32601}else{-32602},"message":message}}))
}
fn history(thread: &str) -> String {
    format!(".codex/sessions/2026/01/01/rollout-2026-01-01T10-00-00-{thread}.jsonl")
}

fn record(payload: Value) -> Value {
    json!({"type":"event_msg","timestamp":super::claude::iso(millis()),"payload":payload})
}

fn limits(pct: [u32; 2]) -> Value {
    let window = |i: usize, mins: u64| json!({"usedPercent":pct[i],"windowDurationMins":mins,"resetsAt":millis()/1000+mins*60});
    json!({"limitId":"codex","limitName":null,"normalModelSlug":null,"primary":window(0,300),"secondary":window(1,10080),"credits":{"hasCredits":false,"unlimited":false,"balance":"0"},"individualLimit":null,"spendControlReached":null,"planType":"prolite","rateLimitReachedType":null})
}
fn interrupted_limit(change: Option<&str>) -> io::Result<Option<Value>> {
    Ok(test_limit("codex", change)?.map(|(usage, resets)| {
        let mut v = limits(usage);
        v["primary"]["resetsAt"] = json!(resets[0]);
        v["secondary"]["resetsAt"] = json!(resets[1]);
        if usage.contains(&100) {
            v["rateLimitReachedType"] = json!("rate_limit_reached");
        }
        v
    }))
}
fn model() -> Value {
    json!({"id":MODEL,"model":MODEL,"upgrade":null,"upgradeInfo":null,"availabilityNux":null,"displayName":MODEL,"description":"Lab","modelSpecialty":null,"hidden":false,
    "supportedReasoningEfforts":[{"reasoningEffort":"low","description":"Quick"},{"reasoningEffort":"high","description":"Detailed"}],"defaultReasoningEffort":"high","inputModalities":["text","image"],"supportsPersonality":false,"multiAgentVersion":null,
    "additionalSpeedTiers":[],"serviceTiers":[{"id":"priority","name":"Fast","description":"Priority processing"}],"defaultServiceTier":null,"availableAccessPrograms":null,"isDefault":true})
}

pub struct Codex {
    chats: BTreeMap<String, Chat>,
    cwd: String,
    quota: Value,
    serial: u64,
}

impl Codex {
    pub fn new() -> io::Result<Self> {
        Ok(Self { chats: BTreeMap::new(), cwd: std::env::current_dir()?.display().to_string(), quota: limits([11, 21]), serial: 0 })
    }

    fn open(&mut self, method: &str, rpc: &Value, p: &Value) -> io::Result<()> {
        let resume = method == "thread/resume";
        let key = if resume {
            let Some(key) = p["threadId"].as_str() else { return error(rpc, "missing threadId") };
            if p["cwd"].as_str().is_some_and(|cwd| std::path::Path::new(cwd).join(".syntra-lab-missing-rollout").is_file()) {
                return error(rpc, &format!("no rollout found for thread id {key}"));
            }
            key.to_owned()
        } else {
            id()
        };
        if method == "thread/start" && self.chats.is_empty() {
            notify("remoteControl/status/changed", json!({"status":"disabled","serverName":"lab","installationId":id(),"environmentId":null}))?;
            notify("skills/changed", json!({}))?;
        }
        let cut = if method == "thread/fork" {
            if let Some(selected) = p["lastTurnId"].as_str() {
                let Some(source) = p["threadId"].as_str().and_then(|id| self.chats.get(id)) else { return error(rpc, "missing source") };
                if !source.completed.iter().any(|id| id == selected) {
                    return error(rpc, "unknown completed turn");
                }
                Some(selected.to_owned())
            } else {
                None
            }
        } else {
            None
        };
        let chat = self.chats.entry(key.clone()).or_insert_with(|| Chat::new(key, &self.cwd));
        if let Some(id) = cut {
            chat.turn = id;
        }
        chat.configure(p);
        if method == "thread/fork" {
            chat.fork = p["threadId"].clone();
        }
        let thread = chat.thread();
        let s = &chat.settings;
        let mut result = json!({"thread":thread,"model":s["model"],"modelProvider":"openai","serviceTier":s["serviceTier"],"disabledPluginIds":[],"cwd":s["cwd"],"runtimeWorkspaceRoots":[s["cwd"]],"instructionSources":[],
        "approvalPolicy":s["approvalPolicy"],"approvalsReviewer":"user","sandbox":s["sandboxPolicy"],"activePermissionProfile":null,"reasoningEffort":s["effort"],"multiAgentMode":"explicitRequestOnly"});
        if resume {
            for field in ["collaborationMode", "initialTurnsPage", "turnsBackwardsCursor", "itemsBackwardsCursor"] {
                result[field] = Value::Null;
            }
        }
        reply(rpc, result)?;
        if resume {
            Ok(())
        } else {
            notify("thread/started", json!({"thread":thread}))
        }
    }
}
impl Driver for Codex {
    fn input(&mut self, v: Value) -> io::Result<()> {
        let rpc = &v["id"];
        let p = &v["params"];
        let key = p["threadId"].as_str().unwrap_or_default();
        let Some(method) = v["method"].as_str() else {
            if let Some(chat) = self.chats.values_mut().find(|c| c.ask.as_ref().is_some_and(|a| rpc == a.id)) {
                return chat.respond(&v["result"]);
            }
            return Ok(());
        };
        match method {
            "initialize" => return reply(rpc, json!({"userAgent":format!("syntra_lab/{}", super::codex_version()),"codexHome":self.cwd,"platformFamily":std::env::consts::FAMILY,"platformOs":std::env::consts::OS})),
            "feedback/upload" if p["includeLogs"] == false && p.get("threadId").is_none() && p["reason"] == "fixture only" => return reply(rpc, json!({"threadId":"feedback-id"})),
            "initialized" => return Ok(()),
            "plugin/installed" => return reply(rpc, json!({"marketplaces":[{"plugins":[{"name":"Lab plugin","enabled":true}]}]})),
            "remoteControl/status/read" => return reply(rpc, json!({"status":"disabled"})),
            "windowsSandbox/readiness" => return reply(rpc, json!({"status":"ready"})),
            "thread/sample/cancel" => return reply(rpc, json!({})),
            "model/list" => return reply(rpc, json!({"data":[model()],"nextCursor":null})),
            "skills/list" => {
                let Some(cwd) = p["cwds"][0].as_str() else { return error(rpc, "missing cwd") };
                let path = std::path::Path::new(cwd).join(".agents/skills/lab-review/SKILL.md");
                return reply(rpc, json!({"data":[{"cwd":cwd,"errors":[],"skills":[{"name":"lab-review","path":path,"description":"Lab review","enabled":true,"scope":"repo"}]}]}));
            }
            "account/read" => {
                let mut result = json!({"account":{"type":"chatgpt","email":"lab@example.invalid","planType":"prolite"},"requiresOpenaiAuth":false});
                if std::env::current_exe()?.parent().is_some_and(|dir| dir.join(".syntra-lab-verified-user").is_file()) {
                    result["userId"] = json!("syntra-lab-user");
                }
                return reply(rpc, result);
            }
            "account/rateLimits/read" => {
                if let Some(quota) = interrupted_limit(None)? {
                    self.quota = quota;
                }
                if let Some(dir) = std::env::current_exe()?.parent() {
                    if dir.join(".syntra-lab-delay-usage").is_file() {
                        std::thread::sleep(std::time::Duration::from_millis(850));
                    }
                    if dir.join(".syntra-lab-fail-usage").is_file() {
                        return error(rpc, "Usage unavailable");
                    }
                }
                return reply(
                    rpc,
                    json!({"ordinaryUsageAllowed":self.quota["primary"]["usedPercent"]!=100&&self.quota["secondary"]["usedPercent"]!=100,"rateLimits":self.quota,"rateLimitsByLimitId":{"codex":self.quota},"rateLimitResetCredits":null,"accountId":"lab","rateLimitUpsell":null}),
                );
            }
            "thread/start" | "thread/resume" | "thread/fork" => return self.open(method, rpc, p),
            "thread/unsubscribe" => return reply(rpc, json!({"status":if self.chats.remove(key).is_some(){"unsubscribed"}else{"notLoaded"}})),
            "thread/loaded/list" => {
                let mut data = vec![];
                for chat in self.chats.values() {
                    chat.loaded(&mut data);
                }
                return reply(rpc, json!({"data":data,"nextCursor":null}));
            }
            _ => {}
        }
        if let Some((parent, index)) = self.chats.values_mut().find_map(|chat| chat.parent_of(key)) {
            let agent = &parent.agents[index].chat;
            return match method {
                "thread/read" => reply(rpc, json!({"thread":agent.thread()})),
                "thread/backgroundTerminals/list" => reply(rpc, json!({"data":[],"nextCursor":null})),
                "turn/interrupt" if agent.turn == p["turnId"] || p["turnId"] == "" => {
                    parent.finish_agent(index, true)?;
                    reply(rpc, json!({}))
                }
                _ => error(rpc, "invalid child request"),
            };
        }
        if let Some(thread) = self.chats.values().find_map(|c| c.finished.iter().find(|t| t["id"] == key)) {
            return match method {
                "thread/read" => reply(rpc, json!({"thread":thread})),
                "thread/turns/list" => reply(rpc, json!({"data":thread["turns"],"nextCursor":null})),
                "thread/backgroundTerminals/list" => reply(rpc, json!({"data":[],"nextCursor":null})),
                _ => error(rpc, "finished thread"),
            };
        }
        let Some(chat) = self.chats.get_mut(key) else { return error(rpc, "unknown thread") };
        match method {
            "thread/read" => reply(rpc, json!({"thread":chat.thread()})),
            "thread/turns/list" if p["limit"] == 1 => {
                let latest = chat.turn_info(if chat.active { "inProgress" } else { "completed" });
                reply(rpc, json!({"data":[latest],"nextCursor":null}))
            }
            "thread/goal/set" if p["origin"] == "user" => {
                if let Some(text) = p["objective"].as_str() {
                    chat.goal = Some(text.to_owned());
                }
                reply(rpc, json!({"goal":{"threadId":key,"status":p["status"].as_str().unwrap_or("active"),"objective":chat.goal}}))
            }
            "thread/goal/get" => reply(rpc, json!({"goal":chat.goal.as_ref().map(|text|json!({"threadId":key,"status":"active","objective":text}))})),
            "thread/goal/clear" if p["origin"] == "user" => reply(rpc, json!({"cleared":chat.goal.take().is_some()})),
            "experimentalFeature/list" => reply(rpc, json!({"data":[{"name":"lab-feature","enabled":false}]})),
            "thread/memory/read" => reply(rpc, json!({"summary":"Orchard memo"})),
            "hooks/list" if p.get("cwds").is_none() => reply(rpc, json!({"data":[{"hooks":[{"eventName":"Lab event","enabled":true}]}]})),
            "app/installed" => reply(rpc, json!({"apps":[{"runtimeName":"Calendar","enabled":true}]})),
            "mcpServerStatus/list" => reply(rpc, json!({"data":[{"name":"Orchard MCP","authStatus":"unsupported"},{"name":"syntra_playwright","runtimeStatus":"connected","tools":{"browser_navigate":{},"browser_snapshot":{}}}]})),
            "review/start" if p["delivery"] == "inline" && p["target"]["type"] == "uncommittedChanges" && !chat.active => {
                chat.start(None, &Value::Null)?;
                reply(rpc, json!({"reviewThreadId":key,"turn":chat.turn_info("inProgress")}))?;
                chat.answer("Review complete")
            }
            "thread/sample" => {
                let question = p["prompt"].as_str().unwrap_or_default();
                if p["stream"] == false && !chat.active && p["expectedTurnId"] == chat.turn && p["disableMcp"] == true && p["allowInProgressTurn"] == false && question.contains("Predict the next message") {
                    return reply(rpc, json!({"sourceTurnId":chat.turn, "responseId":id(), "text":"Run the Codex tests"}));
                }
                if p["expectedTurnId"] != chat.turn || p["disableMcp"] != true || p["stream"] != true || chat.active != (p["allowInProgressTurn"] == true) || question.contains("parent-only-315") {
                    return error(rpc, "invalid sample");
                }
                if question.ends_with("hold sample") {
                    return Ok(());
                }
                let answer = if question.ends_with("attempt tool") {
                    None
                } else if question.contains("Orchard sample") {
                    Some("Follow-up sample")
                } else if chat.active {
                    Some("Independent sample")
                } else {
                    Some("Orchard sample")
                };
                if let Some(text) = answer {
                    notify("thread/sample/textDelta", json!({"requestId":rpc,"delta":text}))?;
                }
                reply(rpc, json!({"sourceTurnId":chat.turn, "responseId":id(), "text":answer}))
            }
            "thread/settings/update" | "turn/settings/update" => {
                if method == "turn/settings/update" && (!chat.active || p["turnId"] != chat.turn) {
                    return reply(rpc, json!({"status":"targetUnavailable"}));
                }
                chat.configure(p);
                reply(rpc, if method == "turn/settings/update" { json!({"status":"applied"}) } else { json!({}) })?;
                chat.settings_updated()
            }
            "turn/start" if !chat.active => {
                for payload in [json!({"type":"task_started"}), json!({"type":"user_message","message":content(&p["input"])})] {
                    remember(&history(&chat.key), record(payload))?;
                }
                let arrived = super::receipt(&p["input"]);
                let changed = ["model", "approvalPolicy", "sandboxPolicy", "effort", "serviceTier"].iter().any(|&field| !p[field].is_null() && p[field] != chat.settings[field]);
                chat.configure(p);
                chat.start(Some(rpc), &p["clientTurnId"])?;
                if changed {
                    chat.settings_updated()?;
                }
                chat.user(p)?;
                if let Some((turn, item)) = chat.late.take() {
                    chat.output(&turn, item, true)?;
                }
                if let Some(reply) = arrived {
                    return chat.answer(&reply);
                }
                let (op, arg) = script(&p["input"]);
                if op == "codex-warnings" {
                    notify("warning", json!({"threadId":chat.key, "message":"Under-development features enabled: default_mode_request_user_input. Under-development features are incomplete and may behave unpredictably."}))?;
                    for _ in 0..2 {
                        notify("deprecationNotice", json!({"summary":"The old display option is deprecated.", "details":"Use the new display option."}))?;
                        notify("warning", json!({"threadId":chat.key, "turnId":chat.turn, "message":"Some project instructions were skipped.", "details":"Review the instruction size limit. File: /example/project/AGENTS.md"}))?;
                    }
                    notify("configWarning", json!({"summary":"Invalid value for `model_reasoning_effort`.", "details":"Choose a supported effort level.","path":"/example/config.toml","range":{"start":{"line":18,"column":3}}}))?;
                    return chat.answer("Request completed.");
                }
                if op == "cyber" {
                    let message = "This request was flagged for possible cybersecurity risk.";
                    notify("warning", json!({"threadId":chat.key, "turnId":chat.turn, "message":message, "details":"Contact support at https://help.openai.com/"}))?;
                    if arg == "continue" {
                        return chat.answer("Request completed.");
                    }
                    std::thread::sleep(Duration::from_millis(800));
                    chat.active = false;
                    let mut turn = chat.turn_info("failed");
                    turn["error"] = json!({"message":message,"codexErrorInfo":{"httpConnectionFailed":{"httpStatusCode":403}},"additionalDetails":null});
                    notify("turn/completed", json!({"threadId":chat.key,"turn":turn}))?;
                    return chat.status_changed(&[]);
                }
                if op == "limit" {
                    if let Some(quota) = interrupted_limit(Some(arg))? {
                        self.quota = quota;
                    }
                    chat.text("partial before limit", "commentary")?;
                    chat.usage(&self.quota)?;
                    chat.active = false;
                    chat.ended();
                    let mut turn = chat.turn_info("failed");
                    turn["error"] = json!({"message":"Usage limit reached","codexErrorInfo":"usageLimitExceeded","additionalDetails":null});
                    notify("turn/completed", json!({"threadId":chat.key,"turn":turn}))?;
                    return chat.status_changed(&[]);
                }
                if op == "quota" {
                    self.quota = limits(quota(arg));
                }
                if matches!(op, "approve" | "question") {
                    let serial = self.serial;
                    self.serial += 1;
                    chat.ask(serial, op == "question", arg)?;
                    if op == "question" && arg == "expired" {
                        chat.ask = None;
                        notify("serverRequest/resolved", json!({"threadId":chat.key,"requestId":serial}))?;
                        return chat.answer("Checking finished.");
                    }
                    return Ok(());
                }
                chat.prompt(op, arg, content(&p["input"]), &self.quota)
            }
            "turn/start" | "turn/steer" => {
                if !chat.active || method == "turn/steer" && p["expectedTurnId"] != chat.turn {
                    return error(rpc, "stale turn");
                }
                reply(rpc, if method == "turn/start" { json!({"turn":chat.turn_info("inProgress")}) } else { json!({"turnId":chat.turn}) })?;
                chat.user(p)?;
                if let Some(mut item) = chat.demo.take() {
                    item["status"] = json!("completed");
                    item["exitCode"] = json!(0);
                    item["aggregatedOutput"] = json!("running tests\ntests passed");
                    send(chat.completed(&chat.turn, item))?;
                    chat.text("Checking the result.", "commentary")?;
                    chat.output(&chat.turn, chat.command("bash -lc 'git status'")?, true)?;
                    chat.output(&chat.turn, chat.command("cmd /c git diff --stat")?, true)?;
                    let mut failed = chat.command("sh -c 'git diff --exit-code'")?;
                    failed["status"] = json!("failed");
                    failed["exitCode"] = json!(1);
                    send(chat.completed(&chat.turn, failed))?;
                    chat.output(&chat.turn, chat.command("git log -1")?, true)?;
                    return chat.answer("Checks complete.");
                }
                if let Some((_, slow)) = &mut chat.slow {
                    let text = format!("Steered: {} ", content(&p["input"]));
                    slow.text.push_str(&text);
                    chat.delta(&text)?;
                }
                Ok(())
            }
            "turn/interrupt" => {
                if !chat.active || p["turnId"] != chat.turn && p["turnId"] != "" {
                    return error(rpc, "stale turn");
                }
                chat.interrupt()?;
                reply(rpc, json!({}))
            }
            "thread/backgroundTerminals/list" => {
                let start = p["cursor"].as_str().and_then(|v| v.parse().ok()).unwrap_or(0usize).min(chat.tasks.len());
                let end = (start + p["limit"].as_u64().unwrap_or(100).clamp(1, 1000) as usize).min(chat.tasks.len());
                reply(rpc, json!({"data":chat.tasks[start..end].iter().map(|task|&task.row).collect::<Vec<_>>(),"nextCursor":(end<chat.tasks.len()).then(||end.to_string())}))
            }
            "thread/backgroundTerminals/terminate" => {
                let index = chat.tasks.iter().position(|task| task.row["processId"] == p["processId"]);
                if let Some(i) = index {
                    chat.finish_task(i, true)?;
                }
                reply(rpc, json!({"terminated":index.is_some()}))
            }
            "thread/backgroundTerminals/clean" => {
                while !chat.tasks.is_empty() {
                    chat.finish_task(0, true)?;
                }
                reply(rpc, json!({}))
            }
            "thread/compact/start" if !chat.active => {
                reply(rpc, json!({}))?;
                chat.start(None, &Value::Null)?;
                chat.compact()
            }
            _ => error(rpc, "unknown method"),
        }
    }
    fn tick(&mut self) -> io::Result<Option<Instant>> {
        let mut next = None;
        for chat in self.chats.values_mut() {
            if let Some(at) = chat.tick(&self.quota)? {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
        }
        Ok(next)
    }
}

struct Ask {
    id: u64,
    item: Value,
    question: bool,
}
struct Agent {
    chat: Chat,
    due: Instant,
}
struct Task {
    row: Value,
    item: Value,
    turn: String,
    due: Instant,
}
struct Chat {
    goal: Option<String>,
    key: String,
    session: String,
    parent: Option<String>,
    fork: Value,
    created: u64,
    settings: Value,
    turn: String,
    client: Value,
    started: u64,
    active: bool,
    ask: Option<Ask>,
    slow: Option<(Value, Slow)>,
    burst: Burst,
    ephemeral: bool,
    late: Option<(String, Value)>,
    demo: Option<Value>,
    tasks: Vec<Task>,
    agents: Vec<Agent>,
    finished: std::collections::VecDeque<Value>,
    completed: std::collections::VecDeque<String>,
    wake: bool,
    child: Option<Sleeper>,
    next_pid: u64,
}
impl Chat {
    fn loaded<'a>(&'a self, data: &mut Vec<&'a str>) {
        data.push(&self.key);
        for agent in &self.agents {
            agent.chat.loaded(data);
        }
    }

    fn parent_of(&mut self, key: &str) -> Option<(&mut Chat, usize)> {
        if let Some(index) = self.agents.iter().position(|a| a.chat.key == key) {
            return Some((self, index));
        }
        self.agents.iter_mut().find_map(|a| a.chat.parent_of(key))
    }

    fn new(key: String, cwd: &str) -> Self {
        let settings = json!({"disabledPluginIds":[],"cwd":cwd,"environments":null,"approvalPolicy":"untrusted","approvalsReviewer":"user","sandboxPolicy":{"type":"readOnly","networkAccess":false},"activePermissionProfile":null,
        "model":MODEL,"modelProvider":"openai","serviceTier":null,"effort":"xhigh","summary":null,"collaborationMode":{"mode":"default","settings":{"model":MODEL,"reasoning_effort":"xhigh","developer_instructions":null}},"multiAgentMode":"explicitRequestOnly","personality":null});
        Self {
            goal: None,
            session: key.clone(),
            key,
            parent: None,
            fork: Value::Null,
            created: millis() / 1000,
            settings,
            turn: String::new(),
            client: Value::Null,
            started: 0,
            active: false,
            ask: None,
            slow: None,
            burst: std::iter::repeat_n(Step::Tool, 0),
            ephemeral: false,
            late: None,
            demo: None,
            tasks: vec![],
            agents: vec![],
            finished: Default::default(),
            completed: Default::default(),
            wake: false,
            child: None,
            next_pid: 100,
        }
    }
    fn configure(&mut self, p: &Value) {
        if let Some(ephemeral) = p["ephemeral"].as_bool() {
            self.ephemeral = ephemeral;
        }
        for field in ["model", "approvalPolicy", "effort", "sandboxPolicy", "cwd", "serviceTier", "approvalsReviewer", "summary", "collaborationMode"] {
            if !p[field].is_null() {
                self.settings[field] = p[field].clone();
            }
        }
        if let Some(sandbox) = p["sandbox"].as_str() {
            self.settings["sandboxPolicy"] = match sandbox {
                "danger-full-access" => json!({"type":"dangerFullAccess"}),
                "workspace-write" => json!({"type":"workspaceWrite","writableRoots":[],"readOnlyAccess":{"type":"fullAccess"},"networkAccess":false,"excludeTmpdirEnvVar":false,"excludeSlashTmp":false}),
                _ => json!({"type":"readOnly","networkAccess":false}),
            };
        }
        self.settings["collaborationMode"]["settings"]["model"] = self.settings["model"].clone();
        self.settings["collaborationMode"]["settings"]["reasoning_effort"] = self.settings["effort"].clone();
    }
    fn settings_updated(&self) -> io::Result<()> {
        notify("thread/settings/updated", json!({"threadId":self.key,"threadSettings":self.settings}))
    }
    fn status(&self, flags: &[&str]) -> Value {
        if self.active {
            json!({"type":"active","activeFlags":flags})
        } else {
            json!({"type":"idle"})
        }
    }
    fn status_changed(&self, flags: &[&str]) -> io::Result<()> {
        notify("thread/status/changed", json!({"threadId":self.key,"status":self.status(flags)}))
    }
    fn thread(&self) -> Value {
        let cwd = &self.settings["cwd"];
        let source =
            if let Some(parent) = &self.parent { json!({"subAgent":{"thread_spawn":{"parent_thread_id":parent,"depth":if parent==&self.session{1}else{2},"agent_path":format!("/{}",self.key),"agent_role":"worker","agent_nickname":"Lab"}}}) } else { json!("vscode") };
        json!({"id":self.key,"environments":[{"environmentId":"local","cwd":cwd,"runtimeWorkspaceRoots":[cwd]}],"extra":null,"sessionId":self.session,"forkedFromId":self.fork,"attachedToThreadId":null,"parentThreadId":self.parent,"preview":"","ephemeral":self.ephemeral,"section":null,"sectionEnteredAt":null,"projectId":null,
        "historyMode":"paginated","modelProvider":"openai","model":self.settings["model"],"reasoningEffort":self.settings["effort"],"createdAt":self.created,"updatedAt":millis()/1000,"recencyAt":millis()/1000,"status":self.status(&[]),"path":null,"cwd":cwd,"cliVersion":"0.177.4","originator":"syntra_lab","source":source,
        "canAcceptDirectInput":self.parent.is_none(),"threadSource":null,"agentNickname":self.parent.as_ref().map(|_|"Lab"),"agentRole":self.parent.as_ref().map(|_|"worker"),"gitInfo":null,"name":null,"daybreakEnabled":null,"daybreakProgramPropagationEnrolled":false,"turns":[]})
    }
    fn turn_info(&self, status: &str) -> Value {
        let done = status != "inProgress";
        let error = if status == "failed" { json!({"message":"Simulated failure","codexErrorInfo":null,"additionalDetails":null,"misalignment":null}) } else { Value::Null };
        json!({"id":self.turn,"clientTurnId":self.client,"rootTurnId":self.turn,"items":[],"itemsView":"notLoaded","status":status,"error":error,"startedAt":self.started/1000,"completedAt":done.then(||millis()/1000),"durationMs":done.then(||millis().saturating_sub(self.started))})
    }
    fn start(&mut self, rpc: Option<&Value>, client: &Value) -> io::Result<()> {
        self.turn = id();
        self.client = client.clone();
        self.started = millis();
        self.active = true;
        let turn = self.turn_info("inProgress");
        if let Some(rpc) = rpc {
            let mut receipt = turn.clone();
            receipt["startedAt"] = Value::Null;
            reply(rpc, json!({"turn":receipt}))?;
        }
        self.status_changed(&[])?;
        notify("turn/started", json!({"threadId":self.key,"turn":turn}))
    }
    fn ended(&self) {
        remember_later(history(&self.key), record(json!({"type":"task_complete"})));
    }
    fn end(&mut self, status: &str) -> io::Result<()> {
        self.active = false;
        self.ended();
        if status == "completed" {
            if self.completed.len() >= 128 {
                self.completed.pop_front();
            }
            self.completed.push_back(self.turn.clone());
        }
        notify("turn/completed", json!({"threadId":self.key,"turn":self.turn_info(status)}))?;
        self.status_changed(&[])
    }

    fn item(&self, mut item: Value) -> io::Result<Value> {
        let now = millis();
        if item["id"].is_null() {
            item["id"] = json!(id());
        }
        item["startedAtMs"] = json!(now);
        item["completedAtMs"] = Value::Null;
        notify("item/started", json!({"item":item,"threadId":self.key,"turnId":self.turn,"startedAtMs":now}))?;
        Ok(item)
    }
    fn completed(&self, turn: &str, mut item: Value) -> Value {
        let now = millis();
        item["completedAtMs"] = json!(now);
        let tokens = item["text"].as_str().map(|t| t.split_whitespace().count());
        json!({"method":"item/completed","params":{"item":item,"threadId":self.key,"turnId":turn,"contentTokenCount":tokens,"completedAtMs":now},"emittedAtMs":now})
    }
    fn pair(&self, item: Value) -> io::Result<()> {
        send(self.completed(&self.turn, self.item(item)?))
    }
    fn user(&self, p: &Value) -> io::Result<()> {
        self.pair(json!({"type":"userMessage","clientId":p["clientUserMessageId"],"content":p["input"]}))
    }
    fn message(&self, phase: &str) -> io::Result<Value> {
        self.item(json!({"type":"agentMessage","moderation":null,"id":format!("msg_{}",id()),"text":"","phase":phase,"memoryCitation":null,"delivery":null,"questions":null}))
    }
    fn piece(&self, item: &Value, text: &str) -> io::Result<()> {
        notify("item/agentMessage/delta", json!({"threadId":self.key,"turnId":self.turn,"itemId":item["id"],"delta":text}))
    }
    fn delta(&self, text: &str) -> io::Result<()> {
        if let Some((item, _)) = &self.slow {
            self.piece(item, text)?;
        }
        Ok(())
    }
    fn text(&self, text: &str, phase: &str) -> io::Result<()> {
        let mut item = self.message(phase)?;
        for chunk in chunks(text) {
            self.piece(&item, chunk)?;
        }
        item["text"] = json!(text);
        remember(&history(&self.key), record(json!({"type":"agent_message","message":text})))?;
        send(self.completed(&self.turn, item))
    }
    fn answer(&mut self, text: &str) -> io::Result<()> {
        self.text(text, "final_answer")?;
        self.end("completed")
    }
}

impl Chat {
    fn command(&self, command: &str) -> io::Result<Value> {
        self.item(json!({"type":"commandExecution","id":format!("exec-{}",id()),"pluginId":null,"scriptPath":null,"command":command,"cwd":self.settings["cwd"],"processId":null,"source":"agent","status":"inProgress",
        "commandActions":[{"type":"unknown","command":command}],"aggregatedOutput":null,"exitCode":null,"durationMs":null}))
    }
    fn output(&self, turn: &str, mut item: Value, allowed: bool) -> io::Result<()> {
        if allowed {
            for text in [OUTPUT, "\r\n"] {
                notify("item/commandExecution/outputDelta", json!({"threadId":self.key,"turnId":turn,"itemId":item["id"],"delta":text}))?;
            }
            item["status"] = json!("completed");
            item["exitCode"] = json!(0);
            item["durationMs"] = json!(1);
            item["source"] = json!("unifiedExecStartup");
            item["processId"] = json!("99");
            item["aggregatedOutput"] = json!(format!("{OUTPUT}\r\n"));
        } else {
            item["status"] = json!("declined");
        }
        send(self.completed(turn, item))
    }
    fn ask(&mut self, serial: u64, question: bool, example: &str) -> io::Result<()> {
        let item = if question { json!({"id":id()}) } else { self.command(COMMAND)? };
        self.status_changed(&[if question { "waitingOnUserInput" } else { "waitingOnApproval" }])?;
        let (method, params) = if question {
            let fields = match example {
                "uac" => {
                    json!({"id":"access","header":"Windows","question":"Windows отказала в доступе к 96 файлам (149 МиБ). Запросить повышение прав?","isOther":true,"isSecret":false,"options":[{"label":"Да, готов подтвердить UAC","description":"Дождаться запроса Windows."},{"label":"Нет, оставь защищённые файлы","description":"Пропустить недоступные файлы."}]})
                }
                "free" => json!({"id":"comment","header":"Notes","question":"Any additional details?","isOther":false,"isSecret":false,"options":null}),
                _ => json!({"id":"language","header":"Language","question":QUESTION,"isOther":true,"isSecret":false,"options":options()}),
            };
            ("item/tool/requestUserInput", json!({"threadId":self.key,"turnId":self.turn,"itemId":item["id"],"questions":[fields],"isBlocking":true,"autoResolutionMs":null}))
        } else {
            (
                "item/commandExecution/requestApproval",
                json!({"kind":"command","threadId":self.key,"turnId":self.turn,"itemId":item["id"],"startedAtMs":item["startedAtMs"],"environmentId":"local","command":COMMAND,"cwd":self.settings["cwd"],"commandActions":item["commandActions"],
            "proposedExecpolicyAmendment":["git","--version"],"availableDecisions":["accept","acceptForSession",{"acceptWithExecpolicyAmendment":{"execpolicy_amendment":["git","--version"]}},"decline","cancel"]}),
            )
        };
        send(json!({"method":method,"id":serial,"params":params}))?;
        self.ask = Some(Ask { id: serial, item, question });
        Ok(())
    }
    fn respond(&mut self, result: &Value) -> io::Result<()> {
        let Some(ask) = self.ask.take() else { return Ok(()) };
        notify("serverRequest/resolved", json!({"threadId":self.key,"requestId":ask.id}))?;
        self.status_changed(&[])?;
        if ask.question {
            if result["decision"] == "cancel" {
                return self.end("interrupted");
            }
            return self.answer(&format!("Answered: {}", result["answers"]));
        }
        let decision = &result["decision"];
        let accepted = decision == "accept" || decision == "acceptForSession" || decision.get("acceptWithExecpolicyAmendment").is_some();
        self.output(&self.turn, ask.item, accepted)?;
        if decision == "cancel" {
            self.end("interrupted")
        } else {
            self.answer(if accepted { "approved" } else { "denied" })
        }
    }
    fn interrupt(&mut self) -> io::Result<()> {
        self.demo = None;
        self.burst = std::iter::repeat_n(Step::Tool, 0);
        if self.ask.is_some() {
            return self.respond(&json!({"decision":"cancel"}));
        }
        if let Some((mut item, slow)) = self.slow.take() {
            item["text"] = slow.text.into();
            send(self.completed(&self.turn, item))?;
        }
        self.end("interrupted")
    }
    fn edit(&self) -> io::Result<()> {
        let path = std::path::Path::new(self.settings["cwd"].as_str().unwrap_or_default()).join("sample.txt");
        let mut item = self.item(json!({"type":"fileChange","id":format!("exec-{}",id()),"changes":[{"path":path,"kind":{"type":"update","move_path":null},"diff":DIFF}],"status":"inProgress"}))?;
        item["status"] = json!("completed");
        send(self.completed(&self.turn, item))?;
        notify("turn/diff/updated", json!({"threadId":self.key,"turnId":self.turn,"diff":format!("diff --git a/sample.txt b/sample.txt\n--- a/sample.txt\n+++ b/sample.txt\n{DIFF}")}))
    }
    fn compact(&mut self) -> io::Result<()> {
        self.pair(json!({"type":"contextCompaction"}))?;
        self.end("completed")
    }
    fn usage(&self, limits: &Value) -> io::Result<()> {
        let tokens = json!({"totalTokens":15,"inputTokens":10,"cachedInputTokens":0,"cacheWriteInputTokens":0,"outputTokens":5,"reasoningOutputTokens":0});
        notify("thread/tokenUsage/updated", json!({"threadId":self.key,"turnId":self.turn,"tokenUsage":{"total":tokens,"last":tokens,"modelContextWindow":258400}}))?;
        notify("account/rateLimits/updated", json!({"rateLimits":limits}))
    }
    fn prompt(&mut self, op: &str, arg: &str, input: &str, limits: &Value) -> io::Result<()> {
        match op {
            "report-settings" => self.answer(&format!("effort {} tier {}", self.settings["effort"].as_str().unwrap_or("unset"), self.settings["serviceTier"].as_str().unwrap_or("unset"))),
            "text" => self.answer(arg),
            "question-stack" => {
                let mut first = self.message("commentary")?;
                first["text"] = json!("Which release policy should we use?");
                first["delivery"] = json!("async");
                first["questions"] = json!([{"title":"Which release policy should we use?", "options":["Stable releases only","Include preview builds","Other"]}]);
                send(self.completed(&self.turn, first.clone()))?;
                send(self.completed(&self.turn, first))?;
                self.text("Checking for updates.", "commentary")?;
                self.output(&self.turn, self.command(COMMAND)?, true)?;
                self.text("Which language should we use?\n\n- English\n- Italian", "commentary")?;
                self.answer("The update check is complete.")
            }
            "async-question" => {
                let mut item = self.message("final_answer")?;
                item["delivery"] = json!("async");
                item["text"] = json!("Choose a language for the report.");
                item["questions"] = json!([{"title":"Which language?", "options":["English","Italian"]}]);
                send(self.completed(&self.turn, item))?;
                self.end("completed")
            }
            "mixed" => {
                self.text("Checking the project.", "commentary")?;
                self.output(&self.turn, self.command(COMMAND)?, true)?;
                self.usage(limits)?;
                self.edit()?;
                self.answer(MIXED)
            }
            "late" => {
                self.late = Some((self.turn.clone(), self.command(COMMAND)?));
                self.answer("started")
            }
            "slow" | "stream" | "burst" | "replay" => {
                self.slow = Some((self.message("final_answer")?, Slow::paced(op, arg)));
                Ok(())
            }
            "stream-images" => {
                let item = self.message("final_answer")?;
                let mut slow = Slow::new("4");
                slow.text.push_str("![First](before.png)\n\n![Second](after.png)\n\n![Repeated](before.png)\n\n");
                self.piece(&item, &slow.text)?;
                self.slow = Some((item, slow));
                Ok(())
            }
            "agents" | "nested" | "tasks" => {
                let n = if op == "nested" { 1 } else { count(arg) };
                if n > 256usize.saturating_sub(self.tasks.len() + self.agents.len()) {
                    self.text("Lab supports 256 concurrent workers", "commentary")?;
                    return self.end("failed");
                }
                for _ in 0..n {
                    if op == "tasks" {
                        self.task()?;
                    } else {
                        self.agent(op == "nested")?;
                    }
                }
                self.answer("started")
            }
            "quota" => {
                self.usage(limits)?;
                self.answer("quota updated")
            }
            "tools" | "flood" => {
                self.burst = burst(op, arg);
                if self.burst.len() == 0 {
                    self.answer("done")
                } else {
                    Ok(())
                }
            }
            "long-line" => {
                let mut item = self.message("commentary")?;
                item["text"] = json!(wire::MARKER);
                wire::long_line(self.completed(&self.turn, item), count(arg))?;
                self.answer("done")
            }
            "edit" => {
                self.edit()?;
                self.answer("edited")
            }
            "activity" => {
                self.text("Checking the two renderings.", "commentary")?;
                self.output(&self.turn, self.command(COMMAND)?, true)?;
                self.pair(json!({"type":"contextCompaction"}))?;
                for name in ["before.png", "after.png"] {
                    self.pair(json!({"type":"imageView","path":name}))?;
                }
                self.text("The second rendering uses the updated scale.", "commentary")?;
                self.edit()?;
                for _ in 0..3 {
                    self.output(&self.turn, self.command(COMMAND)?, true)?;
                }
                self.answer("Both renderings checked.")
            }
            "command-demo" => {
                let item = self.command(r#"pwsh -NoProfile -Command "wsl.exe -d Ubuntu --exec bash -lc 'cargo test && git status | tee log'""#)?;
                notify("item/commandExecution/outputDelta", json!({"threadId":self.key,"turnId":self.turn,"itemId":item["id"],"delta":"running tests\n"}))?;
                self.demo = Some(item);
                Ok(())
            }
            "image" => {
                self.pair(json!({"type":"imageGeneration","status":"completed","revisedPrompt":null,"failure":null,"generationId":id(),"result":PNG}))?;
                self.answer("image")
            }
            "plan" => {
                notify("turn/plan/updated", json!({"threadId":self.key,"turnId":self.turn,"explanation":null,"plan":[{"step":"Read sample.txt","status":"completed"},{"step":"Replace beta with gamma","status":"inProgress"},{"step":"Run tests","status":"pending"}]}))?;
                self.pair(json!({"type":"plan","text":PLAN}))?;
                self.end("completed")
            }
            "fail" => self.end("failed"),
            "crash" => std::process::exit(42),
            "ignore-stdin" => {
                self.text("ignoring stdin", "commentary")?;
                ignore()
            }
            "child" => {
                let text = child(&mut self.child)?;
                self.answer(&text)
            }
            "compact" | "/compact" => self.compact(),
            "browser-host" => {
                self.pair(json!({"type":"mcpToolCall","server":"cua_repl","tool":"js","arguments":{"code":"cua.listBrowsers()"},"result":{"isError":true,"content":[{"type":"text","text":"The browser access host is unavailable"}]},"status":"completed"}))?;
                self.text(r#"::browser-complete{title="Обнаружил недоступность браузерного подключения"}"#, "commentary")?;
                self.answer("Подключиться к браузеру не удалось.")
            }
            "browser-probe" => {
                for tool in ["browser_navigate", "browser_snapshot", "browser_type", "browser_click", "browser_take_screenshot"] {
                    let mut content = json!([{"type":"text","text":tool}]);
                    if tool == "browser_take_screenshot" {
                        let path = std::path::Path::new(self.settings["cwd"].as_str().unwrap_or_default()).join("browser-page.png");
                        if let Ok(data) = std::fs::read(path) {
                            content = json!([{"type":"image","mimeType":"image/png","data":STANDARD.encode(data)}]);
                        }
                    }
                    self.pair(json!({"type":"mcpToolCall","server":"syntra_playwright","tool":tool,"status":"completed","result":{"content":content,"isError":false}}))?;
                }
                self.text(r#"::browser-complete{title="Checked the local form"}"#, "commentary")?;
                self.answer("The form returned **Received Syntra**.")
            }
            _ if input.starts_with("Continue the interrupted task from the last confirmed step") => self.answer(super::resumed("codex")?),
            _ => self.answer(input),
        }
    }

    fn task(&mut self) -> io::Result<()> {
        let mut item = self.command("cargo test")?;
        let pid = self.next_pid.to_string();
        self.next_pid += 1;
        item["processId"] = json!(pid);
        item["source"] = json!("unifiedExecStartup");
        let row = json!({"itemId":item["id"],"processId":pid,"command":item["command"],"cwd":item["cwd"],"osPid":null,"cpuPercent":null,"rssKb":null});
        self.tasks.push(Task { row, item, turn: self.turn.clone(), due: Instant::now() + WORK_TIME });
        Ok(())
    }
    fn finish_task(&mut self, index: usize, stopped: bool) -> io::Result<()> {
        let Task { turn, mut item, .. } = self.tasks.remove(index);
        item["status"] = json!(if stopped { "failed" } else { "completed" });
        item["exitCode"] = json!(if stopped { 130 } else { 0 });
        item["durationMs"] = json!(millis().saturating_sub(item["startedAtMs"].as_u64().unwrap_or_default()));
        item["aggregatedOutput"] = json!(if stopped { "stopped" } else { "tests passed" });
        self.wake = true;
        send(self.completed(&turn, item))
    }
    fn activity(&self, key: &str, kind: &str) -> io::Result<()> {
        let now = millis();
        send(self.completed(&self.turn, json!({"type":"subAgentActivity","model":self.settings["model"],"reasoningEffort":self.settings["effort"],"id":id(),"kind":kind,"agentThreadId":key,"agentPath":format!("/{key}"),"startedAtMs":now})))
    }
    fn agent(&mut self, nested: bool) -> io::Result<()> {
        let mut chat = Chat::new(id(), "");
        chat.settings = self.settings.clone();
        chat.parent = Some(self.key.clone());
        chat.session = self.session.clone();
        self.activity(&chat.key, "started")?;
        notify("thread/started", json!({"thread":chat.thread()}))?;
        chat.start(None, &Value::Null)?;
        if nested {
            chat.agent(false)?;
        }
        let due = Instant::now() + if self.parent.is_some() { Duration::from_secs(2) } else { WORK_TIME };
        self.agents.push(Agent { chat, due });
        Ok(())
    }
    fn finish_agent(&mut self, index: usize, stopped: bool) -> io::Result<()> {
        let mut agent = self.agents.remove(index).chat;
        while !agent.agents.is_empty() {
            agent.finish_agent(0, stopped)?;
        }
        if stopped {
            agent.interrupt()?;
        } else {
            agent.answer("Checks passed")?;
        }
        let mut thread = agent.thread();
        thread["turns"] = json!([agent.turn_info(if stopped { "interrupted" } else { "completed" })]);
        self.finished.append(&mut agent.finished);
        self.finished.push_back(thread);
        while self.finished.len() > 256 {
            self.finished.pop_front();
        }
        self.activity(&agent.key, if stopped { "interrupted" } else { "completed" })?;
        self.wake = true;
        Ok(())
    }
    fn tick(&mut self, limits: &Value) -> io::Result<Option<Instant>> {
        let now = Instant::now();
        if let Some((item, slow)) = &mut self.slow {
            if slow.finished(now) {
                item["text"] = std::mem::take(&mut slow.text).into();
                if let Some((item, _)) = self.slow.take() {
                    send(self.completed(&self.turn, item))?;
                }
                self.end("completed")?;
            } else if slow.next <= now {
                let piece = slow.advance();
                self.delta(&piece)?;
            }
        }
        let mut next = None;
        if let Some(step) = self.burst.next() {
            match step {
                Step::Tool => {
                    self.output(&self.turn, self.command(COMMAND)?, true)?;
                    self.usage(limits)?;
                }
                Step::Flood => {
                    let mut item = self.message("commentary")?;
                    for _ in 0..8 {
                        self.piece(&item, &FLOOD[..8192])?;
                    }
                    item["text"] = json!(FLOOD.as_str());
                    send(self.completed(&self.turn, item))?;
                }
            }
            if self.burst.len() != 0 {
                next = Some(now);
            } else {
                self.answer("done")?;
            }
        }
        for agent in &mut self.agents {
            if let Some(at) = agent.chat.tick(limits)? {
                next = Some(next.map_or(at, |n: Instant| n.min(at)));
            }
        }
        while let Some(i) = self.agents.iter().position(|a| a.due <= now) {
            self.finish_agent(i, false)?;
        }
        while let Some(i) = self.tasks.iter().position(|a| a.due <= now) {
            self.finish_task(i, false)?;
        }
        if self.wake && !self.active {
            self.wake = false;
            self.start(None, &Value::Null)?;
            self.answer("Background work finished")?;
        }
        Ok(self.slow.iter().map(|(_, s)| s.next).chain(self.tasks.iter().map(|t| t.due)).chain(self.agents.iter().map(|a| a.due)).chain(next).min())
    }
}
