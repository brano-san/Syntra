use crate::hosts::Hosts;
use crate::library::Shelf;
use crate::runtime::Cancellation;
use crate::runtime::ports::{CopyText, Error, Result, WorkPort};
use crossbeam_channel::Sender;
use melro_core::event::Scope;
use melro_core::ids::SessionId;
use melro_core::phrase;
use melro_core::target::{Target, TargetPath};
use melro_core::transcript::Block;
use melro_gfx::shell::Waker;
use melro_host::proto::{Reply, Request};
use melro_ui::effect::{DecodedImage, Effect, OpenAction, Update};
use std::fs::File;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(target_os = "linux")]
use melro_linux as platform;
#[cfg(windows)]
use melro_windows as platform;

const PASTE_FOLDER: &str = ".melro/attachments";
const READ_STEP: u32 = 512 << 10;
const RUNNABLE: [&str; 24] = ["exe", "com", "scr", "pif", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "msi", "msp", "reg", "lnk", "url", "jar", "appref-ms", "desktop", "sh"];

pub enum Ask {
    CopyPng(Vec<u8>),
    SaveAs { source: TargetPath, name: String },
}

pub struct Desktop {
    pub hosts: Hosts,
    pub shelf: Shelf,
    pub asks: Sender<Ask>,
    pub waker: Arc<dyn Waker>,
    pub attachments: PathBuf,
}

fn native_path(source: &TargetPath) -> PathBuf {
    match &source.target {
        Target::Local => PathBuf::from(source.path.as_ref()),
        Target::Wsl(wsl) => PathBuf::from(format!(r"\\wsl.localhost\{}{}", wsl.distro, source.path.replace('/', "\\"))),
    }
}

fn runnable(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| RUNNABLE.iter().any(|known| extension.eq_ignore_ascii_case(known)))
}

fn encode_png(image: &DecodedImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|error| Error::Service(error.to_string()))?;
    writer.write_image_data(&image.rgba).map_err(|error| Error::Service(error.to_string()))?;
    writer.finish().map_err(|error| Error::Service(error.to_string()))?;
    Ok(bytes)
}

pub fn save_copy(hosts: &Hosts, source: &TargetPath, destination: &Path) -> Result<()> {
    let service = |error: std::io::Error| Error::Service(error.to_string());
    let cancel = Cancellation::default();
    let partial = destination.with_added_extension("melro-part");
    let mut file = File::create(&partial).map_err(service)?;
    let mut offset = 0;
    let outcome = loop {
        let reply = hosts.request(&source.target, Request::Read { path: source.path.to_string(), offset, limit: READ_STEP }, &cancel);
        let (bytes, total) = match reply {
            Ok(Reply::Bytes { bytes, total }) => (bytes.0, total),
            Ok(_) => break Err(Error::InvalidData),
            Err(error) => break Err(error),
        };
        if let Err(error) = file.write_all(&bytes) {
            break Err(service(error));
        }
        offset += bytes.len() as u64;
        if offset >= total || bytes.is_empty() {
            break if offset == total { Ok(()) } else { Err(Error::InvalidData) };
        }
    };
    drop(file);
    match outcome {
        Ok(()) => std::fs::rename(&partial, destination).map_err(service),
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            Err(error)
        }
    }
}

impl Desktop {
    fn ask(&self, ask: Ask) -> Result<()> {
        self.asks.send(ask).map_err(|_| Error::Closed)?;
        self.waker.wake();
        Ok(())
    }
}

fn opened(success: bool) -> Result<()> {
    if success {
        Ok(())
    } else {
        Err(Error::Service(phrase!("The system could not open it", "Система не смогла это открыть").into()))
    }
}

impl WorkPort for Desktop {
    fn request(&self, target: &Target, request: Request, cancel: &Cancellation) -> Result<Reply> {
        self.hosts.request(target, request, cancel)
    }

    fn upload(&self, root: &TargetPath, name: &str, bytes: Vec<u8>, cancel: &Cancellation) -> Result<TargetPath> {
        let path = if root.target.is_local() {
            std::fs::create_dir_all(&self.attachments).map_err(|error| Error::Service(error.to_string()))?;
            self.attachments.join(name).to_string_lossy().into_owned()
        } else {
            format!("{}/{PASTE_FOLDER}/{name}", root.path.trim_end_matches('/'))
        };
        match self.hosts.upload(&root.target, path, bytes, true, cancel)? {
            Reply::Written { path } => Ok(TargetPath { target: root.target.clone(), path: path.into() }),
            _ => Err(Error::InvalidData),
        }
    }

    fn read(&self, effect: Effect, cancel: &Cancellation) -> Result<Update> {
        cancel.check()?;
        self.shelf.answer(effect)
    }

    fn page(&self, session: SessionId, stream: &Scope, range: Range<u32>, cancel: &Cancellation) -> Result<Vec<Arc<Block>>> {
        cancel.check()?;
        self.shelf.blocks(session, stream, range)
    }

    fn copy_text(&self) -> CopyText {
        melro_ui::transcript::copy::copy_text
    }

    fn resource(&self, source: TargetPath, action: OpenAction, _line: Option<u32>, image: Option<DecodedImage>, _cancel: &Cancellation) -> Result<()> {
        let path = native_path(&source);
        match action {
            OpenAction::Open if runnable(&path) => opened(platform::reveal_path(&path)),
            OpenAction::Open => opened(platform::open_path(&path)),
            OpenAction::Reveal => opened(platform::reveal_path(&path)),
            OpenAction::CopyImage => self.ask(Ask::CopyPng(encode_png(&image.ok_or(Error::InvalidData)?)?)),
            OpenAction::Save => {
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                self.ask(Ask::SaveAs { source, name })
            }
        }
    }

    fn open_url(&self, url: &str, _cancel: &Cancellation) -> Result<()> {
        opened(platform::open_url(url))
    }
}
