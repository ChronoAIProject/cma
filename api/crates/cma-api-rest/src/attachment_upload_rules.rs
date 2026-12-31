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

/// A duplicate header is refused before the first value is interpreted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_header_rule(first, repeated, result)))]
pub fn attachment_header<T>(first: Option<T>, repeated: bool) -> Result<Option<T>, ()> {
    if repeated {
        Err(())
    } else {
        Ok(first)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentLengthRefusal {
    Invalid,
    TooLarge,
}

/// A parsed explicit length is usable only within the attachment limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_declared_length_rule(limit, parsed, result)))]
pub fn attachment_declared_length<E>(
    limit: usize,
    parsed: Result<usize, E>,
) -> Result<usize, AttachmentLengthRefusal> {
    match parsed {
        Err(_) => Err(AttachmentLengthRefusal::Invalid),
        Ok(length) if length > limit => Err(AttachmentLengthRefusal::TooLarge),
        Ok(length) => Ok(length),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentBodyRefusal<E> {
    Framing(E),
    TimedOut,
}

/// Only a completed body can proceed to the already authorized upload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_upload_body_rule(observed, result)))]
pub fn attachment_upload_body<B, E, T>(
    observed: Result<Result<B, E>, T>,
) -> Result<B, AttachmentBodyRefusal<E>> {
    match observed {
        Ok(Ok(body)) => Ok(body),
        Ok(Err(error)) => Err(AttachmentBodyRefusal::Framing(error)),
        Err(_) => Err(AttachmentBodyRefusal::TimedOut),
    }
}
