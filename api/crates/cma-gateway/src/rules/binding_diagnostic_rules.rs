//! Admission limits for read-only binding observations.
use crate::response_rules::matches_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_diagnostic_rules_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PeerUrlParts<'a> {
    pub scheme: &'a str,
    pub host: bool,
    pub username: &'a str,
    pub password: bool,
    pub query: bool,
    pub fragment: bool,
    pub path: &'a str,
}

// Rule — A peer relay address names only a plain HTTP or HTTPS origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures peer_relay_url_allowed_rule(parts, result)))]
pub fn peer_relay_url_allowed(parts: PeerUrlParts<'_>) -> bool {
    (parts.scheme == "http" || parts.scheme == "https")
        && parts.host
        && matches_text(Some(parts.username), "")
        && !parts.password
        && !parts.query
        && !parts.fragment
        && parts.path == "/"
}

// Rule — Authenticate only a ready, query-free GET with one proof header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures peer_request_allowed_rule(ready, method, query, proof_headers, result)))]
pub fn peer_request_allowed(ready: bool, method: &str, query: bool, proof_headers: usize) -> bool {
    ready && method == "GET" && !query && proof_headers == 1
}

// Rule — Read a successful peer reply only with one proof header and no oversized advertised body.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures peer_headers_allowed_rule(status, proof_headers, advertised, maximum, result)))]
pub fn peer_headers_allowed(
    status: u16,
    proof_headers: usize,
    advertised: Option<u64>,
    maximum: u64,
) -> bool {
    status == 200
        && proof_headers == 1
        && match advertised {
            Some(length) => length <= maximum,
            None => true,
        }
}

// Rule — Count reporters without underflow and preserve either source of truncation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures overview_report_evidence_rule(registered, available, page_truncated, sample_truncated, result),
))]
pub fn overview_report_evidence(
    registered: usize,
    available: usize,
    page_truncated: bool,
    sample_truncated: bool,
) -> (usize, bool) {
    (
        registered.saturating_sub(available),
        page_truncated || sample_truncated,
    )
}

// Rule — Accept the encoded overview at or below the caller's exact byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures overview_size_allowed_rule(bytes, maximum, result)))]
pub fn overview_size_allowed(bytes: usize, maximum: usize) -> bool {
    bytes <= maximum
}

// Rule — Bound the UTF-8 bytes of each diagnostic timestamp before parsing it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_timestamps_rule(first, retry, result)))]
pub fn timestamps_allowed(first: &[u8], retry: Option<&[u8]>) -> bool {
    first.len() <= 64
        && match retry {
            Some(value) => value.len() <= 64,
            None => true,
        }
}

// Rule — An observation may be at most five seconds old and has at most the configured number of holds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_sample_rule(observed, now_ms, holds, maximum, result)))]
pub fn sample_allowed(observed: u64, now_ms: u64, holds: usize, maximum: usize) -> bool {
    let now = now_ms / 1000;
    observed <= now && now - observed <= 5 && holds <= maximum
}

// Rule — Admit one distinct hold with valid identity, chronology and phase evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_hold_rule(distinct, attempts, first, observed, retry, deferred, result)))]
pub fn hold_allowed(
    distinct: bool,
    attempts: u32,
    first: u64,
    observed: u64,
    retry: Option<u64>,
    deferred: bool,
) -> bool {
    distinct
        && attempts > 0
        && first <= observed
        && match retry {
            Some(retry) => deferred && retry <= observed.saturating_add(301),
            None => !deferred,
        }
}

// Rule — Preserve a prefix of the measured holds across all reporters and stop at the first overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_report_budget_rule(remaining, bytes, result)))]
pub fn reserve_hold_bytes(remaining: Option<usize>, bytes: usize) -> Option<usize> {
    remaining?.checked_sub(bytes)?.checked_sub(1)
}

// Rule — Diagnostic identity text is nonempty, within the supplied UTF-8 byte bound, and free of control characters.
#[allow(
    clippy::needless_as_bytes,
    reason = "Verus links the byte slice to the UTF-8 view"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_text_rule(text, maximum, result)))]
pub fn valid_text(text: &str, maximum: usize) -> bool {
    super::target_id(
        text.as_bytes().len(),
        maximum,
        true,
        false,
        super::target_text::contains_control(text),
    )
}

// Rule — Reserve the fixed report envelope and per-reporter overhead before any hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_report_capacity_rule(reporters, maximum, result)))]
pub fn report_capacity(reporters: usize, maximum: usize) -> Option<usize> {
    maximum.checked_sub(reporters.checked_mul(256)?.checked_add(1024)?)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HoldObservation<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub attempts: u32,
    pub first: u64,
    pub retry: Option<u64>,
    pub deferred: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_sandbox_absent_rule(holds@, end, sandbox, result)))]
pub fn diagnostic_sandbox_absent(holds: &[HoldObservation<'_>], end: usize, sandbox: &str) -> bool {
    if end > holds.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= end <= holds.len(),
            forall |j: int| 0 <= j < index ==> (#[trigger] holds@[j]).sandbox@ != sandbox@,
        decreases end - index,
    ))]
    while index < end {
        if holds[index].sandbox == sandbox {
            return false;
        }
        index += 1;
    }
    true
}

/// Admit every retained hold and require each Sandbox identity to occur once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_holds_rule(holds@, observed, result)))]
pub fn diagnostic_holds_allowed(holds: &[HoldObservation<'_>], observed: u64) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= holds.len(),
            forall |i: int| 0 <= i < index ==> valid_hold_at(holds@, i, observed),
        decreases holds.len() - index,
    ))]
    while index < holds.len() {
        let hold = &holds[index];
        let sandbox_valid = valid_text(hold.sandbox, 256);
        let owner_valid = valid_text(hold.owner, 512);
        let distinct = diagnostic_sandbox_absent(holds, index, hold.sandbox);
        let admitted = hold_allowed(
            distinct,
            hold.attempts,
            hold.first,
            observed,
            hold.retry,
            hold.deferred,
        );
        proof! {
            assert(valid_hold_at(holds@, index as int, observed)
                == (sandbox_valid && owner_valid && admitted));
        }
        if !sandbox_valid || !owner_valid || !admitted {
            proof! {
                assert(!valid_hold_at(holds@, index as int, observed));
            }
            return false;
        }
        index += 1;
    }
    true
}
