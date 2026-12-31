//! Document read admission, quota views, and public refusal metadata.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("document_read_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentRefusal {
    AccountDeletionInProgress,
    ShareRecipientUnavailable,
    InvalidShareRecipient,
    RecipientDirectoryUnavailable,
    Invalid,
    SourceTooLarge,
    NotFound,
    Conflict,
    IdempotencyConflict,
    Capacity,
    QuotaExceeded {
        document_count: bool,
        retained_bytes: bool,
        retained_objects: bool,
    },
    Unavailable,
    Corrupt,
}

/// HTTP problem status codes: RFC 9110 §15 and RFC 6585 §4 (429).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_refusal_rule(reason, result)))]
pub fn document_refusal(reason: DocumentRefusal) -> (u16, &'static str) {
    use DocumentRefusal::*;
    match reason {
        AccountDeletionInProgress => (403, "account_deletion_in_progress"),
        ShareRecipientUnavailable => (409, "share_recipient_unavailable"),
        InvalidShareRecipient => (400, "invalid_share_recipient"),
        RecipientDirectoryUnavailable => (503, "recipient_directory_unavailable"),
        Invalid | SourceTooLarge => (400, "invalid_document_request"),
        NotFound => (404, "document_not_found"),
        Conflict => (409, "document_revision_conflict"),
        IdempotencyConflict => (409, "idempotency_key_reused"),
        Capacity | QuotaExceeded { .. } => (429, "document_capacity"),
        Unavailable | Corrupt => (503, "document_unavailable"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocumentLimit {
    DocumentCount,
    RetainedBytes,
    RetainedObjects,
    DocumentSourceBytes,
    Other,
}

/// Preserve the count, bytes and objects refusal order. Unrelated errors have no quota detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_limit_reasons_rule(reason, result)))]
pub fn document_limit_reasons(reason: DocumentRefusal) -> [Option<DocumentLimit>; 3] {
    use DocumentLimit::*;
    match reason {
        DocumentRefusal::Capacity => [Some(Other), None, None],
        DocumentRefusal::SourceTooLarge => [Some(DocumentSourceBytes), None, None],
        DocumentRefusal::QuotaExceeded {
            document_count,
            retained_bytes,
            retained_objects,
        } => [
            if document_count {
                Some(DocumentCount)
            } else {
                None
            },
            if retained_bytes {
                Some(RetainedBytes)
            } else {
                None
            },
            if retained_objects {
                Some(RetainedObjects)
            } else {
                None
            },
        ],
        _ => [None, None, None],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaState {
    Disabled,
    NotReady,
    Ready,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReclaimState {
    Pending,
    Released,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaObservation {
    Disabled,
    NotReady,
    Ready {
        usage: [u64; 3],
        limits: [u64; 3],
        reclaim: Option<ReclaimState>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuotaProjection {
    pub state: QuotaState,
    pub deletion_available: bool,
    pub measures: Option<[(u64, u64); 3]>,
    pub reclaim: Option<ReclaimState>,
}

/// Only a ready quota contains usage or reclaim information, preserving the charged values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_projection_rule(snapshot, deletion_available, result)))]
pub fn quota_projection(snapshot: QuotaObservation, deletion_available: bool) -> QuotaProjection {
    match snapshot {
        QuotaObservation::Disabled => QuotaProjection {
            state: QuotaState::Disabled,
            deletion_available,
            measures: None,
            reclaim: None,
        },
        QuotaObservation::NotReady => QuotaProjection {
            state: QuotaState::NotReady,
            deletion_available,
            measures: None,
            reclaim: None,
        },
        QuotaObservation::Ready {
            usage,
            limits,
            reclaim,
        } => QuotaProjection {
            state: QuotaState::Ready,
            deletion_available,
            measures: Some([
                (usage[0], limits[0]),
                (usage[1], limits[1]),
                (usage[2], limits[2]),
            ]),
            reclaim,
        },
    }
}

/// Return the exact successful decoder or timeout observation and no value on error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_observation_rule(observed, result)))]
pub fn document_observation<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DocumentReadInputError<Q, T> {
    Query(Q),
    Token(T),
}

/// Query decoder refusal precedes the exact token observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_read_inputs_rule(query, token, result)))]
pub fn document_read_inputs<Q, T, QE, TE>(
    query: Result<Q, QE>,
    token: Result<T, TE>,
) -> Result<(Q, T), DocumentReadInputError<QE, TE>> {
    let query = match query {
        Ok(query) => query,
        Err(error) => return Err(DocumentReadInputError::Query(error)),
    };
    match token {
        Ok(token) => Ok((query, token)),
        Err(error) => Err(DocumentReadInputError::Token(error)),
    }
}

/// A missing revision cursor starts at zero. A supplied cursor must decode to an exact u64.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures document_revision_cursor_rule(cursor, result)))]
pub fn document_revision_cursor<E>(cursor: Option<Result<u64, E>>) -> Option<u64> {
    match cursor {
        None => Some(0),
        Some(Ok(value)) => Some(value),
        Some(Err(_)) => None,
    }
}
