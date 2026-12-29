//! Outgoing request configuration and bounded response reads.

use std::time::Duration;

use reqwest::{Client, ClientBuilder, Response};
use tokio::time::Instant;

/// Credentialed and pinned requests stop at the first redirect response.
// formal: core — Apply the no-follow rule to a Reqwest redirect attempt. | rules::follow_redirect
pub fn no_redirect_client() -> ClientBuilder {
    Client::builder().redirect(reqwest::redirect::Policy::custom(|attempt| {
        if crate::rules::follow_redirect(attempt.previous().len()) {
            attempt.follow()
        } else {
            attempt.stop()
        }
    }))
}

/// Whole seconds for a Retry-After header, rounded up with a minimum of one.
// formal: core — Convert the duration into whole and fractional seconds. | rules::retry_seconds
pub fn retry_after_seconds(wait: Duration) -> u64 {
    crate::rules::retry_seconds(wait.as_secs(), wait.subsec_nanos())
}

/// Bound a retry by the earlier of the caller deadline and the request timeout.
/// A request timeout beyond the clock's representable range uses the caller deadline.
// formal: core — Convert the caller deadline and request timeout to durations from the same clock reading. | rules::earlier_request_timeout
pub fn request_deadline(deadline: Instant, now: Instant, timeout: Option<Duration>) -> Instant {
    let request = timeout.map(|duration| duration.as_nanos());
    let caller = deadline
        .checked_duration_since(now)
        .map(|duration| duration.as_nanos());
    if crate::rules::earlier_request_timeout(request, caller) {
        timeout
            .and_then(|duration| now.checked_add(duration))
            .unwrap_or(deadline)
    } else {
        deadline
    }
}

/// Allow another attempt only when its delay leaves strictly more than the floor.
// formal: core — Convert each duration into nanoseconds and apply the retry margin. | rules::retry_fits
pub fn retry_fits(
    attempt: u8,
    attempts: u8,
    delay: Duration,
    floor: Duration,
    remaining: Duration,
) -> bool {
    crate::rules::retry_fits(
        attempt,
        attempts,
        delay.as_nanos(),
        floor.as_nanos(),
        remaining.as_nanos(),
    )
}

#[derive(Debug, thiserror::Error)]
pub enum BodyError {
    #[error("response exceeds the byte limit")]
    Limit,
    #[error("response read failed")]
    Read(#[source] reqwest::Error),
}

/// Read at most `max` bytes. Check the declared length before polling any chunks.
/// Set `preallocate` to reserve space for a valid declared length.
// formal: blocked — Refuse declared and accumulated excess, and propagate read failure. Arithmetic is proved, while stream error and preallocation ordering remain open. | body_limits_known_and_streamed
pub async fn bounded_body(
    mut response: Response,
    max: usize,
    preallocate: bool,
) -> Result<Vec<u8>, BodyError> {
    let length = response.content_length();
    if !crate::rules::declared_length_fits(length, max as u64) {
        return Err(BodyError::Limit);
    }
    let mut body = if preallocate {
        Vec::with_capacity(
            length
                .and_then(|length| usize::try_from(length).ok())
                .unwrap_or(0),
        )
    } else {
        Vec::new()
    };
    while let Some(chunk) = response.chunk().await.map_err(BodyError::Read)? {
        if !crate::rules::chunk_fits(body.len(), chunk.len(), max) {
            return Err(BodyError::Limit);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
