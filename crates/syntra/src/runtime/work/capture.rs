use super::*;
use syntra_core::transcript::{Body, Delivery};
use syntra_store::{ImageData, ImagePreview, StoredImage};
use syntra_ui::effect::DecodedImage;

const THUMBNAIL: u32 = 480;
#[cfg(test)]
mod tests;

pub(super) struct Capture {
    id: u64,
    session: SessionId,
    key: NativeId,
    root: TargetPath,
    provider: ProviderKind,
    login: Option<u64>,
    external: Option<NativeId>,
    at_ms: i64,
    source: ImageSource,
    cancel: Cancellation,
}

#[derive(Clone)]
pub(in crate::runtime) struct Live {
    provider: ProviderKind,
    session: Option<String>,
    login: Option<u64>,
}

impl Pool {
    pub(super) fn capture_for(&self, effect: &Effect) -> Option<u64> {
        let (session, key) = match effect {
            Effect::DecodeImage { source: ImageSource::Stored { session, key, .. }, .. } | Effect::LocateImage { session, key, .. } | Effect::StoredImage { session, key, .. } => (session, key),
            _ => return None,
        };
        self.capture_keys.iter().find_map(|(&id, (s, k))| (s == session && k == key).then_some(id))
    }

    pub(in crate::runtime) fn capturing(&self) -> bool {
        !self.capture_keys.is_empty()
    }

    pub(in crate::runtime) fn capturing_session(&self, session: SessionId) -> bool {
        self.capture_keys.values().any(|(id, _)| *id == session)
    }

    fn capture(&mut self, job: Capture) -> Result<()> {
        let bytes = match &job.source {
            ImageSource::Encoded { bytes, .. } => bytes.len(),
            ImageSource::Path(path) => path.len(),
            _ => return Err(Error::Unsupported),
        };
        if bytes + self.pending.values().map(|(_, _, bytes)| bytes).sum::<usize>() > LIMIT {
            return Err(Error::TooLarge);
        }
        let id = job.id;
        let event = (job.session, job.key.clone());
        let pending = (Key::Capture(job.session), job.cancel.clone(), bytes);
        self.captures.try_send(job).map_err(|_| Error::Busy)?;
        self.capture_keys.insert(id, event);
        self.pending.insert(id, pending);
        Ok(())
    }
}

impl Engine {
    pub(in crate::runtime) fn capture_image(&mut self, session: SessionId, event: &mut AgentEvent) {
        let (AgentEvent::ImageViewed { image, .. } | AgentEvent::Image { image, .. }) = event else { return };
        let Some(slot) = self.sessions.get(&session).filter(|s| s.connection().is_some() && !s.failed) else { return };
        let path = match &image {
            ImageSource::Path(path) => Some(path.clone()),
            ImageSource::Encoded { .. } => None,
            _ => return,
        };
        let mut root = slot.meta.root.clone();
        if let Some(path) = path.as_deref() {
            let attached = slot.state.transcript().live().any(|block| {
                matches!(&block.body, Body::User { attachments, delivery: Delivery::Sent | Delivery::Accepted, .. }
                    if attachments.iter().any(|file| file.image && file.source.target == root.target && file.source.path.as_ref() == path))
            });
            if attached {
                root.path = path.into();
            }
        }
        self.pool.next += 1;
        let key = NativeId::unique();
        let source = image.clone();
        let job =
            Capture { id: self.pool.next, session, key: key.clone(), root, provider: slot.meta.provider, login: slot.meta.history.login, external: slot.meta.external_id.clone().or_else(|| slot.binding.clone()), at_ms: self.ms, source, cancel: Cancellation::default() };
        match self.pool.capture(job) {
            Ok(()) => *image = ImageSource::Stored { session, key, path },
            Err(_) if path.is_none() => {}
            Err(error) => {
                *image = ImageSource::Stored { session, key: key.clone(), path };
                self.emit(Update::ImageStored { session, key, error: Some(error.to_string()) });
            }
        }
    }
}

