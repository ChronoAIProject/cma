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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentMetadataRefusal<E> {
    Key(E),
    Query,
}

/// Require the upload key before accepting query metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_request_metadata_rule(key, query, result)))]
pub fn attachment_request_metadata<K, Q, E, I>(
    key: Result<K, E>,
    query: Result<Q, I>,
) -> Result<(K, Q), AttachmentMetadataRefusal<E>> {
    let key = match key {
        Ok(key) => key,
        Err(error) => return Err(AttachmentMetadataRefusal::Key(error)),
    };
    match query {
        Ok(query) => Ok((key, query)),
        Err(_) => Err(AttachmentMetadataRefusal::Query),
    }
}

/// Accept an unencoded body and retain the original media type when supplied.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_media_type_rule(media, encoded, result)))]
pub fn attachment_media_type(media: Option<&str>, encoded: bool) -> Option<&str> {
    if encoded {
        return None;
    }
    Some(media.unwrap_or("application/octet-stream"))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentFailure<A, C> {
    Access(A),
    Capacity(C),
    Invalid,
    TooLarge,
    NotReady,
    Unsupported,
    Conflict,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttachmentReply<A, C> {
    Access(A),
    Capacity(C),
    Problem(u16, &'static str, &'static str),
}

/// Keep the original delegated failure or select its exact public problem.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_failure_rule(failure, result)))]
pub fn attachment_failure<A, C>(failure: AttachmentFailure<A, C>) -> AttachmentReply<A, C> {
    // HTTP status codes are defined by RFC 9110 §15.
    use AttachmentFailure::*;
    match failure {
        Access(error) => AttachmentReply::Access(error),
        Capacity(error) => AttachmentReply::Capacity(error),
        Invalid => AttachmentReply::Problem(
            400,
            "invalid_attachment",
            "Attachment metadata or body is invalid.",
        ),
        TooLarge => AttachmentReply::Problem(
            413,
            "attachment_too_large",
            "Each attachment may contain at most 20 MiB.",
        ),
        NotReady => AttachmentReply::Problem(
            409,
            "attachment_agent_not_ready",
            "The Agent environment must be active before uploading attachments.",
        ),
        Unsupported => AttachmentReply::Problem(
            409,
            "attachment_runtime_upgrade_required",
            "This retained runtime does not support persistent attachment uploads. Use an Agent created with a supported runtime.",
        ),
        Conflict => AttachmentReply::Problem(
            409,
            "attachment_conflict",
            "The upload key or Agent environment changed. Retry an uncertain upload using the original key and file.",
        ),
        Unavailable => AttachmentReply::Problem(
            503,
            "attachment_unavailable",
            "Upload is temporarily unavailable. Retry with the original key and file.",
        ),
    }
}
