//! Manager wire projection of the Gateway artifact claim. Gateway validates
//! its complete domain schema over HTTP; no Gateway implementation is linked.
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("protocol_spec.rs");

use super::artifact_policy::{
    artifact_syntax_valid, attachment_path_is_valid, derived_text_action, render_supplement,
    ArtifactSyntax, DerivedTextAction, SupplementRender,
};
use super::continuation_policy::{matches_original_artifact, OriginalFile, StoredArtifact};
use super::upload_policy::upload_digest_matches;
use super::MediaError;

pub const MAX_CONTINUATION_TEXT_BYTES: usize = 64 * 1024;
pub const MAX_CONTINUATION_FILE_BYTES: u64 = 20 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaContinuationKind {
    Original,
    Transcript,
    TextExcerpt,
}
impl MediaContinuationKind {
    /// Rule — Return the exact wire tag of this media continuation kind.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_continuation_kind_tag_rule(self, result)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Transcript => "transcript",
            Self::TextExcerpt => "text_excerpt",
        }
    }
}

// Rule — Serialize the exact historical ordinal and tag for the public media continuation kind.
#[cfg_attr(verus_keep_ghost, verus_spec(form => ensures media_continuation_kind_wire_rule(kind, form)))]
pub fn media_continuation_kind_wire(kind: MediaContinuationKind) -> (u32, &'static str) {
    (kind as u32, kind.as_str())
}

// Rule — Decode only the three historical media continuation ordinals.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures media_continuation_kind_from_ordinal_rule(ordinal, kind)))]
pub fn media_continuation_kind_from_ordinal(ordinal: u32) -> Option<MediaContinuationKind> {
    match ordinal {
        0 => Some(MediaContinuationKind::Original),
        1 => Some(MediaContinuationKind::Transcript),
        2 => Some(MediaContinuationKind::TextExcerpt),
        _ => None,
    }
}

mod kind_wire {
    use super::{media_continuation_kind_from_ordinal, media_continuation_kind_wire, MediaContinuationKind};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize)]
    #[serde(rename = "MediaContinuationKind", rename_all = "snake_case")]
    enum MediaContinuationKindWire {
        Original,
        Transcript,
        TextExcerpt,
    }

    impl Serialize for MediaContinuationKind {
        // formal: core — Serialize the original Serde unit variant using the exact tag and historical ordinal. | media_continuations::protocol::media_continuation_kind_wire
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let (ordinal, tag) = media_continuation_kind_wire(*self);
            serializer.serialize_unit_variant("MediaContinuationKind", ordinal, tag)
        }
    }

    impl<'de> Deserialize<'de> for MediaContinuationKind {
        // formal: core — Retain the original derived Serde reader and project its exact ordinal to the public kind. | media_continuations::protocol::media_continuation_kind_from_ordinal
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let stored = MediaContinuationKindWire::deserialize(deserializer)?;
            media_continuation_kind_from_ordinal(stored as u32)
                .ok_or_else(|| serde::de::Error::custom("unknown media continuation kind ordinal"))
        }
    }
}

/// The descriptor always names the original uploaded file. For a derived kind,
/// content_sha256 hashes exact UTF-8 derived text; source_sha256 hashes the bytes
/// consumed by derivation. For Original both hashes name the original bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaArtifactClaim {
    pub attachment_index: u8,
    pub kind: MediaContinuationKind,
    pub content_sha256: String,
    pub source_sha256: String,
    pub name: String,
    pub media_type: String,
    pub size_bytes: u64,
    /// None for an upload; required for a queued supplement. Hashes the complete
    /// canonical input, including the Manager-verified persisted file path.
    pub text_sha256: Option<String>,
}
impl MediaArtifactClaim {
    // formal: core — Expose the decoded descriptor's bytes and MIME split to the exact lexical rule. | media_continuations::artifact_policy::artifact_syntax_valid
    pub fn validate(&self) -> Result<(), MediaError> {
        let fields = ArtifactSyntax {
            attachment_index: self.attachment_index,
            is_original: self.kind == MediaContinuationKind::Original,
            content_digest: self.content_sha256.as_bytes(),
            source_digest: self.source_sha256.as_bytes(),
            text_digest: self.text_sha256.as_deref().map(str::as_bytes),
            name: self.name.as_bytes(),
            size_bytes: self.size_bytes,
            mime_bytes: self.media_type.len(),
            mime_parts: self
                .media_type
                .split_once('/')
                .map(|(kind, subtype)| (kind.as_bytes(), subtype.as_bytes())),
        };
        if artifact_syntax_valid(fields) {
            Ok(())
        } else {
            Err(MediaError::Invalid)
        }
    }

    // formal: core — Compare the decoded stored descriptor to the exact original projection. | media_continuations::continuation_policy::matches_original_artifact
    pub fn is_original_of(&self, requested: &Self) -> bool {
        matches_original_artifact(
            requested.original_file(),
            StoredArtifact {
                file: self.original_file(),
                original: self.kind == MediaContinuationKind::Original,
                content_digest: &self.content_sha256,
                text_digest: self.text_sha256.as_deref(),
            },
        )
    }

    // formal: no decision — Borrow the fields that identify the original file.
    fn original_file(&self) -> OriginalFile<'_> {
        OriginalFile {
            index: self.attachment_index,
            name: &self.name,
            media_type: &self.media_type,
            size_bytes: self.size_bytes,
            source_digest: &self.source_sha256,
        }
    }

    // formal: no decision — Set the Original fields to the retained source digest and clear derived evidence.
    pub fn original(&self) -> Self {
        Self {
            kind: MediaContinuationKind::Original,
            content_sha256: self.source_sha256.clone(),
            text_sha256: None,
            ..self.clone()
        }
    }

    // formal: core — Classify the original or derived text before consulting Ring's digest. | media_continuations::artifact_policy::derived_text_action
    pub fn validate_derived_text(&self, text: &str) -> Result<(), MediaError> {
        self.validate()?;
        let original = self.kind == MediaContinuationKind::Original;
        let valid = match derived_text_action(
            original,
            text.is_empty(),
            !original && !text.trim().is_empty(),
            text.len(),
        ) {
            DerivedTextAction::Invalid => false,
            DerivedTextAction::AcceptOriginal => true,
            DerivedTextAction::VerifyDerivedDigest => {
                upload_digest_matches(&self.content_sha256, &sha256(text.as_bytes()))
            }
        };
        if !valid {
            return Err(MediaError::Invalid);
        }
        Ok(())
    }
}

/// Both services render this exact input after a successful original-file
/// receipt. Manager supplies the path from its own durable verified receipt.
// formal: core — Validate the original source and render the exact labels, path, file facts and derived text. | media_continuations::artifact_policy::render_supplement
pub fn supplement_text(
    artifact: &MediaArtifactClaim,
    path: &str,
    derived_text: &str,
) -> Result<String, MediaError> {
    artifact.validate_derived_text(derived_text)?;
    if !attachment_path_is_valid(path.as_bytes()) {
        return Err(MediaError::Invalid);
    }
    let size = artifact.size_bytes.to_string();
    Ok(render_supplement(SupplementRender {
        kind: artifact.kind,
        name: &artifact.name,
        path,
        media_type: &artifact.media_type,
        size: &size,
        source_digest: &artifact.source_sha256,
        derived_text,
    }))
}

// formal: no decision — Use Ring SHA-256 on the supplied bytes and format every output byte in lowercase hexadecimal.
pub fn sha256(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Digest the complete original retained Activity without dropping any fields.
pub fn activity_digest(value: serde_json::Value) -> String {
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
