//! The next position of a published title and the generation that guards it.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlePublicationStep {
    Next { revision: u64, sequence: u64 },
    NoRevision,
    NoSequence,
}

// Rule — A published title takes the next revision and the next log sequence. A used up revision is reported first.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures title_publication_step_rule(revision, last_seq, step)))]
pub fn title_publication_step(revision: u64, last_seq: u64) -> TitlePublicationStep {
    if revision == u64::MAX {
        TitlePublicationStep::NoRevision
    } else if last_seq == u64::MAX {
        TitlePublicationStep::NoSequence
    } else {
        TitlePublicationStep::Next {
            revision: revision + 1,
            sequence: last_seq + 1,
        }
    }
}

/// A generation in the stored lineage of a claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredGeneration {
    Int64(i64),
    Null,
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardGeneration {
    Bound(u64),
    /// The claim was made without a running generation, so nothing can guard it.
    Absent,
    Corrupt,
}

// Rule — A guard binds the positive generation that the claim stored. A claim without one has no guard, and any other value is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures title_guard_generation_rule(stored, guard)))]
pub fn title_guard_generation(stored: StoredGeneration) -> GuardGeneration {
    match stored {
        StoredGeneration::Int64(value) => {
            if value > 0 {
                GuardGeneration::Bound(value as u64)
            } else {
                GuardGeneration::Corrupt
            }
        }
        StoredGeneration::Null => GuardGeneration::Absent,
        StoredGeneration::Malformed => GuardGeneration::Corrupt,
    }
}
