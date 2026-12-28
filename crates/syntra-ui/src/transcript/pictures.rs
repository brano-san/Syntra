use super::*;

pub(crate) fn stored_key(session: SessionId, key: &syntra_core::ids::NativeId) -> u64 {
    cache::hash(("stored-image", session, key))
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub(super) fn texture_key(&self, source: &ImageSource, index: usize) -> u64 {
        let owner = match &self.block.body {
            Body::User { key, .. } | Body::Assistant { key, .. } | Body::Plan { key, .. } | Body::Image { key, .. } => Some(key),
            Body::Work(group) => group.images.get(index).map(|view| &view.key),
            _ => None,
        };
        let scope = ("inline-image", self.session, &self.state.stream, self.block.id, std::mem::discriminant(&self.block.body), owner);
        match source {
            ImageSource::Stored { session, key, .. } => stored_key(*session, key),
            ImageSource::Path(path) => cache::hash((scope, "path", image_root(self.block, self.context.root, index), path)),
            ImageSource::Remote(url) => cache::hash((scope, "remote", url)),
            ImageSource::Encoded { .. } => cache::hash((scope, "embedded", matches!(self.block.body, Body::Image { .. }).then_some(self.block.revision))),
        }
    }
}

fn image_root<'a>(block: &'a Block, root: &'a TargetPath, index: usize) -> &'a TargetPath {
    match &block.body {
        Body::User { attachments, .. } => attachments.get(index).filter(|a| a.image).map_or(root, |a| &a.source),
        _ => root,
    }
}

pub(super) fn image(block: &Block, root: &TargetPath, index: usize, source: ImageSource) -> GalleryImage {
    let root = image_root(block, root, index);
    GalleryImage { location: ImageLocation { block: block.id, index }, root: root.clone(), source, prefetched: None }
}

pub(super) fn markdown_source(url: &str) -> ImageSource {
    if url.starts_with("https://") || url.starts_with("http://") {
        ImageSource::Remote(url.to_owned())
    } else if url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
        ImageSource::Path(url.to_owned())
    } else {
        ImageSource::Path(crate::markdown::decoded(url))
    }
}

pub fn visit(block: &Block, codex: bool, mut emit: impl FnMut(ImageLocation, ImageSource)) {
    let mut add = |index, source| emit(ImageLocation { block: block.id, index }, source);
    let text = match &block.body {
        Body::User { attachments, .. } => {
            for (index, attachment) in attachments.iter().enumerate().filter(|(_, a)| a.image) {
                add(index, ImageSource::Path(attachment.source.path.to_string()))
            }
            return;
        }
        Body::Work(group) => {
            for (index, view) in group.images.iter().enumerate() {
                add(index, view.image.clone())
            }
            return;
        }
        Body::Image { image, .. } => {
            add(0, image.clone());
            return;
        }
        Body::Assistant { text, .. } => text.as_str(),
        Body::Plan { steps, proposal: Some(text), .. } if steps.is_empty() => text.as_ref(),
        _ => return,
    };
    if text.contains("![") {
        let doc = match &block.body {
            Body::Assistant { complete, .. } if codex => Markdown::codex(text, !complete),
            _ => Markdown::parse(text),
        };
        for (index, part) in doc.parts.iter().enumerate() {
            if let Kind::Image(url) = &part.kind {
                add(index, markdown_source(url));
            }
        }
    }
}

pub fn get(block: &Block, codex: bool, root: &TargetPath, at: ImageLocation) -> Option<GalleryImage> {
    let mut found = None;
    visit(block, codex, |location, source| {
        if at == location {
            found = Some(image(block, root, at.index, source));
        }
    });
    found
}

impl GalleryImage {
    pub const NEIGHBOR_LIMIT: usize = 4 << 20;

    pub fn bytes(&self) -> usize {
        let size = match &self.source {
            ImageSource::Stored { key, path, .. } => key.as_str().len() + path.as_ref().map_or(0, String::capacity),
            ImageSource::Encoded { bytes, .. } => bytes.len(),
            ImageSource::Path(path) | ImageSource::Remote(path) => path.capacity(),
        };
        size + self.prefetched.as_ref().map_or(0, |bytes| bytes.len())
    }

    pub(crate) fn decode(&self, key: u64, max_side: u32) -> Effect {
        let source = self.prefetched.as_ref().map_or_else(|| self.source.clone(), |bytes| ImageSource::Encoded { media_type: String::new(), bytes: bytes.clone() });
        Effect::DecodeImage { key, target: self.root.target.clone(), base: self.root.path.to_string(), source, max_side }
    }

    pub(crate) fn action(&self, action: crate::effect::OpenAction) -> Option<Effect> {
        match &self.source {
            ImageSource::Stored { session, key, .. } => Some(Effect::StoredImage { session: *session, key: key.clone(), action }),
            ImageSource::Path(path) => Some(Effect::OpenResource { target: self.root.target.clone(), path: work::full(path, &self.root.path), line: None, action }),
            ImageSource::Encoded { bytes, .. } => Some(Effect::EmbeddedImage { bytes: bytes.clone(), action }),
            ImageSource::Remote(_) => None,
        }
    }
}
