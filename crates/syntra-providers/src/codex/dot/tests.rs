#![allow(clippy::unwrap_used)]
use super::*;
use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn parse(line: &[u8]) -> Value {
    assert!(line.ends_with(b"\n"));
    serde_json::from_slice(line).unwrap()
}

fn receive(p: &mut Protocol, v: Value) -> Result<Event, Error> {
    p.decode(&encode(&v))
}

fn ack(p: &mut Protocol, id: u64) -> Event {
    receive(p, json!({"id":id,"result":{}})).unwrap()
}

fn initialized() -> Protocol {
    let mut p = Protocol::default();
    let init = parse(&p.init().unwrap());
    assert_eq!(init["method"], "initialize");
    assert_eq!(init["params"]["capabilities"]["experimentalApi"], true);
    assert!(ack(&mut p, 1) == Event::Initialized);
    p
}

fn spawned() -> Protocol {
    let mut p = initialized();
    p.spawn("/bin/codex", "/tmp", 24, 80).unwrap();
    assert!(ack(&mut p, 2) == Event::Spawned);
    p
}

#[test]
fn launch_only_the_resolved_tui_once() {
    let mut p = initialized();
    assert_eq!(p.init(), Err(Error::Invalid));
    assert_eq!(p.spawn("codex", "/tmp", 24, 80), Err(Error::Invalid));
    assert_eq!(p.spawn("/bin/codex", ".", 24, 80), Err(Error::Invalid));
    assert_eq!(p.spawn("/bin/codex", "/tmp", 0, 80), Err(Error::Invalid));
    let exe = "/home/test/programs & tools/codex";
    let cwd = "/tmp/sample \"project\"";
    let [ready, spawn] = p.spawn(exe, cwd, 24, 80).unwrap();
    assert_eq!(parse(&ready), json!({"method":"initialized"}));
    let rpc = parse(&spawn);
    assert_eq!(rpc["method"], "process/spawn");
    assert_eq!(
        rpc["params"],
        json!({
        "command":[exe,"--enable","tui_dots","--no-daemon"],"cwd":cwd,"env":{"TERM":"xterm-256color"},
            "tty":true,"processHandle":HANDLE,"size":{"rows":24,"cols":80},"outputBytesCap":null,"timeoutMs":null
        })
    );
    assert_eq!(p.spawn(exe, cwd, 24, 80), Err(Error::Invalid));
    assert_eq!(p.input(b"/dot"), Err(Error::Invalid));
    assert!(ack(&mut p, 1) == Event::Ignore);
    assert!(ack(&mut p, 2) == Event::Spawned);
    assert!(ack(&mut p, 2) == Event::Ignore);
}

#[test]
fn pty_bytes_and_exit_are_scoped_to_one_handle() {
    let mut p = spawned();
    let bytes = b"\x1b[9;2H\xff\x00\x02\r\n";
    let input = parse(&p.input(bytes).unwrap());
    assert_eq!(input["method"], "process/writeStdin");
    assert_eq!(input["params"], json!({"processHandle":HANDLE,"deltaBase64":STANDARD.encode(bytes)}));
    let resize = parse(&p.resize(36, 90).unwrap());
    assert_eq!(resize["method"], "process/resizePty");
    assert_eq!(resize["params"], json!({"processHandle":HANDLE,"size":{"rows":36,"cols":90}}));
    let output = |handle: &str| json!({"method":"process/outputDelta","params":{"processHandle":handle,"stream":"stdout","deltaBase64":STANDARD.encode(bytes),"capReached":false}});
    assert!(receive(&mut p, output("other")).unwrap() == Event::Ignore);
    assert!(receive(&mut p, output(HANDLE)).unwrap() == Event::Output(bytes.to_vec()));
    assert!(ack(&mut p, 4) == Event::Ignore);
    assert!(ack(&mut p, 3) == Event::Ignore);
    assert_eq!(parse(&p.kill().unwrap())["method"], "process/kill");
    assert_eq!(p.input(b"text"), Err(Error::Invalid));
    let exit = |handle: &str| json!({"method":"process/exited","params":{"processHandle":handle,"exitCode":7,"outputDrainTimedOut":true}});
    assert!(receive(&mut p, exit("other")).unwrap() == Event::Ignore);
    assert!(receive(&mut p, exit(HANDLE)).unwrap() == Event::Exited(7));
    assert!(receive(&mut p, output(HANDLE)).unwrap() == Event::Ignore);
    assert_eq!(p.kill(), Err(Error::Invalid));
}

