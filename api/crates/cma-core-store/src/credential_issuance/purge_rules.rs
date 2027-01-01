//! When a Sandbox still has a credential obligation that a purge must keep.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::IssuanceState;

#[cfg(verus_keep_ghost)]
include!("purge_rules_spec.rs");

// Rule — A key in use, a key in delivery and a key to revoke are obligations.
#[cfg_attr(verus_keep_ghost, verus_spec(owed =>
    ensures credential_purge_keys_rule(current, pending, revocations, owed)
))]
pub fn credential_purge_keys_owed(current: bool, pending: bool, revocations: usize) -> bool {
    current || pending || revocations != 0
}

/// The issuance marker of a Sandbox by its stored type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssuanceMarker {
    Missing,
    Int64(i64),
    Other,
}

// Rule — No marker means no issuance and a positive one means an issuance. Every other value is unclear.
#[cfg_attr(verus_keep_ghost, verus_spec(marked =>
    ensures credential_purge_marker_rule(marker, marked)
))]
pub fn credential_purge_marked(marker: IssuanceMarker) -> Option<bool> {
    match marker {
        IssuanceMarker::Missing => Some(false),
        IssuanceMarker::Int64(count) => {
            if count > 0 {
                Some(true)
            } else {
                None
            }
        }
        IssuanceMarker::Other => None,
    }
}

/// The issuance that a purge finds for its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurgeIssuance {
    Missing,
    Unreadable,
    Stored {
        own: bool,
        managed: bool,
        state: IssuanceState,
        receipt: bool,
    },
}

// Rule — Without an issuance only an unmarked Sandbox is free. With one, it must be marked, its own, managed, and accepted or retired by a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(owed =>
    ensures credential_purge_issuance_rule(marked, issuance, owed)
))]
pub fn credential_purge_issuance_owed(marked: bool, issuance: PurgeIssuance) -> bool {
    match issuance {
        PurgeIssuance::Missing => marked,
        PurgeIssuance::Unreadable => true,
        PurgeIssuance::Stored {
            own,
            managed,
            state,
            receipt,
        } => {
            let settled = matches!(state, IssuanceState::Accepted) || receipt;
            !(marked && own && managed && settled)
        }
    }
}

// Rule — A stored credential or a stored revocation is still an obligation.
#[cfg_attr(verus_keep_ghost, verus_spec(owed =>
    ensures credential_purge_rows_rule(credential, revocation, owed)
))]
pub fn credential_purge_rows_owed(credential: bool, revocation: bool) -> bool {
    credential || revocation
}
