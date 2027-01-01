//! Decide whether a failed Create keeps exactly the Home that its row proves.

use super::home_dispatch_rules::{home_marker, home_marker_is_sent, HomeDispatch};
#[cfg(verus_keep_ghost)]
use super::home_dispatch_rules::{one_comparison, one_marker_form};
use cma_operation_runner::fenced_timeout::Confirmed;
use cma_sandbox_domain::lease::MajorOpKind;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rollback_home_rules_spec.rs");

/// One stored field that must be a document.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredDocument<D> {
    Missing,
    Document(D),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorityRoute<D, A> {
    Compare { stored: D, expected: A },
    Ordinary,
}

/// Rule — The row and the rollback both hold a detached authority, or neither does.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures rollback_authority_rule(stored, expected, route)))]
pub fn rollback_authority_route<D, A>(
    stored: StoredDocument<D>,
    expected: Option<A>,
) -> Option<AuthorityRoute<D, A>> {
    match (stored, expected) {
        (StoredDocument::Missing, None) => Some(AuthorityRoute::Ordinary),
        (StoredDocument::Document(stored), Some(expected)) => {
            Some(AuthorityRoute::Compare { stored, expected })
        }
        _ => None,
    }
}

/// The failed Home beside a detached authority.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetachedRollbackHome<R> {
    pub released: bool,
    pub has_native_pool: bool,
    pub receipt: Option<R>,
}

/// Rule — A detached rollback keeps its exact authority and its unreleased Home with the receipt of that authority. No Home request was sent.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires one_detached_comparison(stored, expected, request, home, receipt, same_authority, same_receipt),
    ensures detached_rollback_rule(stored, expected, request, home, receipt, same_authority, same_receipt, matches)
))]
pub fn detached_rollback_matches<A, M, R>(
    stored: A,
    expected: A,
    request: Option<M>,
    home: Option<DetachedRollbackHome<R>>,
    receipt: R,
    same_authority: impl FnOnce(A, A) -> bool,
    same_receipt: impl FnOnce(R, R) -> bool,
) -> bool {
    let Some(home) = home else {
        return false;
    };
    let Some(held) = home.receipt else {
        return false;
    };
    request.is_none()
        && !home.released
        && !home.has_native_pool
        && same_authority(stored, expected)
        && same_receipt(held, receipt)
}

/// Rule — A recorded answer is the receipt of the failed Home. Without proof of the original request the Home needs a receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires one_receipt_comparison(original, receipt, same_receipt),
    ensures rollback_original_rule(original, receipt, same_receipt, matches)
))]
pub fn rollback_original_matches<A, R>(
    original: Option<HomeDispatch<A>>,
    receipt: Option<R>,
    same_receipt: impl FnOnce(A, R) -> bool,
) -> bool {
    match (original, receipt) {
        (Some(HomeDispatch::Accepted(answer)), Some(held)) => same_receipt(answer, held),
        (Some(HomeDispatch::Accepted(_)), None) => false,
        (Some(HomeDispatch::Observe), _) => true,
        (Some(HomeDispatch::First) | None, receipt) => receipt.is_some(),
    }
}

/// Rule — Only a cold Create whose unbound Home stays pending has an original request to compare.
#[cfg_attr(verus_keep_ghost, verus_spec(reads => ensures rollback_reads_original_rule(kind, custody, reads)))]
pub fn rollback_reads_original(kind: MajorOpKind, custody: RollbackHomeCustody) -> bool {
    match (kind, custody) {
        (MajorOpKind::ProvisionSandbox, RollbackHomeCustody::Unbound { pending }) => pending,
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

/// Rule — A stored Home is unbound while it is unreleased and has no receipt and no native pool. It stays pending when the failed Home exists and is unreleased.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures rollback_custody_rule(home, failed_released, custody)))]
pub fn rollback_home_custody(
    home: Option<StoredHome>,
    failed_released: Option<bool>,
) -> RollbackHomeCustody {
    match home {
        None => RollbackHomeCustody::Missing,
        Some(StoredHome {
            released: false,
            has_receipt: false,
            has_native_pool: false,
        }) => RollbackHomeCustody::Unbound {
            pending: match failed_released {
                Some(released) => !released,
                None => false,
            },
        },
        Some(_) => RollbackHomeCustody::Bound,
    }
}

/// Rule — A pending Home needs a marker of its exact request in one of the two forms. A released or missing Home needs a row without a marker.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires one_rollback_marker(custody, observed, expected, same),
    ensures rollback_marker_rule(custody, observed, expected, same, matches)
))]
pub fn rollback_marker_matches<D: Copy>(
    custody: RollbackHomeCustody,
    observed: StoredDocument<D>,
    expected: Option<(D, D)>,
    same: impl Fn(D, D) -> bool,
) -> bool {
    match (custody, observed, expected) {
        (RollbackHomeCustody::Bound, _, _) => true,
        (
            RollbackHomeCustody::Unbound { pending: true },
            StoredDocument::Document(marker),
            Some((plain, single)),
        ) => home_marker_is_sent(home_marker(Some(marker), plain, single, same)),
        (RollbackHomeCustody::Unbound { pending: true }, _, _) => false,
        (_, StoredDocument::Missing, _) => true,
        _ => false,
    }
}

/// The result of comparing retained terminal evidence to the requested lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateRollbackState {
    Continue,
    Superseded,
    StaleFence,
    Replayed,
}

/// Rule — Only an open Create goes on to a transaction. Every settled state answers with its own confirmation, and a replay reports no new write.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settled_rollback_rule(state, settled)))]
pub fn settled_rollback(state: CreateRollbackState) -> Option<Confirmed<()>> {
    match state {
        CreateRollbackState::Continue => None,
        CreateRollbackState::Superseded => Some(Confirmed::Superseded),
        CreateRollbackState::StaleFence => Some(Confirmed::StaleFence),
        CreateRollbackState::Replayed => Some(Confirmed::Replayed(())),
    }
}

/// Rule — Only a stored document is read on. A missing field and another type hold nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures held_document_rule(stored, held)))]
pub fn held_document<D>(stored: StoredDocument<D>) -> Option<D> {
    match stored {
        StoredDocument::Document(document) => Some(document),
        _ => None,
    }
}
