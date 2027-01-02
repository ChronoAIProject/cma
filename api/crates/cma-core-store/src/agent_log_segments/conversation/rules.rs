//! Decide what one conversation publication may do with the Agent that it read.
use crate::agent_log_segments::writer_plan::capacity::AppendCapacity;
use crate::agent_log_segments::writer_reconcile::rules::Outcome;
use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Who publishes, with the row `R` that the live recorder has read already.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Source<R> {
    Conversation,
    Checkpoint,
    Live(R),
    StaleTurn,
    TurnPolicy,
}

/// Which checkpoint the publication installs itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstalledCheckpoint {
    /// The stored one is carried on.
    Carried,
    Live,
    Settlement,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourcePlan {
    /// The ordinary writer. Only it orders an interrupt after output that was stored meanwhile.
    pub conversation: bool,
    /// The Agent may be restarting.
    pub during_restart: bool,
    /// The turn timeout must allow the publication.
    pub ordinary: bool,
    pub installs: InstalledCheckpoint,
}

// Rule — Only a checkpoint writes during a restart, only the turn policy may pass its own timeout, and only the live recorder and a settlement install their checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures conversation_source_rule(source, plan)))]
pub fn source_plan<R>(source: &Source<R>) -> SourcePlan {
    SourcePlan {
        conversation: matches!(source, Source::Conversation),
        during_restart: matches!(source, Source::Checkpoint),
        ordinary: !matches!(source, Source::TurnPolicy),
        installs: match source {
            Source::Conversation | Source::Checkpoint => InstalledCheckpoint::Carried,
            Source::Live(_) => InstalledCheckpoint::Live,
            Source::StaleTurn | Source::TurnPolicy => InstalledCheckpoint::Settlement,
        },
    }
}

// Rule — A restarting Agent takes only a publication that may run during a restart.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures conversation_open_rule(during_restart, status, open)))]
pub fn publication_open(during_restart: bool, status: AgentStatus) -> bool {
    during_restart || !matches!(status, AgentStatus::Restarting)
}

// Rule — The segmented writer takes a segmented log and a legacy log with a prepared adoption.
#[cfg_attr(verus_keep_ghost, verus_spec(uses => ensures conversation_writer_rule(segmented, adoption, uses)))]
pub fn uses_segments(segmented: bool, adoption: bool) -> bool {
    segmented || adoption
}

/// What a normal segment said about the refused entries.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityProbe {
    Fits,
    Exceeded,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityAnswer {
    Settle,
    Conflict,
    /// The probe itself failed and reports its own error.
    Failed,
}

// Rule — Only entries that do not fit a fresh normal segment permit a capacity settlement.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures conversation_capacity_rule(probe, answer)))]
pub fn capacity_answer(probe: CapacityProbe) -> CapacityAnswer {
    match probe {
        CapacityProbe::Fits => CapacityAnswer::Conflict,
        CapacityProbe::Exceeded => CapacityAnswer::Settle,
        CapacityProbe::Failed => CapacityAnswer::Failed,
    }
}

// Rule — A settlement and a batch with finished text may use the reserve of the segment.
#[cfg_attr(verus_keep_ghost, verus_spec(capacity => ensures conversation_reserve_rule(settlement, spliced, capacity)))]
pub fn batch_capacity(settlement: bool, spliced: bool) -> AppendCapacity {
    if settlement || spliced {
        AppendCapacity::StopOrFailure
    } else {
        AppendCapacity::Normal
    }
}

// Rule — The batch is another one only when finishing the text added entries.
#[cfg_attr(verus_keep_ghost, verus_spec(spliced => ensures conversation_splice_rule(before, after, spliced)))]
pub fn text_was_finished(before: usize, after: usize) -> bool {
    after > before
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriterFence {
    /// Agents have no owning member here.
    Unowned,
    Conflict,
    Held,
}

// Rule — Where Agents have an owner, a checkpoint is written only under the token of this Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures conversation_owner_rule(owned, token, agent, fence)))]
pub fn writer_fence(owned: bool, token: Option<&str>, agent: &str) -> WriterFence {
    if !owned {
        return WriterFence::Unowned;
    }
    match token {
        Some(token) if token == agent => WriterFence::Held,
        _ => WriterFence::Conflict,
    }
}

// Rule — A stored checkpoint answers a replay only when it is the same update and the caller may replay.
#[cfg_attr(verus_keep_ghost, verus_spec(answers => ensures conversation_replay_rule(allowed, stored, update, answers)))]
pub fn answers_replay(allowed: bool, stored: Option<&str>, update: &str) -> bool {
    match stored {
        Some(stored) => allowed && stored == update,
        None => false,
    }
}

/// What is known about the publication that a replayed checkpoint names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplayFacts<'a, P> {
    pub mutation: bool,
    pub segmented: Option<bool>,
    /// What the exact readback found.
    pub outcome: Option<&'a Outcome<P>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplayProof {
    /// The next fact is still to be read.
    Open,
    Proved,
    Unproved,
}

// Rule — A replayed publication on a segmented log needs its exact receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(proof => ensures conversation_receipt_rule(facts, proof)))]
pub fn replay_proof<P>(facts: &ReplayFacts<'_, P>) -> ReplayProof {
    if !facts.mutation {
        return ReplayProof::Proved;
    }
    match (facts.segmented, facts.outcome) {
        (None, _) | (Some(true), None) => ReplayProof::Open,
        (Some(false), _) | (Some(true), Some(Outcome::Recorded(_))) => ReplayProof::Proved,
        (Some(true), Some(Outcome::Unknown)) => ReplayProof::Unproved,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationRequest<'a, A, L, C, K> {
    pub agent: &'a A,
    pub logs: &'a L,
    pub claim: &'a C,
    pub revision: u64,
    pub last_seq: u64,
    pub generation: u64,
    pub appended_at: &'a str,
    pub capacity: bool,
    pub checkpoint: Option<&'a K>,
}

/// Everything that the publication was asked to store, in the order of its digest.
pub type RequestedFields<'a, A, L, C, K> = (
    &'a A,
    &'a L,
    &'a C,
    u64,
    u64,
    u64,
    &'a str,
    bool,
    Option<&'a K>,
);

// Rule — A publication is named by the revision and the last entry that it expects, and its digest covers every requested field in the stored order.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures publication_request_rule(request, named)))]
pub fn publication_request<'a, A, L, C, K>(
    request: PublicationRequest<'a, A, L, C, K>,
) -> ((u64, u64), RequestedFields<'a, A, L, C, K>) {
    (
        (request.revision, request.last_seq),
        (
            request.agent,
            request.logs,
            request.claim,
            request.revision,
            request.last_seq,
            request.generation,
            request.appended_at,
            request.capacity,
            request.checkpoint,
        ),
    )
}

// Rule — Only an installed owner service receives the original fence token.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_fence_port_rule(installed, token, result)))]
pub fn writer_fence_port<P, T>(installed: Option<P>, token: T) -> Option<(P, T)> {
    match installed {
        Some(port) => Some((port, token)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PassedOutputEffect {
    ConfirmChoice,
    CancelRevisions,
}

// Rule — Retained-choice confirmation precedes cancellation of the passed output revisions.
#[cfg_attr(verus_keep_ghost, verus_spec(effects => ensures passed_output_order_rule(effects@)))]
pub fn passed_output_order() -> [PassedOutputEffect; 2] {
    [
        PassedOutputEffect::ConfirmChoice,
        PassedOutputEffect::CancelRevisions,
    ]
}
