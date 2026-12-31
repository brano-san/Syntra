use crate::frame::{self, FrameError};
use crate::proto::*;
use crate::{requests, resolve};
use crossbeam_channel::{bounded, never, select, select_biased, Receiver, Sender};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::thread;
use std::time::{Duration, Instant};

mod running;
use running::Running;
pub use crate::resolve::facts;
#[cfg(unix)]
pub use crate::process::reap;

const CLEANUP_TIME: Duration = Duration::from_millis(900);
const FLUSH_TIME: Duration = Duration::from_millis(50);
const MAX_DEFERRED_REPLIES: usize = 132;

pub fn serve(mut input: impl Read + Send + 'static, mut output: impl Write + Send + 'static) -> Result<(), FrameError> {
    let version = frame::handshake_server(&mut input, &mut output)?;
    let (tx, rx) = bounded(32);
    let (errors, failed) = bounded(1);
    thread::Builder::new().name("host-reader".into()).spawn(move || {
        let mut buf = Vec::new();
        loop {
            match frame::read_frame(&mut input, &mut buf) {
                Ok(msg) => {
                    let end = matches!(msg, ToHost::Goodbye { .. });
                    if tx.send(msg).is_err() || end {
                        break;
                    }
                }
                Err(e) => {
                    let _ = errors.send(e);
                    break;
                }
            }
        }
    })?;
    let mut buf = Vec::new();
    dispatch(rx, version, move |msg, _| frame::write_frame(&mut output, &msg.for_version(version), &mut buf))?;
    if let Ok(e) = failed.try_recv() {
        return Err(e);
    }
    Ok(())
}

pub fn serve_channels(input: Receiver<ToHost>, output: Sender<FromHost>) -> Result<(), FrameError> {
    dispatch(input, NEWEST_VERSION, move |msg, abort| send_interruptible(&output, msg, abort))
}

fn send_interruptible(output: &Sender<FromHost>, msg: FromHost, abort: &Receiver<()>) -> Result<(), FrameError> {
    select_biased! {
        recv(abort) -> _ => Err(io::Error::from(io::ErrorKind::TimedOut).into()),
        send(output, msg) -> result => result.map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe).into()),
    }
}

#[derive(Clone)]
struct Outbox {
    version: u16,
    usage: crate::usage::Registry,
    control: Sender<FromHost>,
    bulk: Sender<FromHost>,
    abort: Receiver<()>,
}

impl Outbox {
    fn notify(&self, msg: FromHost) -> Result<(), FrameError> {
        send_interruptible(&self.control, msg, &self.abort)
    }
}

enum Disconnect {
    Input,
    Writer,
    Overflow,
}

