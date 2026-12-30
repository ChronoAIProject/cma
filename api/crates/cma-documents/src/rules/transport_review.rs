use std::cmp::Ordering;

use super::{byte_prefix, DocumentError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transport_review_spec.rs");

/// Rule — Both credential clients request the create scope only for writable storage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_scope_result(read_only, result)))]
pub fn storage_scope(read_only: bool) -> &'static str {
    if read_only {
        "proxy object:read object:download"
    } else {
        "proxy object:create object:read object:download"
    }
}

/// Rule — Retry only the three gateway failure statuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_retry_status_result(status, result)))]
pub fn storage_retry_status(status: u16) -> bool {
    matches!(status, 502..=504)
}

/// Rule — Retry connection, timeout, request or body failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_retry_transport_result(connect, timeout, request, body, result)))]
pub fn storage_retry_transport(connect: bool, timeout: bool, request: bool, body: bool) -> bool {
    connect || timeout || request || body
}

/// Rule — Delay enabled GET retries by 100 through 300 milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_get_jitter_result(random, result)))]
pub fn storage_get_jitter(random: u64) -> u64 {
    100 + random % 201
}

/// Rule — An announced response size must fit before reading chunks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_announced_length_result(length, limit, result)))]
pub fn storage_announced_length(length: Option<u64>, limit: u64) -> Result<(), DocumentError> {
    if let Some(bytes) = length {
        if bytes > limit {
            return Err(DocumentError::Corrupt);
        }
    }
    Ok(())
}

/// A storage request starts only while the sampled time precedes its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_budget_result(now_to_deadline, result)))]
pub fn storage_budget(now_to_deadline: Ordering) -> Result<(), DocumentError> {
    if matches!(now_to_deadline, Ordering::Less) {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Locate the original prefix before the literal object collection suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures storage_bucket_prefix_result(path@, result)))]
pub fn storage_bucket_prefix(path: &[u8]) -> Option<usize> {
    let prefix = path.len().checked_sub(8)?;
    let tail = &path[prefix..path.len()];
    let suffix = &[b'/', b'o', b'b', b'j', b'e', b'c', b't', b's'];
    let matches = crate::rules::byte_prefix(tail, suffix);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(suffix@ =~= seq![b'/', b'o', b'b', b'j', b'e', b'c', b't', b's']);
        assert(tail@ =~= path@.skip(prefix as int));
        assert(tail@.len() == suffix@.len());
        if matches {
            assert(tail@ =~= suffix@);
        }
    }
    if matches {
        Some(prefix)
    } else {
        None
    }
}

/// Rule — A disabled maintenance operation refuses before any malformed input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_admission_result(enabled, valid, result)))]
pub fn maintenance_admission(enabled: bool, valid: bool) -> Result<(), DocumentError> {
    if !enabled {
        Err(DocumentError::Unavailable)
    } else if !valid {
        Err(DocumentError::Invalid)
    } else {
        Ok(())
    }
}

/// Rule — Advance a token only with a successful exchange and a representable next generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_next_generation_result(generation, result)))]
pub fn token_next_generation(generation: u64) -> Result<u64, DocumentError> {
    if generation == u64::MAX {
        Err(DocumentError::Unavailable)
    } else {
        Ok(generation + 1)
    }
}

/// Rule — Failures are capped at five, with base delays of 2, 4, 8, 16 and 30 seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_failed_refresh_result(failures, result)))]
pub fn token_failed_refresh(failures: u32) -> (u32, u64) {
    match failures {
        0 => (1, 2),
        1 => (2, 4),
        2 => (3, 8),
        3 => (4, 16),
        _ => (5, 30),
    }
}

/// Rule — The object path ends with a slash, the complete digest, and the Markdown suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures upload_digest_suffix_result(key@, digest@, result)))]
pub fn upload_digest_suffix(key: &[u8], digest: &[u8]) -> bool {
    if key.len() < 4 || digest.len() > key.len() - 4 {
        return false;
    }
    let start = key.len() - 4 - digest.len();
    let end = start + digest.len() + 1;
    if key[start] != b'/' || key[end] != b'.' || key[end + 1] != b'm' || key[end + 2] != b'd' {
        return false;
    }
    byte_prefix(&key[start + 1..end], digest)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectRoute {
    Download,
    Upload {
        fenced: bool,
        generation: u64,
        recreate: bool,
    },
}

/// Rule — Downloads have their own route. An upload preserves its fence and generation,
/// and requests recreation only for a successor generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures object_route_result(write, result)))]
pub fn object_route(write: Option<(u64, bool)>) -> ObjectRoute {
    match write {
        None => ObjectRoute::Download,
        Some((generation, fenced)) => ObjectRoute::Upload {
            fenced,
            generation,
            recreate: generation > 1,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TokenRefresh<T> {
    Replace {
        value: T,
        generation: u64,
        failures: u32,
    },
    Keep {
        error: DocumentError,
        failures: u32,
        delay_seconds: u64,
    },
}

/// Rule — Apply the refresh result once. Keep the installed token on failure or generation overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_refresh_outcome_result(exchange, generation, failures, result)))]
pub fn token_refresh_outcome<T>(
    exchange: Result<T, DocumentError>,
    generation: u64,
    failures: u32,
) -> TokenRefresh<T> {
    let error = match exchange {
        Ok(value) => match token_next_generation(generation) {
            Ok(generation) => {
                return TokenRefresh::Replace {
                    value,
                    generation,
                    failures: 0,
                }
            }
            Err(error) => error,
        },
        Err(error) => error,
    };
    let (failures, delay_seconds) = token_failed_refresh(failures);
    TokenRefresh::Keep {
        error,
        failures,
        delay_seconds,
    }
}
