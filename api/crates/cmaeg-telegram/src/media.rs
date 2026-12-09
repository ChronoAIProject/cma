//! File and caption facts proven by an exact ordinary-media edit receipt.
use crate::{message::message_identity, presentation, Error, MediaKind};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFact {
    pub id: String,
    pub locator: Option<String>,
    pub filename: Option<String>,
    pub mime: Option<String>,
    pub size: Option<u64>,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaObservation {
    pub files: Vec<FileFact>,
    pub caption: String,
    pub presentation: presentation::Presentation,
    pub eligible: bool,
}

pub fn observe_media(
    value: &Value,
    bot: &str,
    chat: &str,
    thread: Option<&str>,
    message: &str,
    kind: MediaKind,
) -> Result<MediaObservation, Error> {
    let bad = || Error::Unconfirmed;
    if message_identity(value, chat, thread)? != message
        || value["from"]["id"]
            .as_i64()
            .map(|id| id.to_string())
            .as_deref()
            != Some(bot)
        || value["from"]["is_bot"] != true
        || value.get("reply_markup").is_some()
        || value.get("business_connection_id").is_some()
        || value.get("sender_business_bot").is_some()
    {
        return Err(bad());
    }
    let wanted = kind.editable_field().ok_or_else(bad)?;
    for field in [
        "photo",
        "document",
        "audio",
        "video",
        "animation",
        "voice",
        "sticker",
        "paid_media",
        "live_photo",
        "text",
    ] {
        if field != wanted && value.get(field).is_some() {
            return Err(bad());
        }
    }
    let caption = match value.get("caption") {
        None => "",
        Some(v) => v.as_str().ok_or_else(bad)?,
    };
    if caption.len() > 4096 || caption.encode_utf16().count() > 1024 {
        return Err(bad());
    }
    let items: Vec<&Value> = if wanted == "photo" {
        let photos = value[wanted]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 24)
            .ok_or_else(bad)?;
        photos.iter().collect()
    } else {
        vec![&value[wanted]]
    };
    let mut files = Vec::new();
    for item in items {
        let id = opaque(&item["file_unique_id"])?;
        if files.iter().any(|f: &FileFact| f.id == id) {
            return Err(bad());
        }
        let size = number(item, "file_size")?;
        let width = number(item, "width")?;
        let height = number(item, "height")?;
        if wanted == "photo" && (width.is_none() || height.is_none()) {
            return Err(bad());
        }
        files.push(FileFact {
            id,
            locator: Some(opaque(&item["file_id"])?),
            filename: optional_text(item, "file_name", 255)?,
            mime: optional_text(item, "mime_type", 255)?,
            size,
            width,
            height,
            metadata: presentation::asset_metadata(item)?,
        });
    }
    files.sort_by(|a, b| a.id.cmp(&b.id));
    let (presentation, eligible) = presentation::observe(value, caption, kind)?;
    Ok(MediaObservation {
        files,
        caption: caption.into(),
        presentation,
        eligible,
    })
}

fn opaque(v: &Value) -> Result<String, Error> {
    v.as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 512
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
        .map(str::to_owned)
        .ok_or(Error::Unconfirmed)
}
fn optional_text(v: &Value, key: &str, max: usize) -> Result<Option<String>, Error> {
    v.get(key)
        .map(|v| {
            v.as_str()
                .filter(|s| !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or(Error::Unconfirmed)
        })
        .transpose()
}
fn number(v: &Value, key: &str) -> Result<Option<u64>, Error> {
    v.get(key)
        .map(|v| v.as_u64().filter(|n| *n > 0).ok_or(Error::Unconfirmed))
        .transpose()
}
