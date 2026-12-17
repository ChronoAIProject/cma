//! Legacy relay attachment and slash-command projections from Discord JSON.
use cmaeg_core::activity::AttachmentKind;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidAttachments;

pub fn kind(file: &Value) -> (AttachmentKind, &'static str) {
    let mime = file["content_type"].as_str().unwrap_or("");
    if mime.starts_with("image/") {
        (AttachmentKind::Image, "image")
    } else if mime.starts_with("audio/") {
        (AttachmentKind::Audio, "audio")
    } else if mime.starts_with("video/") {
        (AttachmentKind::Video, "video")
    } else {
        (AttachmentKind::File, "file")
    }
}

pub fn files(message: &Value, interaction: bool) -> Result<Vec<&Value>, InvalidAttachments> {
    let entries: Vec<&Value> = if let Some(value) = message.get("attachments") {
        value.as_array().ok_or(InvalidAttachments)?.iter().collect()
    } else if interaction {
        match message.pointer("/data/resolved/attachments") {
            Some(Value::Object(files)) => files.values().collect(),
            None => Vec::new(),
            _ => return Err(InvalidAttachments),
        }
    } else {
        Vec::new()
    };
    Ok(entries
        .into_iter()
        .filter(|file| file["url"].is_string())
        .collect())
}

/// NyxID's slash-command flattening; components stay ordinary content until
/// the gateway has issued and verified its own interaction capability.
pub fn interaction_text(message: &Value) -> Option<String> {
    let data = message.get("data")?;
    if let Some(name) = data["name"].as_str() {
        let options = data["options"]
            .as_array()
            .map(|options| {
                options
                    .iter()
                    .filter_map(|option| {
                        let name = option["name"].as_str()?;
                        let value = option.get("value")?;
                        let value = value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string());
                        Some(format!("{name}={value}"))
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        return Some(if options.is_empty() {
            format!("/{name}")
        } else {
            format!("/{name} {options}")
        });
    }
    data["custom_id"].as_str().map(str::to_owned)
}
