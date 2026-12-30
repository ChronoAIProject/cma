#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Advancement needs a targeted turn and verified original source history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == capture_evidence_rule(turn, exact_history)))]
pub fn advance_proven(turn: Option<u64>, exact_history: bool) -> bool {
    turn.is_some() && exact_history
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AdvanceDisposition {
    Continue,
    CaptureAdvanced,
    SequenceConflict,
}

// Rule — Unproved advancement is a conflict. A proved advance proceeds only when allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_disposition_rule(proven, allowed, result)))]
pub fn advance_disposition(proven: bool, allowed: bool) -> AdvanceDisposition {
    match (proven, allowed) {
        (true, true) => AdvanceDisposition::Continue,
        (true, false) => AdvanceDisposition::CaptureAdvanced,
        (false, _) => AdvanceDisposition::SequenceConflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CaptureCheck {
    ReadHistory,
    RequireSameHead,
    Keep,
}

// Rule — A changed cursor needs a history proof. An equal cursor needs an unchanged head in strict or advancing reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_gate_rule(sequence, original, revision, original_revision, allow_advance, result)))]
pub fn capture_check(
    sequence: u64,
    original: u64,
    revision: u64,
    original_revision: u64,
    allow_advance: bool,
) -> CaptureCheck {
    if sequence != original {
        CaptureCheck::ReadHistory
    } else if revision == original_revision || allow_advance {
        CaptureCheck::RequireSameHead
    } else {
        CaptureCheck::Keep
    }
}

// Rule — Only trusted and potentially advancing histories can use bounded readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == capture_read_rule(verified_prefix, potentially_advanced)))]
pub fn should_read(verified_prefix: bool, potentially_advanced: bool) -> bool {
    verified_prefix && potentially_advanced
}
