#![allow(clippy::unwrap_used)]
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

#[test]
fn management_only_accepts_named_local_models_and_loopback() {
    assert_eq!(port("http://localhost:19473/"), Ok(19473));
    for url in ["0.0.0.0:11434", "https://example.com", "localhost:80", "127.0.0.1:1234/v1", "localhost@other:1024"] {
        assert!(port(url).is_err())
    }
    for model in ["cloud/model", "ollama/a/../b", "ollama/abc:cloud", "ollama/xyz-cloud", "ollama/--x", "ollama/user/"] {
        assert_eq!(syntra_core::opencode::local_model(model), None)
    }
    assert_eq!(syntra_core::opencode::local_model("ollama/Duggles/qwen4-35b-uncensored:256k"), Some("Duggles/qwen4-35b-uncensored:256k"));
}

fn reply(listener: &TcpListener, path: &str, response: Value) -> Value {
    let (mut stream, _) = listener.accept().unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut reader = BufReader::new(&stream);
    let mut head = String::new();
    reader.read_line(&mut head).unwrap();
    assert!(head.starts_with(path), "{head}");
    let mut size = 0;
    for line in reader.by_ref().lines() {
        let line = line.unwrap().to_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(len) = line.strip_prefix("content-length:") {
            size = len.trim().parse().unwrap()
        }
        assert!(!line.starts_with("authorization:"));
    }
    let mut data = vec![0; size];
    reader.read_exact(&mut data).unwrap();
    let response = response.to_string();
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response}", response.len()).unwrap();
    if size == 0 {
        Value::Null
    } else {
        serde_json::from_slice(&data).unwrap()
    }
}

fn scan(listener: &TcpListener, installed: bool, active: bool) {
    reply(listener, "GET /api/version ", json!({"version":"0.40.22"}));
    let entry = json!({"name":"test:latest","digest":"f00","size":43,"size_vram":19,"context_length":4096});
    reply(listener, "GET /api/tags ", json!({"models":if installed{vec![&entry]}else{vec![]}}));
    reply(listener, "GET /api/ps ", json!({"models":if active{vec![&entry]}else{vec![]}}));
}

#[test]
fn local_model_lifecycle_checks_state_before_and_after_each_action() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = Api::new(listener.local_addr().unwrap().port(), &Task::Scan);
    let service = std::thread::spawn(move || {
        scan(&listener, false, false);
        assert_eq!(reply(&listener, "POST /api/pull ", json!({"status":"success"})), json!({"model":"test:latest","stream":false}));
        scan(&listener, true, false);
        scan(&listener, true, false);
        assert_eq!(reply(&listener, "POST /api/generate ", json!({"done":true}))["keep_alive"], "15m");
        scan(&listener, true, true);
        scan(&listener, true, true);
        scan(&listener, true, true);
        assert_eq!(reply(&listener, "POST /api/generate ", json!({"done":true}))["keep_alive"], -1);
        scan(&listener, true, true);
        scan(&listener, true, true);
        assert_eq!(reply(&listener, "POST /api/generate ", json!({"done":true}))["keep_alive"], 0);
        scan(&listener, true, false);
        scan(&listener, true, false);
        scan(&listener, true, false);
        assert_eq!(reply(&listener, "DELETE /api/delete ", Value::Null)["model"], "test:latest");
        scan(&listener, false, false);
    });
    let run = |task| api.execute(task, &AtomicBool::new(false));
    let name = "test:latest".to_string();
    assert_eq!(run(Task::Pull(name.clone())).unwrap().models.len(), 1);
    let m = run(Task::Load(name.clone(), Some(15))).unwrap().models.remove(0);
    assert_eq!(m.memory, Some(Memory { size: 43, vram: 19, context: Some(4096) }));
    assert_eq!(run(Task::Remove(name.clone(), "f00".into())), Err(Failure::Busy));
    assert!(run(Task::Keep(name.clone(), Some(0))).is_ok());
    assert_eq!(run(Task::Unload(name.clone())).unwrap().models[0].memory, None);
    assert_eq!(run(Task::Remove(name.clone(), "old".into())), Err(Failure::Changed));
    assert!(run(Task::Remove(name, "f00".into())).unwrap().models.is_empty());
    service.join().unwrap();
}
