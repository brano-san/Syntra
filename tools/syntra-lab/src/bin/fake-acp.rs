use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

#[path = "fake-acp/antigravity.rs"]
mod antigravity;
#[path = "fake-acp/kimi.rs"]
mod kimi;

fn main() -> io::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if std::env::current_exe()?.file_stem().is_some_and(|stem| stem == "kimi") {
        return kimi::run(&args);
    }
    if std::env::current_exe()?.file_stem().is_some_and(|stem| stem == "agy") || args.iter().any(|arg| matches!(arg.as_str(), "--version" | "--help" | "--process-per-session" | "usage" | "login" | "models")) {
        return antigravity::run(&args);
    }
    let mut output = io::stdout().lock();
    let mut turns = 0;
    let mut session = String::new();
    for line in io::stdin().lock().lines() {
        let frame: Value = serde_json::from_str(&line?)?;
        let params = &frame["params"];
        let result = match frame["method"].as_str() {
            Some("initialize") => json!({"protocolVersion":1,"agentInfo":{"name":"Fixture","version":"1.0.0"},"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}),
            Some("session/new" | "session/resume") => {
                if !std::path::Path::new(params["cwd"].as_str().unwrap_or_default()).is_absolute() {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                if frame["method"] == "session/resume" {
                    turns = 2;
                }
                session = params["sessionId"].as_str().map_or_else(|| format!("lab-{}", std::process::id()), str::to_owned);
                json!({"sessionId":session,"configOptions":[{"type":"select","category":"model","id":"model","currentValue":"ollama/test","options":[{"value":"ollama/test","name":"Test"},{"value":"lmstudio/test","name":"Test"}]}]})
            }
            Some("session/prompt") if params["sessionId"] == session && !session.is_empty() => {
                turns += 1;
                if turns == 2 && params["prompt"][0]["text"] != "/review пример" {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                writeln!(
                    output,
                    "{}",
                    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"review","description":"Review a change"},{"name":"login","description":"Log in"}]}}})
                )?;
                if params["prompt"][0]["text"] == "agent-warning" {
                    for _ in 0..2 {
                        writeln!(
                            output,
                            "{}",
                            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":{"sessionUpdate":"notice","severity":"warning","title":"Project rules were skipped.","description":"The instructions exceed the size limit. File: /example/AGENTS.md"}}})
                        )?;
                    }
                }
                for data in ["Verified ".into(), format!("turn {turns}")] {
                    writeln!(output, "{}", json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":data}}}}))?;
                }
                json!({"stopReason":"end_turn"})
            }
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        writeln!(output, "{}", json!({"jsonrpc":"2.0","id":frame["id"],"result":result}))?;
        output.flush()?;
    }
    Ok(())
}
