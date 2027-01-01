#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Advancement needs a targeted turn and verified original source history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == capture_evidence_rule(checked_history)))]
pub fn advance_proven(checked_history: Option<bool>) -> bool {
    matches!(checked_history, Some(true))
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

// Rule — A changed head that the requested turn cannot explain is incompatible. An equal head never is.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == capture_incompatible_rule(changed, potentially_advanced)))]
pub fn head_incompatible(changed: bool, potentially_advanced: bool) -> bool {
    changed && !potentially_advanced
}

/// What a legacy capture observed after its cursor check.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureObservation {
    /// The cursor is equal and the head was not compared.
    Unread,
    Head {
        same: bool,
    },
    History {
        proven: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureContinuation {
    Unchanged,
    Advanced,
    CaptureAdvanced,
    SequenceConflict,
}

// Rule — A compared head must be the same. A read history must prove the advance, and the caller must accept it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_continuation_rule(observed, allow_advance, result)))]
pub fn capture_continuation(
    observed: CaptureObservation,
    allow_advance: bool,
) -> CaptureContinuation {
    match observed {
        CaptureObservation::Unread | CaptureObservation::Head { same: true } => {
            CaptureContinuation::Unchanged
        }
        CaptureObservation::Head { same: false } => CaptureContinuation::SequenceConflict,
        CaptureObservation::History { proven } => {
            match advance_disposition(proven, allow_advance) {
                AdvanceDisposition::Continue => CaptureContinuation::Advanced,
                AdvanceDisposition::CaptureAdvanced => CaptureContinuation::CaptureAdvanced,
                AdvanceDisposition::SequenceConflict => CaptureContinuation::SequenceConflict,
            }
        }
    }
}