#[test]
fn reject_unsupported_or_corrupt_rpc_without_reflecting_input() {
    let mut p = initialized();
    p.spawn("/bin/codex", "/", 23, 80).unwrap();
    assert_eq!(receive(&mut p, json!({"id":2,"error":{"code":-32601,"message":"details"}})).err(), Some(Error::Unsupported));
    let mut p = spawned();
    assert!(receive(&mut p, json!({"method":"account/updated","params":{}})).unwrap() == Event::Ignore);
    assert_eq!(receive(&mut p, json!({"id":42,"method":"account/chatgptAuthTokens/refresh"})).err(), Some(Error::Unsupported));
    assert_eq!(p.decode(b"{").err(), Some(Error::Invalid));
    let mut output = json!({"method":"process/outputDelta","params":{"processHandle":HANDLE,"stream":"stdout","deltaBase64":"?"}});
    assert_eq!(receive(&mut p, output.clone()).err(), Some(Error::Invalid));
    output["params"]["capReached"] = json!(true);
    assert_eq!(receive(&mut p, output).err(), Some(Error::Limit));
    p.input(b"a").unwrap();
    assert_eq!(receive(&mut p, json!({"id":3,"error":{"code":-32602,"message":"details"}})).err(), Some(Error::Failed));
}

#[test]
fn bounded_requests_without_automatic_retry() {
    let mut p = spawned();
    assert_eq!(p.input(&vec![0; super::super::MAX_INPUT + 1]), Err(Error::Limit));
    assert_eq!(p.decode(&vec![0; super::super::MAX_BUFFER + 1]).err(), Some(Error::Limit));
    for _ in 0..super::super::MAX_PENDING {
        p.input(b"n").unwrap();
    }
    assert_eq!(p.input(b"!"), Err(Error::Limit));
    assert!(ack(&mut p, 3) == Event::Ignore);
    assert!(p.input(b"z").is_ok());
}

struct TestServer(Child, std::path::PathBuf);

impl Drop for TestServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

#[test]
#[ignore = "Set SYNTRA_TEST_CODEX to an absolute path to the native Codex executable"]
fn installed_app_server_pty() {
    if std::env::var_os("SYNTRA_DOT_TEST_CHILD").is_some() {
        assert!(std::io::stdin().is_terminal() && std::io::stdout().is_terminal());
        println!("pty-ready");
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "input");
        println!("pty-received");
        std::thread::park_timeout(Duration::from_secs(30));
        return;
    }
    let exe = std::env::var("SYNTRA_TEST_CODEX").unwrap();
    assert!(std::path::Path::new(&exe).is_absolute());
    let home = std::env::temp_dir().join(format!("syntra-dot-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    std::fs::write(home.join("config.toml"), "cli_auth_credentials_store = 'file'\ncheck_for_update_on_startup = false\nchatgpt_base_url = 'http://127.0.0.1:1/'\n[analytics]\nenabled = false\n[feedback]\nenabled = false\n").unwrap();
    let mut cmd = Command::new(&exe);
    cmd.args(["app-server", "--listen", "stdio://"]).env_clear().current_dir(&home).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    for name in ["PATH", "SystemRoot", "WINDIR", "COMSPEC", "SystemDrive", "PATHEXT", "ProgramFiles", "ProgramData"] {
        if let Some(value) = std::env::var_os(name) {
            cmd.env(name, value);
        }
    }
    for name in ["HOME", "USERPROFILE", "CODEX_HOME", "APPDATA", "LOCALAPPDATA", "TMP", "TEMP", "TMPDIR", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR", "XDG_DATA_HOME", "XDG_STATE_HOME"] {
        cmd.env(name, &home);
    }
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "OPENAI_BASE_URL"] {
        cmd.env(name, "http://127.0.0.1:1/");
    }
    let mut server = TestServer(cmd.spawn().unwrap(), home);
    let reader = BufReader::new(server.0.stdout.take().unwrap());
    let (send, receive) = std::sync::mpsc::sync_channel(16);
    std::thread::spawn(move || {
        for line in reader.split(b'\n') {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let mut stdin = server.0.stdin.take().unwrap();
    let mut p = Protocol::default();
    stdin.write_all(&p.init().unwrap()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut output = String::new();
    let mut sent = false;
    let mut killed = false;
    loop {
        let line = receive.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap().unwrap();
        match p.decode(&line).unwrap() {
            Event::Initialized => {
                let [ready, spawn] = p.spawn(&exe, server.1.to_str().unwrap(), 25, 80).unwrap();
                let mut rpc = parse(&spawn);
                rpc["params"]["command"] = json!([std::env::current_exe().unwrap(), "--ignored", "--nocapture", "installed_app_server_pty"]);
                rpc["params"]["env"]["SYNTRA_DOT_TEST_CHILD"] = json!("1");
                stdin.write_all(&ready).unwrap();
                stdin.write_all(&encode(&rpc)).unwrap();
            }
            Event::Spawned => stdin.write_all(&p.resize(27, 88).unwrap()).unwrap(),
            Event::Output(bytes) => {
                output.push_str(&String::from_utf8_lossy(&bytes));
                assert!(output.len() < 64 << 10);
                if !sent && output.contains("pty-ready") {
                    stdin.write_all(&p.input(b"input\r").unwrap()).unwrap();
                    sent = true;
                }
                if !killed && output.contains("pty-received") {
                    stdin.write_all(&p.kill().unwrap()).unwrap();
                    killed = true;
                }
            }
            Event::Exited(_) => break,
            Event::Ignore => {}
        }
    }
    assert!(sent && killed);
}
