//! Byte custody decisions for the Agent attachment upload.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_upload_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentChunk {
    Accept,
    TooLarge,
    WrongLength,
}

/// The hard limit takes precedence over the declared length.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_chunk_rule(limit, declared, received, incoming, result)))]
pub fn attachment_chunk(
    limit: usize,
    declared: Option<usize>,
    received: usize,
    incoming: usize,
) -> AttachmentChunk {
    if incoming > limit.saturating_sub(received) {
        return AttachmentChunk::TooLarge;
    }
    if let Some(declared) = declared {
        if incoming > declared.saturating_sub(received) {
            return AttachmentChunk::WrongLength;
        }
    }
    AttachmentChunk::Accept
}

/// With a declared length, the completed body must contain exactly that many bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_body_complete_rule(declared, received, result)))]
pub fn attachment_body_complete(declared: Option<usize>, received: usize) -> bool {
    match declared {
        Some(declared) => declared == received,
        None => true,
    }
}
