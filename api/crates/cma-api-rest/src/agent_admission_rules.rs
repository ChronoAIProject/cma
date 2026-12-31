//! Receipt and decoder routing for the REST Agent command adapter.

use crate::{
    idempotency_guard::{fresh_guard, IdempotencyGuard},
    IdempotencyProblem,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentReceiptStep<G, R, T, A> {
    Continue(G),
    Return(R),
    Reauthorize(R, T),
    Refence(R, T, A),
}

/// Recheck the original submission before returning its earlier reply.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_receipt_step_rule(observed, submission, authority, result)))]
pub fn agent_receipt_step<S, C, R, T, A>(
    observed: Result<IdempotencyGuard<S, C, R>, R>,
    submission: Option<T>,
    authority: Option<A>,
) -> AgentReceiptStep<IdempotencyGuard<S, C, R>, R, T, A> {
    let response = match fresh_guard(observed) {
        Ok(guard) => return AgentReceiptStep::Continue(guard),
        Err(response) => response,
    };
    match (submission, authority) {
        (None, _) => AgentReceiptStep::Return(response),
        (Some(submission), None) => AgentReceiptStep::Reauthorize(response, submission),
        (Some(submission), Some(authority)) => {
            AgentReceiptStep::Refence(response, submission, authority)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentCommandStep<G, T, E> {
    Execute(G, T),
    ReturnFence(IdempotencyProblem),
    FinishDecodeRefusal(G, E),
}

/// A decoder refusal cannot replace a fenced reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_command_step_rule(guard, decoded, result)))]
pub fn agent_command_step<S, C, R, T, E>(
    guard: IdempotencyGuard<S, C, R>,
    decoded: Result<T, E>,
) -> AgentCommandStep<IdempotencyGuard<S, C, R>, T, E> {
    match (guard, decoded) {
        (guard, Ok(command)) => AgentCommandStep::Execute(guard, command),
        (IdempotencyGuard::Fenced(problem), Err(_)) => AgentCommandStep::ReturnFence(problem),
        (guard, Err(error)) => AgentCommandStep::FinishDecodeRefusal(guard, error),
    }
}

/// Only an acquired replacement of an expired intent requires lookup first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_lookup_before_admit_rule(guard, result)))]
pub fn agent_lookup_before_admit<S, C, R>(guard: &IdempotencyGuard<S, C, R>) -> bool {
    matches!(
        guard,
        IdempotencyGuard::Acquired {
            replaced_expired: true,
            ..
        }
    )
}
