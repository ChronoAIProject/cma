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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentBodyIntake<T, E, C, S> {
    DecodeSucceeded(T),
    RefuseDecode(E),
    CheckStanding(E, C, S),
}

/// Before returning a decoder refusal, recheck opening standing when both inputs exist.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_body_intake_rule(body, caller, service, result)))]
pub fn agent_body_intake<T, E, C, S>(
    body: Result<T, E>,
    caller: Option<C>,
    service: Option<S>,
) -> AgentBodyIntake<T, E, C, S> {
    match body {
        Ok(body) => AgentBodyIntake::DecodeSucceeded(body),
        Err(error) => match (caller, service) {
            (Some(caller), Some(service)) => AgentBodyIntake::CheckStanding(error, caller, service),
            _ => AgentBodyIntake::RefuseDecode(error),
        },
    }
}

/// The immutable admission response has a queued body only for Message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_accepted_body_rule(message, result)))]
pub fn agent_accepted_body(message: bool) -> Option<bool> {
    if message {
        Some(true)
    } else {
        None
    }
}

/// Error tags used to decide whether a folded reservation was attempted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FoldedRefusalKind {
    Authority,
    Input,
    ModelMismatch,
    Other,
}

/// An explicit fallback wins before the reservation-attempt flag is read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_folded_read_reservation_rule(kind, fallback_reported, result)))]
pub fn agent_folded_read_reservation(kind: FoldedRefusalKind, fallback_reported: bool) -> bool {
    !fallback_reported
        && matches!(
            kind,
            FoldedRefusalKind::Authority
                | FoldedRefusalKind::Input
                | FoldedRefusalKind::ModelMismatch
        )
}

/// Observations of one folded admission attempt after the service returns.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FoldedAdmission<E> {
    Succeeded {
        sealed: bool,
    },
    Failed {
        error: E,
        fallback_reported: bool,
        reservation_attempted: Option<bool>,
    },
}

/// Report only a sealed success, otherwise follow the observed fallback or refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_folded_reply_rule(reply, observed, result)))]
pub fn agent_folded_reply<R, E>(reply: R, observed: FoldedAdmission<E>) -> Result<Option<R>, E> {
    match observed {
        FoldedAdmission::Succeeded { sealed: true } => Ok(Some(reply)),
        FoldedAdmission::Succeeded { sealed: false } => Ok(None),
        FoldedAdmission::Failed {
            fallback_reported: true,
            ..
        }
        | FoldedAdmission::Failed {
            reservation_attempted: Some(false),
            ..
        } => Ok(None),
        FoldedAdmission::Failed { error, .. } => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentCompletion<R, O, E> {
    LeaveRecoverable(E),
    AlreadySealed(R),
    RecordEncoded(R, O),
    RecordAcknowledgement,
}

/// Keep the original admission failure or select exactly one receipt action.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_completion_rule(admission, encoded, result)))]
pub fn agent_completion<R, O, E>(
    admission: Result<(), E>,
    encoded: Option<(R, O, bool)>,
) -> AgentCompletion<R, O, E> {
    match admission {
        Err(error) => AgentCompletion::LeaveRecoverable(error),
        Ok(()) => match encoded {
            Some((reply, _, true)) => AgentCompletion::AlreadySealed(reply),
            Some((reply, outcome, false)) => AgentCompletion::RecordEncoded(reply, outcome),
            None => AgentCompletion::RecordAcknowledgement,
        },
    }
}

/// The service's three successful direct-admission outcomes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DirectAdmissionOutcome {
    Committed,
    AccountDeletionInProgress,
    Fallback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DirectAdmissionReply<R, E> {
    Acknowledge(R),
    AccountDeletionInProgress,
    Fallback,
    CheckStanding(E),
}

/// Only a committed direct attempt returns the prepared acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_direct_reply_rule(reply, admission, result)))]
pub fn agent_direct_reply<R, E>(
    reply: R,
    admission: Result<DirectAdmissionOutcome, E>,
) -> DirectAdmissionReply<R, E> {
    match admission {
        Ok(DirectAdmissionOutcome::Committed) => DirectAdmissionReply::Acknowledge(reply),
        Ok(DirectAdmissionOutcome::AccountDeletionInProgress) => {
            DirectAdmissionReply::AccountDeletionInProgress
        }
        Ok(DirectAdmissionOutcome::Fallback) => DirectAdmissionReply::Fallback,
        Err(error) => DirectAdmissionReply::CheckStanding(error),
    }
}

/// A current standing refusal takes precedence over the original admission error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_direct_refusal_rule(admission, standing, result)))]
pub fn agent_direct_refusal<E>(admission: E, standing: Result<(), E>) -> E {
    match standing {
        Ok(()) => admission,
        Err(error) => error,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FencedAdmissionReply<E> {
    Acknowledge,
    ReturnFence(IdempotencyProblem),
    RefuseLookup(E),
}

/// A fenced command can be acknowledged only when the authorized lookup finds it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_fenced_reply_rule(fence, lookup, result)))]
pub fn agent_fenced_reply<R, E>(
    fence: IdempotencyProblem,
    lookup: Result<Option<R>, E>,
) -> FencedAdmissionReply<E> {
    match lookup {
        Ok(Some(_)) => FencedAdmissionReply::Acknowledge,
        Ok(None) => FencedAdmissionReply::ReturnFence(fence),
        Err(error) => FencedAdmissionReply::RefuseLookup(error),
    }
}

/// Bind a usable command digest to the original claim and encoded receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_outer_completion_rule(claim, outcome, digest, result)))]
pub fn agent_outer_completion<'a, C, O, D, E>(
    claim: &'a C,
    outcome: &'a O,
    digest: Result<D, E>,
) -> Option<(&'a C, &'a O, D)> {
    match digest {
        Ok(digest) => Some((claim, outcome, digest)),
        Err(_) => None,
    }
}
