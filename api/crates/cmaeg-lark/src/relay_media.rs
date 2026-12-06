//! Relay media normalization produces facts and correlation outcomes without I/O.
use cmaeg_core::activity::{
    Attachment, AttachmentKind, AttachmentSource, FactRepairs, MediaVariant,
};
use serde_json::Value;

/// Sanitized envelope facts, retaining the original download position.
pub struct MediaItem<'a> {
    pub index: u8,
    pub image_key: Option<&'a str>,
    pub file_key: Option<&'a str>,
    pub filename: Option<&'a str>,
    pub mime_type: Option<&'a str>,
    pub size_bytes: Option<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Correlation {
    InvalidLocator,
    Matched,
    Unmatched,
}

/// The longest `file_key` or `image_key` NyxID's envelope keeps, so the longest
/// key that can ever correlate to a download index.
const MAX_KEY_BYTES: usize = 1_024;

/// The one attachment of a Lark media message.
pub struct LarkMedia {
    pub attachment: Attachment,
    /// The `payload.content.type` NyxID sets for this message type.
    pub nyxid_type: &'static str,
    pub repairs: FactRepairs,
    pub correlation: Correlation,
}

/// The raw content key naming the resource, which NyxID copies into the
/// envelope entry's field of the same name.
#[derive(Clone, Copy)]
enum Key {
    Image,
    File,
}

impl Key {
    fn field(self) -> &'static str {
        match self {
            Self::Image => "image_key",
            Self::File => "file_key",
        }
    }

    fn of<'a>(self, item: &MediaItem<'a>) -> Option<&'a str> {
        match self {
            Self::Image => item.image_key,
            Self::File => item.file_key,
        }
    }
}

/// The attachment of a Lark `image`, `file`, `audio`, `media` or `video` message, or
/// `None` for any other `message_type`. `content` is `event.message.content`
/// parsed from its JSON string; `envelope` is `payload.content.attachments`.
pub fn extract<'a>(
    message_type: &str,
    content: &Value,
    envelope: impl IntoIterator<Item = MediaItem<'a>>,
) -> Option<LarkMedia> {
    // Each type's attachment kind, its bounded metric label, its variant and
    // NyxID's content type.
    let (key_field, kind, variant, nyxid_type) = match message_type {
        "image" => (
            Key::Image,
            AttachmentKind::Image,
            MediaVariant::Image,
            "image",
        ),
        "file" => (Key::File, AttachmentKind::File, MediaVariant::File, "file"),
        "audio" => (
            Key::File,
            AttachmentKind::Audio,
            MediaVariant::Audio,
            "audio",
        ),
        // The cover `image_key` is ignored: NyxID cannot serve it.
        "media" | "video" => (
            Key::File,
            AttachmentKind::Video,
            MediaVariant::Media,
            "video",
        ),
        _ => return None,
    };
    let key = lark_key(content.get(key_field.field()));
    let item = key.and_then(|key| {
        envelope
            .into_iter()
            .find(|item| key_field.of(item) == Some(key))
    });
    let mut attachment = Attachment {
        reference: key.map_or_else(|| "lark:item-0".to_owned(), |key| format!("lark:{key}")),
        kind,
        filename: None,
        mime_type: item
            .as_ref()
            .and_then(|item| item.mime_type.map(str::to_owned)),
        size_bytes: item.as_ref().and_then(|item| item.size_bytes),
        source: item
            .as_ref()
            .map(|item| AttachmentSource::NyxidRelay { index: item.index }),
        variant: Some(variant),
        duration_seconds: None,
        width: None,
        height: None,
        thumbnail: None,
        emoji: None,
    };
    if matches!(message_type, "file" | "media" | "video") {
        attachment.filename = match content.get("file_name") {
            Some(Value::String(name)) => Some(name.clone()),
            _ => item
                .as_ref()
                .and_then(|item| item.filename.map(str::to_owned)),
        };
    }
    if matches!(message_type, "audio" | "media" | "video") {
        attachment.duration_seconds = duration_seconds(content.get("duration"));
    }
    let correlation = if key.is_none() {
        Correlation::InvalidLocator
    } else if item.is_some() {
        Correlation::Matched
    } else {
        Correlation::Unmatched
    };
    let repairs = attachment.normalize_facts();
    Some(LarkMedia {
        attachment,
        nyxid_type,
        repairs,
        correlation,
    })
}

/// A Lark resource key: a JSON string of 1..=1024 bytes, every byte ASCII
/// graphic. Whitespace, controls and non-ASCII never occur in a real key, and
/// the key is rendered into the stable `lark:<key>` reference.
pub fn lark_key(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|key| {
        (1..=MAX_KEY_BYTES).contains(&key.len()) && key.bytes().all(|byte| byte.is_ascii_graphic())
    })
}

/// Lark declares durations in milliseconds. A partial second rounds up, so a
/// short clip never reads as 0:00; a value too large for the fact saturates and
/// is then dropped by normalization rather than clamped into an invented one.
fn duration_seconds(value: Option<&Value>) -> Option<u32> {
    let milliseconds = value?.as_u64()?;
    Some(u32::try_from(milliseconds.div_ceil(1_000)).unwrap_or(u32::MAX))
}

#[cfg(test)]
#[path = "relay_media_tests.rs"]
mod tests;
