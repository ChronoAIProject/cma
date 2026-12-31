//! Select compatibility clauses for a submitted work replacement.

#[cfg(verus_keep_ghost)]
use crate::work_lease_renewal::rules::choose_time;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkFormatFields {
    pub authority_protocol: bool,
    pub historical_step: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retain_work_step_rule(lifecycle, work, result)))]
pub fn retain_work_step(lifecycle: bool, work: Option<WorkFormatFields>) -> bool {
    lifecycle
        && matches!(
            work,
            Some(WorkFormatFields {
                authority_protocol: false,
                historical_step: false
            })
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acquisition_short_rule(protocol, result)))]
pub fn acquisition_is_short(protocol: Option<&str>) -> bool {
    matches!(protocol, Some(name) if name == "renewed_v1")
}

/// A field that identifies one claim of the work.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaseIdentity {
    Holder,
    Fence,
}

/// Which side of a replacement a value comes from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueSource {
    Stored,
    Submitted,
}

/// Where both copies of the lease expiry come from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExpirySource {
    pub same_claim: [LeaseIdentity; 2],
    pub on_same_claim: ValueSource,
    pub otherwise: ValueSource,
}

// A renewal may have moved the expiry after the submitted row was read, so the same claim keeps the stored one.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures expiry_source_rule(plan)))]
pub fn expiry_source() -> ExpirySource {
    ExpirySource {
        same_claim: [LeaseIdentity::Holder, LeaseIdentity::Fence],
        on_same_claim: ValueSource::Stored,
        otherwise: ValueSource::Submitted,
    }
}

/// How a row that already uses the short protocol keeps it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PromotionPlan {
    pub promoted_version: i64,
    pub protocol: &'static str,
    /// Submitted versions that already carry their own runtime provenance.
    pub own_versions: [i64; 3],
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures promotion_rule(migration, image_origin, managed_machine, plan)))]
pub fn promotion_plan(migration: i64, image_origin: i64, managed_machine: i64) -> PromotionPlan {
    PromotionPlan {
        promoted_version: 3,
        protocol: "renewed_v1",
        own_versions: [migration, image_origin, managed_machine],
    }
}

/// The end of a short claim beside the server clock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ShortTerm {
    pub operator: &'static str,
    pub seconds: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(term => ensures short_term_rule(term)))]
pub fn short_term() -> ShortTerm {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("$min"); reveal_strlit("$max"); }
    ShortTerm {
        operator: "$min",
        seconds: 15,
    }
}
