use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

pub(super) const FILE: &str =
    phrase!("Check the file size and model capabilities. Use project files for references and queue them instead of sending immediately.", "Проверьте размер файла и возможности модели. Для ссылок выбирайте файлы проекта и отправляйте их через очередь.");
const BODY_BUDGET: usize = (10 << 20) - 1024;

#[derive(Default, Clone, Copy)]
pub(super) struct Modalities {
    pub image: bool,
    audio: bool,
    pdf: bool,
    video: bool,
}

impl Modalities {
    pub fn parse(value: &Value) -> Self {
        Self { image: value["image"] == true, audio: value["audio"] == true, pdf: value["pdf"] == true, video: value["video"] == true }
    }

    fn accepts(self, mime: &str) -> bool {
        match mime {
            "image/jpeg" | "image/png" | "image/webp" | "image/gif" => self.image,
            "audio/mpeg" | "audio/mp3" | "audio/wav" | "audio/ogg" | "audio/flac" | "audio/mp4" | "audio/aac" | "audio/webm" => self.audio,
            "application/pdf" => self.pdf,
            "video/mp4" | "video/webm" | "video/quicktime" | "video/mpeg" => self.video,
            _ => false,
        }
    }

    pub fn supports(self, parts: &[Value]) -> bool {
        parts.iter().all(|block| match field(block, "type") {
            "text" | "resource_link" => true,
            "image" | "audio" => self.accepts(field(block, "mimeType")),
            "resource" => self.accepts(field(&block["resource"], "mimeType")),
            _ => false,
        })
    }
}

fn project_uri(root: &str, path: &str) -> Option<String> {
    let win = root.as_bytes().get(1) == Some(&b':');
    let slash = |s: &str| if win { s.replace('\\', "/") } else { s.to_owned() };
    let root = slash(root);
    let root = root.trim_end_matches('/');
    let path = slash(path);
    let (parent, rest) = path.split_at_checked(root.len())?;
    if !rest.starts_with('/') || !(parent == root || win && parent.eq_ignore_ascii_case(root)) {
        return None;
    }
    Some(format!("file://{path}"))
}

impl QwenAdapter {
    pub(super) fn content(&mut self, message: &NativeId, text: &str, attachments: &[Attachment], formats: Modalities, steering: bool) -> Option<Vec<Value>> {
        let media = self.media.take().filter(|(id, _)| id == message).map(|(_, data)| data).unwrap_or_default();
        let mut size = text.len();
        if size > 4 << 20 || attachments.len() > 32 {
            return None;
        }
        let mut parts = Vec::new();
        if !text.is_empty() {
            parts.push(json!({"type":"text","text":text}));
        }
        for file in attachments {
            let path = file.source.path.as_ref();
            let mime = file.media_type.as_str();
            if path.split(['/', '\\']).any(|s| matches!(s, ".." | ".")) || path.ends_with(['/', '\\']) || file.image != mime.starts_with("image/") {
                return None;
            }
            let mut resource = crate::acp::resource(file, &self.spec)?;
            if matches!(mime, "application/octet-stream" | "text/plain" | "text/markdown" | "application/json") {
                if steering {
                    return None;
                }
                resource["uri"] = Value::String(project_uri(&self.spec.cwd.path, path)?);
                parts.push(resource);
                continue;
            }
            if !formats.accepts(mime) {
                return None;
            }
            let (_, bytes) = media.iter().find(|(source, data)| source == &file.source && !data.is_empty())?;
            size = size.checked_add(bytes.len())?;
            if size > 6 << 20 {
                return None;
            }
            let data = STANDARD.encode(bytes);
            let block = if file.image || !steering && mime.starts_with("audio/") {
                let kind = if file.image { "image" } else { "audio" };
                json!({"type":kind,"data":data,"mimeType":mime})
            } else {
                let name = field(&resource, "uri").rsplit('/').next()?;
                json!({"type":"resource","resource":{"uri":format!("attachment:///{name}"),"mimeType":mime,"blob":data}})
            };
            parts.push(block);
        }
        (!parts.is_empty() && serde_json::to_vec(&parts).ok()?.len() <= BODY_BUDGET).then_some(parts)
    }
}
