//! Erasure audit reasons that can be retained in durable events.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("audit_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasureFailureCode {
    Unavailable,
    RateLimited,
    PermissionDenied,
    Unsupported,
    InvalidResponse,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErasureBlock {
    OwnerAuthorityUnavailable,
    /// Permanent bounded-input refusal; isolate the attributed cohort member.
    CapacityExceeded {
        class: String,
        limit: u64,
    },
    /// The attributed record requires repair of its ownership evidence.
    CorruptRecord {
        collection: String,
    },
    /// Retained reference refusal accepted when reading persisted receipts and events.
    RetainedReferencePending {
        collection: String,
    },
    /// A reference that requires identity redaction before account erasure can proceed.
    IdentityRedactionPending {
        collection: String,
    },
    RetirementArchiveHold {
        sandbox_id: String,
    },
    SandboxRetirementFailed {
        sandbox_id: String,
    },
    HomeNotFinal {
        sandbox_id: String,
    },
    ObjectStoreRefused {
        reason: ErasureFailureCode,
    },
    BillingSettlementPending,
    /// A name from the static erasure catalog, never caller-supplied text.
    UnsupportedResidue {
        collection: String,
    },
    /// Static residue class names supplied by the reconciler.
    ResidueFound {
        classes: Vec<String>,
    },
    /// The record engine needs operator intervention for the whole cohort,
    /// such as a missing or mismatched transaction drain qualification. A
    /// static reason name, never caller-supplied text.
    CohortInterventionRequired {
        reason: String,
    },
}
/// Supply exactly the raw Sandbox ID that requires a digest before audit retention.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_subject_rule(*reason, result)))]
pub fn audit_subject(reason: &ErasureBlock) -> Option<&str> {
    match reason {
        ErasureBlock::RetirementArchiveHold { sandbox_id }
        | ErasureBlock::SandboxRetirementFailed { sandbox_id }
        | ErasureBlock::HomeNotFinal { sandbox_id } => Some(sandbox_id.as_str()),
        _ => None,
    }
}

/// Apply the supplied audit digest only to a Sandbox-bearing reason and preserve its tag.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures audit_rewrite_rule(*old(reason), digest, *final(reason))))]
pub fn replace_audit_subject(reason: &mut ErasureBlock, digest: String) {
    match reason {
        ErasureBlock::RetirementArchiveHold { sandbox_id } => *sandbox_id = digest,
        ErasureBlock::SandboxRetirementFailed { sandbox_id } => *sandbox_id = digest,
        ErasureBlock::HomeNotFinal { sandbox_id } => *sandbox_id = digest,
        _ => {}
    }
}
