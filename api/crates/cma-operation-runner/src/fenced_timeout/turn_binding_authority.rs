//! Stored binding authority for admitted commands and deferred continuations.

use cma_sandbox_domain::command_parent::{
    binding_command_matches, BindingAdmission, BindingCommandIdentity,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_binding_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingPhase {
    Ready,
    Provisioning,
    Failed,
    Retired,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingCoordinates<'a> {
    pub binding: &'a str,
    pub generation: u64,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BindingAncestry<'a, P, C> {
    pub provider: (&'a P, &'a P),
    pub conversation: (&'a C, &'a C),
    pub phase: BindingPhase,
    pub delivering_credential: bool,
    pub conversation_ready: bool,
    pub parent: BindingCoordinates<'a>,
    pub child: BindingCoordinates<'a>,
}

/// Rule — Compare both full records in order, then the live parent, ready
/// conversation and every coordinate of the retained ancestry.
#[cfg_attr(verus_keep_ghost, verus_spec(current =>
    requires binding_ancestry_answers(&facts, same_provider, same_conversation),
    ensures turn_binding_ancestry_result(&facts, same_provider, same_conversation, current),
))]
pub fn turn_binding_ancestry<'a, P, C, F, G>(
    facts: BindingAncestry<'a, P, C>,
    same_provider: F,
    same_conversation: G,
) -> bool
where
    F: Fn(&'a P, &'a P) -> bool,
    G: Fn(&'a C, &'a C) -> bool,
{
    same_provider(facts.provider.0, facts.provider.1)
        && same_conversation(facts.conversation.0, facts.conversation.1)
        && (matches!(facts.phase, BindingPhase::Ready)
            || matches!(facts.phase, BindingPhase::Provisioning) && facts.delivering_credential)
        && facts.conversation_ready
        && facts.child.binding == facts.parent.binding
        && facts.child.generation == facts.parent.generation
        && facts.child.owner == facts.parent.owner
        && facts.child.sandbox == facts.parent.sandbox
        && facts.child.workspace == facts.parent.workspace
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingCheck<'a, E> {
    Provider(Result<(), E>),
    Conversation(Result<(), E>),
    Current(bool),
    Command(BindingAdmission<'a>, BindingCommandIdentity<'a>, bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingDecision<E> {
    CheckConversation,
    CompareRecords,
    Current,
    Accepted,
    Corrupt(E),
    Conflict,
    Invalid,
}

/// Rule — Preserve the first validation error, refuse stale authority before
/// comparing a command, and distinguish invalid command provenance.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures turn_binding_check_result(check, step)))]
pub fn turn_binding_check<E>(check: BindingCheck<'_, E>) -> BindingDecision<E> {
    use BindingDecision::*;
    match check {
        BindingCheck::Provider(Ok(())) => CheckConversation,
        BindingCheck::Conversation(Ok(())) => CompareRecords,
        BindingCheck::Provider(Err(error)) | BindingCheck::Conversation(Err(error)) => Corrupt(error),
        BindingCheck::Current(true) => Current,
        BindingCheck::Current(false) => Conflict,
        BindingCheck::Command(expected, observed, owner) => {
            if binding_command_matches(expected, observed, owner) {
                Accepted
            } else {
                Invalid
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingSource<'a> {
    Reservation { proof: bool, authority: &'a [u8], external_event: bool },
    Retry(&'a [u8]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingRoute {
    CheckProof,
    Unbound,
    Invalid,
    ReadBinding(usize),
    NoRetry,
}

/// Rule — An explicit proof takes priority. A binding prefix or external
/// event without a proof cannot enter ordinary admission. Only that exact
/// prefix opens a retry lookup, including the original empty suffix case.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures turn_binding_source_result(source, route)))]
pub fn turn_binding_source(source: BindingSource<'_>) -> BindingRoute {
    let prefix = [b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    match source {
        BindingSource::Reservation { proof, authority, external_event } => {
            if proof {
                BindingRoute::CheckProof
            } else if authority.starts_with(&prefix) || external_event {
                BindingRoute::Invalid
            } else {
                BindingRoute::Unbound
            }
        }
        BindingSource::Retry(authority) => {
            if authority.starts_with(&prefix) {
                BindingRoute::ReadBinding(prefix.len())
            } else {
                BindingRoute::NoRetry
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingSlot<'a> {
    pub binding: &'a str,
    pub generation: u64,
    pub agent: &'a str,
}

/// Rule — Select the first conversation in the stored traversal order for
/// the exact binding, its current generation and the command's Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures turn_binding_first_result(request, rows@, selected),
))]
pub fn turn_binding_first(request: BindingSlot<'_>, rows: &[BindingSlot<'_>]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows.len(),
        forall |i: int| 0 <= i < index ==> !binding_slot_matches(request, #[trigger] rows@[i]),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if row.binding == request.binding
            && row.generation == request.generation
            && row.agent == request.agent
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingRead<T, E> {
    Provider(Result<Option<T>, E>),
    Conversation(Result<Option<T>, E>),
    Proof(T, Result<(), E>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BindingReadStep<T, E> {
    ReadConversation(T),
    CheckCommand(T),
    Retry(T),
    NoRetry,
    Error(E),
}

/// Rule — Keep read errors distinct from absence and from a refused command.
/// Only the exact qualified proof may authorize the deferred attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures turn_binding_read_result(read, step)))]
pub fn turn_binding_read<T, E>(read: BindingRead<T, E>) -> BindingReadStep<T, E> {
    use BindingReadStep::*;
    match read {
        BindingRead::Provider(Ok(Some(parent))) => ReadConversation(parent),
        BindingRead::Conversation(Ok(Some(row))) => CheckCommand(row),
        BindingRead::Provider(Ok(None)) | BindingRead::Conversation(Ok(None)) => NoRetry,
        BindingRead::Provider(Err(error)) | BindingRead::Conversation(Err(error)) => Error(error),
        BindingRead::Proof(proof, Ok(())) => Retry(proof),
        BindingRead::Proof(_, Err(_)) => NoRetry,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingFence {
    Proof { supplied: bool },
    ParentWrite(u64),
    Provider { found: bool },
    Conversation { found: bool },
    Input { continuation: bool, proof: bool, external_event: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingFenceStep {
    Skip,
    Lock,
    ReadProvider,
    ReadConversation,
    Validate,
    CheckReset,
    Conflict,
}

/// Rule — Serialize the parent before reading the exact conversation. A
/// continuation bypasses only the fresh input reset check.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures turn_binding_fence_result(fence, step)))]
pub fn turn_binding_fence(fence: BindingFence) -> BindingFenceStep {
    use BindingFenceStep::*;
    match fence {
        BindingFence::Proof { supplied: true } => Lock,
        BindingFence::Proof { supplied: false } => Skip,
        BindingFence::ParentWrite(1) => ReadProvider,
        BindingFence::Provider { found: true } => ReadConversation,
        BindingFence::Conversation { found: true } => Validate,
        BindingFence::ParentWrite(_) | BindingFence::Provider { found: false }
            | BindingFence::Conversation { found: false } => Conflict,
        BindingFence::Input { continuation, proof, external_event } => {
            if !continuation && proof && external_event {
                CheckReset
            } else {
                Skip
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DeferredBinding {
    Observe { deferred: bool, ownership: bool, owner: bool },
    Proof { present: bool },
    ReadFailure { corrupt: bool },
    ParentFence { matched: bool },
    AgentFence(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredBindingStep {
    Skip,
    StaleClaim,
    ReadProof,
    Revoked,
    Retry,
    ParkCorrupt,
    ReturnError,
    FenceOwner,
    Conflict,
    Publish,
}

/// Rule — Only deferred evidence needs an execution owner and a current
/// proof. Park corrupt reads, propagate other failures and require both fences.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures turn_binding_reconcile_result(observation, step)))]
pub fn turn_binding_reconcile(observation: DeferredBinding) -> DeferredBindingStep {
    use DeferredBindingStep::*;
    match observation {
        DeferredBinding::Observe { deferred: false, .. } => Skip,
        DeferredBinding::Observe { ownership: true, owner: false, .. } => StaleClaim,
        DeferredBinding::Observe { .. } => ReadProof,
        DeferredBinding::Proof { present: true } => Retry,
        DeferredBinding::Proof { present: false } => Revoked,
        DeferredBinding::ReadFailure { corrupt: true } => ParkCorrupt,
        DeferredBinding::ReadFailure { corrupt: false } => ReturnError,
        DeferredBinding::ParentFence { matched: true } => FenceOwner,
        DeferredBinding::AgentFence(1) => Publish,
        DeferredBinding::ParentFence { matched: false } | DeferredBinding::AgentFence(_) => Conflict,
    }
}

/// Rule — A provider conversation overrides the original event conversation
/// only when present. Only an undelegated API actor supplies a subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures turn_binding_context_result(event, api, result),
))]
pub fn turn_binding_context<'a>(
    event: Option<(&'a str, Option<&'a str>)>,
    api: Option<(&'a str, Option<&'a str>)>,
) -> (Option<&'a str>, Option<&'a str>) {
    let conversation = match event {
        Some((_, Some(provider))) => Some(provider),
        Some((original, None)) => Some(original),
        None => None,
    };
    let subject = match api {
        Some((subject, None)) => Some(subject),
        _ => None,
    };
    (conversation, subject)
}
