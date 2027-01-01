//! Authority and exact command updates for a displayed reconciliation retry.

use super::super::reconciliation_reason::Reason;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_retry_eligible_result(parked, terminal, result)))]
pub fn park_retry_eligible(parked: bool, terminal: bool) -> bool {
    parked && !terminal
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParkRetryEvidence<'a, C, D, A> {
    pub marker: &'a str,
    pub command: &'a C,
    pub command_revision: u64,
    pub dispatch: &'a D,
    pub agent: &'a A,
    pub agent_revision: u64,
    pub runtime_generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_retry_identity_result(&evidence, result)))]
pub fn park_retry_identity<C, D, A>(
    evidence: ParkRetryEvidence<'_, C, D, A>,
) -> (&str, &C, u64, &D, &A, u64, Option<u64>) {
    (
        evidence.marker,
        evidence.command,
        evidence.command_revision,
        evidence.dispatch,
        evidence.agent,
        evidence.agent_revision,
        evidence.runtime_generation,
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParkRetryUpdate {
    RetainRecheck(Reason),
    RemoveMarker,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParkRetryAction<'a, D> {
    ShowToken(&'a str),
    Refuse,
    Requeue {
        effects: [ParkRetryEffect<'a, D>; 2],
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParkRetryEffect<'a, D> {
    FenceAgent(&'a D),
    UpdateCommand { row: &'a D, update: ParkRetryUpdate },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_retry_action_result(token, submitted, agent, command, recheck, &result)))]
pub fn park_retry_action<'a, D>(
    token: &'a str,
    submitted: Option<&str>,
    agent: &'a D,
    command: &'a D,
    recheck: Option<Reason>,
) -> ParkRetryAction<'a, D> {
    let Some(submitted) = submitted else {
        return ParkRetryAction::ShowToken(token);
    };
    if submitted != token {
        return ParkRetryAction::Refuse;
    }
    let update = match recheck {
        Some(reason) => ParkRetryUpdate::RetainRecheck(reason),
        None => ParkRetryUpdate::RemoveMarker,
    };
    ParkRetryAction::Requeue {
        effects: [
            ParkRetryEffect::FenceAgent(agent),
            ParkRetryEffect::UpdateCommand {
                row: command,
                update,
            },
        ],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ParkRetryRead<'a, R> {
    Missing,
    Display(&'a R),
    Unchanged,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures park_retry_read_result(submitted, receipt, &result)))]
pub fn park_retry_without_authority<'a, R>(
    submitted: Option<&str>,
    receipt: Option<&'a R>,
) -> ParkRetryRead<'a, R> {
    match (submitted, receipt) {
        (Some(_), _) => ParkRetryRead::Unchanged,
        (None, Some(receipt)) => ParkRetryRead::Display(receipt),
        (None, None) => ParkRetryRead::Missing,
    }
}

/// An eligible park also needs the valid retained cancellation of its row, which is read only after the park.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires park_retry_asks(parked, terminal) ==> cancellation.requires(()) && single_cancellation_answer(cancellation),
    ensures park_retry_admitted_result(parked, terminal, cancellation, result)
))]
pub fn park_retry_admitted<E, C: FnOnce() -> Result<(), E>>(
    parked: bool,
    terminal: bool,
    cancellation: C,
) -> bool {
    park_retry_eligible(parked, terminal) && cancellation().is_ok()
}
