//! Decide whether a failed Create keeps exactly the Home that its row proves.

use cma_sandbox_domain::lease::MajorOpKind;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rollback_home_rules_spec.rs");

/// The stored detached authority, before it is decoded.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredAuthority {
    Missing,
    Document,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityRoute {
    Compare,
    Ordinary,
}

/// Rule — The row and the rollback both hold a detached authority, or neither does.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures rollback_authority_rule(stored, expected, route)))]
pub fn rollback_authority_route(stored: StoredAuthority, expected: bool) -> Option<AuthorityRoute> {
    match (stored, expected) {
        (StoredAuthority::Missing, false) => Some(AuthorityRoute::Ordinary),
        (StoredAuthority::Document, true) => Some(AuthorityRoute::Compare),
        _ => None,
    }
}

/// The failed Home beside a detached authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetachedRollbackHome {
    pub released: bool,
    pub has_native_pool: bool,
    pub receipt_matches: bool,
}

/// Rule — A detached rollback keeps its exact authority and its unreleased Home. No Home request was sent.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures detached_rollback_rule(authority_matches, request_sent, home, matches)))]
pub fn detached_rollback_matches(
    authority_matches: bool,
    request_sent: bool,
    home: Option<DetachedRollbackHome>,
) -> bool {
    let Some(home) = home else {
        return false;
    };
    authority_matches
        && !request_sent
        && !home.released
        && !home.has_native_pool
        && home.receipt_matches
}

/// What the row proves about the original Home request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackOriginal {
    Unproven,
    Unanswered,
    /// The recorded answer, compared with the receipt of the failed Home.
    Answered {
        receipt_matches: bool,
    },
}

/// Rule — A recorded answer is the receipt of the failed Home. Without proof of the original request the Home needs a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures rollback_original_rule(original, has_receipt, matches)))]
pub fn rollback_original_matches(original: RollbackOriginal, has_receipt: bool) -> bool {
    match original {
        RollbackOriginal::Unproven => has_receipt,
        RollbackOriginal::Unanswered => true,
        RollbackOriginal::Answered { receipt_matches } => receipt_matches,
    }
}

/// Rule — Only a cold Create with an unreleased Home has an original request to compare.
#[cfg_attr(verus_keep_ghost, verus_spec(reads => ensures rollback_reads_original_rule(kind, pending, reads)))]
pub fn rollback_reads_original(kind: MajorOpKind, pending: bool) -> bool {
    match kind {
        MajorOpKind::ProvisionSandbox => pending,
        _ => false,
    }
}

/// The Home of the Create before its rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackHomeCustody {
    Missing,
    /// The Home was released or already has a receipt or a native pool.
    Bound,
    /// Nothing was bound. `pending` says whether the failed Home is unreleased.
    Unbound {
        pending: bool,
    },
}

/// The attachments of the Home before its rollback.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredHome {
    pub released: bool,
    pub has_receipt: bool,
    pub has_native_pool: bool,
}

/// Rule — A stored Home is unbound while it is unreleased and has no receipt and no native pool.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures rollback_custody_rule(home, pending, custody)))]
pub fn rollback_home_custody(home: Option<StoredHome>, pending: bool) -> RollbackHomeCustody {
    match home {
        None => RollbackHomeCustody::Missing,
        Some(StoredHome {
            released: false,
            has_receipt: false,
            has_native_pool: false,
        }) => RollbackHomeCustody::Unbound { pending },
        Some(_) => RollbackHomeCustody::Bound,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollbackMarker {
    Missing,
    Original,
    Other,
}

/// Rule — A pending Home needs the marker of its exact request. A released or missing Home needs a row without a marker.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures rollback_marker_rule(custody, marker, matches)))]
pub fn rollback_marker_matches(custody: RollbackHomeCustody, marker: RollbackMarker) -> bool {
    match (custody, marker) {
        (RollbackHomeCustody::Bound, _) => true,
        (RollbackHomeCustody::Unbound { pending: true }, RollbackMarker::Original) => true,
        (RollbackHomeCustody::Unbound { pending: false }, RollbackMarker::Missing) => true,
        (RollbackHomeCustody::Missing, RollbackMarker::Missing) => true,
        _ => false,
    }
}
