//! Decide whether an Agent record can be admitted, started and kept.

use crate::agent_connection_rules::retained_conversation_is_valid;
use crate::agent_transition::{no_agent_runtime_effects, AgentRuntimeEffects};
use crate::binding::validation::valid_sha256;
use crate::provenance_records::AgentOrigin;
use crate::queued_message::{QueuedAgentMessage, MAX_QUEUED_AGENT_MESSAGES};
use crate::status::{AgentStatus, WorktreeStatus};
use crate::SandboxModelError;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

/// The Worktree, Workspace, Sandbox and owner that a record names.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RecordLineage<'a> {
    pub worktree: &'a str,
    pub workspace: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

/// The Worktree fields that an Agent start depends on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct WorktreeAssignment<'a> {
    pub status: WorktreeStatus,
    pub agent: Option<&'a str>,
    pub base_commit: &'a str,
}

/// The identity and counters of an Agent before its admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct NewAgent<'a> {
    pub id: &'a str,
    pub status: AgentStatus,
    pub revision: u64,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    /// The runtime grants the conversation ability.
    pub can_converse: bool,
    pub last_seq: u64,
    pub guidance_revision: u64,
    pub next_fence: u64,
}

/// Records that only an Agent with a past can have, beside its runtime effects.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct EarlierRecords {
    pub failure: bool,
    pub turn_timeout: bool,
    pub settings: bool,
    pub preferences: bool,
    pub observations: bool,
    pub worktree_recoveries: bool,
}

/// What the stored timeout says about itself.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct TimeoutCheck {
    pub valid: bool,
    /// The timeout names this Agent, its creation key and its creation digest.
    pub same_incarnation: bool,
    pub open: bool,
}

/// The conversation identity and position that an Agent keeps.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct RetainedConversation<'a> {
    pub status: AgentStatus,
    pub previously_ready: bool,
    pub conversation_id: Option<&'a str>,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
    pub last_seq: u64,
}

/// What each stored part says about itself. An absent part is `None`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct StoredParts {
    pub settings: Option<bool>,
    pub preferences: bool,
    pub queued_messages: bool,
    pub first_message: Option<bool>,
    pub operation: Option<bool>,
    pub operation_sequence: Option<u64>,
}

// Rule — An Agent and its Worktree name the same Worktree, Workspace, Sandbox and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_lineage_rule(agent, worktree, result)))]
pub fn matching_lineage(
    agent: RecordLineage<'_>,
    worktree: RecordLineage<'_>,
) -> Result<(), SandboxModelError> {
    if worktree.worktree != agent.worktree
        || worktree.workspace != agent.workspace
        || worktree.sandbox != agent.sandbox
        || worktree.owner != agent.owner
    {
        return Err(SandboxModelError::Prerequisite {
            resource: "agent",
            detail: "worktree lineage does not match",
        });
    }
    Ok(())
}

// Rule — An Agent starts in a ready Worktree that is assigned to it, with a positive revision and next fence. The checks refuse in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_prerequisites_rule(worktree, agent, revision, next_fence, result)))]
pub fn startup_prerequisites(
    worktree: WorktreeAssignment<'_>,
    agent: &str,
    revision: u64,
    next_fence: u64,
) -> Result<(), SandboxModelError> {
    if !matches!(worktree.status, WorktreeStatus::Ready) {
        return Err(SandboxModelError::Prerequisite {
            resource: "agent",
            detail: "worktree is not ready",
        });
    }
    let assigned = match worktree.agent {
        Some(assigned) => assigned == agent,
        None => false,
    };
    if !assigned {
        return Err(SandboxModelError::Prerequisite {
            resource: "agent",
            detail: "worktree is already assigned",
        });
    }
    if revision == 0 || next_fence == 0 {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.revision",
        });
    }
    Ok(())
}

