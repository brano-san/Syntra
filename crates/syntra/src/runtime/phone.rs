use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::AtomicU64;
use syntra_core::session::Activity;
use syntra_ui::effect::{PhoneRequest, PhoneStatus};

const WINDOW: Duration = Duration::from_secs(120);
const REFRESH: Duration = Duration::from_secs(1);
const MAX_CHATS: usize = 24;

#[derive(Default)]
struct Gate {
    closed: AtomicBool,
    confirmed: AtomicU64,
}

pub(super) struct Panel {
    gate: Arc<Gate>,
    state: Receiver<PhoneStatus>,
    snapshots: Sender<SnapshotData>,
    aliases: std::hash::RandomState,
    pub(super) next: Instant,
    refresh: Instant,
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.gate.closed.store(true, Ordering::Release);
    }
}

struct SnapshotData {
    at: i64,
    rows: Vec<(u8, u64, u8)>,
}

impl SnapshotData {
    fn from_sessions<'a>(sessions: impl Iterator<Item = SessionSummary<'a>>, settings: &Settings, aliases: &std::hash::RandomState) -> Self {
        use std::hash::BuildHasher;
        let mut rows = std::collections::BinaryHeap::new();
        for session in sessions.filter(|s| !s.meta.archived && settings.enabled(s.meta.provider)) {
            let kind = match session.activity {
                Activity::NeedsAnswer => 1,
                _ if session.failure.is_some() => 3,
                Activity::Running => 2,
                Activity::Quiet => match session.last_outcome {
                    Some(TurnOutcome::Failed { .. }) => 3,
                    Some(TurnOutcome::Completed) => 4,
                    _ => continue,
                },
            };
            let provider = match session.meta.provider {
                ProviderKind::Claude => 1,
                ProviderKind::Codex => 2,
                ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => continue,
            };
            rows.push((kind, std::cmp::Reverse(session.meta.id.0), provider));
            if rows.len() > MAX_CHATS {
                rows.pop();
            }
        }
        let rows = rows.into_sorted_vec().into_iter().map(|(kind, id, provider)| (kind, aliases.hash_one(id.0), provider)).collect();
        Self { at: unix_ms(), rows }
    }

    fn send(&self, out: &mut impl Write) -> io::Result<()> {
        if !(0..=5000).contains(&unix_ms().saturating_sub(self.at)) {
            return out.write_all(&[3]);
        }
        let mut data = vec![2];
        data.extend_from_slice(&self.at.to_be_bytes());
        data.push(self.rows.len() as u8);
        for (kind, id, provider) in &self.rows {
            data.extend_from_slice(&[*kind, *provider]);
            data.extend_from_slice(&id.to_be_bytes());
        }
        out.write_all(&data)
    }
}

impl Engine {
    pub(super) fn phone(&mut self, request: PhoneRequest) {
        match request {
            PhoneRequest::Revoke => {
                self.phone = None;
                self.emit(Update::Phone(PhoneStatus::Off));
            }
            PhoneRequest::Confirm(ticket) => {
                if let Some(p) = &self.phone {
                    p.gate.confirmed.store(ticket, Ordering::Release);
                }
            }
            PhoneRequest::Networks | PhoneRequest::Listen(_) => {
                if self.phone.is_some() {
                    return;
                }
                let (events, state) = bounded(5);
                let (snapshots, rx) = bounded(1);
                let gate = Arc::new(Gate::default());
                let guard = gate.clone();
                let result = thread::Builder::new().name("phone".into()).spawn(move || {
                    if serve(request, &events, rx, &guard).is_err() {
                        let _ = events.try_send(PhoneStatus::Failed);
                    }
                });
                if result.is_err() {
                    self.emit(Update::Phone(PhoneStatus::Failed));
                    return;
                }
                self.phone = Some(Panel { gate, state, snapshots, aliases: std::hash::RandomState::new(), next: self.now, refresh: self.now });
            }
        }
    }

