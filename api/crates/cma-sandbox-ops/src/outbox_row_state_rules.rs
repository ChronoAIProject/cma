//! Route persisted Outbox evidence to its original decoder and phase rules.

use cma_types::CompensationDebtKind;

use crate::outbox_retire_plan_rules::{RetirementMintTarget, RetirementPlanLink};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_row_state_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutboxRowClass {
    MintGuard,
    CredentialRevoke,
    PoolClaimCleanup,
    Other,
}

// Rule — Only a credential row with the exact native mint key is a Mint guard.
#[cfg_attr(verus_keep_ghost, verus_spec(class => ensures outbox_row_class_rule(kind, native_mint, class)))]
pub fn outbox_row_class(kind: CompensationDebtKind, native_mint: bool) -> OutboxRowClass {
    match kind {
        CompensationDebtKind::CredentialRevoke if native_mint => OutboxRowClass::MintGuard,
        CompensationDebtKind::CredentialRevoke => OutboxRowClass::CredentialRevoke,
        CompensationDebtKind::PoolClaimCleanup => OutboxRowClass::PoolClaimCleanup,
        _ => OutboxRowClass::Other,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeDebtPayloadRoute {
    MintGuard,
    CredentialTargets,
    ChannelTargets,
    HomeReservation,
    HomeGroup,
    ConfirmedHome,
    PoolClaim,
}

// Rule — Native payloads use their debt kind, with a sole reservation preceding the Home group field.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures native_debt_payload_route_rule(kind, fields, mint, reservation, targets, route)))]
pub fn native_debt_payload_route(
    kind: CompensationDebtKind,
    fields: usize,
    mint: bool,
    reservation: bool,
    targets: bool,
) -> NativeDebtPayloadRoute {
    match kind {
        CompensationDebtKind::CredentialRevoke if mint => NativeDebtPayloadRoute::MintGuard,
        CompensationDebtKind::CredentialRevoke => NativeDebtPayloadRoute::CredentialTargets,
        CompensationDebtKind::ChannelUnbind => NativeDebtPayloadRoute::ChannelTargets,
        CompensationDebtKind::HomeStorageRelease if fields == 1 && reservation => {
            NativeDebtPayloadRoute::HomeReservation
        }
        CompensationDebtKind::HomeStorageRelease if targets => NativeDebtPayloadRoute::HomeGroup,
        CompensationDebtKind::HomeStorageRelease => NativeDebtPayloadRoute::ConfirmedHome,
        CompensationDebtKind::PoolClaimCleanup => NativeDebtPayloadRoute::PoolClaim,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoricalDebtPayloadRoute {
    Credential,
    Home,
    InvalidChannel,
    InvalidPoolClaim,
}

// Rule — Historical rows recognize only credential and Home payloads, with distinct refusals for the other two kinds.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures historical_debt_payload_route_rule(kind, route)))]
pub fn historical_debt_payload_route(kind: CompensationDebtKind) -> HistoricalDebtPayloadRoute {
    match kind {
        CompensationDebtKind::CredentialRevoke => HistoricalDebtPayloadRoute::Credential,
        CompensationDebtKind::HomeStorageRelease => HistoricalDebtPayloadRoute::Home,
        CompensationDebtKind::ChannelUnbind => HistoricalDebtPayloadRoute::InvalidChannel,
        CompensationDebtKind::PoolClaimCleanup => HistoricalDebtPayloadRoute::InvalidPoolClaim,
    }
}

// Rule — Target collection decoding admits only a single-field envelope containing the targets field.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures debt_targets_envelope_rule(fields, targets, valid)))]
pub fn debt_targets_envelope(fields: usize, targets: bool) -> bool {
    fields == 1 && targets
}

// Rule — A historical mint field makes the full original mint identity mandatory.
#[cfg_attr(verus_keep_ghost, verus_spec(present => ensures historical_mint_present_rule(operation, provider, digest, present)))]
pub fn historical_mint_present(operation: bool, provider: bool, digest: bool) -> bool {
    operation || provider || digest
}

// Rule — Only channel debts may bind to a resource other than the Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures debt_resource_kind_rule(kind, sandbox, admitted)))]
pub fn debt_resource_kind(kind: CompensationDebtKind, sandbox: bool) -> bool {
    sandbox || matches!(kind, CompensationDebtKind::ChannelUnbind)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DebtTargetCollision {
    Insert,
    Duplicate,
    Conflict,
}

// Rule — A vacant target key inserts, an equal value is retained once, and a different value refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures debt_target_collision_rule(existing, action)))]
pub fn debt_target_collision(existing: Option<bool>) -> DebtTargetCollision {
    match existing {
        None => DebtTargetCollision::Insert,
        Some(true) => DebtTargetCollision::Duplicate,
        Some(false) => DebtTargetCollision::Conflict,
    }
}

// Rule — A missing historical issuance flag defaults to false, and a malformed flag refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_issuance_flag_rule(observed, result)))]
pub fn historical_issuance_flag(observed: Result<Option<bool>, ()>) -> Result<bool, ()> {
    match observed {
        Ok(None) => Ok(false),
        Ok(Some(value)) => Ok(value),
        Err(()) => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoricalKeyArray {
    Empty,
    Decode,
    Invalid,
}

// Rule — Historical key IDs are optional. A field that is present must be an array.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures historical_key_array_rule(observed, route)))]
pub fn historical_key_array(observed: Option<bool>) -> HistoricalKeyArray {
    match observed {
        None => HistoricalKeyArray::Empty,
        Some(true) => HistoricalKeyArray::Decode,
        Some(false) => HistoricalKeyArray::Invalid,
    }
}

// Rule — A channel binding version must be positive before the existing signed BSON range check.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures positive_channel_binding_version_rule(version, valid)))]
pub fn positive_channel_binding_version(version: u64) -> bool {
    version > 0
}

// Rule — An admitted source reference must retain the exact original key.
#[cfg_attr(verus_keep_ghost, verus_spec(linked => ensures stored_source_key_matches_rule(recorded, expected, linked)))]
pub fn stored_source_key_matches(recorded: Option<&str>, expected: &str) -> bool {
    match recorded {
        Some(key) => key == expected,
        None => false,
    }
}

// Rule — A successor link carries the original successor key, operation and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(linked => ensures row_link_identity_rule(key, recorded, expected_key, expected, linked)))]
pub fn row_link_identity(
    key: Option<&str>,
    recorded: Option<RetirementPlanLink<'_>>,
    expected_key: &str,
    expected: RetirementPlanLink<'_>,
) -> bool {
    if key != Some(expected_key) {
        return false;
    }
    match recorded {
        Some(record) => record.operation == expected.operation && record.fence == expected.fence,
        None => false,
    }
}

// Rule — Final link admission requires both the original link and a successor containing the exact minted identity.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures row_link_admission_rule(linked, included, admitted)))]
pub fn row_link_admission(linked: bool, included: bool) -> bool {
    linked && included
}

// Rule — Exact Mint inclusion is witnessed by a target with all three original coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(included => ensures row_mint_included_rule(mint, targets, included)))]
pub fn row_mint_included(
    mint: RetirementMintTarget<'_>,
    targets: &[Option<RetirementMintTarget<'_>>],
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= targets@.len(),
        forall|i: int| 0 <= i < index ==> !row_target_is_original(mint, #[trigger] targets@[i]),
        decreases targets@.len() - index,
    ))]
    while index < targets.len() {
        if let Some(target) = targets[index] {
            if target.operation == mint.operation
                && target.provider == mint.provider
                && target.digest == mint.digest
            {
                return true;
            }
        }
        index += 1;
    }
    false
}

// Rule — An empty normalized target set cannot represent a payable obligation.
#[cfg_attr(verus_keep_ghost, verus_spec(payable => ensures debt_has_payable_targets_rule(count, payable)))]
pub fn debt_has_payable_targets(count: usize) -> bool {
    count != 0
}
