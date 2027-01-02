//! Qualify the early replay of a Revive rollback and its terminal transaction.

use crate::rules::retained_text;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource};
use cma_sandbox_domain::{OpExecPhase, lease::MajorOpKind};

use super::revive_readback_rules::{RetainedReadGuard, retained_read_guard};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_rollback_terminal_spec.rs");

/// The original rollback cause and proof digest as stored in the phase row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReviveRollbackEvidence<'a> {
    pub cause: Option<&'a str>,
    pub proof_sha256: Option<&'a str>,
}

// Rule — The early read can replay only the same rollback cause and proof from the returned phase row.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures revive_rollback_replay_result(expected, observed, outcome)))]
pub fn revive_rollback_replay(expected: ReviveRollbackEvidence<'_>, observed: Option<ReviveRollbackEvidence<'_>>) -> Confirmed<()> {
    let (Some(cause), Some(proof), Some(row)) = (expected.cause, expected.proof_sha256, observed)
    else {
        return Confirmed::Superseded;
    };
    if retained_text(row.cause, cause).is_ok() && retained_text(row.proof_sha256, proof).is_ok() {
        Confirmed::Replayed(())
    } else {
        Confirmed::Superseded
    }
}

/// The earlier fence observation translated from the transaction's guard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReviveRollbackFence {
    Current,
    Stale,
    Superseded,
}

/// The result of the last step before preparing a terminal write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveRollbackObservation<T> {
    Fence(ReviveRollbackFence),
    Phase(Option<T>),
    RestorePin(bool),
    Renewal(Option<u64>),
    UnpausedAgent(Option<T>),
}

/// The next read or the original refusal, determined before its effect is executed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveRollbackAction<T> {
    ReadCurrent,
    Current(T),
    ReadReplay,
    Prepare,
    ReadUnpausedAgent,
    ReadIssuance(u64),
    ReadPausedRoster,
    Conflict,
    Return(Confirmed<()>),
}

// Rule — Only a Revive on its own Sandbox in FencingRollback may construct a rollback transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(start =>
    ensures revive_rollback_start_result(resource, kind, phase, start)
))]
pub fn revive_rollback_start(
    resource: &OperationResource,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> bool {
    matches!(
        retained_read_guard(resource, kind, MajorOpKind::ReviveSandbox, phase),
        RetainedReadGuard::PhaseOnly
    )
}

// Rule — Follow the exact fence, current row, restore pin, issuance and Agent checks in order.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures revive_rollback_action_result(observed, action)))]
pub fn revive_rollback_action<T>(
    observed: ReviveRollbackObservation<T>,
) -> ReviveRollbackAction<T> {
    use ReviveRollbackAction as Action;
    use ReviveRollbackObservation as Seen;

    match observed {
        Seen::Fence(ReviveRollbackFence::Current) => Action::ReadCurrent,
        Seen::Fence(ReviveRollbackFence::Stale) => Action::Return(Confirmed::StaleFence),
        Seen::Fence(ReviveRollbackFence::Superseded) => Action::Return(Confirmed::Superseded),
        Seen::Phase(Some(row)) => Action::Current(row),
        Seen::Phase(None) => Action::ReadReplay,
        Seen::RestorePin(true) => Action::Return(Confirmed::Superseded),
        Seen::RestorePin(false) => Action::Prepare,
        Seen::Renewal(Some(generation)) => Action::ReadIssuance(generation),
        Seen::Renewal(None) => Action::ReadUnpausedAgent,
        Seen::UnpausedAgent(Some(_)) => Action::Conflict,
        Seen::UnpausedAgent(None) => Action::ReadPausedRoster,
    }
}

/// The credential disposition read from the original rollback issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveIssuanceDisposition {
    NoDispatch,
    Accepted {
        provider_identity: String,
        provider_key_id: String,
    },
    Unknown {
        mint_op_id: String,
        provider_identity: String,
        request_digest: String,
    },
}

/// The exact existing key or mint that must be revoked.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ReviveRollbackRevocation {
    Key {
        provider_identity: String,
        provider_key_id: String,
    },
    Mint {
        mint_op_id: String,
        provider_identity: String,
        request_digest: String,
    },
}

// Rule — Advance the generation only when its actual issuance yields a revocation target.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures revive_rollback_revocation_result(generation, issuance, target)))]
pub fn revive_rollback_revocation(generation: u64, issuance: ReviveIssuanceDisposition) -> Option<(u64, ReviveRollbackRevocation)> {
    match issuance {
        ReviveIssuanceDisposition::NoDispatch => None,
        ReviveIssuanceDisposition::Accepted {
            provider_identity,
            provider_key_id,
        } => Some((
            generation,
            ReviveRollbackRevocation::Key {
                provider_identity,
                provider_key_id,
            },
        )),
        ReviveIssuanceDisposition::Unknown {
            mint_op_id,
            provider_identity,
            request_digest,
        } => Some((
            generation,
            ReviveRollbackRevocation::Mint {
                mint_op_id,
                provider_identity,
                request_digest,
            },
        )),
    }
}

/// Every companion write of an applied terminal rollback, in execution order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReviveRollbackCompanion<'a, D, A, E> {
    Revoke(D),
    SettleTrigger,
    SettleAgent(&'a A),
    RecordUsage,
    AppendEvent(E),
}

// Rule — Only an applied terminal write starts its ordered companions. Keep every Agent, then usage and the event.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures revive_rollback_companions_result(outcome, target, agents, event, plan)))]
pub fn revive_rollback_companions<'a, D, A, E>(outcome: Confirmed<()>, target: Option<D>, agents: &'a [A], event: E) -> Result<Vec<ReviveRollbackCompanion<'a, D, A, E>>, Confirmed<()>> {
    if !matches!(outcome, Confirmed::Applied(())) {
        return Err(outcome);
    }

    let mut plan = Vec::new();
    let first_agent = if let Some(target) = target {
        plan.push(ReviveRollbackCompanion::Revoke(target));
        2
    } else {
        1
    };
    plan.push(ReviveRollbackCompanion::SettleTrigger);

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        outcome is Applied,
        first_agent == revive_rollback_first_agent(target),
        index <= agents.len(),
        plan@.len() == first_agent as int + index as int,
        revive_rollback_companion_prefix(target, agents, plan@, index as int),
        decreases agents.len() - index
    ))]
    while index < agents.len() {
        plan.push(ReviveRollbackCompanion::SettleAgent(&agents[index]));
        index += 1;
    }
    plan.push(ReviveRollbackCompanion::RecordUsage);
    plan.push(ReviveRollbackCompanion::AppendEvent(event));
    Ok(plan)
}
