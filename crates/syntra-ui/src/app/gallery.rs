use super::*;

mod input;
mod paint;

pub(super) const BACKDROP: Color = Color::rgba(0x06080ceb);
pub(super) const IMAGE_MEMORY: &str = syntra_core::phrase!("Insufficient image memory. Open a lower-resolution copy.", "Недостаточно памяти для изображения. Откройте копию с меньшим разрешением.");

pub(super) struct Conversation {
    pub session: SessionId,
    pub stream: Scope,
    pub root: TargetPath,
    pub blocks: u32,
    pub codex: bool,
}

#[derive(Default)]
pub(super) struct Gallery {
    viewer: Option<Viewer>,
    retired: VecDeque<u64>,
    evict: Vec<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Control {
    Previous,
    Next,
    Save,
    More,
    Close,
    Minus,
    Plus,
    Fit,
    Actual,
    Open,
    Reveal,
    Copy,
}

struct Viewer {
    id: u64,
    key: u64,
    from: Option<Conversation>,
    entries: Vec<ImageLocation>,
    position: usize,
    pictures: Vec<GalleryImage>,
    page: Option<u64>,
    upload: Option<DecodedImage>,
    original: Option<(u32, u32)>,
    error: Option<String>,
    bar: Rect,
    body: Rect,
    rect: Rect,
    zoom: Option<f32>,
    pan: (f32, f32),
    drag: Option<(f32, f32)>,
    controls: Vec<(Control, Rect, bool)>,
    menu: bool,
    focus: Option<Control>,
}

impl Viewer {
    fn control_id(&self, control: Control) -> u64 {
        self.id ^ (1u64 << 62) ^ control as u64
    }

    fn picture(&self) -> Option<&GalleryImage> {
        let location = self.entries.get(self.position)?;
        self.pictures.iter().find(|p| p.location == *location)
    }

    fn decode(&mut self, out: &mut Vec<Effect>) {
        if let Some(pic) = self.picture() {
            out.push(pic.decode(self.key, u32::MAX));
            self.error = None;
            self.original = None;
        }
    }

    fn load_neighbors(&mut self, out: &mut Vec<Effect>) {
        let Some(from) = &self.from else { return };
        let selected = self.entries[self.position];
        let neighbors = [self.position.wrapping_sub(1), self.position + 1].map(|i| self.entries.get(i).copied());
        self.pictures.retain(|p| p.location == selected || (neighbors.contains(&Some(p.location)) && p.bytes() <= GalleryImage::NEIGHBOR_LIMIT));
        let prefetch = self.picture().is_some();
        let locations: Vec<_> = if prefetch { neighbors.into_iter().flatten().filter(|location| !self.pictures.iter().any(|p| p.location == *location)).collect() } else { vec![selected] };
        if locations.is_empty() {
            return;
        }
        let request = token();
        self.page = Some(request);
        out.push(Effect::GalleryPage { session: from.session, stream: from.stream.clone(), codex: from.codex, root: from.root.clone(), request, locations, prefetch })
    }

    fn fit(&self) -> f32 {
        self.original.map_or(1., |(w, h)| (self.body.w / w as f32).min(self.body.h / h as f32).min(1.))
    }

    fn scale(&self) -> f32 {
        self.zoom.unwrap_or_else(|| self.fit())
    }

    fn layout(&mut self) {
        let Some((w, h)) = self.original else {
            self.rect = Rect::default();
            self.pan = (0., 0.);
            return;
        };
        let (w, h) = (w as f32 * self.scale(), h as f32 * self.scale());
        let dx = ((w - self.body.w) * 0.5).max(0.);
        let dy = ((h - self.body.h) * 0.5).max(0.);
        self.pan = (self.pan.0.clamp(-dx, dx), self.pan.1.clamp(-dy, dy));
        let x = self.body.x + (self.body.w - w) * 0.5 + self.pan.0;
        let y = self.body.y + (self.body.h - h) * 0.5 + self.pan.1;
        self.rect = Rect::new(x.round(), y.round(), w, h);
    }

