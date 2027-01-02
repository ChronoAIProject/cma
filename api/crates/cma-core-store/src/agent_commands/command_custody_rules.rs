//! Decide who may claim, reserve or reconcile a stored Agent command.

use cma_conversation_types::sandbox::{
    agent_io::{AgentResponseStatus, AgentSourceKind},
    AgentOperationKind,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_custody_rules_spec.rs");

/// The guard of a reservation and the launch authority that its commands carry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LaunchReservation {
    /// The reservation is guarded by the admission of a launch.
    pub launch_guard: bool,
    /// The reservation is guarded as a control of a target.
    pub control_guard: bool,
    /// The control targets a queued command.
    pub queued_target: bool,
    /// Whether the replacement carries launch authority, if there is a replacement.
    pub replacement: Option<bool>,
    /// The requested command carries launch authority.
    pub requested: bool,
    /// The requested command is an Interrupt.
    pub interrupt: bool,
}

// Rule — An Interrupt is claimed only while it is the unexpired command that the worker saw. Only then is its lane asked, and the lane's answer stands.
#[cfg_attr(verus_keep_ghost, verus_spec(claimed =>
    requires claim.requires(()),
        forall |one: Result<bool, E>, two: Result<bool, E>| #[trigger] claim.ensures((), one)
            && #[trigger] claim.ensures((), two) ==> one == two,
    ensures interrupt_claim_rule(same_command, interrupt, expired, claim, claimed),
))]
pub fn interrupt_claimed<E, F: FnOnce() -> Result<bool, E>>(
    same_command: bool,
    interrupt: bool,
    expired: bool,
    claim: F,
) -> Result<bool, E> {
    if !same_command || !interrupt || expired {
        return Ok(false);
    }
    claim()
}

// Rule — A command with launch authority is reserved only through the guard of its launch, or as the Interrupt of a running turn without a replacement. That guard admits nothing else, and a replacement never carries the authority.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures launch_reservation_rule(reservation, admitted)))]
pub fn launch_reservation_admitted(reservation: LaunchReservation) -> bool {
    let stop = reservation.control_guard
        && reservation.replacement.is_none()
        && !reservation.queued_target
        && reservation.interrupt;
    reservation.launch_guard == (reservation.requested && !stop)
        && !matches!(reservation.replacement, Some(true))
}

// Rule — A stored command is left alone when it was never dispatched, when it has ended, or while it is parked for another reason than an unchecked predecessor. The park is read only for a dispatched command that has not ended.
#[cfg_attr(verus_keep_ghost, verus_spec(unchanged =>
    requires parked.requires(()), unchecked.requires(()),
        single_park_answer(parked),
        single_park_answer(unchecked),
    ensures reconciliation_unchanged_rule(dispatched, ended, parked, unchecked, unchanged),
))]
pub fn reconciliation_unchanged<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    dispatched: bool,
    ended: bool,
    parked: F,
    unchecked: G,
) -> bool {
    !dispatched || ended || (parked() && !unchecked())
}

// Rule — An ordinary person-owned API or page Interrupt can bind only the running turn of the current Runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures plain_interrupt_target_rule(kind, source, person_owned, turn, generation, target)))]
pub fn plain_interrupt_target(
    kind: AgentOperationKind,
    source: AgentSourceKind,
    person_owned: bool,
    turn: Option<u64>,
    generation: Option<u64>,
) -> Option<(u64, u64)> {
    if !matches!(kind, AgentOperationKind::Interrupt)
        || !person_owned
        || !matches!(
            source,
            AgentSourceKind::UserInterface | AgentSourceKind::Api
        )
    {
        return None;
    }
    match (turn, generation) {
        (Some(turn), Some(generation)) if turn > 0 && generation > 0 => Some((turn, generation)),
        _ => None,
    }
}

// Rule — Bind only a nonterminal ordinary response of the exact running turn and generation, with its original response identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures plain_interrupt_response_rule(target, source_kind, status, guild_launch, response_id, dispatch, bound)))]
pub fn plain_interrupt_response<Id: Copy>(
    target: (u64, u64),
    source_kind: AgentOperationKind,
    status: AgentResponseStatus,
    guild_launch: bool,
    response_id: Option<Id>,
    dispatch: Option<(u64, u64)>,
) -> Option<Id> {
    let current = match dispatch {
        Some((turn, generation)) => turn == target.0 && generation == target.1,
        None => false,
    };
    if matches!(source_kind, AgentOperationKind::SendMessage)
        && matches!(
            status,
            AgentResponseStatus::Queued
                | AgentResponseStatus::InProgress
                | AgentResponseStatus::WaitingAction
        )
        && !guild_launch
        && current
    {
        response_id
    } else {
        None
    }
}

// Rule — A retained cancel can dispatch only on its recorded Runtime generation. An ordinary command without that sidecar keeps its existing route.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures interrupt_generation_rule(retained, current, matches)))]
pub fn interrupt_generation_matches(retained: Option<u64>, current: Option<u64>) -> bool {
    match retained {
        None => true,
        Some(generation) => current == Some(generation),
    }
}
