//! Route a stored compensation debt through its original settlement evidence.

use crate::agent_access_requests::owner_authority::is_control_free;
use crate::outbox_debt_state::{GuardResolution, RetireLink};
use cma_types::nonblank;
use cma_types::operation_keys::{CompensationDebtKind, OutboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_settlement_rules_spec.rs");

/// Observations made in order by the settlement reader on its caller's session.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReferenceSettlementStage<'a, T, E> {
    Phase(OutboxStatus),
    State(Result<(), E>),
    SourceKey(Option<&'a str>),
    SourceRead(Result<Option<T>, E>),
    SourceLinked(Result<bool, E>),
    Resolution(Option<&'a GuardResolution>),
    SuccessfulSuccessor(Option<T>),
    TransferredSuccessor(Result<Option<T>, E>),
    TransferredSourceLinked(Result<bool, E>),
    NeverReservedKind(CompensationDebtKind),
    NeverReservedMint(Option<Option<&'a str>>),
    NeverReservedPrepared(Option<T>, Option<&'a RetireLink>),
    NeverReservedLink {
        original_fence: u64,
        recorded: (u64, &'a str),
        requested: Option<(u64, &'a str)>,
    },
}

/// The next read, or the exact determination already made from the reached evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReferenceSettlementAction<'a, T, E> {
    Pending,
    Settled,
    ValidateState,
    ReadSourceKey,
    ReadSource(&'a str),
    CheckSource(T),
    ReadFailed(E),
    ReadResolution,
    ReadSuccessfulSuccessor,
    DecodeSuccessfulSuccessor(T),
    DecodeTransferredSuccessor(T),
    ReadNeverReservedPayload(Option<&'a RetireLink>),
    VerifyNeverReservedMint,
    ReadNeverReservedPrepared,
    VerifyNeverReservedLink(&'a RetireLink),
    ReadTransferred(&'a RetireLink, &'a str),
    ReadExternalReceipt,
}

/// Rule — Only a settled row with valid state and any required source link reaches resolution.
/// Preserve its exact follow-up read, and require an unreserved mint and a strictly newer scoped link.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures reference_settlement_rule(stage, action)
))]
pub fn reference_settlement_action<'a, T, E>(
    stage: ReferenceSettlementStage<'a, T, E>,
) -> ReferenceSettlementAction<'a, T, E> {
    use ReferenceSettlementAction as Action;
    use ReferenceSettlementStage as Stage;

    match stage {
        Stage::Phase(OutboxStatus::Settled) => Action::ValidateState,
        Stage::State(Ok(())) => Action::ReadSourceKey,
        Stage::SourceKey(Some(key)) => Action::ReadSource(key),
        Stage::SourceKey(None) | Stage::SourceLinked(Ok(true)) => Action::ReadResolution,
        Stage::SourceRead(Ok(Some(source))) => Action::CheckSource(source),
        Stage::SourceRead(Err(error)) | Stage::TransferredSuccessor(Err(error)) => {
            Action::ReadFailed(error)
        }
        Stage::Resolution(Some(GuardResolution::GuardClearedOnSuccess)) => {
            Action::ReadSuccessfulSuccessor
        }
        Stage::Resolution(Some(GuardResolution::DispatchNeverReserved { retirement })) => {
            Action::ReadNeverReservedPayload(retirement.as_ref())
        }
        Stage::Resolution(Some(GuardResolution::TransferredTo {
            retirement,
            successor_key,
        })) => Action::ReadTransferred(retirement, successor_key.as_str()),
        Stage::Resolution(Some(GuardResolution::RollbackActivated) | None) => {
            Action::ReadExternalReceipt
        }
        Stage::SuccessfulSuccessor(Some(row)) => Action::DecodeSuccessfulSuccessor(row),
        Stage::TransferredSuccessor(Ok(Some(row))) => Action::DecodeTransferredSuccessor(row),
        Stage::TransferredSourceLinked(Ok(true)) => Action::ReadExternalReceipt,
        Stage::NeverReservedKind(CompensationDebtKind::CredentialRevoke) => {
            Action::VerifyNeverReservedMint
        }
        Stage::NeverReservedMint(Some(Some(_))) => Action::ReadNeverReservedPrepared,
        Stage::NeverReservedPrepared(None, Some(link)) => Action::VerifyNeverReservedLink(link),
        Stage::NeverReservedPrepared(None, None) => Action::Settled,
        Stage::NeverReservedLink {
            original_fence,
            recorded,
            requested,
        } if recorded.0 > original_fence
            && nonblank(recorded.1)
            && is_control_free(recorded.1.as_bytes())
            && match requested {
                Some(link) => recorded.0 == link.0 && recorded.1 == link.1,
                None => true,
            } =>
        {
            Action::Settled
        }
        _ => Action::Pending,
    }
}

/// An outbox resource retains its kind even when its ID text is shared.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SettlementResource<'a> {
    Sandbox(&'a str),
    Workspace(&'a str),
    Agent(&'a str),
}

/// Rule — Only a Sandbox's one-field payload may name its exact original issuance key.
#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures outbox_mint_guard_rule(resource, fields, observed, expected, key)
))]
pub fn outbox_mint_guard_key<'a, E>(
    resource: SettlementResource<'_>,
    fields: usize,
    observed: Result<&'a str, E>,
    expected: &str,
) -> Option<&'a str> {
    if !matches!(resource, SettlementResource::Sandbox(_)) || fields != 1 {
        return None;
    }
    match observed {
        Ok(key) if key == expected => Some(key),
        _ => None,
    }
}

