use super::*;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader};

#[derive(Default)]
pub(super) struct Frame {
    id: Option<String>,
    event: String,
    data: String,
}

fn read(reader: impl Read, send: Sender<Result<Frame>>, stop: Receiver<()>) -> Result<()> {
    let mut reader = BufReader::new(reader);
    let mut frame = Frame::default();
    let mut line = Vec::new();
    let mut cr = false;
    let mut first = true;
    loop {
        if !matches!(stop.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
            return Err("closed");
        }
        let bytes = reader.fill_buf().map_err(|_| "disconnected")?;
        if bytes.is_empty() {
            return Ok(());
        }
        let n = memchr::memchr2(b'\n', b'\r', bytes).unwrap_or(bytes.len());
        if line.len() + n + frame.data.len() > MAX_BODY {
            return Err("capacity");
        }
        line.extend_from_slice(&bytes[..n]);
        let sep = bytes.get(n).copied();
        reader.consume(n + usize::from(sep.is_some()));
        if cr && sep == Some(b'\n') && line.is_empty() {
            cr = false;
            continue;
        }
        cr = sep == Some(b'\r');
        if sep.is_none() {
            continue;
        }
        let text = std::str::from_utf8(&line).map_err(|_| "invalid_utf8")?;
        let text = if first { text.trim_start_matches('\u{feff}') } else { text };
        first = false;
        if text.is_empty() {
            if !frame.data.is_empty() {
                frame.data.pop();
                send.send(Ok(std::mem::take(&mut frame))).map_err(|_| "closed")?;
            } else {
                frame = Frame::default()
            }
        } else {
            let (field, value) = text.split_once(':').unwrap_or((text, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "id" if value.len() <= 256 && !value.chars().any(char::is_control) => frame.id = Some(value.into()),
                "id" => return Err("invalid_id"),
                "event" if value.len() <= 128 => frame.event = value.into(),
                "data" => {
                    frame.data.push_str(value);
                    frame.data.push('\n')
                }
                _ => {}
            }
        }
        line.clear()
    }
}

pub(super) struct Subscription {
    pub events: Receiver<Result<Frame>>,
    epoch: Option<String>,
    cursor: Option<String>,
    seen: VecDeque<String>,
    generation: String,
    workspace: String,
    failures: usize,
    connected: std::time::Instant,
}

fn relevant(event: &str, data: &Value, session: &str) -> Result<bool> {
    if data.get("type").is_some_and(|t| t != event) || data.get("sessionId").is_some_and(|id| id != session) {
        return Err("history_unverified");
    }
    let nested = data["data"].get("sessionId");
    if event == "sub_session_task_changed" {
        return Ok(nested.is_some_and(|id| id == session));
    }
    if nested.is_some_and(|id| id != session) {
        return Err("history_unverified");
    }
    Ok(true)
}

impl Subscription {
    fn subscribe(http: &Http, cursor: Option<&str>, epoch: Option<&str>) -> Result<(Receiver<Result<Frame>>, Option<String>)> {
        if !matches!(http.stop.try_recv(), Err(crossbeam_channel::TryRecvError::Empty)) {
            return Err("closed");
        }
        let mut req = http.stream.get(format!("{}/session/{}/events", http.url, http.session)).header("Accept", "text/event-stream").header("Authorization", http.token.clone()).header("X-Qwen-Client-Id", &http.client);
        if let Some(id) = cursor {
            req = req.header("Last-Event-ID", id);
            if let Some(epoch) = epoch {
                req = req.header("X-Qwen-Event-Epoch", epoch)
            }
        }
        let res = req.call().map_err(|_| "disconnected")?;
        match res.status().as_u16() {
            200 => {}
            404 => return Err("session_died"),
            409 | 410 => return Err("stale_cursor"),
            503 => return Err("capacity"),
            _ => return Err("unsupported"),
        }
        if !res.headers().get("content-type").and_then(|v| v.to_str().ok()).and_then(|s| s.split(';').next()).is_some_and(|s| s.trim().eq_ignore_ascii_case("text/event-stream")) {
            return Err("unsupported");
        }
        let next = res.headers().get("x-qwen-event-epoch").and_then(|v| v.to_str().ok()).filter(|s| s.len() <= 256).map(String::from);
        let (send, events) = bounded(1);
        let stop = http.stop.clone();
        std::thread::Builder::new()
            .name("qwen-events".into())
            .spawn(move || {
                let result = read(res.into_body().into_reader(), send.clone(), stop);
                if let Err(e) = result {
                    let _ = send.send(Err(e));
                }
            })
            .map_err(|_| "capacity")?;
        Ok((events, next))
    }

    pub(super) fn start(http: &Http, generation: String, workspace: String, saved: Option<&syntra_core::session::QwenCursor>) -> Result<Self> {
        let mut cursor = saved.map(|s| s.id.clone());
        let previous = saved.and_then(|s| s.epoch.as_deref());
        let (events, epoch) = match Self::subscribe(http, cursor.as_deref(), previous) {
            Ok(pair) if cursor.is_none() || previous == pair.1.as_deref() => pair,
            Ok(_) | Err("stale_cursor") if cursor.is_some() => {
                cursor = None;
                Self::subscribe(http, None, None)?
            }
            Ok(_) => return Err("daemon_restarted"),
            Err(e) => return Err(e),
        };
        let seen = cursor.iter().cloned().collect();
        Ok(Self { events, epoch, cursor, seen, generation, workspace, failures: 0, connected: std::time::Instant::now() })
    }

    fn reconnect(&mut self, http: &Http, sink: &Sink<'_>, evicted: bool) -> Result<()> {
        if self.connected.elapsed() >= Duration::from_secs(30) {
            self.failures = 0;
        }
        loop {
            self.failures += 1;
            if self.failures > 4 {
                return Err("daemon_lost");
            }
            if !matches!(sink.stop.recv_timeout(Duration::from_millis(100 << self.failures)), Err(crossbeam_channel::RecvTimeoutError::Timeout)) {
                return Err("closed");
            }
            match Self::subscribe(http, self.cursor.as_deref(), self.epoch.as_deref()) {
                Ok((events, epoch)) => {
                    if epoch != self.epoch {
                        return Err("daemon_restarted");
                    }
                    self.events = events;
                    self.connected = std::time::Instant::now();
                    if evicted || self.cursor.is_none() {
                        sink.send(http.sync()?)?
                    }
                    return Ok(());
                }
                Err("stale_cursor") if self.cursor.is_some() => self.cursor = None,
                Err("disconnected") => {}
                Err(code) => return Err(code),
            }
        }
    }

    fn drain_gap(&mut self, http: &Http, sink: &Sink<'_>) -> Result<()> {
        let deadline = crossbeam_channel::after(Duration::from_secs(12));
        self.cursor = None;
        let mut last = None;
        let mut budget = 32usize << 20;
        loop {
            let frame = select_biased! {
                recv(sink.stop)->_=>return Err("closed"),
                recv(deadline)->_=>return Err("timeout"),
                recv(self.events)->frame=>match frame {
                    Err(_) | Ok(Err("disconnected"))=>return self.reconnect(http,sink,true),
                    Ok(value)=>value?,
                },
            };
            budget = budget.checked_sub(frame.data.len().max(1)).ok_or("history_limit")?;
            let data: Value = serde_json::from_str(&frame.data).map_err(|_| "invalid_json")?;
            let name = if frame.event.is_empty() { data["type"].as_str().ok_or("invalid_event")? } else { &frame.event };
            if !relevant(name, &data, &http.session)? {
                continue;
            }
            match name {
                "session_died" | "session_closed" => return Err("session_died"),
                "client_evicted" => return self.reconnect(http, sink, true),
                "state_resync_required" if data["data"]["reason"] == "epoch_reset" => return Err("daemon_restarted"),
                "replay_complete" => {
                    sink.send(http.sync()?)?;
                    self.cursor = last;
                    return Ok(());
                }
                _ => {}
            }
            if let Some(id) = frame.id {
                last = (!id.is_empty()).then_some(id);
            }
        }
    }

    pub(super) fn apply(&mut self, frame: Option<Result<Frame>>, http: &Http, sink: &Sink<'_>) -> Result<()> {
        let frame = match frame {
            None | Some(Err("disconnected")) => return self.reconnect(http, sink, false),
            Some(result) => result?,
        };
        let data: Value = serde_json::from_str(&frame.data).map_err(|_| "invalid_json")?;
        let event = if frame.event.is_empty() { data["type"].as_str().ok_or("invalid_event")? } else { &frame.event };
        if !relevant(event, &data, &http.session)? {
            return Ok(());
        }
        if event == "session_died" {
            return Err("session_died");
        }
        if event == "client_evicted" {
            return self.reconnect(http, sink, true);
        }
        let reset = frame.id.as_deref() == Some("");
        let id = frame.id.filter(|id| !id.is_empty());
        if event == "state_resync_required" {
            match data["data"]["reason"].as_str() {
                Some("epoch_reset") => return Err("daemon_restarted"),
                Some("ring_evicted" | "seeded_replay_not_in_ring" | "replay_budget_exceeded") => return self.drain_gap(http, sink),
                _ => sink.send(http.sync()?)?,
            }
        } else {
            if id.as_ref().is_some_and(|key| self.seen.contains(key)) {
                return Ok(());
            }
            sink.send(json!({"type":"event","event":event,"data":data,"id":id,"generation":self.generation,"workspace":self.workspace,"epoch":self.epoch}))?;
        }
        if let Some(key) = &id {
            if !matches!(event, "ping" | "heartbeat" | "replay_complete" | "state_resync_required") {
                self.failures = 0;
            }
            if self.seen.len() >= 1024 {
                self.seen.pop_front();
            }
            self.seen.push_back(key.clone());
        }
        if id.is_some() || reset {
            self.cursor = id;
        }
        Ok(())
    }
}
