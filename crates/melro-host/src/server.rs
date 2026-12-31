use crate::frame::{self, FrameError};
use crate::proto::*;
use crate::{requests, resolve};
use crossbeam_channel::{bounded, never, select, select_biased, Receiver, Sender};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::thread;
use std::time::{Duration, Instant};

mod running;
use running::Running;
pub use crate::resolve::facts;
#[cfg(unix)]
pub use crate::process::reap;

const WRITE_TIMEOUT: Duration = Duration::from_secs(1);

fn write_error(timeout: bool) -> FrameError {
    io::Error::from(if timeout { io::ErrorKind::TimedOut } else { io::ErrorKind::BrokenPipe }).into()
}

pub fn serve(mut input: impl Read + Send + 'static, mut output: impl Write + Send + 'static) -> Result<(), FrameError> {
    frame::handshake_server(&mut input, &mut output)?;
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
    let (write, frames) = bounded::<FromHost>(1);
    let (ack, written) = bounded(1);
    thread::Builder::new().name("host-output-frames".into()).spawn(move || {
        let mut buf = Vec::new();
        for msg in frames {
            let result = frame::write_frame(&mut output, &msg, &mut buf);
            let failed = result.is_err();
            if ack.send(result).is_err() || failed {
                break;
            }
        }
    })?;
    dispatch(rx, move |msg| {
        write.send(msg).map_err(|_| write_error(false))?;
        written.recv_timeout(WRITE_TIMEOUT).map_err(|e| write_error(e.is_timeout()))?
    })?;
    if let Ok(e) = failed.try_recv() {
        return Err(e);
    }
    Ok(())
}

pub fn serve_channels(input: Receiver<ToHost>, output: Sender<FromHost>) -> Result<(), FrameError> {
    dispatch(input, move |msg| output.send_timeout(msg, WRITE_TIMEOUT).map_err(|e| write_error(e.is_timeout())))
}

#[derive(Clone)]
struct Outbox {
    control: Sender<FromHost>,
    bulk: Sender<FromHost>,
}

fn dispatch(input: Receiver<ToHost>, mut send: impl FnMut(FromHost) -> Result<(), FrameError> + Send + 'static) -> Result<(), FrameError> {
    let mut pool = requests::Pool::new()?;
    let (control, high) = bounded(128);
    let (bulk, low) = bounded(0);
    let out = Outbox { control, bulk };
    let (closed, loss) = bounded::<()>(0);
    let writer = thread::Builder::new().name("host-writer".into()).spawn(move || {
        let _closed = closed;
        send(FromHost::Welcome { facts: resolve::facts() })?;
        loop {
            let msg = select_biased! {
                recv(high)->v=>v,
                recv(low)->v=>v,
            };
            let Ok(msg) = msg else { break };
            let drained = matches!(msg, FromHost::Drained { .. });
            send(msg)?;
            if drained {
                break;
            }
        }
        Ok::<_, FrameError>(())
    })?;
    let (done, completed) = bounded(64);
    let mut running = HashMap::<ProcessId, Running>::new();
    let mut cleanup = Cleanup::Complete;
    let mut shutdown = None;
    let mut lost = false;
    let mut writer_failed = false;
    let mut timeout = never();
    let mut input = input;
    let mut loss = loss;
    loop {
        if shutdown.is_some() && running.is_empty() && pool.idle() {
            if !lost {
                let _ = out.control.send(FromHost::Drained { cleanup });
            }
            break;
        }
        let mut end = None;
        select! {
            recv(input)->msg=>match msg{
                Ok(ToHost::Spawn{process,launch})=>{
                    if running.len()>=64 || running.contains_key(&process){
                        let error=HostError::new(HostErrorKind::TooLarge,"process limit or duplicate id");
                        let _=out.control.send(FromHost::SpawnFailed{process,error});
                    }else{
                        match Running::start(process,launch,out.clone(),done.clone()){
                            Ok(child)=>{running.insert(process,child);}
                            Err(e)=>{let _=out.control.send(FromHost::SpawnFailed{process,error:e.into()});}
                        }
                    }
                }
                Ok(ToHost::Stdin{process,bytes})=>if let Some(child)=running.get(&process){child.input(bytes.0)},
                Ok(ToHost::CloseStdin{process})=>if let Some(child)=running.get(&process){child.close()},
                Ok(ToHost::Kill{process,grace_ms})=>if let Some(child)=running.get(&process){child.stop(deadline(grace_ms))},
                Ok(ToHost::Credit{process,pipe,bytes})=>if let Some(child)=running.get(&process){child.credit(pipe,bytes)},
                Ok(ToHost::Ping{nonce})=>{let _=out.control.send(FromHost::Pong{nonce});}
                Ok(ToHost::Request{id,request})=>if let Err(error)=pool.submit(id,request){let _=out.control.send(FromHost::Reply{id,result:Err(error)});},
                Ok(ToHost::Cancel{id})=>pool.cancel(id),
                Ok(ToHost::Upload{id,offset,bytes})=>pool.upload(id,offset,bytes),
                Ok(ToHost::Goodbye{grace_ms})=>end=Some(deadline(grace_ms.saturating_sub(950))),
                Err(_)=>{lost=true;end=Some(Instant::now());}
            },
            recv(loss)->_=>{lost=true;writer_failed=true;loss=never();end=Some(Instant::now());},
            recv(completed)->result=>if let Ok((id,state))=result{
                running.remove(&id);
                cleanup=combine(cleanup,state);
            },
            recv(pool.results)->result=>if let Ok((id,result))=result{
                pool.complete(id);
                if !lost{let _=out.control.send(FromHost::Reply{id,result});}
            },
            recv(timeout)->_=>{
                if !lost{let _=out.control.send(FromHost::Drained{cleanup:Cleanup::Unknown});}
                break
            }
        }
        if let Some(end) = end {
            input = never();
            pool.stop();
            for child in running.values() {
                child.stop(end)
            }
            shutdown = Some(end);
            timeout = crossbeam_channel::at(end + Duration::from_millis(900));
        }
    }
    drop(out);
    if lost && !writer_failed {
        return Ok(());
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
