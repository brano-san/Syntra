use super::*;

pub(super) fn image(block: &Block, root: &TargetPath, index: usize, source: ImageSource) -> GalleryImage {
    let root = match &block.body {
        Body::User { attachments, .. } => attachments.get(index).filter(|a| a.image).map_or(root, |a| &a.source),
        _ => root,
    };
    GalleryImage { location: ImageLocation { block: block.id, index }, root: root.clone(), source, prefetched: None }
}

pub(super) fn markdown_source(url: &str) -> ImageSource {
    if url.starts_with("https://") || url.starts_with("http://") {
        ImageSource::Remote(url.to_owned())
    } else {
        ImageSource::Path(url.to_owned())
    }
}

pub fn visit(block: &Block, mut emit: impl FnMut(ImageLocation, ImageSource)) {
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
        for (index, part) in Markdown::parse(text).parts.iter().enumerate() {
            if let Kind::Image(url) = &part.kind {
                add(index, markdown_source(url));
            }
        }
    }
}

pub fn get(block: &Block, root: &TargetPath, at: ImageLocation) -> Option<GalleryImage> {
    let mut found = None;
    visit(block, |location, source| {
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
            ImageSource::Path(path) => Some(Effect::OpenResource { target: self.root.target.clone(), path: work::full(path, &self.root.path), line: None, action }),
            ImageSource::Encoded { bytes, .. } => Some(Effect::EmbeddedImage { bytes: bytes.clone(), action }),
            ImageSource::Remote(_) => None,
        }
    }
}
