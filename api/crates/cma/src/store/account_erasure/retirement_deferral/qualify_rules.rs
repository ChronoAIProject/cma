//! Choose the next retirement qualification read from the retained evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("qualify_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedLease<L> {
    pub lease: L,
    pub removal_held: bool,
    pub shard: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementScope<L> {
    Ready,
    Blocked,
    ReadSeal(L),
}

#[cfg_attr(verus_keep_ghost, verus_spec(scope =>
    ensures erasure_retirement_qualification_scope_rule(retained, expected_shard, scope),
))]
pub fn qualification_scope<L>(
    retained: Option<RetainedLease<L>>,
    expected_shard: i64,
) -> RetirementScope<L> {
    let Some(retained) = retained else {
        return RetirementScope::Ready;
    };
    if retained.removal_held || retained.shard != Some(expected_shard) {
        return RetirementScope::Blocked;
    }
    RetirementScope::ReadSeal(retained.lease)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CredentialQualification {
    ReadCredentials,
    ReadDebts,
    ReadLateKey,
    Blocked,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_retirement_credential_qualification_rule(seal_settled, required, fence, next),
))]
pub fn credential_qualification(
    seal_settled: bool,
    required: Option<bool>,
    fence: Option<i64>,
) -> CredentialQualification {
    if !seal_settled {
        return CredentialQualification::Blocked;
    }
    match (required, fence) {
        (None, _) => CredentialQualification::ReadCredentials,
        (Some(false), _) => CredentialQualification::ReadDebts,
        (Some(true), Some(value)) if value > 0 => CredentialQualification::ReadLateKey,
        (Some(true), _) => CredentialQualification::Blocked,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdoptionAction<E> {
    ReadReceipt,
    NextDebt,
    Blocked,
    Driver(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_retirement_adoption_rule(prepared, receipt, next),
))]
pub fn retirement_adoption_action<E>(
    prepared: bool,
    receipt: Option<Result<bool, E>>,
) -> AdoptionAction<E> {
    if !prepared {
        return AdoptionAction::Blocked;
    }
    match receipt {
        None => AdoptionAction::ReadReceipt,
        Some(Ok(true)) => AdoptionAction::NextDebt,
        Some(Ok(false)) => AdoptionAction::Blocked,
        Some(Err(error)) => AdoptionAction::Driver(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DirectDebtAction {
    NextDebt,
    ReadAdoption,
    Blocked,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures erasure_direct_retirement_debt_rule(
        sandbox, owner, status, expected_sandbox, expected_owner, next),
))]
pub fn direct_debt_action(
    sandbox: Option<&str>,
    owner: Option<&str>,
    status: Option<&str>,
    expected_sandbox: &str,
    expected_owner: &str,
) -> DirectDebtAction {
    match (sandbox, owner, status) {
        (Some(sandbox), Some(owner), Some(status)) if sandbox == expected_sandbox => {
            if owner == expected_owner && status == "settled" {
                DirectDebtAction::NextDebt
            } else {
                DirectDebtAction::ReadAdoption
            }
        }
        _ => DirectDebtAction::Blocked,
    }
}
