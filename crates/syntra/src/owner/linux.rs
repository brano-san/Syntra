use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{UnixStream, UnixListener, SocketAddr};
use std::os::fd::AsRawFd;
use std::io;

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

impl Channel {
    pub(super) fn open(key: &str) -> io::Result<Option<Self>> {
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        let addr = SocketAddr::from_abstract_name(format!("{key}.{uid}"))?;
        match UnixListener::bind_addr(&addr) {
            Ok(listener) => Ok(Some(Self(listener, addr))),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
                if authenticated(&UnixStream::connect_addr(&addr)?)? {
                    Ok(None)
                } else {
                    Err(io::ErrorKind::PermissionDenied.into())
                }
            }
            Err(error) => Err(error),
        }
    }
    pub(super) fn wait(&self) -> io::Result<bool> {
        authenticated(&self.0.accept()?.0)
    }
    pub(super) fn signal(&self) -> io::Result<()> {
        UnixStream::connect_addr(&self.1).map(drop)
    }
}