    pub(super) fn tick_phone(&mut self) {
        let Some(p) = self.phone.as_mut().filter(|p| self.now >= p.next) else { return };
        p.next = self.now + Duration::from_millis(300);
        let refresh = self.now >= p.refresh;
        if refresh {
            p.refresh = self.now + REFRESH;
        }
        let Some(p) = &self.phone else { return };
        if refresh && p.snapshots.is_empty() {
            let _ = p.snapshots.try_send(SnapshotData::from_sessions(self.session_summaries(), &self.settings, &p.aliases));
        }
        let state = match p.state.try_recv() {
            Ok(s) => s,
            Err(crossbeam_channel::TryRecvError::Empty) => return,
            Err(_) => PhoneStatus::Failed,
        };
        if matches!(state, PhoneStatus::Failed | PhoneStatus::Expired | PhoneStatus::Networks(_)) {
            self.phone = None;
        }
        self.emit(Update::Phone(state));
    }
}

fn networks() -> io::Result<Vec<(Ipv4Addr, Ipv4Addr)>> {
    let mut addresses: Vec<_> = if_addrs::get_if_addrs()?
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) if a.ip.is_private() && !i.is_p2p && !a.netmask.is_unspecified() => Some((a.ip, a.netmask)),
            _ => None,
        })
        .collect();
    addresses.sort_unstable();
    addresses.dedup();
    addresses.truncate(16);
    Ok(addresses)
}

fn serve(request: PhoneRequest, events: &Sender<PhoneStatus>, rx: Receiver<SnapshotData>, gate: &Gate) -> io::Result<()> {
    let networks = networks()?;
    let PhoneRequest::Listen(ip) = request else {
        let _ = events.try_send(PhoneStatus::Networks(networks.into_iter().map(|i| i.0).collect()));
        return Ok(());
    };
    let (_, mask) = networks.into_iter().find(|pair| pair.0 == ip).ok_or(io::ErrorKind::AddrNotAvailable)?;
    if gate.closed.load(Ordering::Acquire) {
        return Ok(());
    }
    let server = Server::bind(ip, mask)?;
    let _ = events.try_send(server.qr()?);
    server.listen(events, rx, gate)
}

struct Server {
    address: SocketAddrV4,
    mask: Ipv4Addr,
    listener: TcpListener,
    tls: Arc<rustls::ServerConfig>,
    certificate: Vec<u8>,
}

struct Guest {
    peer: Ipv4Addr,
    proof: [u8; 32],
    code: u32,
    request: u64,
    linked: bool,
}

impl Server {
    fn bind(ip: Ipv4Addr, mask: Ipv4Addr) -> io::Result<Self> {
        let listener = TcpListener::bind((ip, 0))?;
        let SocketAddr::V4(address) = listener.local_addr()? else { return Err(io::ErrorKind::AddrNotAvailable.into()) };
        listener.set_nonblocking(true)?;
        let key = rcgen::generate_simple_self_signed(vec![ip.to_string()]).map_err(io::Error::other)?;
        let der = key.cert.der().clone();
        let certificate = der.to_vec();
        #[expect(deprecated, reason = "Share the existing ring backend with the release verifier and the ephemeral certificate generator")]
        let tls = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(io::Error::other)?
            .with_no_client_auth()
            .with_single_cert(vec![der], rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into())
            .map_err(io::Error::other)?;
        Ok(Self { address, mask, listener, tls: Arc::new(tls), certificate })
    }

    fn link(&self) -> String {
        format!("syntra://pair/{}/{}", self.address, URL_SAFE_NO_PAD.encode(&self.certificate))
    }

    fn qr(&self) -> io::Result<PhoneStatus> {
        let qr = qrcode::QrCode::new(self.link()).map_err(|_| io::ErrorKind::InvalidData)?;
        let width = qr.width();
        let modules = qr.into_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect::<Vec<_>>().into();
        Ok(PhoneStatus::Pairing { address: self.address, width, modules })
    }

    fn local_peer(&self, ip: Ipv4Addr) -> bool {
        (ip.is_private() || self.address.ip().is_loopback() && ip.is_loopback()) && (ip & self.mask) == (*self.address.ip() & self.mask)
    }