// Rule — A new Agent starts at revision 1 with its first log entry, in a Worktree that is being created for it, and with nothing from earlier work. Without a base commit it must also have had no runtime effect.
#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_agent_rule(worktree, agent, origin, effects, earlier, result)))]
pub fn new_agent_admitted(
    worktree: WorktreeAssignment<'_>,
    agent: NewAgent<'_>,
    origin: &AgentOrigin,
    effects: AgentRuntimeEffects,
    earlier: EarlierRecords,
) -> Result<(), SandboxModelError> {
    if worktree.base_commit.as_bytes().is_empty() && !no_agent_runtime_effects(origin, effects) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.bootstrap",
        });
    }
    let assigned = match worktree.agent {
        Some(assigned) => assigned == agent.id,
        None => false,
    };
    let starting = matches!(worktree.status, WorktreeStatus::Creating)
        && assigned
        && matches!(agent.status, AgentStatus::Starting)
        && agent.revision == 1
        && agent.last_seq == 1
        && agent.guidance_revision == 0
        && agent.next_fence != 0
        && agent.can_converse;
    let identified = nonblank(agent.creation_key)
        && agent.creation_key.as_bytes().len() <= 256
        && valid_sha256(agent.creation_fingerprint);
    let untouched = !effects.conversation_id
        && !effects.runtime_generation
        && !effects.active_turn
        && !effects.operation
        && !effects.queued_messages
        && !effects.resolved_skills
        && !earlier.failure
        && !earlier.turn_timeout
        && !earlier.settings
        && !earlier.preferences
        && !earlier.observations
        && !earlier.worktree_recoveries;
    if !(starting && identified && untouched) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.admission",
        });
    }
    Ok(())
}

// Rule — A stored timeout is valid and belongs to this Agent, or there is none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_timeout_rule(timeout, result)))]
pub fn retained_timeout(timeout: Option<TimeoutCheck>) -> Result<(), SandboxModelError> {
    match timeout {
        Some(check) if !check.valid || !check.same_incarnation => {
            Err(SandboxModelError::InvalidValue {
                field: "agent.turn_timeout",
            })
        }
        _ => Ok(()),
    }
}

// Rule — A timeout holds back the purge of its retired Sandbox until it is valid, belongs to this Agent and has ended.
#[cfg_attr(verus_keep_ghost, verus_spec(blocked => ensures purge_block_rule(timeout, blocked)))]
pub fn timeout_blocks_purge(timeout: Option<TimeoutCheck>) -> bool {
    match timeout {
        Some(check) => !check.valid || !check.same_incarnation || check.open,
        None => false,
    }
}

// Rule — The queue holds at most 64 messages in strictly rising log order.
#[cfg_attr(verus_keep_ghost, verus_spec(ordered => ensures queue_order_rule(messages@, ordered)))]
pub fn queue_in_order(messages: &[QueuedAgentMessage]) -> bool {
    if messages.len() > MAX_QUEUED_AGENT_MESSAGES {
        return false;
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= index,
            index <= messages.len() || messages.len() == 0,
            messages.len() <= MAX_QUEUED_AGENT_MESSAGES,
            forall |i: int| 1 <= i < index && i < messages.len()
                ==> messages@[i - 1].sequence < (#[trigger] messages@[i]).sequence,
        decreases messages.len() - index,
    ))]
    while index < messages.len() {
        if messages[index - 1].sequence >= messages[index].sequence {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A stored conversation keeps the identity its status needs, an ordered queue, valid parts and an operation that is not newer than the log.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_conversation_rule(conversation, parts, queue@, result)))]
pub fn stored_conversation(
    conversation: RetainedConversation<'_>,
    parts: StoredParts,
    queue: &[QueuedAgentMessage],
) -> Result<(), SandboxModelError> {
    let identity = retained_conversation_is_valid(
        conversation.status,
        conversation.previously_ready,
        conversation.conversation_id,
        conversation.runtime_generation,
        conversation.active_turn,
    );
    let operation_recorded = match parts.operation_sequence {
        Some(sequence) => sequence <= conversation.last_seq,
        None => true,
    };
    if !identity
        || matches!(parts.settings, Some(false))
        || !parts.preferences
        || !parts.queued_messages
        || matches!(parts.first_message, Some(false))
        || matches!(parts.operation, Some(false))
        || !operation_recorded
        || !queue_in_order(queue)
    {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.conversation",
        });
    }
    Ok(())
}
