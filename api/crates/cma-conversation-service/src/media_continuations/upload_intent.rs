//! Borrowed identity used when reserving or recovering a media upload.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("upload_intent_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MediaUploadIntent<'a> {
    pub id: &'a String,
    pub parent_command_id: &'a String,
    pub parent_fingerprint: &'a String,
    pub agent_id: &'a String,
    pub binding_generation: u64,
    pub source_generation: Option<u64>,
    pub source_expires_at: i64,
    pub attachment_index: u8,
    pub kind: isize,
    pub name: &'a String,
    pub media_type: &'a String,
    pub size_bytes: u64,
    pub content_sha256: &'a String,
    pub source_sha256: &'a String,
    pub text_sha256: &'a Option<String>,
}

impl MediaUploadIntent<'_> {
    // Rule — A retry must identify the same parent, authority, and original upload intent.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures media_upload_intent_rule(self, other, result)))]
    pub fn matches(&self, other: &Self) -> bool {
        self.id == other.id
            && self.parent_command_id == other.parent_command_id
            && self.parent_fingerprint == other.parent_fingerprint
            && self.agent_id == other.agent_id
            && self.binding_generation == other.binding_generation
            && self.source_generation == other.source_generation
            && self.source_expires_at == other.source_expires_at
            && self.attachment_index == other.attachment_index
            && self.kind == other.kind
            && self.name == other.name
            && self.media_type == other.media_type
            && self.size_bytes == other.size_bytes
            && self.content_sha256 == other.content_sha256
            && self.source_sha256 == other.source_sha256
            && self.text_sha256 == other.text_sha256
    }
}
