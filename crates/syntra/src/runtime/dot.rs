use super::*;
use syntra_core::target::TargetPath;
use syntra_providers::codex::dot::{Error as ProtocolError, Event, Protocol};
use syntra_providers::LaunchPlan;
use syntra_ui::dot::{Input, State, Terminal};

const STARTUP: Duration = Duration::from_secs(40);
const FRAME_DELAY: Duration = Duration::from_millis(16);

pub(super) struct Panel {
    id: ConnectionId,
    root: TargetPath,
    launched: bool,
    executable: Option<String>,
    protocol: Protocol,
    screen: Terminal,
    size: (u16, u16),
    requested_size: Option<(u16, u16)>,
    started: bool,
    timeout: Option<Instant>,
    paint: Option<Instant>,
    writing: bool,
    queue: VecDeque<Vec<u8>>,
}

impl Panel {
    pub fn deadline(&self) -> Option<Instant> {
        self.timeout.into_iter().chain(self.paint).min()
    }

    fn send_size(&mut self, host: &mut dyn HostPort) -> Result<()> {
        if self.started && self.requested_size != Some(self.size) {
            let (rows, cols) = self.size;
            let bytes = self.protocol.resize(rows, cols).map_err(|_| Error::InvalidData)?;
            self.write(host, bytes)?;
            self.requested_size = Some(self.size);
        }
        Ok(())
    }

    fn write(&mut self, host: &mut dyn HostPort, bytes: Vec<u8>) -> Result<()> {
        if self.writing {
            if self.queue.len() >= 256 || self.queue.iter().map(Vec::len).sum::<usize>() + bytes.len() > 512 * 1024 {
                return Err(Error::Busy);
            }
            self.queue.push_back(bytes);
            return Ok(());
        }
        self.writing = true;
        host.send(HostCommand::Write { connection: self.id, bytes, urgent: false, tag: None })
    }

    fn send_input(&mut self, host: &mut dyn HostPort, input: &[u8]) -> Result<()> {
        if input.is_empty() || input.len() > 16 * 1024 {
            return Err(Error::InvalidData);
        }
        let bytes = self.protocol.input(input).map_err(|_| Error::InvalidData)?;
        self.write(host, bytes)
    }

    fn event(&mut self, host: &mut dyn HostPort, event: &HostEvent, now: Instant) -> Result<()> {
        match event {
            HostEvent::Spawned { executable, .. } => {
                self.executable = Some(executable.clone());
                let bytes = self.protocol.init().map_err(|_| Error::InvalidData)?;
                self.write(host, bytes)
            }
            HostEvent::Written { .. } => {
                self.writing = false;
                if let Some(line) = self.queue.pop_front() {
                    self.write(host, line)?;
                }
                Ok(())
            }
            HostEvent::Line { bytes, .. } => {
                let event = self.protocol.decode(bytes).map_err(|err| if matches!(err, ProtocolError::Unsupported) { Error::Unsupported } else { Error::InvalidData })?;
                match event {
                    Event::Initialized => {
                        let exe = self.executable.as_deref().ok_or(Error::InvalidData)?;
                        let (rows, cols) = self.size;
                        for line in self.protocol.spawn(exe, &self.root.path, rows, cols).map_err(|_| Error::InvalidData)? {
                            self.write(host, line)?;
                        }
                        self.requested_size = Some(self.size);
                    }
                    Event::Spawned => {
                        self.started = true;
                        self.send_size(host)?;
                    }
                    Event::Output(data) => {
                        let reply = self.screen.process(&data);
                        if !reply.is_empty() {
                            self.send_input(host, &reply)?;
                        }
                        self.timeout = None;
                        self.paint.get_or_insert(now + FRAME_DELAY);
                    }
                    Event::Exited(0) => return Err(Error::Closed),
                    Event::Exited(_) => return Err(Error::Unsupported),
                    Event::Ignore => {}
                }
                Ok(())
            }
            HostEvent::SpawnFailed { .. } => Err(Error::Unsupported),
            _ => Err(Error::InvalidData),
        }
    }
}

fn size(rows: u16, cols: u16) -> (u16, u16) {
    (rows.clamp(2, 100), cols.clamp(2, 240))
}