fn file_error(error: Error) -> Error {
    let Error::Host(host) = &error else { return error };
    if host.kind == HostErrorKind::TooLarge && host.message == "icon XML exceeds 512 KiB" {
        return Error::TooLarge;
    }
    let message = match host.kind {
        HostErrorKind::NotFound => phrase!("The image was moved or deleted before it could be saved.", "Изображение переместили или удалили до сохранения."),
        HostErrorKind::OutcomeUnknown if host.message == "image changed after viewing" => phrase!("The original image changed. A newer version cannot replace it.", "Исходное изображение изменилось. Нельзя заменить его новой версией."),
        HostErrorKind::PermissionDenied => phrase!("Access to this image is restricted. No copy was saved.", "Доступ к изображению ограничен. Копия не сохранена."),
        HostErrorKind::TooLarge => phrase!("The original image exceeds 64 MiB.", "Размер исходного изображения превышает 64 МиБ."),
        HostErrorKind::Unsupported => phrase!("Update the helper in the original environment to read the image.", "Для чтения изображения обновите помощник в исходной среде."),
        _ => return error.context(phrase!("Could not read the original image.", "Не удалось прочитать исходное изображение.")),
    };
    Error::Service(message.into())
}

pub(in crate::runtime) fn read_source(port: &dyn WorkPort, root: &TargetPath, path: &str, live: Option<Live>, at_ms: i64, cancel: &Cancellation) -> Result<Vec<u8>> {
    let path = super::image_path(&root.target, path)?;
    read_stamped(port, root, &path, live, at_ms, LIMIT, cancel).map(|(bytes, _)| bytes).map_err(file_error)
}

pub(super) fn read_stamped(port: &dyn WorkPort, root: &TargetPath, path: &str, live: Option<Live>, at_ms: i64, limit: usize, cancel: &Cancellation) -> Result<(Vec<u8>, syntra_host::proto::ImageStamp)> {
    if !valid_path(&root.target, &root.path) || !valid_path(&root.target, path) || path.split(['/', '\\']).any(|s| s == "..") || path.len() > 32768 || at_ms <= 0 {
        return Err(Error::InvalidData);
    }
    let mut live = live;
    let mut outdated = None;
    let mut result = Vec::new();
    let mut expected = None;
    loop {
        cancel.check()?;
        let (root_path, path, offset) = (root.path.to_string(), path.into(), result.len() as u64);
        let req = match live.clone() {
            Some(Live { provider, session, login: Some(login) }) => Request::ReadProfileImage { root: root_path, path, live: (provider, session), login, at_ms, offset, expected },
            live => Request::ReadImage { root: root_path, path, live: live.map(|live| (live.provider, live.session)), at_ms, offset, expected },
        };
        let reply = match port.request(&root.target, req, cancel) {
            Err(Error::Host(error)) if error.kind == HostErrorKind::Unsupported && expected.is_none() => {
                let Some(shared) = live.as_mut().filter(|live| live.login.is_some()) else { return Err(Error::Host(error)) };
                *shared = Live { provider: shared.provider, session: None, login: None };
                outdated = Some(error);
                continue;
            }
            Err(Error::Host(error)) if error.kind == HostErrorKind::PermissionDenied => return Err(Error::Host(outdated.unwrap_or(error))),
            reply => reply?,
        };
        let Reply::ImageBytes { bytes, stamp } = reply else { return Err(Error::InvalidData) };
        if stamp.size > limit.min(LIMIT) as u64 {
            return Err(Error::TooLarge);
        }
        if expected.is_some_and(|old| old != stamp) || bytes.0.is_empty() || result.len() + bytes.0.len() > stamp.size as usize {
            return Err(Error::InvalidData);
        }
        if expected.is_none() {
            result.reserve_exact(stamp.size as usize);
            expected = Some(stamp);
        }
        result.extend_from_slice(&bytes.0);
        if result.len() == stamp.size as usize {
            return Ok((result, stamp));
        }
    }
}

fn prepare(original: Arc<[u8]>) -> Result<ImageData> {
    let small = image::for_display(&original, THUMBNAIL)?;
    let preview = if small.original.0.max(small.original.1) > THUMBNAIL { Some(ImagePreview { bytes: image::encode_png(&small)?, original_size: small.original }) } else { None };
    Ok(ImageData { original, preview })
}

impl Capture {
    fn save(&self, port: &dyn WorkPort) -> Result<()> {
        self.cancel.check()?;
        let data = match &self.source {
            ImageSource::Encoded { bytes, .. } => prepare(bytes.clone()),
            ImageSource::Path(path) => {
                let live = Some(Live { provider: self.provider, session: self.external.as_ref().map(|id| id.as_str().to_owned()), login: self.login });
                read_source(port, &self.root, path, live, self.at_ms, &self.cancel).and_then(|bytes| prepare(bytes.into()))
            }
            _ => return Err(Error::Unsupported),
        };
        self.cancel.check()?;
        let error = data.as_ref().err().cloned();
        port.image_store()?.save_image(self.session, self.key.clone(), data.map_err(|e| e.to_string()))?.wait()?;
        error.map_or(Ok(()), Err)
    }

