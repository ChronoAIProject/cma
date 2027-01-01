//! When a certificate follows a claim, and when the application may use certificates at all.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stored_rules_spec.rs");

/// One side of a claim. The log state is the complete conversation record.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimSide<'a, C> {
    pub conversation: &'a C,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CertificateCarry {
    pub read_revision: u64,
    pub write_revision: u64,
}

/// An unchanged conversation keeps the leaves read at the current revision for the claimed one.
/// The caller supplies the equality of its own record type.
#[cfg_attr(verus_keep_ghost, verus_spec(carry =>
    requires forall |left: &'a C, right: &'a C| #[trigger] equal.requires((left, right)),
    ensures active_certificate_carry_rule(enabled, current, claimed, equal, carry),
))]
pub fn certificate_carry<'a, C, F: Fn(&'a C, &'a C) -> bool>(
    enabled: bool,
    current: ClaimSide<'a, C>,
    claimed: ClaimSide<'a, C>,
    equal: F,
) -> Option<CertificateCarry> {
    if enabled && equal(current.conversation, claimed.conversation) {
        Some(CertificateCarry {
            read_revision: current.revision,
            write_revision: claimed.revision,
        })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Readiness {
    Ready,
    Inspect,
    Migrate,
}

/// A disabled feature checks nothing. An enabled one requires an inspected schema without gaps.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures
    active_certificate_readiness_rule(enabled, missing_indexes, next),
))]
pub fn readiness(enabled: bool, missing_indexes: Option<usize>) -> Readiness {
    if !enabled {
        return Readiness::Ready;
    }
    match missing_indexes {
        None => Readiness::Inspect,
        Some(0) => Readiness::Ready,
        Some(_) => Readiness::Migrate,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CertificateGrant<'a> {
    pub database: &'a str,
    pub collection: &'static str,
    pub actions: [&'static str; 5],
}

/// The application needs exactly these actions on its own certificate collection.
#[cfg_attr(verus_keep_ghost, verus_spec(grant => ensures
    active_certificate_grant_rule(database, grant),
))]
pub fn required_grant(database: &str) -> CertificateGrant<'_> {
    CertificateGrant {
        database,
        collection: "agent_log_active_proofs_v1",
        actions: ["find", "insert", "update", "remove", "listIndexes"],
    }
}
