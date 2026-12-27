use super::rpc::encode;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const HANDLE: &str = "syntra-dot";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported,
    Invalid,
    Failed,
    Limit,
}

#[derive(PartialEq, Eq)]
pub enum Event {
    Initialized,
    Spawned,
    Output(Vec<u8>),
    Exited(i32),
    Ignore,
}

#[derive(Default, PartialEq, Eq)]
enum Phase {
    #[default]
    New,
    Initializing,
    Initialized,
    Starting,
    Running,
    Stopping,
    Exited,
}

#[derive(Default)]
pub struct Protocol {
    phase: Phase,
    next: u64,
    pending: BTreeSet<u64>,
}

fn size(rows: u16, cols: u16) -> Result<Value, Error> {
    if rows == 0 || cols == 0 {
        return Err(Error::Invalid);
    }
    Ok(json!({"rows":rows,"cols":cols}))
}

fn absolute(path: &str) -> bool {
    !path.chars().any(char::is_control) && (path.starts_with('/') || std::path::Path::new(path).is_absolute())
}

impl Protocol {
    fn request(&mut self, method: &str, params: Value) -> Result<Vec<u8>, Error> {
        if self.pending.len() >= super::MAX_PENDING {
            return Err(Error::Limit);
        }
        self.next = self.next.checked_add(1).ok_or(Error::Limit)?;
        self.pending.insert(self.next);
        Ok(encode(&json!({"id":self.next,"method":method,"params":params})))
    }

    pub fn init(&mut self) -> Result<Vec<u8>, Error> {
        if self.phase != Phase::New {
            return Err(Error::Invalid);
        }
        self.phase = Phase::Initializing;
        self.request("initialize", json!({"clientInfo":{"name":"syntra","title":"Syntra","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}))
    }

    pub fn spawn(&mut self, exe: &str, cwd: &str, rows: u16, cols: u16) -> Result<[Vec<u8>; 2], Error> {
        if self.phase != Phase::Initialized || !absolute(exe) || !absolute(cwd) {
            return Err(Error::Invalid);
        }
        let size = size(rows, cols)?;
        let params = json!({
            "processHandle":HANDLE, "command":[exe, "--enable", "tui_dots", "--no-daemon"],
            "cwd":cwd, "tty":true, "size":size, "env":{"TERM":"xterm-256color"},
            "timeoutMs":null, "outputBytesCap":null
        });
        self.phase = Phase::Starting;
        Ok([encode(&json!({"method":"initialized"})), self.request("process/spawn", params)?])
    }

    pub fn input(&mut self, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        if self.phase != Phase::Running || bytes.is_empty() {
            return Err(Error::Invalid);
        }
        if bytes.len() > super::MAX_INPUT {
            return Err(Error::Limit);
        }
        self.request("process/writeStdin", json!({"processHandle":HANDLE,"deltaBase64":STANDARD.encode(bytes)}))
    }

    pub fn resize(&mut self, rows: u16, cols: u16) -> Result<Vec<u8>, Error> {
        if self.phase != Phase::Running {
            return Err(Error::Invalid);
        }
        self.request("process/resizePty", json!({"processHandle":HANDLE,"size":size(rows,cols)?}))
    }

    pub fn kill(&mut self) -> Result<Vec<u8>, Error> {
        if self.phase != Phase::Running {
            return Err(Error::Invalid);
        }
        let line = self.request("process/kill", json!({"processHandle":HANDLE}))?;
        self.phase = Phase::Stopping;
        Ok(line)
    }

    pub fn decode(&mut self, line: &[u8]) -> Result<Event, Error> {
        if line.len() > super::MAX_BUFFER {
            return Err(Error::Limit);
        }
        let v: Value = serde_json::from_slice(line).map_err(|_| Error::Invalid)?;
        if let Some(method) = v.get("method") {
            if v.get("id").is_some() {
                return Err(Error::Unsupported);
            }
            return self.notification(method.as_str().ok_or(Error::Invalid)?, &v["params"]);
        }
        let id = v["id"].as_u64().ok_or(Error::Invalid)?;
        if !self.pending.remove(&id) {
            return Ok(Event::Ignore);
        }
        if let Some(error) = v.get("error") {
            let message = error["message"].as_str().unwrap_or_default();
            return Err(if error["code"] == -32601 || message.contains("experimentalApi") || message.contains("Method not found") { Error::Unsupported } else { Error::Failed });
        }
        if !v["result"].is_object() {
            return Err(Error::Invalid);
        }
        match self.phase {
            Phase::Initializing => {
                self.phase = Phase::Initialized;
                Ok(Event::Initialized)
            }
            Phase::Starting => {
                self.phase = Phase::Running;
                Ok(Event::Spawned)
            }
            _ => Ok(Event::Ignore),
        }
    }

    fn notification(&mut self, method: &str, params: &Value) -> Result<Event, Error> {
        if !matches!(method, "process/outputDelta" | "process/exited") {
            return Ok(Event::Ignore);
        }
        if params["processHandle"].as_str().ok_or(Error::Invalid)? != HANDLE || !matches!(self.phase, Phase::Running | Phase::Stopping) {
            return Ok(Event::Ignore);
        }
        if method == "process/exited" {
            self.phase = Phase::Exited;
            self.pending.clear();
            if params["stdoutCapReached"] == true || params["stderrCapReached"] == true {
                return Err(Error::Limit);
            }
            let code = params["exitCode"].as_i64().and_then(|n| i32::try_from(n).ok()).ok_or(Error::Invalid)?;
            return Ok(Event::Exited(code));
        }
        if params["capReached"] == true {
            return Err(Error::Limit);
        }
        if !matches!(params["stream"].as_str(), Some("stdout" | "stderr")) {
            return Err(Error::Invalid);
        }
        let data = params["deltaBase64"].as_str().ok_or(Error::Invalid)?;
        STANDARD.decode(data).map(Event::Output).map_err(|_| Error::Invalid)
    }
}

#[cfg(test)]
mod tests;