/// Original authority of a decoded successor or the retirement asking for that successor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SettlementAuthority<'a> {
    pub resource: SettlementResource<'a>,
    pub op_id: &'a str,
    pub fence: u64,
    pub owner_id: &'a str,
    pub sandbox_id: &'a str,
}

/// Rule — The destination must have the exact recorded link. A scoped caller also
/// requires the same numbered operation, resource, owner and Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures transferred_debt_authority_rule(destination, recorded, requested, valid)
))]
pub fn transferred_debt_authority(
    destination: Option<SettlementAuthority<'_>>,
    recorded: &RetireLink,
    requested: Option<SettlementAuthority<'_>>,
) -> bool {
    let Some(destination) = destination else {
        return false;
    };
    if destination.fence != recorded.fence || destination.op_id != recorded.op_id.as_str() {
        return false;
    }
    match requested {
        None => true,
        Some(scope) => {
            let same_resource = match (scope.resource, destination.resource) {
                (SettlementResource::Sandbox(left), SettlementResource::Sandbox(right))
                | (SettlementResource::Workspace(left), SettlementResource::Workspace(right))
                | (SettlementResource::Agent(left), SettlementResource::Agent(right)) => {
                    left == right
                }
                _ => false,
            };
            scope.fence == destination.fence
                && scope.op_id == destination.op_id
                && same_resource
                && scope.owner_id == destination.owner_id
                && scope.sandbox_id == destination.sandbox_id
        }
    }
}

/// Either the actual cursor read or the checked result of the row it returned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PoolDebtCursorObservation<T, E> {
    Next(Result<Option<T>, E>),
    Checked(Result<bool, E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PoolDebtCursorAction<T, E> {
    Check(T),
    ReadNext,
    Pending,
    Clear,
    Refused(E),
}

/// Rule — Check each returned row in order. Advance only after it is settled; only
/// cursor exhaustion clears the gate. Preserve the first read or settlement error.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures retirement_pool_debt_cursor_rule(observed, action)
))]
pub fn retirement_pool_debt_cursor<T, E>(
    observed: PoolDebtCursorObservation<T, E>,
) -> PoolDebtCursorAction<T, E> {
    use PoolDebtCursorAction as Action;
    use PoolDebtCursorObservation as Observed;

    match observed {
        Observed::Next(Ok(Some(row))) => Action::Check(row),
        Observed::Next(Ok(None)) => Action::Clear,
        Observed::Checked(Ok(true)) => Action::ReadNext,
        Observed::Checked(Ok(false)) => Action::Pending,
        Observed::Next(Err(error)) | Observed::Checked(Err(error)) => Action::Refused(error),
    }
}
