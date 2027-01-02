//! Validation decisions over the actual fields of retained Agent model records.

use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_model_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct AgentWorktreeLineage<'a> {
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// Rule — Every Worktree lineage coordinate must match the one recorded on the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_worktree_lineage_result(agent, worktree, result)))]
pub fn agent_worktree_lineage(
    agent: AgentWorktreeLineage<'_>,
    worktree: AgentWorktreeLineage<'_>,
) -> bool {
    agent.worktree == worktree.worktree
        && agent.workspace == worktree.workspace
        && agent.sandbox == worktree.sandbox
        && agent.owner == worktree.owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentPrerequisite {
    WorktreeNotReady,
    WorktreeNotAssigned,
    Revision,
    ReadConversation,
}

/// Rule — Check Worktree readiness, its exact assignment, then the Agent revision and fence.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures agent_prerequisite_result(status, assigned, agent, revision, next_fence, action)))]
pub fn agent_prerequisite(
    status: WorktreeStatus,
    assigned: Option<&str>,
    agent: &str,
    revision: u64,
    next_fence: u64,
) -> AgentPrerequisite {
    if !matches!(status, WorktreeStatus::Ready) {
        AgentPrerequisite::WorktreeNotReady
    } else if !matches!(assigned, Some(owner) if owner == agent) {
        AgentPrerequisite::WorktreeNotAssigned
    } else if revision == 0 || next_fence == 0 {
        AgentPrerequisite::Revision
    } else {
        AgentPrerequisite::ReadConversation
    }
}

/// Rule — Require both conversation identity fields together and require them for an Agent that has had a live conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_conversation_identity_result(status, ready_at, conversation, generation, valid)))]
pub fn agent_conversation_identity(
    status: AgentStatus,
    ready_at: Option<&str>,
    conversation: Option<&str>,
    generation: Option<u64>,
) -> bool {
    match (conversation, generation) {
        (Some(id), Some(generation)) => {
            nonblank(id) && id.as_bytes().len() <= 512 && generation > 0
        }
        (None, None) => match status {
            AgentStatus::Ready
            | AgentStatus::Working
            | AgentStatus::WaitingApproval
            | AgentStatus::Paused => false,
            AgentStatus::Stopped | AgentStatus::Deleted => ready_at.is_none(),
            AgentStatus::Starting
            | AgentStatus::Stopping
            | AgentStatus::Restarting
            | AgentStatus::Deleting
            | AgentStatus::Failed => true,
        },
        _ => false,
    }
}

/// Rule — Check the queue bound, then validate each reached record before comparing its original sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires agent_queue_answers(messages, limit, observe),
    ensures agent_queue_result(messages, limit, observe, accepted),
))]
pub fn agent_validation_queue<'a, M, F>(messages: &'a [M], limit: usize, observe: F) -> bool
where
    F: Fn(&'a M) -> Option<u64>,
{
    if messages.len() > limit {
        return false;
    }
    let mut index = 0;
    let mut previous = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= messages.len(),
        messages.len() <= limit,
        agent_queue_answers(messages, limit, observe),
        agent_queue_prefix(messages, observe, index as int),
        (previous is None) <==> index == 0,
        previous matches Some(sequence) ==> {
            &&& observe.ensures((&messages@[index as int - 1],), Some(sequence))
            &&& agent_queue_observation_has_one_answer(messages, observe, index as int - 1)
        },
        decreases messages.len() - index
    ))]
    while index < messages.len() {
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(observe.requires((&messages@[index as int],)));
            assert(agent_queue_observation_has_one_answer(messages, observe, index as int));
        }
        let sequence = observe(&messages[index]);
        #[cfg(verus_keep_ghost)]
        proof! {
            assert(observe.ensures((&messages@[index as int],), sequence));
        }
        match sequence {
            Some(sequence) if !matches!(previous, Some(earlier) if earlier >= sequence) => {
                #[cfg(verus_keep_ghost)]
                proof! {
                    let position = index as int;
                    assert(observe.ensures((&messages@[position],), Some(sequence)));
                    if position > 0 {
                        let earlier = previous.unwrap();
                        assert(earlier < sequence);
                        assert(observe.ensures((&messages@[position - 1],), Some(earlier)));
                        assert(exists |before: u64| before < sequence
                            && #[trigger] observe.ensures((&messages@[position - 1],), Some(before)));
                    }
                    assert(queue_ordered_through(messages, observe, position, sequence));
                    assert(agent_queue_row(messages, observe, position));
                }
                previous = Some(sequence);
            }
            _ => {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(!agent_queue_row(messages, observe, index as int)) by {
                        if agent_queue_row(messages, observe, index as int) {
                            let current = choose |n: u64| queue_ordered_through(messages, observe, index as int, n);
                            assert(observe.ensures((&messages@[index as int],), Some(current)));
                            assert(sequence == Some(current));
                            if let Some(earlier) = previous {
                                let before = choose |n: u64| n < current
                                    && observe.ensures((&messages@[index as int - 1],), Some(n));
                                let position = index as int - 1;
                                assert(agent_queue_observation_has_one_answer(messages, observe, position));
                                assert(observe.ensures((&messages@[position],), Some(earlier)));
                                assert(observe.ensures((&messages@[position],), Some(before)));
                                assert(Some(earlier) == Some(before));
                            }
                            assert(false);
                        }
                    }
                    assert(!agent_queue_prefix(messages, observe, messages.len() as int));
                }
                return false;
            }
        }
        index += 1;
    }
    true
}