    pub(super) fn execute(self, port: &dyn WorkPort) -> Completed {
        let error = self.save(port).err().map(|e| e.to_string());
        Completed { id: self.id, result: Ok(Update::ImageStored { session: self.session, key: self.key, error }.into()), failed_read: None }
    }
}

struct Loaded {
    bytes: Vec<u8>,
    original: Option<(u32, u32)>,
}

fn load(port: &dyn WorkPort, session: SessionId, key: &NativeId, preview: bool, cancel: &Cancellation) -> Result<Loaded> {
    cancel.check()?;
    let store = port.image_store()?;
    let get = || store.image(session, key.clone(), preview)?.wait();
    let mut image = get().map_err(|error| match error {
        syntra_store::Error::Missing => Error::Service(phrase!("No saved copy of this image is available.", "Сохранённая копия изображения недоступна.").into()),
        e => e.into(),
    })?;
    if matches!(image, StoredImage::Failed(_)) {
        let origin = store.missing_image(session, key.clone())?.wait()?;
        if let Some(path) = origin.path {
            image = StoredImage::Recover { root: origin.root, path, at_ms: origin.at_ms };
        }
    }
    if let StoredImage::Recover { root, path, at_ms } = image {
        let bytes = read_source(port, &root, &path, None, at_ms, cancel)?;
        cancel.check()?;
        store.save_image(session, key.clone(), Ok(prepare(bytes.into())?))?.wait()?;
        image = get()?;
    }
    cancel.check()?;
    match image {
        StoredImage::Bytes { bytes, original_size } => Ok(Loaded { bytes, original: original_size }),
        StoredImage::Failed(message) => Err(Error::Service(message)),
        StoredImage::Recover { .. } => Err(Error::InvalidData),
    }
}

pub(super) fn decode(port: &dyn WorkPort, session: SessionId, key: &NativeId, side: u32, cancel: &Cancellation) -> Result<DecodedImage> {
    let Loaded { bytes, original } = load(port, session, key, side <= THUMBNAIL, cancel)?;
    let imported = side <= THUMBNAIL && original.is_none() && key.as_str().starts_with("embedded/");
    let mut image = image::for_display(&bytes, if imported { THUMBNAIL } else { side })?;
    if let Some(original) = original {
        image.original = original;
    } else if imported {
        if image.original.0.max(image.original.1) > THUMBNAIL {
            let preview = ImagePreview { bytes: image::encode_png(&image)?, original_size: image.original };
            port.image_store()?.cache_image_preview(session, key.clone(), preview)?.wait()?;
        }
        if image.width.max(image.height) > side {
            image = image::finish(image.rgba, (image.width, image.height), image.original, side)?;
        }
    }
    Ok(image)
}

pub(super) fn action(port: &dyn WorkPort, session: SessionId, key: &NativeId, action: OpenAction, cancel: &Cancellation) -> Result<()> {
    let Loaded { bytes, .. } = load(port, session, key, false, cancel)?;
    if action == OpenAction::Save {
        let extension = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            "jpg"
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            "gif"
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            "webp"
        } else if bytes.starts_with(b"\0\0\x01\0") {
            "ico"
        } else {
            return Err(Error::Unsupported);
        };
        return port.save_original(bytes, extension);
    }
    port.embedded(image::for_display(&bytes, u32::MAX)?, action, cancel)
}

pub(super) fn locate(port: &dyn WorkPort, session: SessionId, key: &NativeId, targets: &[Target], path: &Path, cancel: &Cancellation) -> Result<()> {
    let store = port.image_store()?;
    let origin = store.missing_image(session, key.clone())?.wait().map_err(|error| match error {
        syntra_store::Error::AlreadyBound => Error::Service(phrase!("The original image is already saved.", "Исходное изображение уже сохранено.").into()),
        _ => Error::Service(phrase!("The original image event is missing. Reopen this chat.", "Событие просмотра изображения не найдено. Заново откройте чат.").into()),
    })?;
    let source = picked(targets, Target::Local, path_text(path)?)?;
    if source.target != origin.root.target {
        return Err(Error::TargetMismatch);
    }
    let bytes = read_source(port, &source, &source.path, None, origin.at_ms, cancel)?;
    let data = prepare(bytes.into())?;
    cancel.check()?;
    store.save_image(session, key.clone(), Ok(data))?.wait()?;
    Ok(())
}
