use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use syntra_core::opencode::{valid_name, Failure, Inventory, Memory, Model, Report, Task};

static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn port(value: &str) -> Result<u16, Failure> {
    let value = value.trim_end_matches('/');
    let value = value.strip_prefix("http://").unwrap_or(value);
    let (host, number) = value.split_once(':').unwrap_or((value, "11434"));
    if !matches!(host, "127.0.0.1" | "localhost") {
        return Err(Failure::Foreign);
    }
    number.parse().ok().filter(|n| *n >= 1024).ok_or(Failure::Invalid)
}

fn start(port: u16) -> Result<(), Failure> {
    #[cfg(windows)]
    let executable = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).filter(|p| p.is_absolute()).map(|p| p.join("Programs/Ollama/ollama.exe")).filter(|p| p.is_file());
    #[cfg(not(windows))]
    let executable = ["/usr/local/bin/ollama", "/usr/bin/ollama", "/Applications/Ollama.app/Contents/Resources/ollama"].iter().map(std::path::PathBuf::from).find(|p| p.is_file());
    let mut cmd = Command::new(executable.ok_or(Failure::Unavailable)?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.arg("serve").env("OLLAMA_HOST", format!("127.0.0.1:{port}")).current_dir(std::env::temp_dir()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|_| Failure::Unavailable)?;
    std::thread::Builder::new()
        .name("ollama-wait".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .map_err(|_| Failure::Unknown)?;
    Ok(())
}

struct Api {
    origin: String,
    port: u16,
    client: ureq::Agent,
}
impl Api {
    fn new(port: u16, task: &Task) -> Self {
        let client = ureq::Agent::config_builder().proxy(None).max_redirects(0).http_status_as_error(false).timeout_connect(Some(Duration::from_secs(2))).timeout_global(Some(task.operation_timeout())).build().new_agent();
        Self { origin: format!("http://127.0.0.1:{port}/api"), port, client }
    }

    fn call(&self, path: &str, data: Option<Value>) -> Result<Value, Failure> {
        let url = format!("{}/{}", self.origin, path);
        let mutating = data.is_some();
        let response = if let Some(body) = data {
            let bytes = serde_json::to_vec(&body).map_err(|_| Failure::Invalid)?;
            if path == "delete" {
                self.client.delete(&url).force_send_body().header("Content-Type", "application/json").send(bytes)
            } else {
                self.client.post(&url).header("Content-Type", "application/json").send(bytes)
            }
        } else {
            self.client.get(&url).call()
        }
        .map_err(|_| if mutating { Failure::Unknown } else { Failure::Offline })?;
        if response.status() != 200 {
            return Err(Failure::Failed);
        }
        let mut bytes = Vec::new();
        response.into_body().into_reader().take(2_097_153).read_to_end(&mut bytes).map_err(|_| Failure::Unknown)?;
        if bytes.len() > 2_097_152 {
            return Err(Failure::TooLarge);
        }
        if bytes.is_empty() && path == "delete" {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).map_err(|_| Failure::Invalid)
    }

    fn inventory(&self) -> Report {
        let value = self.call("version", None)?;
        let version = value["version"].as_str().filter(|v| v.len() <= 48 && v.chars().next().is_some_and(|c| c.is_ascii_digit()) && v.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'+'))).ok_or(Failure::Invalid)?;
        let tags = self.call("tags", None)?;
        let active = self.call("ps", None)?;
        Ok(Inventory { port: self.port, version: Some(version.to_owned()), models: inventory(&tags, &active)? })
    }

    fn execute(&self, task: Task, stop: &AtomicBool) -> Report {
        let before = match self.inventory() {
            Err(Failure::Offline) if matches!(task, Task::Scan) => return Ok(Inventory { port: self.port, version: None, models: vec![] }),
            Err(Failure::Offline) if matches!(task, Task::Start) => {
                if stop.load(Ordering::Acquire) {
                    return Err(Failure::Failed);
                }
                start(self.port)?;
                for _ in 0..60 {
                    if stop.load(Ordering::Acquire) {
                        return Err(Failure::Unknown);
                    }
                    std::thread::sleep(Duration::from_millis(200));
                    if let Ok(result) = self.inventory() {
                        return Ok(result);
                    }
                }
                return Err(Failure::Offline);
            }
            result => result?,
        };
        let name = match &task {
            Task::Scan | Task::Start => return Ok(before),
            Task::Load(n, _) | Task::Keep(n, _) | Task::Remove(n, _) | Task::Unload(n) | Task::Pull(n) => n,
        };
        if !valid_name(name) || stop.load(Ordering::Acquire) {
            return Err(Failure::Invalid);
        }
        let model = before.models.iter().find(|m| m.name == *name);
        let loaded = model.is_some_and(|m| m.memory.is_some());
        if model.is_none() && !matches!(task, Task::Pull(_)) {
            return Err(Failure::Changed);
        }
        match &task {
            Task::Load(_, time) | Task::Keep(_, time) => {
                if !loaded && matches!(task, Task::Keep(..)) {
                    return Ok(before);
                }
                let mut data = json!({"model":name,"stream":false});
                if let Some(minutes) = time {
                    data["keep_alive"] = match minutes {
                        0 => json!(-1),
                        t @ (5 | 15 | 30) => json!(format!("{t}m")),
                        _ => return Err(Failure::Invalid),
                    };
                }
                if self.call("generate", Some(data))?["done"] != true {
                    return Err(Failure::Unknown);
                }
            }
            Task::Unload(_) => {
                if !loaded {
                    return Ok(before);
                }
                if self.call("generate", Some(json!({"model":name,"stream":false,"keep_alive":0})))?["done"] != true {
                    return Err(Failure::Unknown);
                }
            }
            Task::Pull(_) => {
                if loaded {
                    return Err(Failure::Busy);
                }
                if self.call("pull", Some(json!({"model":name,"stream":false})))?["status"] != "success" {
                    return Err(Failure::Unknown);
                }
            }
            Task::Remove(_, digest) => {
                if loaded {
                    return Err(Failure::Busy);
                }
                if digest.is_empty() || model.is_none_or(|m| m.digest != *digest) {
                    return Err(Failure::Changed);
                }
                self.call("delete", Some(json!({"model":name})))?;
            }
            _ => return Err(Failure::Invalid),
        }
        for _ in 0..20 {
            let result = self.inventory().map_err(|_| Failure::Unknown)?;
            let found = result.models.iter().find(|m| m.name == *name);
            let active = found.is_some_and(|m| m.memory.is_some());
            if match task {
                Task::Unload(_) => !active,
                Task::Remove(..) => found.is_none(),
                Task::Pull(_) => found.is_some(),
                _ => active,
            } {
                return Ok(result);
            }
            if stop.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Err(Failure::Unknown)
    }
}

