//! Match a committed credit Interrupt to the command and its current policy.

use cma_types::{resource_access::ResourceOwner, SubjectId};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credit_interrupt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InterruptCommand<'a> {
    pub id: &'a str,
    pub agent: &'a str,
    pub turn: Option<u64>,
    pub owner: &'a ResourceOwner,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InterruptReservation<'a> {
    pub command: &'a str,
    pub agent: &'a str,
    pub turn: u64,
    pub payer: &'a SubjectId,
    pub policy_revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InterruptPolicy<'a> {
    pub owner: &'a ResourceOwner,
    pub revision: u64,
}

// Rule — Credit execution requires the original command, Agent and turn and a current policy for the same person at the reserved revision.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_interrupt_admission(command, reservation, policy, accepted)))]
pub fn credit_interrupt_admission_matches(
    command: InterruptCommand<'_>,
    reservation: InterruptReservation<'_>,
    policy: InterruptPolicy<'_>,
) -> bool {
    command.id == reservation.command
        && command.agent == reservation.agent
        && command.turn == Some(reservation.turn)
        && crate::rules::matches_personal_owner(reservation.payer, command.owner)
        && crate::rules::matches_personal_owner(reservation.payer, policy.owner)
        && policy.revision == reservation.policy_revision
}

// Rule — An Interrupt has a live queue window only when both timestamps are parsed and the observed time precedes the original deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures credit_interrupt_queue_window(now, deadline, live)))]
pub fn credit_interrupt_queue_open(now: Option<u64>, deadline: Option<u64>) -> bool {
    matches!((now, deadline), (Some(now), Some(deadline)) if now < deadline)
}

use cma_sandbox_domain::owner_pause::{
    credit_interrupt_target_matches, credit_pause_target_matches, CreditInterruptCoordinates,
    CreditInterruptSnapshot, CreditPauseCoordinates, CreditPauseSnapshot,
};

/// Grant a standing lookup to an operator or to the exact owner with own-Sandbox access.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures credit_preflight_permission(caller, owner, control_any, use_own, allowed)
))]
pub fn credit_preflight_allowed(
    caller: &SubjectId,
    owner: &SubjectId,
    control_any: bool,
    use_own: bool,
) -> bool {
    control_any || (crate::rules::same_subject(caller, owner) && use_own)
}

/// Execute the committed Interrupt only for its original command and two current targets.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures credit_interrupt_execution(command, reservation, policy, sandbox, agent, allowed)
))]
pub fn credit_interrupt_execution_matches(
    command: InterruptCommand<'_>,
    reservation: InterruptReservation<'_>,
    policy: InterruptPolicy<'_>,
    sandbox: (CreditPauseCoordinates<'_>, CreditPauseSnapshot<'_>),
    agent: (CreditInterruptCoordinates<'_>, CreditInterruptSnapshot<'_>),
) -> bool {
    credit_interrupt_admission_matches(command, reservation, policy)
        && credit_pause_target_matches(sandbox.0, Some(sandbox.1))
        && credit_interrupt_target_matches(agent.0, agent.1)
}
