//! Decide how a Create is admitted, whose credential it settles and which Home debt its rollback leaves.

use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — A Create that took a prepared Sandbox claims it. Every other Create provisions its own.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures create_kind_rule(prepared, kind)))]
pub fn create_kind(prepared: bool) -> MajorOpKind {
    if prepared {
        MajorOpKind::ClaimPreparedSandbox
    } else {
        MajorOpKind::ProvisionSandbox
    }
}

/// The runtime generation that a Create starts with, and the claim that it takes over.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreateSource<C> {
    pub generation: u64,
    pub claim: Option<C>,
}

/// Rule — A prepared Create takes the claim of exactly its bound generation. A cold Create starts generation 1 and has no runtime yet. No other operation creates.
/// `runtime` is the bound runtime with its provision generation, `claim` the retained claim with its generation.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures create_source_rule(kind, runtime, claim, source)))]
pub fn create_source<C>(
    kind: MajorOpKind,
    runtime: Option<Option<u64>>,
    claim: Option<(C, u64)>,
) -> Option<CreateSource<C>> {
    match (kind, runtime) {
        (MajorOpKind::ProvisionSandbox, None) => Some(CreateSource {
            generation: 1,
            claim: None,
        }),
        (MajorOpKind::ClaimPreparedSandbox, Some(Some(generation))) if generation > 0 => {
            match claim {
                Some((claim, claimed)) if claimed == generation => Some(CreateSource {
                    generation,
                    claim: Some(claim),
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Rule — A Create starts under the first fence. After a warm receiver a prepared Create takes the next one, which must still be a stored number.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures create_fence_rule(kind, first, warm_receiver, fence)))]
pub fn create_fence(kind: MajorOpKind, first: u64, warm_receiver: Option<u64>) -> Option<u64> {
    match (warm_receiver, kind) {
        (None, _) => Some(first),
        (Some(warm), MajorOpKind::ClaimPreparedSandbox)
            if warm != 0 && warm < i64::MAX as u64 - 1 =>
        {
            Some(warm + 1)
        }
        _ => None,
    }
}

/// Rule — Only a cold Create waits longer when a test holds its start. Without such a hold the deadline stays.
#[cfg_attr(verus_keep_ghost, verus_spec(moved => ensures create_deadline_rule(kind, deadline_ms, extra_wait_ms, moved)))]
pub fn create_deadline(
    kind: MajorOpKind,
    deadline_ms: i64,
    extra_wait_ms: Option<i64>,
) -> Option<i64> {
    match (extra_wait_ms, kind) {
        (Some(extra), MajorOpKind::ProvisionSandbox) => deadline_ms.checked_add(extra),
        _ => Some(deadline_ms),
    }
}

/// The Create that asks for admission: its aggregate, its row and its operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProposedCreate<'a, K> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub row_id: Option<&'a str>,
    pub row_owner: Option<&'a str>,
    pub row_status: Option<&'a str>,
    pub operation: &'a K,
}

/// Rule — A Create is admitted only with exactly the expected operation, while the aggregate and its own row both say that it is provisioning.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires same_operation.requires((create.operation, expected)) && one_comparison(same_operation, create.operation, expected),
    ensures create_admitted_rule(create, expected, same_operation, admitted)
))]
pub fn create_is_admitted<K>(
    create: &ProposedCreate<'_, K>,
    expected: &K,
    same_operation: impl FnOnce(&K, &K) -> bool,
) -> bool {
    same_operation(create.operation, expected)
        && matches!(create.status, SandboxStatus::Provisioning)
        && names(create.row_id, create.sandbox_id)
        && names(create.row_owner, create.owner)
        && names(create.row_status, "provisioning")
}

/// Rule — A stored text agrees only when the row has it and it is the expected one.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures create_row_text_rule(stored, expected, named)))]
pub fn names(stored: Option<&str>, expected: &str) -> bool {
    match stored {
        Some(stored) => stored == expected,
        None => false,
    }
}

/// Rule — Only a cold Create pins the image of its first start. A prepared Create keeps the image that already runs.
#[cfg_attr(verus_keep_ghost, verus_spec(pins => ensures first_image_rule(kind, pins)))]
pub fn pins_first_image(kind: MajorOpKind) -> bool {
    matches!(kind, MajorOpKind::ProvisionSandbox)
}

/// Where the credential of a Create comes from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateCredential {
    /// The platform issues it. A guard holds the issue until the Create ends.
    Guarded,
    /// The owner supplied it. It is stored before the Create and has no guard.
    Supplied,
}

