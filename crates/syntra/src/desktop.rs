use crate::hosts::Hosts;
use crate::library::Shelf;
use crate::runtime::{Cancellation, encode_png};
use crate::runtime::ports::{CopyText, Error, Result, WorkPort};
use crossbeam_channel::Sender;
use syntra_core::event::Scope;
use syntra_core::ids::SessionId;
use syntra_core::phrase;
use syntra_core::target::{Target, TargetPath};
use syntra_core::transcript::Block;
use syntra_gfx::shell::Waker;
use syntra_host::proto::{Reply, Request};
use syntra_ui::effect::{DecodedImage, Effect, OpenAction, Update, opens_directly};
use std::fs::File;
use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(target_os = "linux")]
use syntra_linux as platform;
#[cfg(windows)]
use syntra_windows as platform;

const PASTE_FOLDER: &str = ".local/share/syntra/attachments";
const READ_STEP: u32 = 512 << 10;
#[cfg(unix)]
const TEXTS: &[&str] = &["txt", "md", "log", "csv", "json", "toml", "yaml", "yml", "xml", "rs", "c", "cpp", "h", "css"];

pub enum SaveSource {
    File(TargetPath),
    Image(Vec<u8>),
}

pub enum Ask {
    Failed(&'static str),
    CopyPng(Vec<u8>),
    SaveAs { source: SaveSource, name: String },
}

enum Launch<'a> {
    Url(&'a str),
    Path(&'a Path),
    Reveal(&'a Path),
}

impl Launch<'_> {
    #[cfg(target_os = "linux")]
    fn start(self, late: impl FnOnce() + Send + 'static) -> bool {
        match self {
            Self::Url(url) => platform::open_url(url, late),
            Self::Path(path) => platform::open_path(path, late),
            Self::Reveal(path) => platform::reveal_path(path, late),
        }
    }

    #[cfg(windows)]
    fn start(self, _: impl FnOnce() + Send + 'static) -> bool {
        match self {
            Self::Url(url) => platform::open_url(url),
            Self::Path(path) => platform::open_path(path),
            Self::Reveal(path) => platform::reveal_path(path),
        }
    }
}

pub struct Desktop {
    pub hosts: Hosts,
    pub shelf: Shelf,
    pub asks: Sender<Ask>,
    pub waker: Arc<dyn Waker>,
    pub attachments: PathBuf,
    pub store: std::sync::Weak<syntra_store::Store>,
}

fn native_path(source: &TargetPath) -> Result<PathBuf> {
    match &source.target {
        Target::Local => Ok(PathBuf::from(source.path.as_ref())),
        #[cfg(windows)]
        Target::Wsl(wsl) => {
            let name = syntra_host::wsl::resolve(&wsl.registration).ok_or(Error::TargetMismatch)?;
            if name.contains(['/', '\\', ':']) || !source.path.starts_with('/') || source.path.contains(['\\', ':']) || source.path.split('/').any(|part| part == ".." || part.ends_with(['.', ' '])) {
                return Err(Error::Service(phrase!("Windows cannot represent this WSL path. Check for invalid characters or a trailing dot or space.", "Windows не может открыть этот путь WSL. Проверьте недопустимые символы, точки и пробелы в конце имени.").into()));
            }
            Ok(PathBuf::from(format!(r"\\wsl.localhost\{}{}", name, source.path.replace('/', "\\"))))
        }
        #[cfg(not(windows))]
        Target::Wsl(_) => Err(Error::Service(phrase!("Opening WSL files requires Windows.", "Открывать файлы WSL можно только в Windows.").into())),
    }
}

#[cfg(unix)]
fn executable_text(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let text = path.extension().and_then(|e| e.to_str()).is_some_and(|e| TEXTS.iter().any(|known| known.eq_ignore_ascii_case(e)));
    text && path.symlink_metadata().is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable_text(_: &Path) -> bool {
    false
}

fn open_document(path: &Path) -> bool {
    if !path.to_str().is_some_and(opens_directly) || !path.symlink_metadata().is_ok_and(|meta| meta.is_file()) || executable_text(path) {
        return false;
    }
    let mut magic = [0u8; 4];
    let Ok(n) = File::open(path).and_then(|mut file| file.read(&mut magic)) else { return false };
    let header = &magic[..n];
    !header.starts_with(b"MZ") && !header.starts_with(b"\x7fELF") && !header.starts_with(b"#!")
}

fn upload_name(name: &str) -> Result<String> {
    if matches!(name, "" | "." | "..") || name.contains(['\\', '/', ':', '"']) || name.chars().any(char::is_control) || name.ends_with(['.', ' ']) {
        return Err(Error::Service(phrase!("Invalid attachment name. Remove path separators, quotes, colons and trailing dots or spaces.", "Недопустимое имя вложения. Уберите разделители пути, кавычки, двоеточия, точки и пробелы в конце имени.").into()));
    }
    let id = syntra_core::ids::NativeId::unique();
    let mut short = name;
    if name.len() > 180 {
        short = &name[name.ceil_char_boundary(name.len() - 180)..];
    }
    Ok(format!("{}-{short}", id.as_str()))
}

pub fn save_copy(hosts: &Hosts, source: &SaveSource, destination: &Path) -> Result<()> {
    let service = Error::from;
    let cancel = Cancellation::default();
    let partial = destination.with_file_name(format!(".syntra-{}.part", syntra_core::ids::NativeId::unique().as_str()));
    let mut file = File::create_new(&partial).map_err(service)?;
    let mut expected = None;
    let mut offset = 0;
    let outcome = match source {
        SaveSource::Image(bytes) => file.write_all(bytes).map_err(service),
        SaveSource::File(source) => loop {
            let reply = hosts.request(&source.target, Request::Read { path: source.path.to_string(), offset, limit: READ_STEP }, &cancel);
            let (bytes, total) = match reply {
                Ok(Reply::Bytes { bytes, total }) => (bytes.0, total),
                Ok(_) => break Err(Error::Service(phrase!("The file service returned an unexpected response. Reconnect and retry.", "Файловая служба вернула неожиданный ответ. Подключитесь заново и повторите попытку.").into())),
                Err(error) => break Err(error),
            };
            if expected.replace(total).is_some_and(|size| size != total) || bytes.len() as u64 > total.saturating_sub(offset) {
                break Err(Error::Service(phrase!("The source file changed during copying. Save a new copy after editing is complete.", "Исходный файл изменился во время копирования. Сохраните копию после завершения редактирования.").into()));
            }
            if let Err(error) = file.write_all(&bytes) {
                break Err(service(error));
            }
            offset += bytes.len() as u64;
            if offset >= total || bytes.is_empty() {
                break if offset == total {
                    Ok(())
                } else {
                    Err(Error::Service(phrase!("Reading stopped before the end of the file. Check the source and try again.", "Не удалось дочитать файл до конца. Проверьте исходный файл и повторите попытку.").into()))
                };
            }
        },
    };
    let outcome = outcome.and_then(|()| file.sync_all().map_err(service));
    drop(file);
    let result = outcome.and_then(|()| std::fs::rename(&partial, destination).map_err(service));
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

fn send(asks: &Sender<Ask>, waker: &dyn Waker, ask: Ask) -> Result<()> {
    asks.try_send(ask).map_err(|e| if e.is_full() { Error::Busy } else { Error::Closed })?;
    waker.wake();
    Ok(())
}

impl Desktop {
    fn ask(&self, ask: Ask) -> Result<()> {
        send(&self.asks, self.waker.as_ref(), ask)
    }

    fn start(&self, target: Launch<'_>, message: &'static str) -> bool {
        let (asks, waker) = (self.asks.clone(), self.waker.clone());
        target.start(move || drop(send(&asks, waker.as_ref(), Ask::Failed(message))))
    }

    fn launch(&self, target: Launch<'_>, message: &'static str) -> Result<()> {
        opened(self.start(target, message), message)
    }
}

const NOT_OPENED: &str = phrase!("Check access and the default application for this file type.", "Проверьте права доступа и приложение по умолчанию для этого типа файлов.");
const NOT_REVEALED: &str = phrase!("The file manager could not show this item. Check that the folder still exists.", "Файловый менеджер не смог показать объект. Проверьте, существует ли папка.");
const UNCERTAIN_SHOWN: &str = phrase!("It is shown in its folder: Syntra could not rule out that this file is a program or script.", "Файл показан в папке: Syntra не смогла исключить, что это программа или сценарий.");
const EXECUTABLE_SHOWN: &str = phrase!(
    "The file is marked as executable, so Syntra shows it in the file manager instead of opening it. Clear the executable permission to open it here.",
    "Файл помечен как исполняемый, поэтому Syntra показывает его в файловом менеджере и не открывает. Чтобы открыть файл отсюда, снимите разрешение на выполнение."
);
const EXECUTABLE_HIDDEN: &str = phrase!(
    "The file is marked as executable, so Syntra does not open it, and the file manager could not show it. Clear the executable permission to open it here.",
    "Файл помечен как исполняемый, поэтому Syntra его не открывает, а файловый менеджер не смог его показать. Чтобы открыть файл отсюда, снимите разрешение на выполнение."
);

fn opened(success: bool, message: &'static str) -> Result<()> {
    if success {
        Ok(())
    } else {
        Err(Error::Service(message.into()))
    }
}

fn open_or_reveal(path: &Path, open: impl FnOnce(&Path, &'static str) -> bool, show: impl FnOnce(&Path, &'static str) -> bool) -> Result<()> {
    if open_document(path) || path.is_dir() {
        return opened(open(path, NOT_OPENED), NOT_OPENED);
    }
    let (hidden, shown) = if executable_text(path) { (EXECUTABLE_HIDDEN, EXECUTABLE_SHOWN) } else { (NOT_REVEALED, UNCERTAIN_SHOWN) };
    opened(show(path, hidden), hidden)?;
    Err(Error::Service(shown.into()))
}

impl WorkPort for Desktop {
    fn image_store(&self) -> Result<Arc<syntra_store::Store>> {
        self.store.upgrade().ok_or(Error::Closed)
    }

    fn save_original(&self, bytes: Vec<u8>, extension: &'static str) -> Result<()> {
        self.ask(Ask::SaveAs { source: SaveSource::Image(bytes), name: format!("image.{extension}") })
    }

    fn request(&self, target: &Target, request: Request, cancel: &Cancellation) -> Result<Reply> {
        self.hosts.request(target, request, cancel)
    }

    fn request_progress(&self, target: &Target, request: Request, cancel: &Cancellation, progress: &mut dyn FnMut(syntra_core::maintenance::InstallProgress)) -> Result<Reply> {
        self.hosts.request_progress(target, request, cancel, progress)
    }

    fn upload(&self, root: &TargetPath, name: &str, bytes: Vec<u8>, cancel: &Cancellation) -> Result<TargetPath> {
        if bytes.len() > 64 << 20 {
            return Err(Error::TooLarge);
        }
        let paste = root.target.is_local() && name == "paste.png";
        let name = upload_name(name)?;
        let path = if root.target.is_local() {
            std::fs::create_dir_all(&self.attachments)?;
            self.attachments.join(name).into_os_string().into_string().map_err(|_| Error::InvalidData)?
        } else {
            let home = self.hosts.home(&root.target)?;
            if !home.starts_with('/') {
                return Err(Error::InvalidData);
            }
            format!("{}/{PASTE_FOLDER}/{name}", home.trim_end_matches('/'))
        };
        match self.hosts.upload(&root.target, path, bytes, true, cancel)? {
            Reply::Written { path } => {
                if paste {
                    let result = self.store.upgrade().ok_or(syntra_store::Error::Closed).and_then(|store| store.register_local_paste(PathBuf::from(&path))?.wait());
                    if let Err(error) = result {
                        std::fs::remove_file(&path)?;
                        return Err(error.into());
                    }
                }
                Ok(TargetPath { target: root.target.clone(), path: path.into() })
            }
            _ => Err(Error::InvalidData),
        }
    }

    fn read(&self, effect: Effect, cancel: &Cancellation) -> Result<Update> {
        cancel.check()?;
        if let Effect::Statistics { request, query, task } = effect {
            return self.shelf.statistics(request, &query, &task, || cancel.check().is_err());
        }
        if let Effect::ExportChat { request, chat, path } = effect {
            let result = self.shelf.export_chat(chat, &path, cancel);
            return Ok(Update::Exported { request, result });
        }
        self.shelf.answer(effect)
    }

    fn page(&self, session: SessionId, stream: &Scope, range: Range<u32>, cancel: &Cancellation) -> Result<Vec<Arc<Block>>> {
        cancel.check()?;
        self.shelf.blocks(session, stream, range)
    }

    fn copy_text(&self) -> CopyText {
        syntra_ui::transcript::copy::copy_text
    }

    fn embedded(&self, image: DecodedImage, action: OpenAction, cancel: &Cancellation) -> Result<()> {
        let bytes = encode_png(&image)?;
        cancel.check()?;
        match action {
            OpenAction::Save => self.save_original(bytes, "png"),
            OpenAction::CopyImage => self.ask(Ask::CopyPng(bytes)),
            _ => Err(Error::Unsupported),
        }
    }

    fn resource(&self, source: TargetPath, action: OpenAction, _line: Option<u32>, image: Option<DecodedImage>, _cancel: &Cancellation) -> Result<()> {
        let path = native_path(&source)?;
        match action {
            OpenAction::Open => open_or_reveal(&path, |path, late| self.start(Launch::Path(path), late), |path, late| self.start(Launch::Reveal(path), late)),
            OpenAction::Reveal => self.launch(Launch::Reveal(&path), NOT_REVEALED),
            OpenAction::Preview(_) => Err(Error::Unsupported),
            OpenAction::CopyImage => self.ask(Ask::CopyPng(encode_png(&image.ok_or(Error::InvalidData)?)?)),
            OpenAction::Save => {
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                self.ask(Ask::SaveAs { source: SaveSource::File(source), name })
            }
        }
    }

    fn open_url(&self, url: &str, _cancel: &Cancellation) -> Result<()> {
        let reason = if cfg!(target_os = "linux") {
            phrase!("The browser did not open. Check your default browser and install xdg-desktop-portal or xdg-utils.", "Браузер не открылся. Проверьте браузер по умолчанию и установите xdg-desktop-portal или xdg-utils.")
        } else {
            phrase!("The browser did not open. Check your default browser settings.", "Браузер не открылся. Проверьте настройки браузера по умолчанию.")
        };
        self.launch(Launch::Url(url), reason)
    }
}

#[cfg(test)]
mod tests;