    fn magnify(&mut self, factor: f32, x: f32, y: f32) {
        if self.original.is_none() || self.rect.w <= 0. || self.rect.h <= 0. {
            return;
        }
        let scale = self.scale();
        let zoom = (scale * factor).clamp(self.fit().min(0.1), 16.);
        let ratio = zoom / scale;
        self.pan.0 += (x - self.rect.x - self.rect.w * 0.5) * (1. - ratio);
        self.pan.1 += (y - self.rect.y - self.rect.h * 0.5) * (1. - ratio);
        self.zoom = Some(zoom);
        self.layout();
    }
}

impl Gallery {
    pub(super) fn stored(&mut self, session: SessionId, key: &NativeId, out: &mut Vec<Effect>) {
        if let Some(v) = &mut self.viewer {
            if v.picture().is_some_and(|p| matches!(&p.source, ImageSource::Stored { session: s, key: k, .. } if *s == session && k == key)) && v.original.is_none() {
                v.decode(out);
            }
        }
    }

    pub(super) fn visible(&self) -> bool {
        self.viewer.is_some()
    }

    pub(super) fn owns(&self, key: u64) -> bool {
        self.viewer.as_ref().is_some_and(|v| v.key == key) || self.retired.contains(&key)
    }

    pub(super) fn index(&mut self, request: u64, entries: Option<Vec<ImageLocation>>, out: &mut Vec<Effect>) {
        let Some(v) = self.viewer.as_mut().filter(|v| v.id == request) else { return };
        let Some(entries) = entries else { return };
        let Some(location) = v.entries.get(v.position) else { return };
        if let Ok(index) = entries.binary_search(location) {
            v.entries = entries;
            v.position = index;
            v.load_neighbors(out);
        }
    }

    pub(super) fn page(&mut self, request: u64, pictures: Vec<GalleryImage>, out: &mut Vec<Effect>) {
        let Some(v) = self.viewer.as_mut().filter(|v| v.page == Some(request)) else { return };
        v.page = None;
        let waiting = v.picture().is_none();
        for p in pictures {
            if !v.pictures.iter().any(|known| known.location == p.location) {
                v.pictures.push(p)
            }
        }
        if waiting {
            if v.picture().is_some() {
                v.decode(out);
                v.load_neighbors(out);
            } else {
                v.error = Some(syntra_core::phrase!("Could not retrieve this picture from history. Reopen it from the chat.", "Не удалось получить изображение из истории. Откройте его заново из чата.").into())
            }
        }
    }

    pub(super) fn external(&mut self, key: u64, file: TargetPath, out: &mut Vec<Effect>) {
        let Some(v) = self.viewer.as_mut().filter(|v| v.key == key) else { return };
        let Some(location) = v.entries.get(v.position) else { return };
        let Some(pic) = v.pictures.iter_mut().find(|p| p.location == *location) else { return };
        if !matches!(&pic.source, ImageSource::Path(path) if path != pic.root.path.as_ref()) || file.target != pic.root.target || !resources::image_path(&file.path) {
            v.error = Some(syntra_core::phrase!("Cannot open this image. Check the file path and format.", "Не удалось открыть изображение. Проверьте путь и формат файла.").into());
            return;
        }
        pic.source = ImageSource::Path(file.path.to_string());
        pic.root = file;
        v.decode(out);
    }

    pub(super) fn receive(&mut self, key: u64, image: Result<DecodedImage, String>) {
        let Some(v) = self.viewer.as_mut().filter(|v| v.key == key) else { return };
        match image {
            Ok(image) if image.original == (image.width, image.height) && image.width > 0 && image.height > 0 => {
                v.upload = Some(image);
                v.error = None;
            }
            Err(reason) => v.error = Some(reason),
            _ => v.error = Some(syntra_core::phrase!("The full-size image was not received. Reopen the original file.", "Изображение в исходном размере не получено. Откройте исходный файл заново.").into()),
        }
    }

