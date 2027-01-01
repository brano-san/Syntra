use super::*;

pub(super) type Stream = BufReader<ureq::BodyReader<'static>>;

pub(super) fn frame(reader: &mut impl BufRead) -> io::Result<Value> {
    let mut line = Vec::new();
    let mut data = Vec::new();
    loop {
        line.clear();
        let limit = MAX_BODY.saturating_sub(data.len());
        let n = reader.by_ref().take(limit as u64 + 1).read_until(b'\n', &mut line)?;
        if n == 0 || !line.ends_with(b"\n") || n > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if line.is_empty() && !data.is_empty() {
            return Ok(serde_json::from_slice(&data)?);
        }
        if let Some(value) = line.strip_prefix(b"data:") {
            if !data.is_empty() {
                data.push(b'\n');
            }
            data.extend_from_slice(value.strip_prefix(b" ").unwrap_or(value));
        }
    }
}

impl Client {
    pub(super) fn subscribe(&self) -> Result<Stream, HostError> {
        let response = self.events()?;
        if matches!(response.status().as_u16(), 401 | 403) {
            return Err(authentication());
        }
        if response.status() != 200 || !http::content_type(&response, "text/event-stream") {
            return Err(incompatible());
        }
        let mut reader = BufReader::new(response.into_body().into_reader());
        if frame(&mut reader).map_err(|_| incompatible())?["type"] != "server.connected" {
            return Err(incompatible());
        }
        Ok(reader)
    }
}

fn reconnect(client: &Client, output: &Output, failures: &mut u32) -> Option<Stream> {
    while *failures < 5 {
        let mut jitter = [0];
        let _ = getrandom::fill(&mut jitter);
        let backoff = Duration::from_millis((150_u64 << *failures) + u64::from(jitter[0]) / 2);
        *failures += 1;
        if !matches!(output.cancelled.recv_timeout(backoff), Err(crossbeam_channel::RecvTimeoutError::Timeout)) {
            return None;
        }
        match client.subscribe() {
            Ok(reader) => return output.send(json!({"reconnect":true})).then_some(reader),
            Err(error) if error.kind == HostErrorKind::Io => continue,
            Err(_) => return None,
        }
    }
    None
}

pub(super) fn listen(mut reader: Stream, client: &Client, output: &Output, shared: &Arc<Shared>) {
    let mut failures = 0;
    loop {
        let opened = Instant::now();
        let mut events = super::v2::Events::default();
        while let Ok(envelope) = frame(&mut reader) {
            if matches!(envelope["type"].as_str(), Some("server.connected" | "server.disposed" | "location.shutdown")) {
                break;
            }
            let Some(event) = events.convert(&envelope) else { continue };
            if !output.send(event) {
                return;
            }
        }
        drop(reader);
        if opened.elapsed() >= Duration::from_secs(20) {
            failures = 0;
        }
        if shared.state().closed {
            return;
        }
        let Some(next) = reconnect(client, output, &mut failures) else {
            if !shared.state().closed {
                Running(shared.clone()).stop(Instant::now());
            }
            return;
        };
        reader = next;
    }
}
