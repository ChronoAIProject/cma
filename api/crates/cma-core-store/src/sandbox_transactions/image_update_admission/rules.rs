#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CredentialReceiver<'a> {
    Absent,
    Grant {
        epoch: Option<i64>,
        member: Option<&'a str>,
    },
    Malformed,
}

/// Rule — Qualify the observed credential receiver before advancing the epoch for a changed member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_admission_epoch_rule(observed, previous, credential, requested, result)))]
pub fn credential_epoch(
    observed: i64,
    previous: Option<&str>,
    credential: CredentialReceiver<'_>,
    requested: &str,
) -> Option<i64> {
    let current = match credential {
        CredentialReceiver::Absent => None,
        CredentialReceiver::Malformed => return None,
        CredentialReceiver::Grant { epoch, member } => {
            let epoch = epoch?;
            if epoch <= 0 || epoch > observed {
                return None;
            }
            if epoch == observed {
                let member = member?;
                if member.is_empty() {
                    return None;
                }
                Some(member)
            } else {
                None
            }
        }
    };
    if matches!(previous, Some(member) if member != requested)
        || matches!(current, Some(member) if member != requested)
    {
        observed.checked_add(1)
    } else {
        Some(observed)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmissionFence {
    Current,
    Stale,
    Superseded,
}

/// Rule — Only a stale fence yields the original admission conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_admission_conflict_rule(fence, result)))]
pub fn image_admission_conflict(fence: AdmissionFence) -> bool {
    matches!(fence, AdmissionFence::Stale)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ImageAdmissionFilterFields {
    pub stored_lease: &'static str,
    pub owner: &'static str,
    pub revision: &'static str,
    pub revision_error: &'static str,
    pub checks: [ImageAdmissionCheck; 4],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ImageAdmissionCheck {
    UnchangedLease {
        path: &'static str,
    },
    UnchangedEpoch {
        path: &'static str,
        default: i64,
        expected: i64,
    },
    Before {
        clock: &'static str,
        cutoff_ms: i64,
    },
}

/// Rule — Bind the original identity and compare the lease, epoch and strict live cutoffs in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_admission_filter_rule(epoch, lease_until_ms, deadline_at_ms, result)))]
pub fn image_admission_filter_fields(
    epoch: i64,
    lease_until_ms: i64,
    deadline_at_ms: i64,
) -> ImageAdmissionFilterFields {
    ImageAdmissionFilterFields {
        stored_lease: "op_lease",
        owner: "owner",
        revision: "revision",
        revision_error: "image update revision",
        checks: [
            ImageAdmissionCheck::UnchangedLease { path: "$op_lease" },
            ImageAdmissionCheck::UnchangedEpoch {
                path: "$owner_epoch",
                default: 1,
                expected: epoch,
            },
            ImageAdmissionCheck::Before {
                clock: "$$NOW",
                cutoff_ms: lease_until_ms,
            },
            ImageAdmissionCheck::Before {
                clock: "$$NOW",
                cutoff_ms: deadline_at_ms,
            },
        ],
    }
}
