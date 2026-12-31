use super::*;

struct Worker {
    entry: Value,
    tool: String,
    due: Instant,
    parent: Option<String>,
}

struct Ask {
    request: String,
    tool: String,
    name: &'static str,
    input: Value,
    message: String,
}

pub struct Claude {
    templates: Value,
    session: String,
    cwd: String,
    model: String,
    mode: String,
    isolated: bool,
    allow_full: bool,
    replay: bool,
    prompt_suggestions: bool,
    index: usize,
    messages: Vec<String>,
    block: usize,
    burst: Burst,
    denials: Vec<Value>,
    workers: Vec<Worker>,
    wake: Vec<Value>,
    origin: Option<Value>,
    prompt_uuid: Option<String>,
    slow: Option<Slow>,
    ask: Option<Ask>,
    check_next_tool: bool,
    late: Option<String>,
    limits: [u32; 2],
    resets: [u64; 2],
    child: Option<Sleeper>,
}

pub(super) fn iso(ms: u64) -> String {
    let seconds = ms / 1000;
    let days = seconds / 86400 + 719468;
    let era = days / 146097;
    let day = days % 146097;
    let year = (day - day / 1460 + day / 36524 - day / 146096) / 365;
    let ordinal = day - (365 * year + year / 4 - year / 100);
    let march = (5 * ordinal + 2) / 153;
    let d = ordinal - (153 * march + 2) / 5 + 1;
    let m = (march + 2) % 12 + 1;
    let y = year + era * 400 + u64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", seconds / 3600 % 24, seconds / 60 % 60, seconds % 60, ms % 1000)
}
fn now() -> String {
    iso(millis())
}
fn success(request: &Value, response: Value) -> io::Result<()> {
    send(json!({"type":"control_response","response":{"subtype":"success","request_id":request,"response":response}}))
}

impl Claude {
    pub fn new(args: &[&str]) -> io::Result<Self> {
        let option = |name| args.windows(2).find(|p| p[0] == name).map(|p| p[1].to_owned());
        let resume = if args.contains(&"--fork-session") { None } else { option("--resume") };
        let sec = millis() / 1000;
        Ok(Self {
            templates: serde_json::from_str(include_str!("claude.json"))?,
            session: option("--session-id").or(resume).unwrap_or_else(id),
            cwd: std::env::current_dir()?.display().to_string(),
            model: option("--model").unwrap_or_else(|| "claude-haiku-5-5".into()),
            mode: option("--permission-mode").unwrap_or_else(|| "default".into()),
            isolated: option("--tools").as_deref() == Some("") && args.contains(&"--strict-mcp-config") && args.contains(&"--disable-slash-commands") && args.contains(&"--no-session-persistence"),
            allow_full: args.contains(&"--allow-dangerously-skip-permissions") || option("--permission-mode").as_deref() == Some("bypassPermissions"),
            replay: args.contains(&"--replay-user-messages"),
            prompt_suggestions: false,
            index: 0,
            messages: vec![],
            block: 0,
            burst: std::iter::repeat_n(Step::Tool, 0),
            denials: vec![],
            workers: vec![],
            wake: vec![],
            origin: None,
            prompt_uuid: None,
            slow: None,
            ask: None,
            check_next_tool: false,
            late: None,
            limits: [11, 21],
            resets: [sec + 18000, sec + 604800],
            child: None,
        })
    }

    fn initialize(&self, request: &Value) -> io::Result<()> {
        let mut init = self.templates["init"].clone();
        if std::env::current_exe()?.with_file_name(".syntra-lab-claude-api-billing").try_exists()? {
            init["account"]["apiKeySource"] = json!("ANTHROPIC_API_KEY");
        }
        init["current_permission_mode"] = json!(self.mode);
        init["remote_control_available"] = json!(true);
        init["remote_control_auto_enable"] = json!(false);
        init["pid"] = json!(std::process::id());
        init["models"] = json!([{"value":self.model,"resolvedModel":self.model,"displayName":self.model,"description":"Lab","supportsEffort":true,"supportedEffortLevels":["low","medium","high"],"supportsAdaptiveThinking":true,"supportsFastMode":false,"supportsAutoMode":true,"supportsThinkingOff":true}]);
        send(json!({"type":"control_response","response":{"subtype":"success","request_id":request,"response":init,"pending_permission_requests":[],"pending_user_dialog_requests":[]}}))
    }

    fn system(&self, mut value: Value) -> io::Result<()> {
        value["type"] = json!("system");
        value["uuid"] = json!(id());
        value["session_id"] = json!(self.session);
        value["written_at"] = json!(now());
        send(value)
    }

