use core::cmp::Ordering;

use super::{
    cache_decision, credential_replay, page_window, storage_retry_status, CredentialReplay,
    DocumentError,
};
use crate::document_artifacts::{MAX_BLOB_CURSOR_BYTES, MAX_BLOB_PAGE_KEYS};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("storage_effects_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageTransport {
    Legacy,
    Resilient,
}

/// The configured deployment switch selects the resilient transport.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_transport_result(enabled, result)))]
pub fn storage_transport(enabled: bool) -> StorageTransport {
    if enabled {
        StorageTransport::Resilient
    } else {
        StorageTransport::Legacy
    }
}

/// Only a sample strictly before the deadline has time left to send.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_deadline_result(sample, result)))]
pub fn storage_deadline(sample: Ordering) -> Result<(), DocumentError> {
    if matches!(sample, Ordering::Less) {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// HTTP success is the 2xx class defined in RFC 9110 section 15.3.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_http_success_result(status, result)))]
pub fn storage_http_success(status: u16) -> bool {
    200 <= status && status <= 299
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageHttpOutcome {
    Accept,
    Refresh(CredentialReplay),
    Refuse {
        error: DocumentError,
        retryable: bool,
    },
}

/// Classify the observed response before issuing a credential replay or ending the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_http_outcome_result(transport, state, status, result)))]
pub fn storage_http_outcome(
    transport: StorageTransport,
    state: CredentialReplay,
    status: u16,
) -> StorageHttpOutcome {
    if let Some(next) = credential_replay(state, status) {
        StorageHttpOutcome::Refresh(next)
    } else if storage_http_success(status) {
        StorageHttpOutcome::Accept
    } else {
        StorageHttpOutcome::Refuse {
            error: DocumentError::Unavailable,
            retryable: matches!(transport, StorageTransport::Resilient)
                && storage_retry_status(status),
        }
    }
}

/// The second legacy request has already used the only credential replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_attempts_result(result)))]
pub fn legacy_attempts() -> [CredentialReplay; 2] {
    [CredentialReplay::Available, CredentialReplay::Used]
}

/// A fenced delete requires an HTTP 200 body (RFC 9110 section 15.3.1).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fenced_delete_status_result(status, result)))]
pub fn fenced_delete_status(status: u16) -> bool {
    status == 200
}

/// A decoded fallback bucket reply is usable only when it carries no error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bucket_reply_result(has_error, result)))]
pub fn bucket_reply(has_error: bool) -> Result<(), DocumentError> {
    if has_error {
        Err(DocumentError::Corrupt)
    } else {
        Ok(())
    }
}

/// Returns the first fallback page of retained keys and its exact continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bucket_page_result(retained@, result)))]
pub fn bucket_page(retained: Vec<String>) -> Result<(Vec<String>, Option<String>), DocumentError> {
    let (keys, more) = page_window(retained, MAX_BLOB_PAGE_KEYS);
    let next = if more {
        let last = &keys[MAX_BLOB_PAGE_KEYS - 1];
        if last.as_str().as_bytes().len() > MAX_BLOB_CURSOR_BYTES {
            return Err(DocumentError::Corrupt);
        }
        Some(last.clone())
    } else {
        None
    };
    Ok((keys, next))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryField {
    Ignore,
    Seconds,
    Date,
}

/// Only 429 uses Retry-After (RFC 6585 section 4 and RFC 9110 section 10.2.3).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_field_result(status, header, result)))]
pub fn retry_field(status: u16, header: Option<&[u8]>) -> RetryField {
    let Some(value) = header else {
        return RetryField::Ignore;
    };
    if status != 429 {
        return RetryField::Ignore;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(), status == 429, header == Some(value),
            forall |i: int| 0 <= i < index ==> 48 <= #[trigger] value@[i] <= 57,
        decreases value.len() - index
    ))]
    while index < value.len() {
        let byte = value[index];
        if byte < b'0' || byte > b'9' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(0 <= (index as int) < value@.len());
                assert(value@[index as int] < 48 || value@[index as int] > 57);
                assert(exists |i: int| 0 <= i < value@.len()
                    && (#[trigger] value@[i] < 48 || value@[i] > 57));
                assert(retry_field_result(status, header, RetryField::Date));
            }
            return RetryField::Date;
        }
        index += 1;
    }
    if index == 0 {
        RetryField::Date
    } else {
        RetryField::Seconds
    }
}

/// Past Retry-After dates have no remaining wait.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_date_nanos_result(delta, result)))]
pub fn retry_date_nanos(delta: Result<u128, ()>) -> u128 {
    delta.unwrap_or(0)
}

/// A token refresh may start at the retry instant. Refresh ahead by one fifth of the token lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_cache_decision_result(remaining, lifetime, flight, sample, result)))]
pub fn storage_cache_decision(
    remaining: Option<u128>,
    lifetime: u64,
    flight: bool,
    sample: Ordering,
) -> Result<(bool, bool), DocumentError> {
    let ahead = lifetime as u128 * 200_000_000;
    cache_decision(remaining, ahead, flight, !matches!(sample, Ordering::Less))
}

/// Narrow elapsed milliseconds without wrapping.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures jitter_millis_result(millis, result)))]
pub fn jitter_millis(millis: u128) -> u64 {
    if millis > u64::MAX as u128 {
        u64::MAX
    } else {
        millis as u64
    }
}