/// Rule — A managed credential is issued under a guard. A supplied one has none.
#[cfg_attr(verus_keep_ghost, verus_spec(credential => ensures create_credential_rule(managed, credential)))]
pub fn create_credential(managed: bool) -> CreateCredential {
    if managed {
        CreateCredential::Guarded
    } else {
        CreateCredential::Supplied
    }
}

/// A supplied credential as it is stored, or as the Create names it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SuppliedCredential<'a, S, A> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
    pub source: &'a S,
    pub authority: &'a A,
}

/// Rule — A supplied credential belongs to this Sandbox and owner, has the named source and authority, and its secret fits both the source and the connection.
#[cfg_attr(verus_keep_ghost, verus_spec(own =>
    requires
        reads_source(stored, expected) ==> same_source.requires((stored.source, expected.source))
            && one_comparison(same_source, stored.source, expected.source),
        reads_authority(stored, expected, same_source) ==> same_authority.requires((stored.authority, expected.authority))
            && one_comparison(same_authority, stored.authority, expected.authority),
    ensures supplied_credential_rule(stored, expected, same_source, same_authority, fits_source, fits_connection, own)
))]
pub fn supplied_credential_is_own<S, A>(
    stored: &SuppliedCredential<'_, S, A>,
    expected: &SuppliedCredential<'_, S, A>,
    same_source: impl FnOnce(&S, &S) -> bool,
    same_authority: impl FnOnce(&A, &A) -> bool,
    fits_source: bool,
    fits_connection: bool,
) -> bool {
    stored.sandbox_id == expected.sandbox_id
        && stored.owner == expected.owner
        && same_source(stored.source, expected.source)
        && same_authority(stored.authority, expected.authority)
        && fits_source
        && fits_connection
}

/// The debt that a rolled back Create leaves for its Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeDebt<R, N> {
    /// The Home was released already.
    None,
    /// The provider confirmed the Home. Release exactly this one.
    Confirmed(R),
    /// The request may still be answered. Release what it made.
    Dispatched,
    /// The Home came with the claim of a pool. Release the reservation.
    Reservation(N),
    /// Nothing names what must be released.
    Unnamed,
}

/// Rule — A released Home leaves no debt. A confirmed Home is released by its receipt, before any other evidence. Without a receipt a cold Create releases what its request may have made, and a pool Home its reservation. A Home that names neither is damaged.
#[cfg_attr(verus_keep_ghost, verus_spec(debt => ensures home_debt_rule(released, receipt, reservation, kind, debt)))]
pub fn home_debt<R, N>(
    released: bool,
    receipt: Option<R>,
    reservation: Option<N>,
    kind: MajorOpKind,
) -> HomeDebt<R, N> {
    if released {
        return HomeDebt::None;
    }
    match (receipt, reservation) {
        (Some(receipt), _) => HomeDebt::Confirmed(receipt),
        (None, Some(reservation)) => HomeDebt::Reservation(reservation),
        (None, None) => match kind {
            MajorOpKind::ProvisionSandbox => HomeDebt::Dispatched,
            _ => HomeDebt::Unnamed,
        },
    }
}

/// Rule — A native Home is released by its claimed member and the Sandbox that held it. A native Home without a member is damaged. Every other Home is released by its storage.
/// `native` is the claimed member with its Sandbox, `storage` the storage with its generation.
#[cfg_attr(verus_keep_ghost, verus_spec(allocation => ensures home_allocation_rule(native, storage, allocation)))]
pub fn home_allocation<'a>(
    native: Option<(Option<&'a str>, &'a str)>,
    storage: (&'a str, &'a str),
) -> Option<(&'a str, &'a str)> {
    match native {
        Some((Some(member), sandbox)) => Some((member, sandbox)),
        Some((None, _)) => None,
        None => Some(storage),
    }
}

/// Rule — A cleanup that was already recorded keeps its members. Only without one a new cleanup begins.
#[cfg_attr(verus_keep_ghost, verus_spec(cleanup =>
    requires recorded is None ==> begin.requires(()), one_new_cleanup(recorded, begin),
    ensures reservation_cleanup_rule(recorded, begin, cleanup)
))]
pub fn reservation_cleanup<C>(recorded: Option<C>, begin: impl FnOnce() -> C) -> C {
    match recorded {
        Some(recorded) => recorded,
        None => begin(),
    }
}
