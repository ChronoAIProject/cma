//! Ordered schema creation and startup policy for Creation coverage.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const COLLECTION: &str = "sandbox_creation_proofs";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreationSchemaPlan {
    pub collection: &'static str,
    pub owner_index: &'static str,
    pub owner_keys: [(&'static str, i32); 2],
    pub pending_index: &'static str,
    pub pending_keys: [(&'static str, i32); 3],
}

/// Rule — Ensure the Creation collection, then its owner index, then its pending lease index.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures creation_startup_schema_rule(plan)))]
pub fn creation_startup_schema() -> CreationSchemaPlan {
    CreationSchemaPlan {
        collection: COLLECTION,
        owner_index: "creation_proof_owner",
        owner_keys: [("owner", 1), ("_id", 1)],
        pending_index: "creation_proof_pending_lease",
        pending_keys: [("epoch", 1), ("state.kind", 1), ("lease_until", 1)],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CoverageHealth {
    Missing,
    Healthy,
    Held,
    Invalid,
}

/// Rule — A healthy or explicitly held coverage record has been prepared.
#[cfg_attr(verus_keep_ghost, verus_spec(prepared => ensures creation_coverage_prepared_rule(health, prepared)))]
pub fn coverage_prepared(health: CoverageHealth) -> bool {
    matches!(health, CoverageHealth::Healthy | CoverageHealth::Held)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct MissingCreationCoverage;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CoverageStartup {
    pub held: bool,
    pub pending_hold: bool,
}

/// Rule — Refuse missing activation, preserve an explicit hold and hold invalid evidence pending containment.
#[cfg_attr(verus_keep_ghost, verus_spec(started => ensures creation_coverage_startup_rule(health, started)))]
pub fn startup_coverage(
    health: CoverageHealth,
) -> Result<CoverageStartup, MissingCreationCoverage> {
    let flags = match health {
        CoverageHealth::Missing => return Err(MissingCreationCoverage),
        CoverageHealth::Healthy => CoverageStartup {
            held: false,
            pending_hold: false,
        },
        CoverageHealth::Held => CoverageStartup {
            held: true,
            pending_hold: false,
        },
        CoverageHealth::Invalid => CoverageStartup {
            held: true,
            pending_hold: true,
        },
    };
    Ok(flags)
}
