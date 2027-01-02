//! Complete the exact retained checkout evidence after the selected startup read.

use crate::agent_log_segments::writer_commit::rules::stored_exactly;
use crate::rules::effect_journal_is_empty;
use cma_sandbox_domain::agent_transition::{no_agent_runtime_effects, AgentRuntimeEffects};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_checkout_read_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RemovedCheckoutNoOpen {
    ReadJournal,
    Refuse,
    Accept,
}

// Rule — A keyless checkout can read its journal only for an unopened lifecycle Agent, and it must see the original empty journal.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures
    removed_checkout_no_open_result(lifecycle, runtime, journal, action),
))]
pub fn removed_checkout_no_open(
    lifecycle: bool,
    runtime: AgentRuntimeEffects,
    journal: Option<(&[bool], &[Option<usize>])>,
) -> RemovedCheckoutNoOpen {
    if !no_agent_runtime_effects(lifecycle, runtime) {
        return RemovedCheckoutNoOpen::Refuse;
    }
    match journal {
        None => RemovedCheckoutNoOpen::ReadJournal,
        Some((markers, arrays)) if effect_journal_is_empty(markers, arrays) => {
            RemovedCheckoutNoOpen::Accept
        }
        Some(_) => RemovedCheckoutNoOpen::Refuse,
    }
}

// Rule — An absent original Open has no comparison. A retained Open must be exactly the reconstructed receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        stored matches Some(stored) ==> crate::rules::single_answer(equal, (stored, expected)),
    ensures removed_checkout_kept_open_result(stored, expected, equal, same),
))]
pub fn removed_checkout_kept_open<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>,
    expected: &'a T,
    equal: F,
) -> Option<bool> {
    if stored.is_none() {
        None
    } else {
        Some(stored_exactly(stored, expected, equal))
    }
}

// Rule — A retained pending Open accepts only the original digest from a successful content encoding.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    removed_checkout_pending_digest_result(expected, observed, accepted),
))]
pub fn removed_checkout_pending_digest<E>(expected: &str, observed: Result<&str, E>) -> bool {
    matches!(observed, Ok(digest) if digest == expected)
}
