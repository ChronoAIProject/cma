//! Select the Home cleanup evidence owned by terminal Create rollback.

use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_home_store_rules_spec.rs");

/// The terminal transaction activates the credential guard before enqueuing Home debt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CreateRollbackDebts<H> {
    pub activate_credential_guard: bool,
    pub home: Option<H>,
}

/// A malformed Home refuses both writes. Managed credential cleanup has its
/// own guard even when the Home has already been released.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures create_rollback_debts_result(managed, home, plan),
))]
pub fn create_rollback_debts<H, E>(
    managed: bool,
    home: Result<Option<H>, E>,
) -> Result<CreateRollbackDebts<H>, E> {
    let home = home?;
    Ok(CreateRollbackDebts {
        activate_credential_guard: managed,
        home,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreateBoundHome<'a, H> {
    pub receipt: H,
    pub storage: (&'a str, &'a str),
    pub member: Option<(Option<&'a str>, &'a str)>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateHomeRelease<'a, H, P, C> {
    None,
    Storage {
        receipt: H,
        allocation: &'a str,
        uid: &'a str,
    },
    Dispatched,
    Reservation(P),
    RetainedCleanup(C),
    MissingMember,
    MissingAuthority,
}

/// An acknowledged Home releases the exact attachment. An unacknowledged cold
/// Home still owes its original request after rollback closes compute dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_home_release_result(kind, released, receipt, reservation, result),
))]
pub fn create_home_release<'a, H, P, C>(
    kind: MajorOpKind,
    released: bool,
    receipt: Option<CreateBoundHome<'a, H>>,
    reservation: Option<(P, Option<C>)>,
) -> CreateHomeRelease<'a, H, P, C> {
    if released {
        return CreateHomeRelease::None;
    }
    if let Some(bound) = receipt {
        let (allocation, uid) = match bound.member {
            None => bound.storage,
            Some((Some(name), uid)) => (name, uid),
            Some((None, _)) => return CreateHomeRelease::MissingMember,
        };
        return CreateHomeRelease::Storage {
            receipt: bound.receipt,
            allocation,
            uid,
        };
    }
    match reservation {
        Some((_, Some(cleanup))) => CreateHomeRelease::RetainedCleanup(cleanup),
        Some((pool, None)) => CreateHomeRelease::Reservation(pool),
        None if matches!(kind, MajorOpKind::ProvisionSandbox) => CreateHomeRelease::Dispatched,
        None => CreateHomeRelease::MissingAuthority,
    }
}
