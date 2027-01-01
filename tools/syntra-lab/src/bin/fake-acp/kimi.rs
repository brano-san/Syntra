use super::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SIGN_IN: &str = "https://www.kimi.ai/code/authorize_device?user_code=SYNT-2027";

fn folder() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).ok_or(io::ErrorKind::NotFound)?;
    let path = PathBuf::from(home).join("kimi-lab");
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn record(text: &str) -> io::Result<()> {
    writeln!(std::fs::OpenOptions::new().create(true).append(true).open(folder()?.join("calls"))?, "{text}")
}

pub(super) fn run(args: &[String]) -> io::Result<()> {
    let signed = folder()?.join("signed-in");
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--version"] => println!("2.12.0"),
        ["login"] => {
            record("login")?;
            eprintln!("Opening browser for Kimi device login: {SIGN_IN}");
            eprintln!("If the browser did not open, paste the URL above and enter code: SYNT-2027");
            eprintln!("Code expires in 1800s.\nWaiting for authorization to complete\u{2026}");
            let until = Instant::now() + Duration::from_secs(60);
            while !folder()?.join("approve").exists() {
                if folder()?.join("deny").exists() || Instant::now() > until {
                    eprintln!("Login cancelled: Authorization denied by the user.");
                    std::process::exit(1);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            std::fs::write(signed, [])?;
            record("signed in")?;
        }
        ["provider", "list"] => {
            if signed.exists() {
                println!("managed:kimi-code  type=kimi  models=2  source=oauth");
            }
            println!("\nDefault model: kimi-code/fixture");
        }
        ["acp"] => return Agent { signed: signed.exists(), chats: HashMap::new(), asked: HashMap::new(), serial: 0, calls: 0 }.serve(),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    Ok(())
}

struct Chat {
    model: String,
    thinking: String,
    mode: String,
    turns: u32,
    running: Option<Value>,
}

enum Asked {
    Approval { chat: String, tool: String },
    Question { chat: String },
}

struct Agent {
    signed: bool,
    chats: HashMap<String, Chat>,
    asked: HashMap<u64, Asked>,
    serial: u64,
    calls: u64,
}

fn send(mut value: Value) -> io::Result<()> {
    value["jsonrpc"] = json!("2.0");
    let mut output = io::stdout().lock();
    writeln!(output, "{value}")?;
    output.flush()
}

fn reply(id: &Value, result: Value) -> io::Result<()> {
    send(json!({"id":id,"result":result}))
}

fn refuse(id: &Value, code: i64, message: &str) -> io::Result<()> {
    send(json!({"id":id,"error":{"code":code,"message":message}}))
}

fn update(chat: &str, update: Value) -> io::Result<()> {
    send(json!({"method":"session/update","params":{"sessionId":chat,"update":update}}))
}

fn select(id: &str, category: &str, current: &str, options: &[(&str, &str)]) -> Value {
    let options: Vec<_> = options.iter().map(|(value, name)| json!({"value":value,"name":name})).collect();
    json!({"type":"select","id":id,"name":category,"category":category,"currentValue":current,"options":options})
}

impl Chat {
    fn new() -> Self {
        Self { model: "kimi-code/fixture".into(), thinking: "high".into(), mode: "default".into(), turns: 0, running: None }
    }

    fn options(&self) -> Value {
        json!([
            select("model", "model", &self.model, &[("kimi-code/fixture", "Kimi Fixture"), ("kimi-code/fixture-fast", "Kimi Fixture Fast"), ("elsewhere/model", "Other Model")]),
            select("thinking", "thought_level", &self.thinking, &[("off", "Thinking Off"), ("low", "Thinking Low"), ("high", "Thinking High")]),
            select("mode", "mode", &self.mode, &[("default", "Default"), ("plan", "Plan"), ("auto", "Auto"), ("yolo", "YOLO")]),
        ])
    }
}

impl Agent {
    fn serve(mut self) -> io::Result<()> {
        record("acp")?;
        for line in io::stdin().lock().lines() {
            let frame: Value = serde_json::from_str(&line?)?;
            let (id, params) = (&frame["id"], &frame["params"]);
            let chat = params["sessionId"].as_str().unwrap_or_default().to_owned();
            let Some(method) = frame["method"].as_str() else {
                self.answered(&frame)?;
                continue;
            };
            record(method)?;
            match method {
                "initialize" => reply(
                    id,
                    json!({"protocolVersion":1,"agentInfo":{"name":"Kimi Code CLI","version":"2.12.0"},"authMethods":[{"id":"login","type":"terminal","name":"Login with Kimi account"}],"_meta":{"steering":{"supported":true}},
                        "agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":false,"embeddedContext":true},"sessionCapabilities":{"list":{},"resume":{},"close":{},"delete":{},"fork":{},"additionalDirectories":{}},"auth":{"logout":{}}}}),
                )?,
                "logout" => {
                    let _ = std::fs::remove_file(folder()?.join("signed-in"));
                    self.signed = false;
                    reply(id, json!({}))?;
                }
                "session/new" | "session/resume" | "session/fork" if !self.signed => refuse(id, -32000, "Authentication required")?,
                "session/new" | "session/resume" | "session/fork" => self.open(id, method, params)?,
                "session/delete" | "session/close" => {
                    self.chats.remove(&chat);
                    reply(id, json!({}))?;
                }
                "session/set_config_option" => {
                    let Some(open) = self.chats.get_mut(&chat) else { return Err(io::ErrorKind::InvalidInput.into()) };
                    let value = params["value"].as_str().unwrap_or_default().to_owned();
                    match params["configId"].as_str() {
                        Some("model") => open.model = value,
                        Some("thinking") => open.thinking = value,
                        Some("mode") => open.mode = value,
                        _ => return Err(io::ErrorKind::InvalidInput.into()),
                    }
                    reply(id, json!({"configOptions":open.options()}))?;
                }
                "session/prompt" => self.prompt(id, &chat, params["prompt"][0]["text"].as_str().unwrap_or_default())?,
                "_session/steering" => {
                    let running = self.chats.get_mut(&chat).and_then(|open| open.running.take());
                    let Some(rpc) = running else {
                        reply(id, json!({"outcome":"promptRequired","reason":"noRunningTurn"}))?;
                        continue;
                    };
                    reply(id, json!({"outcome":"injected"}))?;
                    let text = params["prompt"][0]["text"].as_str().unwrap_or_default();
                    self.finish(&rpc, &chat, &format!("Steered with {text}"))?;
                }
                "session/cancel" => {
                    self.asked.retain(|_, asked| !matches!(asked, Asked::Approval { chat: owner, .. } | Asked::Question { chat: owner } if *owner == chat));
                    if let Some(rpc) = self.chats.get_mut(&chat).and_then(|open| open.running.take()) {
                        reply(&rpc, json!({"stopReason":"cancelled"}))?;
                    }
                }
                _ => refuse(id, -32601, "Method not found")?,
            }
        }
        Ok(())
    }

    fn open(&mut self, id: &Value, method: &str, params: &Value) -> io::Result<()> {
        if !std::path::Path::new(params["cwd"].as_str().unwrap_or_default()).is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let saved = params["sessionId"].as_str().unwrap_or_default();
        if method != "session/new" && !saved.starts_with("session_lab-") {
            return refuse(id, -32002, "Resource not found: session");
        }
        self.serial += 1;
        let key = if method == "session/resume" { saved.to_owned() } else { format!("session_lab-{}-{}", std::process::id(), self.serial) };
        let chat = Chat::new();
        let mut result = json!({"configOptions":chat.options()});
        if method != "session/resume" {
            result["sessionId"] = json!(key);
        }
        self.chats.insert(key.clone(), chat);
        reply(id, result)?;
        update(
            &key,
            json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"compact","description":"Compact the conversation","input":{"hint":"<optional instructions>"}},{"name":"undo","description":"Take back your last messages","input":{"hint":"<optional number of messages>"}},{"name":"status","description":"Show current session status"},{"name":"skill:greet","description":"Greet someone"}]}),
        )
    }

    fn say(&self, chat: &str, text: &str) -> io::Result<()> {
        let turn = self.chats.get(chat).map_or(0, |open| open.turns);
        update(chat, json!({"sessionUpdate":"agent_message_chunk","messageId":format!("msg_{turn}_1"),"content":{"type":"text","text":text}}))
    }

    fn finish(&mut self, rpc: &Value, chat: &str, text: &str) -> io::Result<()> {
        self.say(chat, text)?;
        update(chat, json!({"sessionUpdate":"usage_update","used":14288,"size":262144}))?;
        reply(rpc, json!({"stopReason":"end_turn"}))?;
        self.journal(chat)
    }

    fn journal(&self, chat: &str) -> io::Result<()> {
        let Some(home) = std::env::var_os("KIMI_CODE_HOME") else { return Ok(()) };
        let folder = PathBuf::from(home).join("sessions/wd_lab").join(chat).join("agents/main");
        std::fs::create_dir_all(&folder)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64);
        let turn = self.chats.get(chat).map_or(0, |open| open.turns);
        let step = format!("{}-{now}-{turn}", std::process::id());
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("wire.jsonl"))?;
        for line in [
            json!({"type":"turn.prompt","time":now,"input":[],"origin":{"kind":"user"},"turnId":turn}),
            json!({"type":"context.append_loop_event","time":now,"event":{"type":"step.end","uuid":step,"finishReason":"end_turn","usage":{"inputOther":100,"inputCacheRead":900,"inputCacheCreation":0,"output":7}}}),
            json!({"type":"turn.ended","time":now,"turnId":turn,"reason":"completed","continuation":"none"}),
        ] {
            writeln!(file, "{line}")?;
        }
        Ok(())
    }

    fn prompt(&mut self, rpc: &Value, chat: &str, text: &str) -> io::Result<()> {
        let Some(open) = self.chats.get_mut(chat) else { return refuse(rpc, -32002, "Resource not found: session") };
        if open.running.is_some() {
            return send(json!({"id":rpc,"error":{"code":-32600,"message":"Invalid request: another turn is already in progress","data":{"code":"turn.agent_busy"}}}));
        }
        open.turns += 1;
        let turn = open.turns;
        let tool = format!("{turn}:call_{turn}");
        match text {
            "approve" => {
                open.running = Some(rpc.clone());
                let raw = json!({"command":"echo approved"});
                update(chat, json!({"sessionUpdate":"tool_call","toolCallId":tool,"title":"Bash","kind":"execute","status":"pending","rawInput":raw}))?;
                let request = self.ask(Asked::Approval { chat: chat.into(), tool: tool.clone() });
                let options = json!([{"optionId":"approve_once","name":"Approve once","kind":"allow_once"},{"optionId":"approve_always","name":"Approve for this session","kind":"allow_always"},{"optionId":"reject","name":"Reject","kind":"reject_once"}]);
                let content = json!([{"type":"content","content":{"type":"text","text":"echo approved"}},{"type":"content","content":{"type":"text","text":"Requesting approval to Running: echo approved"}}]);
                send(json!({"id":request,"method":"session/request_permission","params":{"sessionId":chat,"options":options,"toolCall":{"toolCallId":tool,"title":"Bash","kind":"execute","content":content,"rawInput":raw}}}))
            }
            "ask" => {
                open.running = Some(rpc.clone());
                update(chat, json!({"sessionUpdate":"tool_call","toolCallId":tool,"title":"AskUserQuestion","kind":"other","status":"in_progress","rawInput":{}}))?;
                let request = self.ask(Asked::Question { chat: chat.into() });
                let choices = json!([{"const":"Oranges","title":"Oranges","description":"Citrus"},{"const":"Apples","title":"Apples","description":"Pome"}]);
                let schema = json!({"type":"object","properties":{"q0":{"type":"string","title":"Fruit","oneOf":choices},"q0_other":{"type":"string","title":"Other","description":"Type your own answer instead of choosing an option."}}});
                send(json!({"id":request,"method":"elicitation/create","params":{"sessionId":chat,"toolCallId":tool,"mode":"form","message":"Which fruit?","requestedSchema":schema}}))
            }
            "long" => {
                open.running = Some(rpc.clone());
                self.say(chat, "Working on it. ")
            }
            "limit" => send(json!({"id":rpc,"error":{"code":-32603,"message":"You exceeded your current quota, please check your plan","data":{"code":"provider.api_error"}}})),
            "crash" => std::process::exit(7),
            _ => self.finish(rpc, chat, &format!("Verified {text}")),
        }
    }

    fn ask(&mut self, asked: Asked) -> u64 {
        let id = self.calls;
        self.calls += 1;
        self.asked.insert(id, asked);
        id
    }

    fn answered(&mut self, frame: &Value) -> io::Result<()> {
        let Some(asked) = frame["id"].as_u64().and_then(|id| self.asked.remove(&id)) else { return Ok(()) };
        let (Asked::Approval { chat, .. } | Asked::Question { chat }) = &asked;
        let chat = chat.clone();
        let Some(rpc) = self.chats.get_mut(&chat).and_then(|open| open.running.take()) else { return Ok(()) };
        let text = match asked {
            Asked::Approval { tool, .. } => {
                let choice = frame["result"]["outcome"]["optionId"].as_str().unwrap_or("none").to_owned();
                let allowed = choice.starts_with("approve");
                update(&chat, json!({"sessionUpdate":"tool_call_update","toolCallId":tool,"status":if allowed { "completed" } else { "failed" },"rawOutput":if allowed { "approved" } else { "Rejected" }}))?;
                format!("Decision {choice}")
            }
            Asked::Question { .. } => format!("Chosen {}", frame["result"]["content"]["q0"].as_str().unwrap_or("nothing")),
        };
        self.finish(&rpc, &chat, &text)
    }
}
