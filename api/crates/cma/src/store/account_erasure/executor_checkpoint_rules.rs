//! Admission of the durable checkpoint before an executor resumes a claim.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("executor_checkpoint_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckpointRead<'a> {
    pub receipt: (&'static str, &'a str),
    pub revision_field: &'static str,
    pub payload_field: &'static str,
}

/// Read only the exact progress row with its original durable envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_read_rule(receipt, result)))]
pub fn checkpoint_read(receipt: &str) -> CheckpointRead<'_> {
    CheckpointRead {
        receipt: ("_id", receipt),
        revision_field: "receipt_revision",
        payload_field: "checkpoint",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointResume<'a> {
    Empty,
    Unavailable,
    Decode(&'a str),
}

/// Resume from a strictly earlier, nonnegative revision with a present payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checkpoint_resume_rule(saved, claimed, result),
))]
pub fn checkpoint_resume(
    saved: Option<(Option<i64>, Option<&str>)>,
    claimed: u64,
) -> CheckpointResume<'_> {
    match saved {
        None => CheckpointResume::Empty,
        Some((Some(revision), Some(payload))) if revision >= 0 && (revision as u64) < claimed => {
            CheckpointResume::Decode(payload)
        }
        Some(_) => CheckpointResume::Unavailable,
    }
}