fn inventory(tags: &Value, active: &Value) -> Result<Vec<Model>, Failure> {
    let tags = tags["models"].as_array().ok_or(Failure::Invalid)?;
    let running = active["models"].as_array().ok_or(Failure::Invalid)?;
    if tags.len() > 512 || running.len() > 512 {
        return Err(Failure::TooLarge);
    }
    let mut list = Vec::new();
    for row in tags {
        let Some(name) = row["name"].as_str().filter(|n| valid_name(n)) else { continue };
        if !row["remote_host"].is_null() || !row["remote_model"].is_null() {
            continue;
        }
        let digest = row["digest"].as_str().filter(|s| !s.is_empty() && s.len() <= 96 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b':')).ok_or(Failure::Invalid)?;
        let memory = running
            .iter()
            .find(|m| m["digest"] == digest || m["name"] == name)
            .map(|m| {
                let size = m["size"].as_u64().ok_or(Failure::Invalid)?;
                let vram = m["size_vram"].as_u64().filter(|v| *v <= size).ok_or(Failure::Invalid)?;
                Ok(Memory { size, vram, context: m["context_length"].as_u64().filter(|x| *x > 0) })
            })
            .transpose()?;
        list.push(Model { name: name.into(), digest: digest.into(), bytes: row["size"].as_u64().ok_or(Failure::Invalid)?, memory });
    }
    list.sort_by(|a, b| b.memory.is_some().cmp(&a.memory.is_some()).then(a.name.cmp(&b.name)));
    Ok(list)
}

pub(super) fn handle(number: u16, task: Task, stop: &AtomicBool) -> Report {
    let number = match number {
        0 => port(&std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "127.0.0.1:11434".into()))?,
        1..=1023 => return Err(Failure::Invalid),
        p => p,
    };
    let _guard = if matches!(task, Task::Scan) { None } else { Some(CHANGING.try_lock().map_err(|_| Failure::Busy)?) };
    Api::new(number, &task).execute(task, stop)
}

#[cfg(test)]
mod tests;
