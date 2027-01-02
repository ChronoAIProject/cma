//! Bind late Mint revocation to the retained Sandbox and connection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("late_mint_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LateMintSandbox<'a> {
    pub status: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub managed: bool,
    pub issuance_fence: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures erasure_late_mint_sandbox_rule(row, issuance_sandbox, issuance_owner, allowed),
))]
pub fn late_mint_sandbox_matches(
    row: LateMintSandbox<'_>,
    issuance_sandbox: &str,
    issuance_owner: &str,
) -> bool {
    (row.status == "retiring" || row.status == "retired")
        && row.sandbox == issuance_sandbox
        && row.owner == issuance_owner
        && row.managed
        && matches!(row.issuance_fence, Some(fence) if fence > 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MintConnection<'a> {
    Refuse,
    Continue(Option<&'a str>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(chosen =>
    ensures erasure_late_mint_connection_rule(sealed, supplied, chosen),
))]
pub fn late_mint_connection<'a>(
    sealed: Option<&'a str>,
    supplied: Option<&'a str>,
) -> MintConnection<'a> {
    match (sealed, supplied) {
        (Some(sealed), Some(supplied)) if sealed != supplied => MintConnection::Refuse,
        (Some(sealed), _) => MintConnection::Continue(Some(sealed)),
        (None, supplied) => MintConnection::Continue(supplied),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LateMintIssuanceState {
    Unknown,
    Accepted,
}

/// Only a prepared issuance in the Unknown state may supply an identity.
#[cfg_attr(verus_keep_ghost, verus_spec(chosen =>
    ensures erasure_late_mint_issuance_rule(state, prepared, chosen),
))]
pub fn late_mint_issuance<'a>(
    state: LateMintIssuanceState,
    prepared: Option<(&'a str, &'a str)>,
) -> Option<(&'a str, &'a str)> {
    match state {
        LateMintIssuanceState::Unknown => prepared,
        LateMintIssuanceState::Accepted => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MintReference {
    WrongKind,
    FenceOutOfRange,
    ReadDebt(i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_late_mint_reference_rule(credential, fence, next),
))]
pub fn late_mint_reference(credential: bool, fence: u64) -> MintReference {
    if !credential {
        MintReference::WrongKind
    } else if fence > i64::MAX as u64 {
        MintReference::FenceOutOfRange
    } else {
        MintReference::ReadDebt(fence as i64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MintTarget<'a> {
    pub operation: &'a str,
    pub provider: &'a str,
    pub request: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures erasure_late_mint_target_rule(stored, expected, matches),
))]
pub fn late_mint_target_matches(stored: Option<MintTarget<'_>>, expected: &MintTarget<'_>) -> bool {
    matches!(stored, Some(stored)
        if stored.operation == expected.operation
            && stored.provider == expected.provider
            && stored.request == expected.request)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PayableMintAuthority<C> {
    Legacy,
    Bound(Option<C>),
    MissingTarget,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PayableMintNext<C> {
    NextReference,
    ReadAuthority,
    Use(Option<C>),
    MissingTarget,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_payable_mint_next_rule(payable, authority, next),
))]
pub fn payable_mint_next<C>(
    payable: bool,
    authority: Option<PayableMintAuthority<C>>,
) -> PayableMintNext<C> {
    if !payable {
        return PayableMintNext::NextReference;
    }
    match authority {
        None => PayableMintNext::ReadAuthority,
        Some(PayableMintAuthority::Legacy) => PayableMintNext::Use(None),
        Some(PayableMintAuthority::Bound(connection)) => PayableMintNext::Use(connection),
        Some(PayableMintAuthority::MissingTarget) => PayableMintNext::MissingTarget,
    }
}
