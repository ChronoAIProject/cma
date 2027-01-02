//! Credit preflight before a new Restart dispatch.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_credit_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DispatchCredit<E> {
    Proceed,
    ReadParent,
    MissingParent,
    OwnerConflict,
    CheckStanding,
    Refused(E),
}

// Rule — Only a fresh dispatch with credit standing reads its parent. A missing or foreign parent precedes the cached credit answer.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures restart_credit_rule(repeated, standing, owner, parent, credit, result)
))]
pub fn dispatch_credit<E>(
    repeated: bool,
    standing: bool,
    owner: &str,
    parent: Option<Option<&str>>,
    credit: Option<Result<(), E>>,
) -> DispatchCredit<E> {
    if repeated || !standing {
        return DispatchCredit::Proceed;
    }
    let parent_owner = match parent {
        None => return DispatchCredit::ReadParent,
        Some(None) => return DispatchCredit::MissingParent,
        Some(Some(parent_owner)) => parent_owner,
    };
    if owner != parent_owner {
        return DispatchCredit::OwnerConflict;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(!repeated && standing);
        assert(parent == Some(Some(parent_owner)));
        assert(parent_owner@ == owner@);
    }
    match credit {
        None => DispatchCredit::CheckStanding,
        Some(Err(error)) => DispatchCredit::Refused(error),
        Some(Ok(_)) => DispatchCredit::Proceed,
    }
}
