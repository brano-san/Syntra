use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{UnixStream, UnixListener, SocketAddr};
use std::os::fd::AsRawFd;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::time::Duration;

const ANSWER_WITHIN: Duration = Duration::from_millis(800);
const TOKEN_LIMIT: u64 = 4096;

pub(super) struct Channel(UnixListener, SocketAddr);

fn authenticated(stream: &UnixStream) -> io::Result<bool> {
    let mut credentials = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: The live socket and correctly sized output buffers remain valid for getsockopt.
    unsafe {
        if libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, std::ptr::from_mut(&mut credentials).cast(), &mut len) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(len as usize == size_of::<libc::ucred>() && credentials.uid == libc::geteuid())
    }
}

fn launch_token() -> String {
    ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].iter().find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty())).unwrap_or_default()
}

fn send_token(mut stream: &UnixStream, token: &str) -> io::Result<()> {
    stream.set_write_timeout(Some(ANSWER_WITHIN))?;
    stream.write_all(format!("{}\n", token.replace('\n', "")).as_bytes())
}

fn read_token(stream: &UnixStream) -> Option<String> {
    stream.set_read_timeout(Some(ANSWER_WITHIN)).ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(TOKEN_LIMIT)).read_line(&mut line).ok()?;
    line.strip_suffix('\n').filter(|token| !token.contains('\0')).map(str::to_owned)
}

impl Channel {
    pub(super) fn open(key: &str) -> io::Result<Option<Self>> {
        Self::open_with(key, &launch_token())
    }
    fn open_with(key: &str, token: &str) -> io::Result<Option<Self>> {
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let addr = SocketAddr::from_abstract_name(format!("{key}.{uid}"))?;
        match UnixListener::bind_addr(&addr) {
            Ok(listener) => Ok(Some(Self(listener, addr))),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                let stream = UnixStream::connect_addr(&addr)?;
                if authenticated(&stream)? {
                    let _ = send_token(&stream, token);
                    Ok(None)
                } else {
                    Err(io::ErrorKind::PermissionDenied.into())
                }
            }
            Err(error) => Err(error),
        }
    }
    pub(super) fn wait(&self) -> io::Result<Option<String>> {
        let stream = self.0.accept()?.0;
        Ok(authenticated(&stream)?.then(|| read_token(&stream).unwrap_or_default()))
    }
    pub(super) fn signal(&self) -> io::Result<()> {
        UnixStream::connect_addr(&self.1).map(drop)
    }
}

#[cfg(test)]
#[path = "linux/tests.rs"]
mod tests;