impl Engine {
    pub(super) fn open_dot(&mut self, connection: ConnectionId, root: TargetPath, rows: u16, cols: u16) {
        if !self.settings.codex || self.dot.is_some() || self.processes.contains_key(&connection) || self.sides.contains_key(&connection) || root.path.is_empty() || root.path.contains('\0') {
            self.emit(Update::Dot { connection, state: State::Unavailable });
            return;
        }
        let (rows, cols) = size(rows, cols);
        let target = root.target.clone();
        self.dot = Some(Panel {
            id: connection,
            root,
            launched: false,
            executable: None,
            protocol: Protocol::default(),
            screen: Terminal::new(rows, cols),
            size: (rows, cols),
            requested_size: None,
            started: false,
            timeout: Some(self.now + STARTUP),
            paint: None,
            writing: false,
            queue: VecDeque::new(),
        });
        self.connect(target.clone());
        self.launch_dot(&target);
    }

    pub(super) fn launch_dot(&mut self, target: &Target) {
        let Some(host) = self.hosts.get(target).filter(|h| h.ready) else { return };
        let Some(dot) = self.dot.as_mut().filter(|d| !d.launched && &d.root.target == target) else { return };
        let launch = LaunchPlan { program: "codex".into(), args: vec!["app-server".into()], cwd: dot.root.path.to_string(), env: vec![] };
        dot.launched = true;
        if self.ports.host.send(HostCommand::Spawn { generation: host.generation, connection: dot.id, launch }).is_err() {
            self.finish_dot(State::Error);
        }
    }

    pub(super) fn dot_lost(&mut self, target: &Target) {
        if self.dot.as_ref().is_some_and(|d| &d.root.target == target) {
            self.finish_dot(State::Error);
        }
    }

    pub(super) fn dot_event(&mut self, event: &HostEvent) -> bool {
        use HostEvent::*;
        let id = match event {
            Spawned { connection, .. } | SpawnFailed { connection, .. } | Written { connection, .. } | Line { connection, .. } | LineTooLong { connection, .. } | Exited { connection, .. } => *connection,
            _ => return false,
        };
        let Some(dot) = self.dot.as_mut().filter(|d| d.id == id) else { return false };
        if let Err(e) = dot.event(self.ports.host.as_mut(), event, self.now) {
            let state = match e {
                Error::Unsupported => State::Unavailable,
                Error::Closed => State::Closed,
                _ => State::Error,
            };
            self.finish_dot(state);
        }
        true
    }

    pub(super) fn tick_dot(&mut self) {
        let Some(dot) = self.dot.as_mut() else { return };
        if dot.timeout.is_some_and(|end| end <= self.now) {
            self.finish_dot(State::Error);
        } else if dot.paint.is_some_and(|due| due <= self.now) {
            dot.paint = None;
            let update = Update::Dot { connection: dot.id, state: dot.screen.snapshot() };
            self.emit(update);
        }
    }

    pub(super) fn dot_input(&mut self, connection: ConnectionId, input: Input) {
        let Some(dot) = self.dot.as_mut().filter(|d| d.id == connection && d.started) else { return };
        if dot.send_input(self.ports.host.as_mut(), &input.into_bytes()).is_err() {
            self.finish_dot(State::Error);
        }
    }

    pub(super) fn resize_dot(&mut self, connection: ConnectionId, rows: u16, cols: u16) {
        let (rows, cols) = size(rows, cols);
        let Some(dot) = self.dot.as_mut().filter(|d| d.id == connection && d.size != (rows, cols)) else { return };
        dot.screen.resize(rows, cols);
        dot.size = (rows, cols);
        if dot.send_size(self.ports.host.as_mut()).is_err() {
            self.finish_dot(State::Error);
        }
    }

    pub(super) fn close_dot(&mut self, connection: ConnectionId) {
        if self.dot.as_ref().is_some_and(|d| d.id == connection) {
            self.stop_dot();
        }
    }

    pub(super) fn stop_dot(&mut self) {
        self.finish_dot(State::Closed);
    }

    fn finish_dot(&mut self, state: State) {
        let Some(mut dot) = self.dot.take() else { return };
        let connection = dot.id;
        if dot.launched {
            if let Ok(bytes) = dot.protocol.kill() {
                let _ = self.ports.host.send(HostCommand::Write { connection, bytes, urgent: true, tag: None });
            }
            if self.ports.host.send(HostCommand::Kill { connection, grace: Duration::from_millis(400) }).is_err() {
                self.report.left_running = None;
            }
        }
        if self.closing.is_none() {
            self.emit(Update::Dot { connection, state });
        }
    }
}
