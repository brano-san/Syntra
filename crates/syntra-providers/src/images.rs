use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use syntra_core::event::ImageSource;

pub fn encoded(data: &str, media_type: &str) -> Option<ImageSource> {
    let (media_type, data) = if let Some(url) = data.strip_prefix("data:") { url.split_once(";base64,")? } else { (media_type, data) };
    if !media_type.starts_with("image/") || media_type.len() > 128 || data.is_empty() || data.len() > 8 << 20 {
        return None;
    }
    let bytes = STANDARD.decode(data).ok()?;
    (!bytes.is_empty()).then(|| ImageSource::Encoded { media_type: media_type.into(), bytes: bytes.into() })
}

pub fn part(part: &Value) -> Option<ImageSource> {
    match part["type"].as_str()? {
        "image" => {
            let source = part.get("source").unwrap_or(part);
            encoded(source["data"].as_str()?, source["media_type"].as_str().or_else(|| source["mimeType"].as_str()).unwrap_or("image/png"))
        }
        "input_image" | "output_image" | "outputImage" => {
            let url = part["image_url"].as_str().or_else(|| part["imageUrl"].as_str())?;
            url.starts_with("data:").then(|| encoded(url, "image/png"))?
        }
        _ => None,
    }
}

pub fn claude_result(data: &Value) -> Option<ImageSource> {
    if data["type"] != "image" {
        return None;
    }
    encoded(data["file"]["base64"].as_str()?, data["file"]["type"].as_str().unwrap_or("image/png"))
}
