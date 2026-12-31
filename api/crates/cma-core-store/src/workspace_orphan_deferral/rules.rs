//! Classify the observed Workspace parent and bound the deferral revision.

#[cfg(verus_keep_ghost)]
use crate::work_claim_authority::rules::time_is;
use crate::work_claim_authority::rules::StoredTime;
use crate::workspace_numbered_renewal::rules::claim_labels;
#[cfg(verus_keep_ghost)]
use crate::workspace_numbered_renewal::rules::numbered_claim_labels_rule;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrphanParent {
    Missing,
    ForeignOwner,
    Present,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_parent_rule(owner, observed_owner, result)))]
pub fn orphan_parent(owner: &str, observed_owner: Option<&str>) -> OrphanParent {
    match observed_owner {
        None => OrphanParent::Missing,
        Some(observed) if observed == owner => OrphanParent::Present,
        Some(_) => OrphanParent::ForeignOwner,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_revision_rule(revision, result)))]
pub fn orphan_next_revision(revision: i64) -> Option<i64> {
    if revision == i64::MAX {
        None
    } else {
        Some(revision + 1)
    }
}

/// The operation that the row must still have at the write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeferredOperation {
    Absent,
    /// The exact observed operation, after its lease ended and with the kind of the row's status.
    SameEnded {
        lease: StoredTime,
        pairs: [(&'static str, &'static str); 2],
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeferralPlan {
    pub operation: DeferredOperation,
    pub absent: [&'static str; 2],
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures orphan_deferral_rule(operation_observed, plan)))]
pub fn orphan_deferral_plan(operation_observed: bool) -> DeferralPlan {
    let labels = claim_labels();
    DeferralPlan {
        operation: if operation_observed {
            DeferredOperation::SameEnded {
                lease: StoredTime::Due,
                pairs: [labels.creating, labels.removing],
            }
        } else {
            DeferredOperation::Absent
        },
        absent: [
            "channel_reuse_cleanup_execution",
            "owned_workspace_cleanup_admission_v1",
        ],
    }
}
