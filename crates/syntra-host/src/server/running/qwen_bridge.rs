use super::*;
#[cfg(test)]
mod tests;

const LINE_LIMIT: usize = 32 << 20;

struct Commands {
    line: Vec<u8>,
    send: Sender<Vec<u8>>,
    stop: Receiver<()>,
}

impl Write for Commands {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        let end = memchr::memchr(b'\n', input);
        let size = end.unwrap_or(input.len());
        if self.line.len() + size > LINE_LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.line.extend_from_slice(&input[..size]);
        if end.is_none() {
            return Ok(size);
        }
        let line = std::mem::take(&mut self.line);
        select_biased! {
            recv(self.stop) -> _ => Err(io::ErrorKind::BrokenPipe.into()),
            send(self.send, line) -> result => result.map(|_| size + 1).map_err(|_| io::ErrorKind::BrokenPipe.into()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn forward(line: &mut Vec<u8>, process: ProcessId, shared: &Shared, out: &Outbox, kill: &Receiver<()>) -> bool {
    if line.len() > LINE_LIMIT || memchr::memchr(b'\n', line).is_some() {
        return false;
    }
    line.push(b'\n');
    read_pipe(line.as_slice(), process, Pipe::Stdout, &shared.stdout, &out.bulk, kill)
}

pub(super) fn supervise(process: ProcessId, (mut launch, executable, existing_only): (Launch, String, bool), out: &Outbox, shared: Arc<Shared>, wake: Receiver<()>, kill: Receiver<()>, settled: &mut bool) -> Result<(), HostError> {
    launch.cwd = qwen::workspace(&launch.cwd)?;
    let cwd = launch.cwd.clone();
    let launcher = resolve::launcher(&launch, &executable).to_owned();
    let mut lease = out.qwen.acquire_mode(&out.usage, process, executable, launch, existing_only)?;
    let endpoint = loop {
        if let Some(endpoint) = lease.endpoint()? {
            break endpoint;
        }
        if kill.recv_timeout(Duration::from_millis(25)).is_ok() {
            return Err(HostError::cancelled());
        }
    };
    if shared.state().stop.is_some() {
        return Err(HostError::cancelled());
    }
    let (cancel, stop) = bounded(0);
    let (send, commands) = bounded(0);
    let (output, events) = bounded(0);
    let settling = bounded(0).1;
    let (done, completed) = bounded(1);
    let (closed, drained) = bounded(1);
    let (start, started) = bounded::<()>(2);
    let input = Commands { line: Vec::new(), send, stop: stop.clone() };
    let (writer, control, ready) = (shared.clone(), out.clone(), started.clone());
    thread::Builder::new().name("qwen-commands".into()).spawn(move || {
        if ready.recv().is_ok() {
            pump(process, input, &writer, (wake, settling), &control);
            let _ = closed.send(());
        }
    })?;
    let workspace = lease.route()?;
    let (registered, identity) = bounded(1);
    let generation = endpoint.generation.clone();
    let (registry, late, worker_generation) = (out.qwen.clone(), identity.clone(), generation.clone());
    thread::Builder::new().name("qwen-http".into()).spawn(move || {
        if started.recv().is_ok() {
            let result = qwen::run(endpoint, workspace, commands, output, stop, registered);
            let detached = registry.detach(process, &worker_generation, &late);
            let _ = done.send((result, detached));
        }
    })?;
    out.notify(FromHost::Spawned { process, os_pid: lease.pid, executable: launcher, cwd }).map_err(|_| HostError::cancelled())?;
    *settled = false;
    let _ = start.send(());
    let _ = start.send(());
    let health = crossbeam_channel::tick(Duration::from_millis(200));
    let mut truncated = false;
    let code = loop {
        select_biased! {
            recv(kill) -> _ => break None,
            recv(out.abort) -> _ => break None,
            recv(health) -> _ => if !lease.alive() { break Some(1) },
            recv(events) -> event => match event {
                Ok(mut line) => if !forward(&mut line, process, &shared, out, &kill) {
                    truncated = true;
                    break Some(1);
                },
                Err(_) => break Some(if matches!(completed.recv_timeout(Duration::from_millis(500)), Ok((Ok(()), true))) { 0 } else { 1 }),
            },
        }
    };
    drop(cancel);
    drop(events);
    shared.state().closed = true;
    let _ = shared.wake.try_send(());
    truncated |= !out.qwen.detach(process, &generation, &identity);
    let cleanup = lease.release();
    truncated |= drained.recv_timeout(Duration::from_millis(200)).is_err();
    *settled = out.notify(FromHost::Exited { process, code, signal: None, truncated, cleanup }).is_ok();
    Ok(())
}
