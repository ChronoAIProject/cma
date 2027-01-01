//! What a parent save may change while its native retirement action is admitted.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The credential evidence a settlement may clear, beside the evidence it retains.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CredentialCustody<R, A, D> {
    pub retained: R,
    pub delivered: bool,
    pub current: Option<A>,
    pub pending: Option<A>,
    pub revoke_debt: Vec<D>,
}

/// Rule — Settlement clears both key authorities, delivery and revoke debt. All other evidence stays.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures settled_credential_rule(credential, settled)))]
pub fn settled_credential<R, A, D>(
    credential: CredentialCustody<R, A, D>,
) -> CredentialCustody<R, A, D> {
    CredentialCustody {
        retained: credential.retained,
        delivered: false,
        current: None,
        pending: None,
        revoke_debt: Vec::new(),
    }
}

/// Rule — The next credential is the current one, or exactly the settled form of the current one.
#[cfg_attr(verus_keep_ghost, verus_spec(preserved =>
    requires
        forall |left: &C, right: &C| #[trigger] equal.requires((left, right)),
        settle.requires((current,)),
    ensures credential_custody_rule(current, next, settle, equal, preserved)
))]
pub fn credential_custody<C, S: FnOnce(&C) -> C, F: Fn(&C, &C) -> bool>(
    current: &C,
    next: &C,
    settle: S,
    equal: F,
) -> bool {
    if equal(current, next) {
        return true;
    }
    let settled = settle(current);
    equal(next, &settled)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedCustody;

/// Rule — Without an action every parent passes. An action must match both parents, and the save must retain the lifecycle and the credential custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |action: &A, parent: &P| #[trigger] matches.requires((action, parent)),
        forall |left: &P, right: &P| #[trigger] same_lifecycle.requires((left, right)),
        forall |left: &P, right: &P| #[trigger] keeps_credential.requires((left, right)),
    ensures parent_custody_rule(action, current, next, matches, same_lifecycle, keeps_credential, result)
))]
pub fn parent_custody<A, P, M, L, C>(
    action: Option<&A>,
    current: &P,
    next: &P,
    matches: M,
    same_lifecycle: L,
    keeps_credential: C,
) -> Result<(), ChangedCustody>
where
    M: Fn(&A, &P) -> bool,
    L: Fn(&P, &P) -> bool,
    C: Fn(&P, &P) -> bool,
{
    let Some(action) = action else {
        return Ok(());
    };
    if matches(action, current)
        && matches(action, next)
        && same_lifecycle(current, next)
        && keeps_credential(current, next)
    {
        Ok(())
    } else {
        Err(ChangedCustody)
    }
}
