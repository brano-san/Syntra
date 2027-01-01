use super::*;
use crate::frame;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::Child;

pub(crate) struct Tree {
    pub child: Child,
    pub pid: u32,
    control: UnixStream,
}

fn transport(e: frame::FrameError) -> io::Error {
    io::Error::other(e)
}

impl Tree {
    pub fn start(exe: &str, launch: &Launch, quiet: bool, isolated: bool) -> io::Result<Self> {
        let (mut control, peer) = UnixStream::pair()?;
        control.set_read_timeout(Some(Duration::from_secs(5)))?;
        control.set_write_timeout(Some(Duration::from_secs(5)))?;
        let fd = peer.as_raw_fd();
        let mut cmd = Command::new("/proc/self/exe");
        cmd.arg("reap").arg(fd.to_string());
        piped(&mut cmd, quiet);
        // SAFETY: Only async-signal-safe descriptor operations run before exec, and peer is held until spawn returns.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        drop(peer);
        let mut buf = Vec::new();
        let result = frame::write_frame(&mut control, &(exe, launch, isolated), &mut buf).and_then(|_| frame::read_frame::<Result<u32, i32>>(&mut control, &mut buf)).map_err(transport).and_then(|pid| pid.map_err(io::Error::from_raw_os_error));
        match result {
            Ok(pid) => Ok(Self { child, pid, control }),
            Err(e) => {
                drop(control);
                let _ = child.wait();
                Err(e)
            }
        }
    }

    pub fn stop(&mut self, force: bool) {
        let _ = self.control.write_all(&[if force { 2 } else { 1 }]);
    }

    pub fn poll(&mut self) -> io::Result<Option<Exit>> {
        if self.child.try_wait()?.is_none() {
            return Ok(None);
        }
        Ok(Some(frame::read_frame(&mut self.control, &mut Vec::new()).map_err(transport)?))
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.control.shutdown(std::net::Shutdown::Both);
            let _ = self.child.wait();
        }
    }
}

extern "C" fn owner_gone(_: i32) {
    LOST.store(true, Ordering::Relaxed)
}
static LOST: AtomicBool = AtomicBool::new(false);

fn kill(pid: i32, signal: i32) {
    // SAFETY: Only a live, unreaped child or its private process group is selected.
    unsafe {
        libc::kill(pid, signal);
    }
}

fn terminate_children(children: &str, deadline: Instant) -> io::Result<u32> {
    let mut count = 0u32;
    if let Ok(list) = std::fs::read_to_string(children) {
        for child in list.split_whitespace().filter_map(|s| s.parse::<i32>().ok()).filter(|n| *n > 1) {
            kill(child, libc::SIGKILL);
            count += 1;
        }
    } else {
        let parent = std::process::id();
        for entry in std::fs::read_dir("/proc")? {
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let entry = entry?;
            let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<i32>().ok()).filter(|pid| *pid > 1) else { continue };
            let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
            let owner = stat.rsplit_once(')').and_then(|(_, fields)| fields.split_whitespace().nth(1)).and_then(|s| s.parse::<u32>().ok());
            if owner == Some(parent) {
                kill(pid, libc::SIGKILL);
                count += 1;
            }
        }
    }
    Ok(count)
}

fn cleanup(deadline: Instant) -> Cleanup {
    let children = format!("/proc/self/task/{}/children", std::process::id());
    loop {
        // SAFETY: This single-threaded subreaper owns all remaining children and does not request status storage.
        let pid = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
        if pid < 0 {
            match io::Error::last_os_error().raw_os_error() {
                Some(libc::ECHILD) => return Cleanup::Complete,
                Some(libc::EINTR) => continue,
                _ => return Cleanup::Unknown,
            }
        }
        if pid > 0 && Instant::now() < deadline {
            continue;
        }
        let Ok(count) = terminate_children(&children, deadline) else { return Cleanup::Unknown };
        if Instant::now() >= deadline {
            return if count == 0 { Cleanup::Unknown } else { Cleanup::Left(count) };
        }
        std::thread::park_timeout(Duration::from_millis(4));
    }
}

fn supervise(mut child: Child, control: &mut UnixStream, mut release: bool) -> io::Result<Exit> {
    let pid = child.id() as i32;
    let mut forced = None;
    let mut message = [0u8; 1];
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if let Some(end) = forced {
            if Instant::now() >= end {
                break None;
            }
            std::thread::park_timeout(Duration::from_millis(5));
            continue;
        }
        let mut polled = libc::pollfd { fd: control.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: The poll array contains exactly one live descriptor.
        let ready = unsafe { libc::poll(&mut polled, 1, 25) };
        if !LOST.load(Ordering::Relaxed) {
            if ready == 0 || (ready < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted) {
                continue;
            }
            if ready > 0 && matches!(control.read(&mut message), Ok(1)) && message[0] == 1 {
                release = false;
                kill(-pid, libc::SIGTERM);
                continue;
            }
        }
        kill(-pid, libc::SIGKILL);
        kill(pid, libc::SIGKILL);
        forced = Some(Instant::now() + Duration::from_millis(400));
    };
    if release && forced.is_none() {
        return Ok(Exit { code: status.and_then(|s| s.code()), signal: status.and_then(|s| s.signal()), cleanup: Cleanup::Complete });
    }
    let cleanup = cleanup(forced.unwrap_or_else(|| Instant::now() + Duration::from_millis(400)));
    Ok(Exit { code: status.and_then(|s| s.code()), signal: status.and_then(|s| s.signal()), cleanup })
}

pub fn reap() -> io::Result<()> {
    let fd = std::env::args().nth(2).and_then(|s| s.parse::<i32>().ok()).filter(|n| *n > 2).ok_or_else(|| io::Error::other("missing control pipe"))?;
    // SAFETY: This standalone process takes ownership of the inherited socket after validating its descriptor.
    let mut control = unsafe {
        if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::signal(libc::SIGUSR1, owner_gone as *const () as libc::sighandler_t) == libc::SIG_ERR || libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) < 0 || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGUSR1, 0, 0, 0) < 0 {
            return Err(io::Error::last_os_error());
        }
        UnixStream::from_raw_fd(fd)
    };
    let mut buf = Vec::new();
    let (exe, launch, isolated): (String, Launch, bool) = frame::read_frame(&mut control, &mut buf).map_err(transport)?;
    let mut cmd = command(&exe, &launch, isolated);
    let parent = std::process::id() as i32;
    // SAFETY: Only raw system calls run in the forked child before exec.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ECHILD));
            }
            Ok(())
        });
    }
    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return frame::write_frame(&mut control, &Result::<u32, i32>::Err(e.raw_os_error().unwrap_or(libc::EIO)), &mut buf).map_err(transport),
    };
    // SAFETY: Only the CLI should retain the standard pipes. The reaper communicates solely through control.
    unsafe {
        for fd in 0..=2 {
            libc::close(fd);
        }
    }
    if frame::write_frame(&mut control, &Result::<u32, i32>::Ok(child.id()), &mut buf).is_err() {
        LOST.store(true, Ordering::Relaxed)
    }
    let result = supervise(child, &mut control, launch.kimi_login());
    if result.is_err() {
        cleanup(Instant::now() + Duration::from_millis(400));
    }
    frame::write_frame(&mut control, &result?, &mut buf).map_err(transport)
}
