use super::*;

pub(super) fn run(args: &[String]) -> io::Result<()> {
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--version"] => println!("1.6.7"),
        ["--help"] => eprintln!("Usage: agy [flags]\nCommands: acp login models usage"),
        ["acp", "--help"] => eprintln!("Usage: agy acp [flags]\n    --process-per-session  Enable workers"),
        ["login", "--help"] => eprintln!("Usage: agy login [flags]\n    --status  Check authentication"),
        ["login", "--status"] => println!("Signed in as test@example.invalid (Google OAuth)."),
        ["models"] => println!("gemini-fixture-low\tGemini Fixture (Low)\ngemini-fixture-high\tGemini Fixture (High)"),
        ["usage", "--help"] => eprintln!("Usage: agy usage [flags]\n    --json    Shorthand for --output-format json"),
        ["usage", "--json"] => {
            let bucket = json!({"id":"gemini-5h","name":"Five Hour Limit","window":"5h","remaining_fraction":0.75,"reset_time":"2027-01-02T03:04:05Z"});
            println!("{}", json!({"status":"SUCCESS","num_turns":0,"command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[bucket]}]}}}));
        }
        ["acp"] | ["acp", "--process-per-session"] => return Session::new().serve(),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    Ok(())
}

struct Session {
    id: String,
    resumed: bool,
    serial: u32,
    options: Value,
    pending: Option<Pending>,
}

enum Pending {
    Edit { rpc: Value, approve: bool, tool: Value },
    Long(Value),
}

fn send(mut value: Value) -> io::Result<()> {
    value["jsonrpc"] = json!("2.0");
    let mut output = io::stdout().lock();
    let line = value.to_string();
    let bytes = line.as_bytes();
    if let Some(i) = bytes.iter().position(|b| *b >= 128) {
        output.write_all(&bytes[..=i])?;
        output.flush()?;
        output.write_all(&bytes[i + 1..])?;
    } else {
        output.write_all(bytes)?;
    }
    output.write_all(b"\n")?;
    output.flush()
}

fn reply(id: &Value, result: Value) -> io::Result<()> {
    send(json!({"id":id,"result":result}))
}

impl Session {
    fn new() -> Self {
        let options = json!([
            {"id":"model","type":"select","category":"model","currentValue":"gemini-fixture-low","options":[{"value":"gemini-fixture-low","name":"Gemini Fixture (Low)"},{"value":"gemini-fixture-high","name":"Gemini Fixture (High)"}]},
            {"id":"thought_level","type":"select","category":"thought_level","currentValue":"low","options":[{"value":"low","name":"Low"},{"value":"high","name":"High"}]},
            {"id":"mode","category":"mode","type":"select","currentValue":"default","options":[{"value":"default","name":"Default"},{"value":"accept-edits","name":"Accept edits"},{"value":"auto","name":"Auto"},{"value":"plan","name":"Plan"}]}
        ]);
        Self { id: String::new(), resumed: false, serial: 0, options, pending: None }
    }

    fn update(&self, update: Value) -> io::Result<()> {
        send(json!({"method":"session/update","params":{"sessionId":self.id,"update":update}}))
    }

    fn text(&self, text: &str) -> io::Result<()> {
        self.update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}))
    }

    fn finish(&self, rpc: &Value, text: &str) -> io::Result<()> {
        self.text(text)?;
        self.update(json!({"sessionUpdate":"usage_update","used":100,"size":4000}))?;
        reply(rpc, json!({"stopReason":"end_turn","usage":{"inputTokens":7,"outputTokens":5,"totalTokens":12}}))
    }

    fn tool(&self) -> String {
        format!("tool-{}", self.serial)
    }

    fn serve(&mut self) -> io::Result<()> {
        for line in io::stdin().lock().lines() {
            let frame: Value = serde_json::from_str(&line?)?;
            let id = &frame["id"];
            let params = &frame["params"];
            match frame["method"].as_str() {
                Some("initialize") => {
                    let result: Value = serde_json::from_str(include_str!("../../../../../crates/syntra-providers/src/acp/antigravity/initialize.json"))?;
                    reply(id, result)?;
                }
                Some("authenticate") if params["methodId"] == "oauth-personal" => reply(id, json!({}))?,
                Some("session/list") => reply(id, json!({"sessions":[]}))?,
                Some("session/new" | "session/resume" | "session/load" | "session/fork") => {
                    if !std::path::Path::new(params["cwd"].as_str().unwrap_or_default()).is_absolute() || !self.id.is_empty() {
                        return Err(io::ErrorKind::InvalidInput.into());
                    }
                    self.resumed = matches!(frame["method"].as_str(), Some("session/resume" | "session/load"));
                    if self.resumed {
                        let Some(saved) = params["sessionId"].as_str().filter(|s| s.starts_with("agy-lab-")) else {
                            send(json!({"id":id,"error":{"code":-32002,"message":"Session not found"}}))?;
                            continue;
                        };
                        self.id = saved.into();
                    } else {
                        self.id = format!("agy-lab-{}", std::process::id());
                    }
                    self.update(json!({"sessionUpdate":"available_commands_update","availableCommands":[{"name":"usage"},{"name":"compact"},{"name":"review"},{"name":"logout"}]}))?;
                    reply(id, json!({"sessionId":self.id,"configOptions":self.options}))?;
                }
                Some(_) if params["sessionId"] != self.id || self.id.is_empty() => return Err(io::ErrorKind::InvalidInput.into()),
                Some("session/set_config_option") => {
                    let Some(option) = self.options.as_array_mut().and_then(|options| options.iter_mut().find(|c| c["id"] == params["configId"])) else { return Err(io::ErrorKind::InvalidInput.into()) };
                    if !option["options"].as_array().is_some_and(|choices| choices.iter().any(|c| c["value"] == params["value"])) {
                        return Err(io::ErrorKind::InvalidInput.into());
                    }
                    option["currentValue"] = params["value"].clone();
                    reply(id, json!({"configOptions":self.options}))?;
                }
                Some("session/prompt") => self.prompt(id, params["prompt"][0]["text"].as_str().unwrap_or_default())?,
                Some("session/close") if self.pending.is_none() => {
                    reply(id, json!({}))?;
                    self.id.clear();
                }
                Some("session/cancel") => {
                    if let Some(Pending::Long(rpc) | Pending::Edit { rpc, .. }) = self.pending.take() {
                        reply(&rpc, json!({"stopReason":"cancelled"}))?;
                    }
                }
                None if id == &json!(self.tool()) => {
                    let Some(Pending::Edit { rpc, approve, mut tool }) = self.pending.take() else { continue };
                    let decision = &frame["result"]["outcome"]["optionId"];
                    let allowed = decision == "yes";
                    if (decision != "no" && !allowed) || allowed != approve {
                        return Err(io::ErrorKind::PermissionDenied.into());
                    }
                    tool["sessionUpdate"] = json!("tool_call_update");
                    tool["status"] = json!(if allowed { "completed" } else { "failed" });
                    self.update(tool)?;
                    self.finish(&rpc, if allowed { "Edit approved" } else { "Edit denied" })?;
                }
                _ => return Err(io::ErrorKind::InvalidInput.into()),
            }
        }
        Ok(())
    }

    fn prompt(&mut self, id: &Value, text: &str) -> io::Result<()> {
        if let Some(pending) = self.pending.take() {
            let Pending::Long(rpc) = pending else { return Err(io::ErrorKind::InvalidInput.into()) };
            if text != "clarify" {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            reply(id, json!({"stopReason":"end_turn"}))?;
            self.update(json!({"sessionUpdate":"tool_call_update","toolCallId":self.tool(),"status":"completed","rawOutput":{"stdout":"done","exitCode":0}}))?;
            return self.finish(&rpc, "Steered once");
        }
        self.serial += 1;
        match text {
            "deny edit" | "approve edit" => {
                let tool = json!({"toolCallId":self.tool(),"kind":"edit","title":"Edit sample.txt","rawInput":{"path":"sample.txt"},"content":[{"type":"diff","path":"sample.txt","oldText":"before\n","newText":"after\n"}]});
                self.pending = Some(Pending::Edit { rpc: id.clone(), approve: text == "approve edit", tool: tool.clone() });
                send(json!({"id":self.tool(),"method":"session/request_permission","params":{"sessionId":self.id,"toolCall":tool,"options":[{"optionId":"yes","kind":"allow_once","name":"Allow once"},{"optionId":"no","kind":"reject_once","name":"Deny once"}]}}))
            }
            "long" => {
                self.pending = Some(Pending::Long(id.clone()));
                self.update(json!({"sessionUpdate":"tool_call","toolCallId":self.tool(),"kind":"execute","title":"Inspect workspace","rawInput":{"command":"echo preview"},"status":"in_progress"}))
            }
            "large" => {
                self.update(json!({"sessionUpdate":"tool_call","toolCallId":self.tool(),"kind":"execute","title":"Inspect workspace","rawInput":{"command":"echo preview"},"rawOutput":{"stdout":"x".repeat(512<<10),"exitCode":0},"status":"completed"}))?;
                self.finish(id, "Large result")
            }
            _ if self.resumed => self.finish(id, &format!("Resumed {} {text}", self.id)),
            _ => self.finish(id, &format!("Verified {text}")),
        }
    }
}