/// Rule — A present active turn is positive and never belongs to a Ready Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_active_turn_result(status, turn, valid)))]
pub fn agent_active_turn(status: AgentStatus, turn: Option<u64>) -> bool {
    match turn {
        None => true,
        Some(turn) => turn > 0 && !matches!(status, AgentStatus::Ready),
    }
}

/// Rule — Only a validated operation at or behind the original log cursor fits the conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures agent_operation_position_result(sequence, last_seq, valid)))]
pub fn agent_operation_position(sequence: u64, last_seq: u64) -> bool {
    sequence <= last_seq
}

/// Rule — A Worktree without its original base may be admitted only before any runtime effects.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires agent_bootstrap_observation_ready(base_commit, no_runtime_effects),
    ensures agent_bootstrap_result(base_commit, no_runtime_effects, accepted),
))]
pub fn agent_bootstrap_allows(
    base_commit: &str,
    no_runtime_effects: impl FnOnce() -> bool,
) -> bool {
    !base_commit.as_bytes().is_empty() || no_runtime_effects()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentAdmissionHeader<'a> {
    pub status: AgentStatus,
    pub id: &'a str,
    pub revision: u64,
    pub key: &'a str,
    pub fingerprint: &'a str,
    pub conversation_supported: bool,
    pub failure_present: bool,
    pub conversation: Option<&'a str>,
    pub generation: Option<u64>,
    pub last_seq: u64,
    pub active_turn: Option<u64>,
    pub timeout_present: bool,
    pub settings_present: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentAdmissionTail {
    pub guidance_revision: u64,
    pub observations_empty: bool,
    pub operation_present: bool,
    pub queue_len: usize,
    pub next_fence: u64,
    pub skills_resolved: bool,
    pub recovery_len: usize,
}

/// Rule — Only a new Starting Agent on its own Creating Worktree can reach preference admission.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures agent_admission_header_result(worktree, assignee, agent, accepted)))]
pub fn agent_admission_header(
    worktree: WorktreeStatus,
    assignee: Option<&str>,
    agent: AgentAdmissionHeader<'_>,
) -> bool {
    matches!(worktree, WorktreeStatus::Creating)
        && matches!(assignee, Some(id) if id == agent.id)
        && matches!(agent.status, AgentStatus::Starting)
        && agent.revision == 1
        && nonblank(agent.key)
        && agent.key.as_bytes().len() <= 256
        && cma_runtime_wire::runtime_ledger_maintenance::valid_sha256(agent.fingerprint)
        && agent.conversation_supported
        && !agent.failure_present
        && agent.conversation.is_none()
        && agent.generation.is_none()
        && agent.last_seq == 1
        && agent.active_turn.is_none()
        && !agent.timeout_present
        && !agent.settings_present
}

/// Rule — Once preferences agree, the original Agent must have its unused conversation and work slots.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures agent_admission_tail_result(tail, accepted)))]
pub fn agent_admission_tail(tail: AgentAdmissionTail) -> bool {
    tail.guidance_revision == 0
        && tail.observations_empty
        && !tail.operation_present
        && tail.queue_len == 0
        && tail.next_fence != 0
        && !tail.skills_resolved
        && tail.recovery_len == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentConversationRead {
    Settings,
    Preferences,
    FirstMessage,
    Operation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentConversationShape {
    pub status: AgentStatus,
    pub identity_valid: bool,
    pub turn: Option<u64>,
    pub queue_valid: bool,
}

/// Rule — Keep the original order from settings to the final retained operation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires agent_conversation_reads_ready(shape, read),
    ensures agent_conversation_checks_result(shape, read, valid),
))]
pub fn agent_conversation_checks<F>(shape: AgentConversationShape, read: F) -> bool
where
    F: Fn(AgentConversationRead) -> bool,
{
    use AgentConversationRead::{FirstMessage, Operation, Preferences, Settings};
    if !read(Settings) || !read(Preferences) {
        return false;
    }
    if !shape.identity_valid || !agent_active_turn(shape.status, shape.turn) || !shape.queue_valid {
        return false;
    }
    read(FirstMessage) && read(Operation)
}
