#![allow(clippy::unwrap_used)]
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};

struct Claude {
    child: Child,
    lines: BufReader<ChildStdout>,
}

impl Drop for Claude {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Claude {
    fn open(program: &Path) -> Self {
        let mut child = Command::new(program).args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap());
        Self { child, lines }
    }

    fn ask(&mut self, message: Value, reply: &str) -> Value {
        writeln!(self.child.stdin.as_mut().unwrap(), "{message}").unwrap();
        loop {
            let mut line = String::new();
            assert_ne!(self.lines.read_line(&mut line).unwrap(), 0);
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["type"] == reply {
                return message;
            }
        }
    }

    fn usage(&mut self) -> [Value; 2] {
        let reply = self.ask(json!({"type":"control_request","request_id":"usage","request":{"subtype":"get_usage"}}), "control_response");
        let limits = &reply["response"]["response"]["rate_limits"];
        ["five_hour", "seven_day"].map(|window| limits[window]["utilization"].clone())
    }
}

#[test]
fn claude_processes_of_one_account_report_the_same_usage() {
    let folder = std::env::temp_dir().join(format!("syntra-lab-usage-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_fake-claude"), &program).unwrap();
    std::fs::write(folder.join(".syntra-lab-claude-usage"), []).unwrap();
    let mut chat = Claude::open(&program);
    let mut open = Claude::open(&program);
    assert_eq!(open.usage(), [11, 21]);
    chat.ask(json!({"type":"user","message":{"role":"user","content":"quota 37 81"}}), "result");
    let mut later = Claude::open(&program);
    for process in [&mut chat, &mut open, &mut later] {
        assert_eq!(process.usage(), [37, 81]);
    }
    drop((chat, open, later));
    std::fs::remove_dir_all(folder).unwrap();
}