    pub(super) fn prepare<B: TextBackend>(&mut self, gfx: &mut Gfx<B>) {
        for key in self.evict.drain(..) {
            gfx.textures.release(key)
        }
        if let Some(v) = &mut self.viewer {
            if let Some(image) = v.upload.take() {
                use syntra_gfx::texture::TextureError;
                match gfx.textures.insert(v.key, image.width, image.height, image.rgba) {
                    Ok(_) => v.original = Some(image.original),
                    Err(error) => {
                        let reason = match error {
                            TextureError::Budget => IMAGE_MEMORY,
                            TextureError::InvalidDimensions => syntra_core::phrase!("The image dimensions do not match its data. Export a new copy.", "Размеры изображения не соответствуют данным. Сохраните новую копию."),
                            TextureError::InUse | TextureError::Exhausted => syntra_core::phrase!("Could not prepare the image for display. Reopen the viewer.", "Не удалось подготовить изображение к показу. Откройте просмотр заново."),
                        };
                        v.error = Some(reason.into());
                    }
                }
            }
            if v.original.is_some() {
                gfx.textures.touch(v.key);
            }
        }
    }

    fn release(&mut self, key: u64, close: bool, out: &mut Vec<Effect>) {
        if self.evict.len() < 512 {
            self.evict.push(key);
        }
        if self.retired.len() >= 512 {
            self.retired.pop_front();
        }
        self.retired.push_back(key);
        out.push(Effect::CancelGallery { key, close });
    }

    fn change(&mut self, forward: bool, out: &mut Vec<Effect>) {
        let Some(mut v) = self.viewer.take() else { return };
        let position = if forward { v.position + 1 } else { v.position.wrapping_sub(1) };
        if position < v.entries.len() {
            self.release(v.key, false, out);
            v.position = position;
            v.page = None;
            v.upload = None;
            v.original = None;
            v.rect = Rect::default();
            v.zoom = None;
            v.pan = (0., 0.);
            v.menu = false;
            v.controls.clear();
            v.key = token();
            v.error = None;
            v.decode(out);
            v.load_neighbors(out);
        }
        self.viewer = Some(v)
    }
}

impl App {
    pub(super) fn open_draft_gallery(&mut self, session: SessionId, index: usize) {
        let Some(chat) = self.chats.get(&session) else { return };
        let pictures: Vec<_> = chat
            .editor
            .draft
            .attachments
            .iter()
            .enumerate()
            .filter(|(_, file)| file.image)
            .map(|(index, file)| GalleryImage { location: ImageLocation { block: BlockId(0), index }, root: file.source.clone(), source: ImageSource::Path(file.source.path.to_string()), prefetched: None })
            .collect();
        let Some(position) = pictures.iter().position(|p| p.location.index == index) else { return };
        self.open_gallery(pictures[position].clone(), None);
        if let Some(viewer) = &mut self.gallery.viewer {
            viewer.position = position;
            viewer.entries = pictures.iter().map(|p| p.location).collect();
            viewer.pictures = pictures;
        }
    }

    pub(super) fn open_gallery(&mut self, picture: GalleryImage, from: Option<Conversation>) {
        if let Some(old) = self.gallery.viewer.take() {
            self.gallery.release(old.key, true, &mut self.effects)
        }
        self.popup = None;
        self.suggestions = None;
        let id = token();
        if let Some(c) = &from {
            self.effects.push(Effect::GalleryIndex { session: c.session, stream: c.stream.clone(), codex: c.codex, request: id, blocks: c.blocks });
        }
        let mut viewer = Viewer {
            id,
            key: token(),
            from,
            entries: vec![picture.location],
            position: 0,
            pictures: vec![picture],
            page: None,
            upload: None,
            original: None,
            error: None,
            bar: Rect::default(),
            body: Rect::default(),
            rect: Rect::default(),
            zoom: None,
            pan: (0., 0.),
            drag: None,
            controls: vec![],
            menu: false,
            focus: None,
        };
        viewer.decode(&mut self.effects);
        self.gallery.viewer = Some(viewer);
    }
}