fn dispatch(input: Receiver<ToHost>, version: u16, mut send: impl FnMut(FromHost, &Receiver<()>) -> Result<(), FrameError> + Send + 'static) -> Result<(), FrameError> {
    let mut pool = requests::Pool::new()?;
    let (control, high) = bounded(128);
    let (bulk, low) = bounded(0);
    let (cancel, abort) = bounded(0);
    let out = Outbox { version, usage: pool.usage.clone(), control, bulk, abort: abort.clone() };
    let (closed, loss) = bounded::<()>(0);
    let mut cancel = Some(cancel);
    let writer = thread::Builder::new().name("host-writer".into()).spawn(move || {
        let _closed = closed;
        send(FromHost::Welcome { facts: resolve::facts() }, &abort)?;
        loop {
            let msg = select_biased! {
                recv(abort) -> _ => break,
                recv(high) -> v => v,
                recv(low) -> v => v,
            };
            let Ok(msg) = msg else { break };
            let drained = matches!(msg, FromHost::Drained { .. });
            send(msg, &abort)?;
            if drained {
                break;
            }
        }
        Ok::<_, FrameError>(())
    })?;
    let (done, completed) = bounded(64);
    let mut running = HashMap::<ProcessId, Running>::new();
    let mut cleanup = Cleanup::Complete;
    let mut shutdown: Option<Instant> = None;
    let mut lost = None;
    let mut timeout = never();
    let mut pending = VecDeque::new();
    let mut input = input;
    let mut loss = loss;
    loop {
        if shutdown.is_some() && running.is_empty() && pool.idle() && pending.is_empty() {
            break;
        }
        let mut end = None;
        let mut reply = None;
        let command = if let Some(msg) = pending.pop_front() {
            select_biased! {
                recv(timeout) -> _ => return Err(io::Error::from(io::ErrorKind::TimedOut).into()),
                send(out.control, msg) -> result => {
                    if result.is_err() {
                        lost = Some(Disconnect::Writer);
                        end = Some(Instant::now());
                    }
                    None
                },
                recv(input) -> command => {
                    pending.push_front(msg);
                    Some(command)
                }
            }
        } else {
            select! {
                recv(input) -> command => Some(command),
                recv(loss) -> _ => {
                    lost = Some(Disconnect::Writer);
                    end = Some(Instant::now());
                    None
                },
                recv(completed) -> result => {
                    if let Ok((id, state)) = result {
                        running.remove(&id);
                        cleanup = combine(cleanup, state);
                    }
                    None
                },
                recv(pool.results) -> result => {
                    if let Ok((id, result)) = result {
                        pool.complete(id);
                        if lost.is_none() {
                            reply = Some(FromHost::Reply { id, result });
                        }
                    }
                    None
                },
                recv(timeout) -> _ => {
                    cleanup = Cleanup::Unknown;
                    break
                }
            }
        };
        if let Some(msg) = command {
            let refresh_path = matches!(msg, Ok(ToHost::Probe { .. }));
            match msg {
                Ok(ToHost::Spawn { process, launch } | ToHost::Probe { process, launch }) => {
                    if running.len() >= 64 || running.contains_key(&process) {
                        let error = HostError::new(HostErrorKind::TooLarge, "process limit or duplicate id");
                        reply = Some(FromHost::SpawnFailed { process, error });
                    } else {
                        match Running::start(process, launch, refresh_path, out.clone(), done.clone()) {
                            Ok(child) => {
                                running.insert(process, child);
                            }
                            Err(e) => reply = Some(FromHost::SpawnFailed { process, error: e.into() }),
                        }
                    }
                }
                Ok(ToHost::Stdin { process, bytes }) => {
                    if let Some(child) = running.get(&process) {
                        child.input(bytes.0)
                    }
                }
                Ok(ToHost::CloseStdin { process }) => {
                    if let Some(child) = running.get(&process) {
                        child.close()
                    }
                }
                Ok(ToHost::Kill { process, grace_ms }) => {
                    if let Some(child) = running.get(&process) {
                        child.stop(deadline(grace_ms))
                    }
                }
                Ok(ToHost::Credit { process, pipe, bytes }) => {
                    if let Some(child) = running.get(&process) {
                        child.credit(pipe, bytes)
                    }
                }
                Ok(ToHost::Ping { nonce }) => reply = Some(FromHost::Pong { nonce }),
                Ok(ToHost::Request { id, request }) if version < 11 && request.requires_npm_protection() => {
                    reply = Some(FromHost::Reply { id, result: Err(HostError::new(HostErrorKind::Unsupported, "incompatible host protocol")) });
                }
                Ok(ToHost::Request { id, request }) => {
                    if let Err(error) = pool.submit(id, request) {
                        reply = Some(FromHost::Reply { id, result: Err(error) });
                    }
                }
                Ok(ToHost::Cancel { id }) => pool.cancel(id),
                Ok(ToHost::Upload { id, offset, bytes }) => pool.upload(id, offset, bytes),
                Ok(ToHost::Goodbye { grace_ms }) => {
                    let grace = Duration::from_millis(u64::from(grace_ms.min(2000)));
                    end = Some(Instant::now() + grace.saturating_sub(CLEANUP_TIME + FLUSH_TIME));
                }
                Err(_) => {
                    lost = Some(Disconnect::Input);
                    end = Some(Instant::now());
                }
            }
        }
        if let Some(msg) = reply {
            if pending.len() < MAX_DEFERRED_REPLIES {
                pending.push_back(msg);
            } else {
                lost = Some(Disconnect::Overflow);
                end = Some(Instant::now());
            }
        }
        if let Some(end) = end {
            input = never();
            if lost.is_some() {
                pending.clear();
                cancel.take();
                loss = never();
            }
            pool.stop();
            for child in running.values() {
                child.stop(end)
            }
            let finish = end + CLEANUP_TIME + FLUSH_TIME;
            let limit = shutdown.map_or(finish, |previous| previous.min(finish));
            shutdown = Some(limit);
            timeout = crossbeam_channel::at(limit - FLUSH_TIME);
        }
    }
    match lost {
        Some(Disconnect::Overflow) => return Err(io::Error::new(io::ErrorKind::WouldBlock, "host control queue full").into()),
        Some(Disconnect::Input) => return Ok(()),
        Some(Disconnect::Writer) => {}
        None => {
            let deadline = shutdown.unwrap_or_else(Instant::now);
            let _ = out.control.send_deadline(FromHost::Drained { cleanup }, deadline);
            if loss.recv_deadline(deadline).is_err_and(|e| e.is_timeout()) {
                return Err(io::Error::from(io::ErrorKind::TimedOut).into());
            }
        }
    }
    writer.join().map_err(|_| io::Error::other("writer stopped"))?
}

fn deadline(ms: u32) -> Instant {
    Instant::now() + Duration::from_millis(ms as u64)
}

fn combine(a: Cleanup, b: Cleanup) -> Cleanup {
    match (a, b) {
        (Cleanup::Unknown, _) | (_, Cleanup::Unknown) => Cleanup::Unknown,
        (Cleanup::Complete, other) | (other, Cleanup::Complete) => other,
        (Cleanup::Left(x), Cleanup::Left(y)) => Cleanup::Left(x.saturating_add(y)),
    }
}
