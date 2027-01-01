use crate::agent_connection_rules::retained_conversation_rule;
use crate::agent_transition::agent_runtime_effects_rule;
use crate::binding::validation::binding_digest_shape;
use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn agent_lineage_rule(
    agent: RecordLineage<'_>, worktree: RecordLineage<'_>, result: Result<(), SandboxModelError>,
) -> bool {
    result == if (agent.worktree@, agent.workspace@, agent.sandbox@, agent.owner@)
        == (worktree.worktree@, worktree.workspace@, worktree.sandbox@, worktree.owner@) {
        Ok::<(), SandboxModelError>(())
    } else {
        Err::<(), SandboxModelError>(SandboxModelError::Prerequisite {
            resource: "agent", detail: "worktree lineage does not match" })
    }
}

pub open spec fn assigned_to(worktree: WorktreeAssignment<'_>, agent: &str) -> bool {
    worktree.agent is Some && worktree.agent->0@ == agent@
}

pub open spec fn agent_prerequisites_rule(
    worktree: WorktreeAssignment<'_>, agent: &str, revision: u64, next_fence: u64,
    result: Result<(), SandboxModelError>,
) -> bool {
    result == if !(worktree.status is Ready) {
        Err::<(), SandboxModelError>(SandboxModelError::Prerequisite {
            resource: "agent", detail: "worktree is not ready" })
    } else if !assigned_to(worktree, agent) {
        Err::<(), SandboxModelError>(SandboxModelError::Prerequisite {
            resource: "agent", detail: "worktree is already assigned" })
    } else if revision == 0 || next_fence == 0 {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.revision" })
    } else {
        Ok::<(), SandboxModelError>(())
    }
}

pub open spec fn new_agent_starts(worktree: WorktreeAssignment<'_>, agent: NewAgent<'_>) -> bool {
    &&& worktree.status is Creating && assigned_to(worktree, agent.id)
    &&& agent.status is Starting && agent.can_converse
    &&& (agent.revision, agent.last_seq, agent.guidance_revision) == (1u64, 1u64, 0u64)
    &&& agent.next_fence > 0
    &&& has_non_whitespace(agent.creation_key@) && agent.creation_key.spec_bytes().len() <= 256
    &&& binding_digest_shape(agent.creation_fingerprint, true)
}

pub open spec fn new_agent_has_a_past(effects: AgentRuntimeEffects, earlier: EarlierRecords) -> bool {
    effects.conversation_id || effects.runtime_generation || effects.active_turn || effects.operation
        || effects.queued_messages || effects.resolved_skills || earlier.failure || earlier.turn_timeout
        || earlier.settings || earlier.preferences || earlier.observations || earlier.worktree_recoveries
}

pub open spec fn new_agent_rule(
    worktree: WorktreeAssignment<'_>, agent: NewAgent<'_>, origin: &AgentOrigin,
    effects: AgentRuntimeEffects, earlier: EarlierRecords, result: Result<(), SandboxModelError>,
) -> bool {
    result == if worktree.base_commit.spec_bytes().len() == 0
        && agent_runtime_effects_rule(origin, effects, false) {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.bootstrap" })
    } else if new_agent_starts(worktree, agent) && !new_agent_has_a_past(effects, earlier) {
        Ok::<(), SandboxModelError>(())
    } else {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.admission" })
    }
}

pub open spec fn retained_timeout_rule(
    timeout: Option<TimeoutCheck>, result: Result<(), SandboxModelError>,
) -> bool {
    result == if timeout is None || (timeout->0.valid && timeout->0.same_incarnation) {
        Ok::<(), SandboxModelError>(())
    } else {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.turn_timeout" })
    }
}

pub open spec fn purge_block_rule(timeout: Option<TimeoutCheck>, blocked: bool) -> bool {
    !blocked <==> timeout is None
        || (timeout->0.valid && timeout->0.same_incarnation && !timeout->0.open)
}

pub open spec fn queue_order_rule(messages: Seq<QueuedAgentMessage>, ordered: bool) -> bool {
    ordered <==> messages.len() <= 64 && forall |i: int| 1 <= i < messages.len()
        ==> messages[i - 1].sequence < (#[trigger] messages[i]).sequence
}

pub open spec fn stored_conversation_rule(
    conversation: RetainedConversation<'_>, parts: StoredParts, queue: Seq<QueuedAgentMessage>,
    result: Result<(), SandboxModelError>,
) -> bool {
    let identity = retained_conversation_rule(
        conversation.status, conversation.previously_ready, conversation.conversation_id,
        conversation.runtime_generation, conversation.active_turn, true,
    );
    let parts_valid = parts.settings != Some(false) && parts.preferences && parts.queued_messages
        && parts.first_message != Some(false) && parts.operation != Some(false);
    let recorded = parts.operation_sequence is Some ==> parts.operation_sequence->0 <= conversation.last_seq;
    result == if identity && parts_valid && recorded && queue_order_rule(queue, true) {
        Ok::<(), SandboxModelError>(())
    } else {
        Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "agent.conversation" })
    }
}

} // verus!
