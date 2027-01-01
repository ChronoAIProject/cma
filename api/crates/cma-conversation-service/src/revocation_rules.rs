//! Bounded reads and exact evidence for the retained revocation worker.

use cma_types::content_digest::order::compare;
use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revocation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevocationPhase {
    Pending,
    Effective,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevocationCapture {
    ReadMembers,
    AlreadyEffective,
    WrongOperation,
}

// Rule — Every page fits its requested length. A page from an unfinished cohort must make progress.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_page_rule(limit, count, require_rows, result)))]
pub fn revocation_page(limit: u32, count: usize, require_rows: bool) -> bool {
    count <= limit as usize && (!require_rows || count > 0)
}

// Rule — Discovery accepts only pending rows strictly beyond the previous key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_discovery_entry_rule(phase, previous, current, result)))]
pub fn revocation_discovery_entry(
    phase: RevocationPhase,
    previous: Option<&[u8]>,
    current: &[u8],
) -> bool {
    if matches!(phase, RevocationPhase::Effective) {
        return false;
    }
    match previous {
        Some(previous) => matches!(compare(previous, current), Ordering::Less),
        None => true,
    }
}

// Rule — A full page alone returns its original last row for the next scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_discovery_cursor_rule(limit, count, last, result)))]
pub fn revocation_discovery_cursor<Key>(
    limit: u32,
    count: usize,
    last: Option<Key>,
) -> Option<Key> {
    if count == limit as usize {
        last
    } else {
        None
    }
}

// Rule — Reject a different operation before interpreting its retained phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_capture_rule(expected, observed, phase, result)))]
pub fn revocation_capture(
    expected: &str,
    observed: &str,
    phase: RevocationPhase,
) -> RevocationCapture {
    if expected != observed {
        RevocationCapture::WrongOperation
    } else {
        match phase {
            RevocationPhase::Effective => RevocationCapture::AlreadyEffective,
            RevocationPhase::Pending => RevocationCapture::ReadMembers,
        }
    }
}

// Rule — A captured member is the next frozen ordinal within the original epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_member_rule(after, ordinal, frozen, epoch, observed_epoch, result)))]
pub fn revocation_member(
    after: u32,
    ordinal: u32,
    frozen: u32,
    epoch: u64,
    observed_epoch: u64,
) -> bool {
    u64::from(ordinal) == u64::from(after) + 1 && ordinal <= frozen && epoch == observed_epoch
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedIdentity<'a, const TEXT: usize, const NUMBERS: usize> {
    pub text: [&'a str; TEXT],
    pub numbers: [u64; NUMBERS],
}

// Rule — A retained identity has exactly the same text and number in every field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_identity_rule(left, right, result)))]
pub fn revocation_identity<const TEXT: usize, const NUMBERS: usize>(
    left: &RetainedIdentity<'_, TEXT, NUMBERS>,
    right: &RetainedIdentity<'_, TEXT, NUMBERS>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= NUMBERS,
            forall |i: int| 0 <= i < index ==> #[trigger] left.numbers@[i] == right.numbers@[i],
        decreases NUMBERS - index
    ))]
    while index < NUMBERS {
        if left.numbers[index] != right.numbers[index] {
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= TEXT,
            forall |i: int| 0 <= i < index ==> (#[trigger] left.text@[i])@ == right.text@[i]@,
        decreases TEXT - index
    ))]
    while index < TEXT {
        if left.text[index] != right.text[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The final readback must match the frozen identity and report effective completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_finalized_rule(original, observed, phase, result)))]
pub fn revocation_finalized<const TEXT: usize, const NUMBERS: usize>(
    original: &RetainedIdentity<'_, TEXT, NUMBERS>,
    observed: &RetainedIdentity<'_, TEXT, NUMBERS>,
    phase: RevocationPhase,
) -> bool {
    revocation_identity(original, observed) && matches!(phase, RevocationPhase::Effective)
}

// Rule — Skip the repeat barrier write only for the same retained receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_barrier_rule(previous, observed, result)))]
pub fn retained_barrier<const TEXT: usize, const NUMBERS: usize>(
    previous: Option<&RetainedIdentity<'_, TEXT, NUMBERS>>,
    observed: &RetainedIdentity<'_, TEXT, NUMBERS>,
) -> bool {
    match previous {
        Some(previous) => revocation_identity(previous, observed),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberEvidence<Barrier> {
    QueryParticipant,
    ValidateRetained(Barrier),
    MissingBarrier,
}

// Rule — An already-completed member must validate its retained barrier instead of querying the participant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_evidence_rule(completed, barrier, result)))]
pub fn member_evidence<Barrier>(
    completed: bool,
    barrier: Option<Barrier>,
) -> MemberEvidence<Barrier> {
    if !completed {
        return MemberEvidence::QueryParticipant;
    }
    match barrier {
        Some(barrier) => MemberEvidence::ValidateRetained(barrier),
        None => MemberEvidence::MissingBarrier,
    }
}

// Rule — Finalization requires one successful result for every frozen member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_finish_rule(expected, outcomes@, result)))]
pub fn revocation_finish<E>(expected: usize, outcomes: &[Result<(), E>]) -> bool {
    if outcomes.len() != expected {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            outcomes.len() == expected,
            0 <= index <= outcomes.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] outcomes@[i]) is Ok,
        decreases outcomes.len() - index,
    ))]
    while index < outcomes.len() {
        if matches!(&outcomes[index], Err(_)) {
            return false;
        }
        index += 1;
    }
    true
}
