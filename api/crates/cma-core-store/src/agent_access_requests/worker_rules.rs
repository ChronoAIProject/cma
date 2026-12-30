use super::AgentAccessPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worker_rules_spec.rs");

/// Transitions directly written by the request worker after it owns the lease.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_transition(from, to, allowed)))]
pub fn legal_transition(from: AgentAccessPhase, to: AgentAccessPhase) -> bool {
    use AgentAccessPhase::*;

    matches!(
        (from, to),
        (Connecting, WaitingQuiet)
            | (Pausing, Granting)
            | (Reviving | Updating | Notifying, Notifying)
            | (Notifying, Succeeded)
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(revision => ensures claim_revision_is_next(previous, revision)))]
pub fn next_claim_revision(previous: u64) -> Option<u64> {
    previous.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures one_replacement_matches(matched, accepted)))]
pub fn exactly_one_match(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures worker_holder_fits(byte_length, blank, accepted)))]
pub fn holder_is_valid(byte_length: usize, blank: bool) -> bool {
    !blank && byte_length <= 128
}

#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures access_retry_millis_match(millis, delay)))]
pub fn retry_delay_millis(millis: u128) -> Option<i64> {
    if millis > 24 * 3600 * 1000 {
        return None;
    }
    Some(millis as i64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures worker_failure_code(code@, accepted)))]
pub fn failure_code_is_valid(code: &[u8]) -> bool {
    if code.is_empty() || code.len() > 96 {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= code.len(), 1 <= code.len() <= 96,
            forall |i: int| 0 <= i < index ==> failure_code_byte(code@[i]),
        decreases code.len() - index
    ))]
    while index < code.len() {
        if !matches!(code[index], b'a'..=b'z' | b'_') {
            return false;
        }
        index += 1;
    }
    true
}