    fn begin(&self) -> io::Result<()> {
        let mut init = self.templates["system"].clone();
        if self.isolated {
            init["tools"] = json!([]);
            init["mcp_servers"] = json!([]);
        }
        init["model"] = json!(self.model);
        init["permissionMode"] = json!(self.mode);
        init["cwd"] = json!(self.cwd);
        init["original_cwd"] = json!(self.cwd);
        self.system(init)?;
        self.system(json!({"subtype":"status","status":"requesting"}))
    }

    fn message(&self, key: &str, blocks: Value) -> Value {
        json!({"model":self.model,"id":key,"type":"message","role":"assistant","content":blocks,"container":null,"stop_reason":null,"stop_sequence":null,"stop_details":null,
        "usage":{"input_tokens":2,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":0},"output_tokens":1,"service_tier":"standard","inference_geo":"global","speed":"standard"},
        "input_transformations":[],"diagnostics":null,"context_management":null})
    }

    fn frame(&self, key: &str, event: Value) -> Value {
        let mut frame = json!({"type":"stream_event","session_id":self.session,"parent_tool_use_id":null,"uuid":id(),"api_message_id":key,"event":event});
        if event["content_block"]["type"] == "thinking" || event["delta"]["type"] == "thinking_delta" {
            frame["thinking_display"] = json!("updates");
        }
        frame
    }
    fn start(&mut self, block: Value) -> io::Result<String> {
        let key = format!("msg_{}", id());
        self.block = 0;
        self.messages.push(key.clone());
        let mut frame = self.frame(&key, json!({"type":"message_start","message":self.message(&key,json!([]))}));
        frame["ttft_ms"] = json!(1);
        frame["thinking_display"] = json!("updates");
        send(frame)?;
        send(self.frame(&key, json!({"type":"content_block_start","index":0,"content_block":block})))?;
        Ok(key)
    }
    fn delta(&self, key: &str, delta: Value) -> io::Result<()> {
        send(self.frame(key, json!({"type":"content_block_delta","index":self.block,"delta":delta})))
    }
    fn next_block(&mut self, key: &str, block: Value) -> io::Result<()> {
        self.block += 1;
        send(self.frame(key, json!({"type":"content_block_start","index":self.block,"content_block":block})))
    }
    fn assistant(&self, key: &str, block: Value) -> Value {
        json!({"type":"assistant","message":self.message(key,json!([block])),"parent_tool_use_id":null,"session_id":self.session,"uuid":id(),"timestamp":now(),"request_id":format!("req_{key}")})
    }
    fn user(&self, blocks: Value) -> Value {
        json!({"type":"user","message":{"role":"user","content":blocks},"parent_tool_use_id":null,"session_id":self.session,"uuid":id(),"timestamp":now()})
    }
    fn block_stop(&self, key: &str) -> io::Result<()> {
        send(self.frame(key, json!({"type":"content_block_stop","index":self.block})))
    }
    fn stop(&self, key: &str, reason: Option<&str>) -> io::Result<()> {
        let mut event = json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null,"stop_details":null,"container":null},"usage":{"input_tokens":2,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":1,"output_tokens_details":{"thinking_tokens":0},"iterations":[]},"context_management":{"applied_edits":[]}});
        let mut stop = self.frame(key, json!({"type":"message_stop"}));
        if reason.is_none() {
            event["context_management"] = Value::Null;
            event["usage"]["server_tool_use"] = json!({"web_search_requests":0,"web_fetch_requests":0});
            event["usage"]["fallback_credit"] = Value::Null;
            stop["abandoned_blocks"] = json!({"api_message_id":key,"from_block_index":self.block+1});
        }
        send(self.frame(key, event))?;
        send(stop)
    }
    fn end_text(&self, key: &str, text: &str, aborted: bool) -> io::Result<()> {
        let mut msg = self.assistant(key, json!({"type":"text","text":text}));
        if aborted {
            msg["aborted"] = json!(true);
        }
        send(msg)?;
        if aborted {
            send(self.user(json!([{"type":"text","text":"[Request interrupted by user]"}])))?;
        }
        self.block_stop(key)?;
        self.stop(key, (!aborted).then_some("end_turn"))
    }
    fn history(&self) -> String {
        format!(".claude/projects/-lab/{}.jsonl", self.session)
    }
    fn record(&self, role: &str, content: Value) -> Value {
        json!({"type":role,"uuid":id(),"timestamp":now(),"sessionId":self.session,"cwd":self.cwd,"message":{"role":role,"content":content}})
    }
    fn text(&mut self, text: &str) -> io::Result<()> {
        remember(&self.history(), self.record("assistant", json!([{"type":"text","text":text}])))?;
        let key = self.start(json!({"type":"text","text":""}))?;
        for piece in chunks(text) {
            self.delta(&key, json!({"type":"text_delta","text":piece}))?;
        }
        self.end_text(&key, text, false)
    }
    fn finish(&mut self, text: &str, error: Option<&str>) -> io::Result<()> {
        remember_later(self.history(), self.record("assistant", json!([{"type":"text","text":text}])));
        let mut result = self.templates[if error.is_some() { "error" } else { "result" }].clone();
        if let Some(reason) = error {
            if text == "Usage limit reached" {
                result["api_error_status"] = json!(429);
            }
            result["terminal_reason"] = json!(reason);
            result["errors"] = json!([text]);
        } else {
            result["result"] = json!(text);
        }
        result["session_id"] = json!(self.session);
        if let Some(run) = self.origin.take() {
            result["origin"] = json!({"kind":"task-notification","producer":"session-task","runId":run});
        } else if let Some(uuid) = self.prompt_uuid.take() {
            result["user_message_uuid"] = json!(uuid);
        }
        result["uuid"] = json!(id());
        result["written_at"] = json!(now());
        result["result_index"] = json!(self.index);
        result["num_turns"] = json!(self.messages.len().max(1));
        result["begun_message_ids"] = std::mem::take(&mut self.messages).into();
        result["permission_denials"] = std::mem::take(&mut self.denials).into();
        let mut stats = self.templates["stats"].clone();
        stats["canonicalModel"] = json!(self.model);
        stats["inputTokens"] = json!(2);
        stats["outputTokens"] = json!(1);
        result["model_usage_since_last_result"] = json!({(&self.model):stats});
        self.index += 1;
        stats["outputTokens"] = json!(self.index);
        result["modelUsage"] = json!({(&self.model):stats});
        send(result)?;
        if self.prompt_suggestions && error.is_none() {
            send(json!({"type":"prompt_suggestion","uuid":id(),"session_id":self.session,"suggestion":"Run the Claude tests"}))?;
        }
        Ok(())
    }
    fn answer(&mut self, text: &str) -> io::Result<()> {
        self.text(text)?;
        self.finish(text, None)
    }

    fn tool(&mut self, name: &str, input: &Value) -> io::Result<(String, String)> {
        self.tool_block(name, input, None)
    }
    fn tool_block(&mut self, name: &str, input: &Value, previous: Option<String>) -> io::Result<(String, String)> {
        let tool = format!("toolu_{}", id());
        let mut block = json!({"type":"tool_use","id":tool,"name":name,"input":{},"caller":{"type":"direct"}});
        let key = if let Some(key) = previous {
            self.next_block(&key, block.clone())?;
            key
        } else {
            self.start(block.clone())?
        };
        let mut raw = input.clone();
        if name == "Edit" {
            if let Some(obj) = raw.as_object_mut() {
                obj.remove("replace_all");
            }
        }
        self.delta(&key, json!({"type":"input_json_delta","partial_json":""}))?;
        self.delta(&key, json!({"type":"input_json_delta","partial_json":wire::encoded(&raw)?}))?;
        block["input"] = input.clone();
        let mut msg = self.assistant(&key, block);
        msg["wire_tool_inputs"] = json!({(&tool):raw});
        send(msg)?;
        self.block_stop(&key)?;
        Ok((tool, key))
    }

    fn result(&self, tool: &str, body: Value, data: Value, source: &str) -> io::Result<()> {
        let rejected = source == "user_reject";
        let mut block = json!({"tool_use_id":tool,"type":"tool_result","content":body});
        if data.get("stdout").is_some() || rejected {
            block["is_error"] = json!(rejected);
        }
        let mut msg = self.user(json!([block]));
        if let Some(parent) = self.workers.iter().find(|w| w.tool == tool).and_then(|w| w.parent.as_ref()) {
            msg["parent_tool_use_id"] = json!(self.workers.iter().find(|w| w.entry["task_id"] == *parent).map(|w| &w.tool));
        }
        msg["tool_use_result"] = data;
        let mut meta = json!({"id":tool,"permission_decision":{"decision":if rejected{"reject"}else{"accept"},"source":source}});
        if rejected {
            meta["non_execution_kind"] = json!("permission-rule");
        }
        if source == "config" && msg["tool_use_result"].get("stdout").is_some() {
            meta["permission_decision"]["reason_type"] = json!("subcommandResults");
        }
        msg["tool_result_meta"] = json!([meta]);
        send(msg)
    }

    fn mixed(&mut self) -> io::Result<()> {
        let key = self.start(json!({"type":"thinking","thinking":"","signature":""}))?;
        send(json!({"type":"system","subtype":"thinking_tokens","estimated_tokens":10,"estimated_tokens_delta":10,"session_id":self.session,"uuid":id()}))?;
        self.delta(&key, json!({"type":"thinking_delta","thinking":"","estimated_tokens":10}))?;
        self.delta(&key, json!({"type":"signature_delta","signature":"bGFi"}))?;
        let mut snapshot = self.assistant(&key, json!({"type":"thinking","thinking":"","signature":"bGFi"}));
        snapshot["thinking_duration_ms"] = json!(1);
        snapshot["thinking_display"] = json!("updates");
        send(snapshot)?;
        self.block_stop(&key)?;
        self.next_block(&key, json!({"type":"text","text":""}))?;
        let text = "Checking the project.";
        self.delta(&key, json!({"type":"text_delta","text":text}))?;
        send(self.assistant(&key, json!({"type":"text","text":text})))?;
        self.block_stop(&key)?;
        self.bash(false, Some(key))?;
        self.answer(MIXED)
    }
    fn bash(&mut self, late: bool, previous: Option<String>) -> io::Result<()> {
        let (tool, key) = self.tool_block("Bash", &json!({"command":COMMAND,"description":"Check Git version","run_in_background":late}), previous)?;
        self.stop(&key, Some("tool_use"))?;
        if late {
            self.late = Some(tool);
            Ok(())
        } else {
            self.bash_output(&tool)
        }
    }
    fn bash_output(&self, tool: &str) -> io::Result<()> {
        self.result(tool, json!(OUTPUT), json!({"stdout":OUTPUT,"stderr":"","interrupted":false,"isImage":false,"noOutputExpected":false}), "config")
    }
    fn edit_input(&self) -> Value {
        json!({"file_path":std::path::Path::new(&self.cwd).join("sample.txt"),"old_string":"beta","new_string":"gamma","replace_all":false})
    }
    fn edited(&self, tool: &str, input: &Value) -> io::Result<()> {
        let old = &input["old_string"];
        let new = &input["new_string"];
        self.result(
            tool,
            json!("Updated sample.txt"),
            json!({"filePath":input["file_path"],"oldString":old,"newString":new,"originalFile":"alpha\nbeta\n",
            "structuredPatch":[{"oldStart":1,"oldLines":2,"newStart":1,"newLines":2,"lines":[" alpha",format!("-{}",old.as_str().unwrap_or_default()),format!("+{}",new.as_str().unwrap_or_default())]}],"userModified":false,"replaceAll":false}),
            "user_temporary",
        )
    }
    fn command_rule(command: &Value) -> Value {
        json!([{"type":"addRules","rules":[{"toolName":"PowerShell","ruleContent":command}],"behavior":"allow","destination":"localSettings"}])
    }
    fn ask_command(&mut self) -> io::Result<()> {
        let command = format!("$files = Get-ChildItem -LiteralPath 'C:\\Examples\\Shared documents\\Проект Орчард\\Source files'\n{}$files | Select-Object Name, Length", "$files = $files | Sort-Object Name\n".repeat(12));
        let input = json!({"command":command,"cwd":"C:\\Examples\\Shared documents\\Проект Орчард\\Development branch"});
        self.ask_tool("PowerShell", input, Self::command_rule(&json!(command)), "Inspect project files")
    }
    fn ask(&mut self, question: bool) -> io::Result<()> {
        let (name, input, suggestions) = if question {
            ("AskUserQuestion", json!({"questions":[{"header":"Language","question":QUESTION,"multiSelect":false,"options":options()}]}), json!([]))
        } else {
            ("Edit", self.edit_input(), json!([{"type":"setMode","mode":"acceptEdits","destination":"session"}]))
        };
        self.ask_tool(name, input, suggestions, if question { QUESTION } else { "sample.txt" })
    }
    fn ask_tool(&mut self, name: &'static str, input: Value, suggestions: Value, description: &str) -> io::Result<()> {
        let (tool, message) = self.tool(name, &input)?;
        let request = id();
        send(json!({"type":"control_request","request_id":request,"request":{"subtype":"can_use_tool","tool_name":name,"display_name":name,"input":input,"description":description,"permission_suggestions":suggestions,"tool_use_id":tool}}))?;
        self.ask = Some(Ask { request, tool, name, input, message });
        Ok(())
    }
    fn respond(&mut self, v: &Value) -> io::Result<()> {
        if !self.ask.as_ref().is_some_and(|ask| ask.request == v["request_id"]) {
            return Ok(());
        }
        let Some(ask) = self.ask.take() else { return Ok(()) };
        self.stop(&ask.message, Some("tool_use"))?;
        let answer = &v["response"];
        if ask.name == "PowerShell" {
            let verdict = if answer == &json!({"behavior":"allow","updatedInput":ask.input}) {
                "accepted once"
            } else if answer == &json!({"behavior":"allow","updatedInput":ask.input,"updatedPermissions":Self::command_rule(&ask.input["command"])}) {
                "accepted localSettings"
            } else if answer == &json!({"behavior":"deny","message":"The user declined."}) {
                "rejected once"
            } else if answer == &json!({"behavior":"deny","message":"The user declined.","interrupt":true}) {
                "rejected with interrupt"
            } else {
                "unexpected permission response"
            };
            self.result(&ask.tool, json!(verdict), json!({}), "user_temporary")?;
            return self.answer(verdict);
        }
        if answer["behavior"] != "allow" {
            self.denials.push(json!({"tool_name":ask.name,"tool_use_id":ask.tool,"tool_input":ask.input}));
            let reason = answer["message"].as_str().unwrap_or("The user declined.");
            self.result(&ask.tool, json!(reason), json!(format!("Error: {reason}")), "user_reject")?;
            return if answer["interrupt"] == true { self.finish(reason, Some("aborted_streaming")) } else { self.answer("denied") };
        }
        if ask.name == "Edit" {
            let input = answer.get("updatedInput").filter(|v| v.get("file_path").is_some()).unwrap_or(&ask.input);
            self.edited(&ask.tool, input)?;
            if std::mem::take(&mut self.check_next_tool) {
                if self.mode == "bypassPermissions" {
                    self.bash(false, None)?;
                    return self.answer("second tool in bypassPermissions");
                }
                return self.ask(false);
            }
            self.answer("approved")
        } else {
            let answers = &answer["updatedInput"]["answers"];
            let text = format!("Answered: {answers}");
            self.result(&ask.tool, json!(text), json!({"questions":ask.input["questions"],"answers":answers}), "user_temporary")?;
            self.answer(&text)
        }
    }
}

impl Claude {
    fn snapshot(&self) -> io::Result<()> {
        self.system(json!({"subtype":"background_tasks_changed","tasks":self.workers.iter().map(|w|&w.entry).collect::<Vec<_>>()}))
    }
    fn spawn(&mut self, agent: bool, parent: Option<String>, duration: Duration) -> io::Result<String> {
        let task = format!("{}{}", if agent { "a" } else { "b" }, id());
        let run = id();
        let kind = if agent { "local_agent" } else { "local_bash" };
        let desc = if agent { "Review changes" } else { "Run background tests" };
        let path = format!("tasks/{task}.output");
        let (name, input, data) = if agent {
            (
                "Agent",
                json!({"description":desc,"prompt":desc,"subagent_type":"general-purpose","run_in_background":true}),
                json!({"isAsync":true,"status":"async_launched","agentId":task,"description":desc,"resolvedModel":self.model,"prompt":desc,"outputFile":path,"canReadOutputFile":true,"canContinueAgent":true}),
            )
        } else {
            ("Bash", json!({"command":"cargo test","run_in_background":true,"description":desc}), json!({"stdout":"","stderr":"","interrupted":false,"isImage":false,"noOutputExpected":false,"backgroundTaskId":task,"backgroundOutputPath":path}))
        };
        let (tool, key) = if let Some(parent_id) = &parent {
            let tool = format!("toolu_{}", id());
            let mut msg = self.assistant(&format!("msg_{}", id()), json!({"type":"tool_use","id":tool,"name":name,"input":input,"caller":{"type":"direct"}}));
            msg["agent_id"] = json!(parent_id);
            msg["parent_tool_use_id"] = json!(self.workers.iter().find(|w| w.entry["task_id"] == *parent_id).map(|w| &w.tool));
            msg["subagent_type"] = json!("general-purpose");
            msg["task_description"] = json!(desc);
            send(msg)?;
            (tool, String::new())
        } else {
            self.tool(name, &input)?
        };
        let mut entry = json!({"task_id":task,"run_id":run,"task_type":kind,"description":desc,"start_time":millis()});
        let mut started = json!({"subtype":"task_started","task_id":task,"run_id":run,"tool_use_id":tool,"description":desc,"is_backgrounded":true,"task_type":kind});
        if agent {
            for item in [&mut entry, &mut started] {
                item["subagent_type"] = json!("general-purpose");
                item["accepts_messages"] = json!(true);
            }
            started["prompt"] = json!(desc);
            started["spawn_depth"] = json!(if parent.is_some() { 2 } else { 1 });
        }
        let due = Instant::now() + duration;
        self.workers.push(Worker { entry, tool: tool.clone(), due, parent });
        self.snapshot()?;
        self.system(started)?;
        let body = if agent { json!([{"type":"text","text":format!("Async agent launched. agentId: {task}")}]) } else { json!(format!("Command running in background with ID: {task}")) };
        self.result(&tool, body, data, "config")?;
        if !key.is_empty() {
            self.stop(&key, Some("tool_use"))?;
        }
        Ok(task)
    }
    fn complete(&mut self, index: usize, stopped: bool) -> io::Result<()> {
        let w = self.workers.remove(index);
        let task = &w.entry["task_id"];
        let run = &w.entry["run_id"];
        let agent = w.entry["task_type"] == "local_agent";
        let summary = if stopped { "stopped" } else { "Checks passed" };
        let mut note = json!({"subtype":"task_notification","task_id":task,"run_id":run,"tool_use_id":w.tool,"status":if stopped{"stopped"}else{"completed"},"output_file":format!("tasks/{}.output",task.as_str().unwrap_or_default()),"summary":summary});
        let elapsed = millis().saturating_sub(w.entry["start_time"].as_u64().unwrap_or_default());
        if agent && !stopped {
            let mut msg = self.assistant(&format!("msg_{}", id()), json!({"type":"text","text":summary}));
            msg["parent_tool_use_id"] = json!(w.tool);
            msg["agent_id"] = task.clone();
            msg["subagent_type"] = json!("general-purpose");
            msg["task_description"] = w.entry["description"].clone();
            note["report_message_uuids"] = json!([msg["uuid"]]);
            note["summary_is_report"] = json!(true);
            note["usage"] = json!({"total_tokens":12,"tool_uses":0,"duration_ms":elapsed});
            send(msg)?;
        } else {
            note["duration_ms"] = json!(elapsed);
        }
        self.system(json!({"subtype":"task_updated","task_id":task,"run_id":run,"patch":{"status":if stopped{"killed"}else{"completed"},"end_time":millis()}}))?;
        self.system(note)?;
        self.snapshot()?;
        if w.parent.is_none() {
            self.wake.push(run.clone());
        }
        Ok(())
    }
    fn limits(&self) -> io::Result<()> {
        let window = |i: usize| json!({"utilization":self.limits[i] as f64/100.,"resetsAt":self.resets[i],"status":if self.limits[i]>=100{"rejected"}else{"allowed"}});
        let active = usize::from(self.limits[1] >= 100);
        send(
            json!({"type":"rate_limit_event","rate_limit_info":{"status":window(active)["status"],"resetsAt":self.resets[active],"rateLimitType":if active==0{"five_hour"}else{"seven_day"},"overageStatus":"rejected","overageDisabledReason":"org_level_disabled_until","isUsingOverage":false,
        "unifiedWindows":{"five_hour":window(0),"seven_day":window(1)},"usageScopes":{"others":{}}},"uuid":id(),"session_id":self.session,"written_at":now()}),
        )
    }
    fn usage(&self) -> Value {
        let mut data = self.templates["usage"].clone();
        for (i, (field, kind, group)) in [("five_hour", "session", "session"), ("seven_day", "weekly_all", "weekly")].into_iter().enumerate() {
            let reset = iso(self.resets[i] * 1000);
            let pct = self.limits[i];
            data["rate_limits"][field] = json!({"utilization":pct,"utilization_precise":pct,"resets_at":reset,"limit_dollars":null,"used_dollars":null,"remaining_dollars":null,"locked_reason":null});
            if let Some(list) = data["rate_limits"]["limits"].as_array_mut() {
                list.push(json!({"kind":kind,"group":group,"percent":pct,"percent_precise":pct,"severity":if pct>=100{"critical"}else{"normal"},"resets_at":reset,"scope":null,"is_active":true}));
            }
        }
        data
    }
    fn interrupt(&mut self) -> io::Result<()> {
        if self.burst.len() != 0 {
            self.burst = std::iter::repeat_n(Step::Tool, 0);
        } else if let Some(slow) = self.slow.take() {
            if let Some(key) = self.messages.last() {
                self.end_text(key, &slow.text, true)?;
            }
        } else if let Some(ask) = self.ask.take() {
            send(json!({"type":"control_cancel_request","request_id":ask.request}))?;
            self.stop(&ask.message, None)?;
        } else {
            return Ok(());
        }
        self.finish("Interrupted", Some("aborted_streaming"))
    }
    fn control(&mut self, request: &Value, p: &Value) -> io::Result<()> {
        let response = match p["subtype"].as_str().unwrap_or_default() {
            "initialize" => {
                self.prompt_suggestions = p["promptSuggestions"] == true;
                return self.initialize(request);
            }
            "get_usage" => {
                if let Some(usage) = shared_usage(None)? {
                    self.limits = usage;
                }
                if let Some((usage, resets)) = test_limit("claude", None)? {
                    self.limits = usage;
                    self.resets = resets;
                }
                self.usage()
            }
            "remote_control" if p["enabled"].is_boolean() => json!({}),
            "set_model" => {
                self.model = p["model"].as_str().unwrap_or("default").into();
                json!({"model":self.model})
            }
            "set_permission_mode" if p["mode"] == "bypassPermissions" && !self.allow_full => return control_error(request, "full access unavailable"),
            "set_permission_mode" if std::env::current_exe()?.with_file_name(".syntra-lab-deny-mode").is_file() => return control_error(request, "restricted mode"),
            "set_permission_mode" => {
                self.mode = p["mode"].as_str().unwrap_or("default").into();
                json!({"mode":self.mode})
            }
            "interrupt" => {
                success(request, json!({"still_queued":[]}))?;
                return self.interrupt();
            }
            "stop_task" => {
                let Some(i) = self.workers.iter().position(|w| w.entry["task_id"] == p["task_id"]) else { return control_error(request, "unknown task") };
                self.complete(i, true)?;
                json!({})
            }
            "set_max_thinking_tokens" | "apply_flag_settings" => json!({}),
            _ => return control_error(request, "unknown request"),
        };
        success(request, response)
    }
    fn prompt(&mut self, v: &Value) -> io::Result<()> {
        let input = &v["message"]["content"];
        if input == "hold before turn" {
            return Ok(());
        }
        if self.replay && self.slow.is_some() && input == "hold until stop" {
            return Ok(());
        }
        if self.replay || self.slow.is_some() || self.ask.is_some() || self.burst.len() != 0 {
            let mut echo = self.user(input.clone());
            echo["isReplay"] = json!(true);
            if let Some(uuid) = v.get("uuid") {
                echo["uuid"] = uuid.clone();
            }
            send(echo)?;
        }
        if let Some(slow) = &mut self.slow {
            let part = format!("Steered: {} ", content(input));
            slow.text.push_str(&part);
            if let Some(key) = self.messages.last() {
                self.delta(key, json!({"type":"text_delta","text":part}))?;
            }
            return Ok(());
        }
        if self.ask.is_some() || self.burst.len() != 0 {
            return Ok(());
        }
        remember(&self.history(), self.record("user", input.clone()))?;
        let arrived = super::receipt(input);
        self.prompt_uuid = v["uuid"].as_str().map(str::to_owned);
        self.begin()?;
        if let Some(reply) = arrived {
            return self.answer(&reply);
        }
        if self.isolated {
            let prompt = content(input);
            return self.answer(if !prompt.contains("orchard-431") || prompt.contains("foreign-279") {
                "Missing or mixed source"
            } else if prompt.contains("A: Verified orchard") {
                "Follow-up verified"
            } else {
                "Verified orchard"
            });
        }
        if let Some(late) = self.late.take() {
            self.bash_output(&late)?;
        }
        let (op, arg) = script(input);
        match op {
            "claude-warnings" => {
                for _ in 0..2 {
                    self.system(json!({"subtype":"informational","level":"warning","tag":"settings_not_in_effect","content":"Invalid JSON in settings.json. File: /example/.claude/settings.json"}))?;
                }
                self.system(json!({"subtype":"api_retry","attempt":2,"error_status":529,"retry_delay_ms":3000,"error_category":"overloaded_error"}))?;
                self.answer("Request completed.")
            }
            "text" => self.answer(arg),
            "mixed" => self.mixed(),
            "late" => {
                self.bash(true, None)?;
                self.answer("started")
            }
            "tools" | "flood" => {
                self.burst = burst(op, arg);
                if self.burst.len() == 0 {
                    self.answer("done")
                } else {
                    Ok(())
                }
            }
            "approve-powershell" => self.ask_command(),
            "question-pages" => self.ask_tool(
                "AskUserQuestion",
                json!({"questions":[
                    {"header":"Language","question":QUESTION,"multiSelect":false,"options":options()},
                    {"header":"Scope","question":"Which platforms?","multiSelect":true,"options":[{"label":"Windows"},{"label":"Linux"}]},
                    {"header":"Details","question":"Any extra details?","multiSelect":false,"options":[]}
                ]}),
                json!([]),
                "Report settings",
            ),
            "approve" | "question" => self.ask(op == "question"),
            "approve-live" => {
                self.check_next_tool = true;
                self.ask(false)
            }
            "agents" | "tasks" | "nested" => {
                let (arg, duration) = arg.strip_suffix(" quick").map_or((arg, WORK_TIME), |arg| (arg, Duration::from_secs(2)));
                let (primary, tasks) = arg.split_once(" tasks ").filter(|_| op == "agents").map_or((arg, 0), |(n, tasks)| (n, count(tasks)));
                let requested = if op == "nested" { 2 } else { count(primary) + tasks };
                if requested > 256usize.saturating_sub(self.workers.len()) {
                    return self.finish("Lab supports 256 concurrent workers", Some("error"));
                }
                if op == "nested" {
                    let parent = self.spawn(true, None, duration)?;
                    self.spawn(true, Some(parent), Duration::from_secs(2))?;
                } else {
                    for index in 0..requested {
                        self.spawn(op == "agents" && index < requested - tasks, None, duration)?;
                    }
                }
                self.answer("started")
            }
            "slow" | "stream" | "burst" | "replay" => {
                self.start(json!({"type":"text","text":""}))?;
                self.slow = Some(Slow::paced(op, arg));
                Ok(())
            }
            "long-line" => {
                let key = format!("msg_{}", id());
                self.messages.push(key.clone());
                wire::long_line(self.assistant(&key, json!({"type":"text","text":wire::MARKER})), count(arg))?;
                self.answer("done")
            }
            "edit" | "plan" | "image" => {
                let (name, input) = match op {
                    "edit" => ("Edit", self.edit_input()),
                    "plan" => ("TodoWrite", json!({"todos":[{"content":"Read sample.txt","activeForm":"Reading sample.txt","status":"completed"},{"content":"Run tests","activeForm":"Running tests","status":"in_progress"}]})),
                    _ => ("Read", json!({"file_path":"sample.png"})),
                };
                let (tool, key) = self.tool(name, &input)?;
                self.stop(&key, Some("tool_use"))?;
                match op {
                    "edit" => self.edited(&tool, &input)?,
                    "plan" => self.result(&tool, json!("Plan updated"), json!({"oldTodos":[],"newTodos":input["todos"]}), "config")?,
                    _ => self.result(&tool, json!([{"type":"image","source":{"type":"base64","media_type":"image/png","data":PNG}}]), json!({"type":"image","file":{"base64":PNG,"type":"image/png","originalSize":68}}), "config")?,
                }
                self.answer(if op == "plan" { PLAN } else { "done" })
            }
            "limit" => {
                if let Some((usage, resets)) = test_limit("claude", Some(arg))? {
                    self.limits = usage;
                    self.resets = resets;
                }
                self.text("partial before limit")?;
                self.limits()?;
                self.finish("Usage limit reached", Some("error"))
            }
            "quota" => {
                self.limits = quota(arg);
                shared_usage(Some(self.limits))?;
                self.limits()?;
                self.answer("quota updated")
            }
            "unknown" => {
                for _ in 0..count(arg) {
                    send(json!({"type":"lab_unknown"}))?;
                }
                self.answer("done")
            }
            "fail" => self.finish("Simulated failure", Some("error")),
            "crash" => std::process::exit(42),
            "ignore-stdin" => {
                self.text("ignoring stdin")?;
                ignore()
            }
            "child" => {
                let text = child(&mut self.child)?;
                self.answer(&text)
            }
            "compact" | "/compact" => {
                self.system(json!({"subtype":"compact_boundary","compact_metadata":{"trigger":"manual","pre_tokens":1234}}))?;
                self.answer("compacted")
            }
            "/orchard:check" | "/orchard:updated" | "/mcp__orchard__summary" | "/verify" => self.answer(&format!("Command received {op} {arg}")),
            "/reload-skills" => {
                self.templates["system"]["slash_commands"] = json!(["compact", "orchard:updated"]);
                self.templates["system"]["skills"] = json!(["orchard:updated"]);
                self.system(json!({"subtype":"commands_changed","commands":[{"name":"compact"},{"name":"orchard:updated"}]}))?;
                self.answer("Catalog updated")
            }
            _ if content(input).starts_with("Continue the interrupted task from the last confirmed step") => self.answer(super::resumed("claude")?),
            _ => self.answer(content(input)),
        }
    }
}

fn control_error(request: &Value, error: &str) -> io::Result<()> {
    send(json!({"type":"control_response","response":{"subtype":"error","request_id":request,"error":error}}))
}

impl Driver for Claude {
    fn input(&mut self, v: Value) -> io::Result<()> {
        match v["type"].as_str() {
            Some("control_request") => self.control(&v["request_id"], &v["request"]),
            Some("control_response") => self.respond(&v["response"]),
            Some("user") => self.prompt(&v),
            _ => Ok(()),
        }
    }
    fn tick(&mut self) -> io::Result<Option<Instant>> {
        let now = Instant::now();
        if let Some(mut slow) = self.slow.take() {
            if slow.finished(now) {
                if let Some(key) = self.messages.last() {
                    self.end_text(key, &slow.text, false)?;
                }
                self.finish(&slow.text, None)?;
            } else {
                if slow.next <= now {
                    let part = slow.advance();
                    if let Some(key) = self.messages.last() {
                        self.delta(key, json!({"type":"text_delta","text":part}))?;
                    }
                }
                self.slow = Some(slow);
            }
        }
        while let Some(index) = self.workers.iter().position(|w| w.due <= now) {
            self.complete(index, false)?;
        }
        if let Some(step) = self.burst.next() {
            match step {
                Step::Tool => self.bash(false, None)?,
                Step::Flood => {
                    let key = self.start(json!({"type":"text","text":""}))?;
                    for _ in 0..8 {
                        self.delta(&key, json!({"type":"text_delta","text":&FLOOD[..8192]}))?;
                    }
                    self.end_text(&key, &FLOOD, false)?;
                }
            }
            if self.burst.len() != 0 {
                return Ok(Some(now));
            }
            self.answer("done")?;
        }
        if self.slow.is_none() && self.ask.is_none() {
            for run in std::mem::take(&mut self.wake) {
                self.origin = Some(run);
                self.begin()?;
                self.answer("Background work finished")?;
            }
        }
        Ok(self.workers.iter().map(|w| w.due).chain(self.slow.iter().map(|s| s.next)).min())
    }
}
