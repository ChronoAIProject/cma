//! Manager wire projection of the Gateway artifact claim. Gateway validates
//! its complete domain schema over HTTP; no Gateway implementation is linked.
use serde::{Deserialize, Serialize};

use layer1_public::rest::binding_media::BindingMediaError;

mod to_cma_core_store;
pub use to_cma_core_store::sha256;
pub use to_cma_core_store::MediaArtifactClaim;
pub use to_cma_core_store::MediaContinuationKind;

pub const MAX_CONTINUATION_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_CONTINUATION_FILE_BYTES: u64 = 20 * 1024 * 1024;

/// Both services render this exact input after a successful original-file
/// receipt. Manager supplies the path from its own durable verified receipt.
pub fn supplement_text(
    artifact: &MediaArtifactClaim,
    path: &str,
    derived_text: &str,
) -> Result<String, BindingMediaError> {
    artifact.validate_derived_text(derived_text)?;
    if !path.starts_with("/home/attachments/")
        || path.len() > 1024
        || path.chars().any(char::is_control)
        || path.split('/').any(|part| matches!(part, "." | ".."))
    {
        return Err(BindingMediaError::Invalid);
    }
    let mut text = format!(
        "Attachment available: {}\nPath: {}\nMedia type: {}\nSize: {} bytes\nSource SHA-256: {}",
        artifact.name, path, artifact.media_type, artifact.size_bytes, artifact.source_sha256
    );
    match artifact.kind {
        MediaContinuationKind::Original => {}
        MediaContinuationKind::Transcript => text.push_str("\n\nTranscript:\n"),
        MediaContinuationKind::TextExcerpt => text.push_str("\n\nText excerpt:\n"),
    }
    text.push_str(derived_text);
    Ok(text)
}

/// Digest the complete original retained Activity without dropping any fields.
pub(super) fn activity_digest(value: serde_json::Value) -> String {
    fn sort(value: serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Object(object) => {
                let sorted = object
                    .into_iter()
                    .map(|(key, value)| (key, sort(value)))
                    .collect::<std::collections::BTreeMap<_, _>>();
                serde_json::Value::Object(sorted.into_iter().collect())
            }
            serde_json::Value::Array(values) => {
                serde_json::Value::Array(values.into_iter().map(sort).collect())
            }
            other => other,
        }
    }
    sha256(&serde_json::to_vec(&sort(value)).expect("JSON serialization"))
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
