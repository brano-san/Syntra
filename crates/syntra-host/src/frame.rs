use crate::proto::{MAGIC, MAX_FRAME, NEWEST_VERSION, OLDEST_VERSION};
use serde::{de::DeserializeOwned, Serialize};
use std::io::{self, Read, Write};
use std::fmt;

#[derive(Debug)]
pub enum FrameError {
    Io(io::Error),
    Codec(postcard::Error),
    Length(usize),
    Trailing,
    Magic,
    Version,
    Truncated,
    Poisoned,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "host transport I/O failed ({})", e.kind()),
            Self::Codec(_) => f.write_str("host message does not match the protocol"),
            Self::Length(n) => write!(f, "invalid frame length {n}"),
            Self::Trailing => f.write_str("trailing frame bytes"),
            Self::Magic => f.write_str("invalid host signature"),
            Self::Version => f.write_str("incompatible host protocol"),
            Self::Truncated => f.write_str("incomplete frame"),
            Self::Poisoned => f.write_str("decoder stopped"),
        }
    }
}

impl std::error::Error for FrameError {}
impl From<io::Error> for FrameError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<postcard::Error> for FrameError {
    fn from(e: postcard::Error) -> Self {
        Self::Codec(e)
    }
}

pub fn handshake_client(mut r: impl Read, mut w: impl Write) -> Result<u16, FrameError> {
    w.write_all(&MAGIC)?;
    w.write_all(&OLDEST_VERSION.to_le_bytes())?;
    w.write_all(&NEWEST_VERSION.to_le_bytes())?;
    w.flush()?;
    let mut a = [0; 6];
    r.read_exact(&mut a)?;
    if a[..4] != MAGIC {
        return Err(FrameError::Magic);
    }
    let v = u16::from_le_bytes([a[4], a[5]]);
    if !(OLDEST_VERSION..=NEWEST_VERSION).contains(&v) {
        return Err(FrameError::Version);
    }
    Ok(v)
}

pub fn handshake_server(mut r: impl Read, mut w: impl Write) -> Result<u16, FrameError> {
    let mut a = [0; 8];
    r.read_exact(&mut a)?;
    if a[..4] != MAGIC {
        return Err(FrameError::Magic);
    }
    let low = u16::from_le_bytes([a[4], a[5]]).max(OLDEST_VERSION);
    let high = u16::from_le_bytes([a[6], a[7]]).min(NEWEST_VERSION);
    let version = if high >= low { high } else { 0 };
    w.write_all(&MAGIC)?;
    w.write_all(&version.to_le_bytes())?;
    w.flush()?;
    if version == 0 {
        return Err(FrameError::Version);
    }
    Ok(version)
}

fn checked(n: usize) -> Result<usize, FrameError> {
    if (1..=MAX_FRAME).contains(&n) {
        Ok(n)
    } else {
        Err(FrameError::Length(n))
    }
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, FrameError> {
    let (msg, rest) = postcard::take_from_bytes(bytes)?;
    if !rest.is_empty() {
        return Err(FrameError::Trailing);
    }
    Ok(msg)
}

struct Body<'a> {
    buf: &'a mut Vec<u8>,
    overflow: Option<usize>,
}

impl Write for Body<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let length = (self.buf.len() - 4).saturating_add(bytes.len());
        if length > MAX_FRAME {
            self.overflow = Some(length);
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn write_frame(mut w: impl Write, msg: &impl Serialize, buf: &mut Vec<u8>) -> Result<(), FrameError> {
    buf.clear();
    buf.extend_from_slice(&[0; 4]);
    let mut body = Body { buf, overflow: None };
    if let Err(e) = postcard::to_io(msg, &mut body) {
        return Err(body.overflow.map_or(FrameError::Codec(e), FrameError::Length));
    }
    let len = checked(buf.len() - 4)?;
    buf[..4].copy_from_slice(&(len as u32).to_le_bytes());
    w.write_all(buf)?;
    w.flush()?;
    Ok(())
}

pub fn read_frame<T: DeserializeOwned>(mut r: impl Read, buf: &mut Vec<u8>) -> Result<T, FrameError> {
    let mut size = [0; 4];
    r.read_exact(&mut size)?;
    let n = checked(u32::from_le_bytes(size) as usize)?;
    buf.resize(n, 0);
    r.read_exact(buf)?;
    decode(buf)
}

#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    size: Option<usize>,
    stopped: bool,
}

impl Decoder {
    pub fn feed<T: DeserializeOwned>(&mut self, mut input: &[u8], mut emit: impl FnMut(T)) -> Result<(), FrameError> {
        if self.stopped {
            return Err(FrameError::Poisoned);
        }
        self.stopped = true;
        while !input.is_empty() {
            let need = self.size.unwrap_or(4);
            let take = (need - self.buf.len()).min(input.len());
            self.buf.extend_from_slice(&input[..take]);
            input = &input[take..];
            if self.buf.len() == need {
                if self.size.take().is_some() {
                    emit(decode(&self.buf)?);
                } else {
                    let bytes = self.buf[..].try_into().map_err(|_| FrameError::Truncated)?;
                    self.size = Some(checked(u32::from_le_bytes(bytes) as usize)?);
                }
                self.buf.clear();
            }
        }
        self.stopped = false;
        Ok(())
    }

    pub fn finish(self) -> Result<(), FrameError> {
        if self.stopped {
            Err(FrameError::Poisoned)
        } else if self.size.is_some() || !self.buf.is_empty() {
            Err(FrameError::Truncated)
        } else {
            Ok(())
        }
    }
}
