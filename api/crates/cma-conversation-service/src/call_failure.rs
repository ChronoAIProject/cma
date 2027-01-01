//! Capacity remains recoverable across the private owner hop; receipts stay put.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("call_failure_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityKind {
    Stream,
    Request,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteFailure {
    Unavailable,
    RelayCapacity,
    Runtime(CapacityKind),
}

// Rule — Only the three exact capacity problem codes select a capacity refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_problem_rule(code, result)))]
pub fn capacity_problem(code: &str) -> RemoteFailure {
    if code == "relay_capacity_exhausted" {
        RemoteFailure::RelayCapacity
    } else if code == "runtime_stream_capacity_exhausted" {
        RemoteFailure::Runtime(CapacityKind::Stream)
    } else if code == "runtime_request_capacity_exhausted" {
        RemoteFailure::Runtime(CapacityKind::Request)
    } else {
        RemoteFailure::Unavailable
    }
}

// Rule — Only an HTTP 429 enters the capacity problem decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_capacity_problem_rule(status, result)))]
pub fn read_capacity_problem(status: u16) -> bool {
    status == 429
}

// Rule — Buffer the next chunk only if it fits the remaining bytes of the 4096-byte problem body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_chunk_rule(held, chunk, result)))]
pub fn capacity_chunk(held: usize, chunk: usize) -> bool {
    chunk <= 4096_usize.saturating_sub(held)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CallFailure<E> {
    Unavailable,
    RelayCapacity,
    Runtime(E),
}

impl<E> From<()> for CallFailure<E> {
    // formal: no decision — An unavailable owner call carries no runtime error.
    fn from(_: ()) -> Self {
        Self::Unavailable
    }
}

// Rule — Pass through the original runtime error or preserve the exact unavailable detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_failure_detail_rule(failure, detail, result)))]
pub fn relay_failure_detail<E>(failure: CallFailure<E>, detail: &str) -> Result<&str, E> {
    match failure {
        CallFailure::Unavailable => Ok(detail),
        CallFailure::RelayCapacity => Ok("relay_capacity_exhausted: slots_exhausted"),
        CallFailure::Runtime(error) => Err(error),
    }
}

impl<E> CallFailure<E> {
    // formal: core — Read only a bounded 429 body and preserve its exact problem-code decision. | call_failure::read_capacity_problem
    pub async fn remote(
        mut response: reqwest::Response,
        runtime_capacity: impl FnOnce(CapacityKind) -> E,
    ) -> Self {
        if !read_capacity_problem(response.status().as_u16()) {
            return Self::Unavailable;
        }
        let mut bytes = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if capacity_chunk(bytes.len(), chunk.len()) => {
                    bytes.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                _ => return Self::Unavailable,
            }
        }
        let Ok(body) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return Self::Unavailable;
        };
        Self::problem(body["code"].as_str().unwrap_or_default(), runtime_capacity)
    }

    // formal: core — Preserve the recognized capacity dimension and leave error construction to the runtime adapter. | call_failure::capacity_problem
    pub fn problem(code: &str, runtime_capacity: impl FnOnce(CapacityKind) -> E) -> Self {
        match capacity_problem(code) {
            RemoteFailure::Unavailable => Self::Unavailable,
            RemoteFailure::RelayCapacity => Self::RelayCapacity,
            RemoteFailure::Runtime(kind) => Self::Runtime(runtime_capacity(kind)),
        }
    }
}

// Rule — The response uses the runtime capacity dimension when present and the exact owner refusal otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_failure_response_rule(capacity, reason, result)))]
pub fn relay_failure_response<R>(
    capacity: Option<CapacityKind>,
    reason: R,
) -> Result<CapacityKind, R> {
    match capacity {
        Some(kind) => Ok(kind),
        None => Err(reason),
    }
}
