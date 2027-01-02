//! Route a stored compensation debt through its original settlement evidence.

use crate::outbox_debt_state::{GuardResolution, RetireLink};
use cma_types::operation_keys::{CompensationDebtKind, OutboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_settlement_rules_spec.rs");

/// Observations made in order by the settlement reader on its caller's session.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReferenceSettlementStage<'a, T> {
    Phase(OutboxStatus),
    StateValid(bool),
    SourceKey(Option<&'a str>),
    SourceLinked(Option<bool>),
    Resolution(Option<&'a GuardResolution>),
    SuccessfulSuccessor(Option<T>),
    TransferredSuccessor(Option<T>),
    TransferredSourceLinked(bool),
    NeverReservedKind(CompensationDebtKind),
    NeverReservedMint(bool),
    NeverReservedPrepared(bool, Option<&'a RetireLink>),
    NeverReservedLink {
        original_fence: u64,
        recorded: &'a RetireLink,
        operation_valid: bool,
        requested: Option<&'a RetireLink>,
    },
}

/// The next read, or the exact determination already made from the reached evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReferenceSettlementAction<'a, T> {
    Pending,
    Settled,
    ValidateState,
    ReadSourceKey,
    ReadSource(&'a str),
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
pub fn reference_settlement_action<'a, T>(
    stage: ReferenceSettlementStage<'a, T>,
) -> ReferenceSettlementAction<'a, T> {
    use ReferenceSettlementAction as Action;
    use ReferenceSettlementStage as Stage;

    match stage {
        Stage::Phase(OutboxStatus::Settled) => Action::ValidateState,
        Stage::StateValid(true) => Action::ReadSourceKey,
        Stage::SourceKey(Some(key)) => Action::ReadSource(key),
        Stage::SourceKey(None) | Stage::SourceLinked(Some(true)) => Action::ReadResolution,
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
        Stage::TransferredSuccessor(Some(row)) => Action::DecodeTransferredSuccessor(row),
        Stage::TransferredSourceLinked(true) => Action::ReadExternalReceipt,
        Stage::NeverReservedKind(CompensationDebtKind::CredentialRevoke) => {
            Action::VerifyNeverReservedMint
        }
        Stage::NeverReservedMint(true) => Action::ReadNeverReservedPrepared,
        Stage::NeverReservedPrepared(false, Some(link)) => Action::VerifyNeverReservedLink(link),
        Stage::NeverReservedPrepared(false, None) => Action::Settled,
        Stage::NeverReservedLink {
            original_fence,
            recorded,
            operation_valid,
            requested,
        } if recorded.fence > original_fence
            && operation_valid
            && match requested {
                Some(link) => {
                    recorded.fence == link.fence && recorded.op_id.as_str() == link.op_id.as_str()
                }
                None => true,
            } =>
        {
            Action::Settled
        }
        _ => Action::Pending,
    }
}

/// Original authority of a decoded successor or the retirement asking for that successor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SettlementAuthority<'a> {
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
    requested: Option<(SettlementAuthority<'_>, bool)>,
) -> bool {
    let Some(destination) = destination else {
        return false;
    };
    if destination.fence != recorded.fence || destination.op_id != recorded.op_id.as_str() {
        return false;
    }
    match requested {
        None => true,
        Some((scope, same_resource)) => {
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