    fn listen(&self, events: &Sender<PhoneStatus>, rx: Receiver<SnapshotData>, gate: &Gate) -> io::Result<()> {
        let start = SystemTime::now();
        let mut guest: Option<Guest> = None;
        let mut snapshot = None;
        let mut next = Instant::now();
        while !gate.closed.load(Ordering::Acquire) {
            if guest.as_ref().is_none_or(|g| !g.linked) && start.elapsed().map_or(true, |t| t >= WINDOW) {
                let _ = events.try_send(PhoneStatus::Expired);
                return Ok(());
            }
            if let Some(g) = guest.as_mut().filter(|g| !g.linked && gate.confirmed.load(Ordering::Acquire) == g.request) {
                g.linked = true;
                let _ = events.try_send(PhoneStatus::Linked(g.peer));
            }
            if let Ok(data) = rx.try_recv() {
                snapshot = Some(data);
            }
            if Instant::now() < next {
                thread::sleep(Duration::from_millis(50));
                continue;
            }
            match self.listener.accept() {
                Ok((stream, SocketAddr::V4(addr))) if self.local_peer(*addr.ip()) => {
                    next = Instant::now() + Duration::from_millis(250);
                    if let Ok(mut channel) = self.channel(stream) {
                        if let Ok(token) = channel.read_token() {
                            if gate.closed.load(Ordering::Acquire) {
                                break;
                            }
                            if guest.as_ref().is_none_or(|g| !g.linked) && start.elapsed().map_or(true, |t| t >= WINDOW) {
                                let _ = events.try_send(PhoneStatus::Expired);
                                return Ok(());
                            }
                            if guest.is_none() {
                                let mut random = [0u8; 12];
                                ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut random).map_err(|_| io::ErrorKind::Other)?;
                                let code = u32::from_be_bytes([random[0], random[1], random[2], random[3]]) % 100_000_000;
                                let request = u64::from_be_bytes(random[4..].try_into().map_err(|_| io::ErrorKind::InvalidData)?).max(1);
                                let peer = *addr.ip();
                                guest = Some(Guest { peer, proof: token, code, request, linked: false });
                                let _ = events.try_send(PhoneStatus::Verify { peer, code, request });
                            }
                            if let Some(g) = guest.as_ref().filter(|g| g.peer == *addr.ip() && g.proof == token) {
                                if !g.linked {
                                    let _ = channel.0.write_all(&[1]).and_then(|_| channel.0.write_all(&g.code.to_be_bytes()));
                                } else if let Some(data) = &snapshot {
                                    let _ = data.send(&mut channel.0);
                                }
                            } else {
                                let _ = channel.0.write_all(&[0]);
                            }
                            let _ = channel.0.flush();
                        }
                    }
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(80)),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn channel(&self, stream: TcpStream) -> io::Result<Channel> {
        stream.set_nonblocking(false)?;
        let conn = rustls::ServerConnection::new(self.tls.clone()).map_err(io::Error::other)?;
        let stream = Timed(stream, Instant::now() + Duration::from_secs(3));
        Ok(Channel(rustls::StreamOwned::new(conn, stream)))
    }
}

struct Timed(TcpStream, Instant);
impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.set_read_timeout(Some(self.1.checked_duration_since(Instant::now()).ok_or(io::ErrorKind::TimedOut)?))?;
        self.0.read(buf)
    }
}
impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.set_write_timeout(Some(self.1.checked_duration_since(Instant::now()).ok_or(io::ErrorKind::TimedOut)?))?;
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

struct Channel(rustls::StreamOwned<rustls::ServerConnection, Timed>);
impl Channel {
    fn read_token(&mut self) -> io::Result<[u8; 32]> {
        use sha2::Digest;
        let mut request = [0u8; 33];
        self.0.read_exact(&mut request)?;
        if request[0] != 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(sha2::Sha256::digest(request).into())
    }
}

#[cfg(test)]
mod tests;
