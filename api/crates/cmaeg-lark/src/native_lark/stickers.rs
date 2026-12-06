//! Received sticker facts never imply download or send authority.
use cmaeg_core::{
    activity::{Attachment, AttachmentKind, MediaVariant},
    channel::lark_resources::safe_id,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
pub const DESCRIPTION: &str =
    "A sticker was received. Lark does not expose its image or visual meaning.";
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceivedSticker {
    file_key: String,
}
impl std::fmt::Debug for ReceivedSticker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReceivedSticker([retained key])")
    }
}
impl ReceivedSticker {
    /// Retained key data; callers must establish custody before sending it.
    pub fn file_key(&self) -> &str {
        &self.file_key
    }

    #[expect(
        clippy::result_unit_err,
        reason = "Preserve the existing parsing error contract across the crate extraction."
    )]
    pub fn parse(content: &Value) -> Result<Self, ()> {
        // Never accept URL, image or upload fallbacks, or invented visual metadata.
        if content.as_object().is_none_or(|v| v.len() != 1) {
            return Err(());
        }
        let file_key = content["file_key"]
            .as_str()
            .filter(|v| safe_id(v, 1024))
            .ok_or(())?;
        Ok(Self {
            file_key: file_key.into(),
        })
    }
    pub fn attachment(&self, message: &str) -> Attachment {
        let hash = Sha256::digest(
            serde_json::to_vec(&(message, &self.file_key)).expect("sticker identity"),
        );
        Attachment {
            reference: format!("native-lark-sticker:{hash:x}"),
            kind: AttachmentKind::Other,
            filename: None,
            mime_type: None,
            size_bytes: None,
            source: None,
            thumbnail: None,
            duration_seconds: None,
            variant: Some(MediaVariant::Sticker),
            width: None,
            height: None,
            emoji: None,
        }
    }
}

#[cfg(test)]
#[path = "sticker_tests.rs"]
mod tests;
