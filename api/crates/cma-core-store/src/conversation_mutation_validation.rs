//! Validate an exact conversation append before the caller writes its transaction.

use layer2_core::{
    sandbox::{
        agent_io::InterruptBindReject,
        store::{AgentConversationMutation, SandboxStoreError},
        Agent,
    },
    seconds_from_rfc3339,
};

pub mod rules;

use rules::{
    advance, generation, lineage, observed, Advance, CurrentLineage, Cursor, Input, Lineage,
    Observed, Replacement, ReplacementLineage,
};

// formal: core — Validate the exact observed append and runtime generations before semantic validation. | conversation_mutation_validation::rules::observed | conversation_mutation_validation::rules::generation
pub fn validate_mutation(
    current: &Agent,
    actual_last_seq: u64,
    mutation: &AgentConversationMutation,
) -> Result<(), SandboxStoreError> {
    let expected = Cursor {
        revision: mutation.expected_agent_revision,
        last: mutation.expected_last_seq,
    };
    let proposed = match advance(expected, u64::try_from(mutation.agent_logs.len()).ok()) {
        Advance::Candidate(cursor) => cursor,
        Advance::RevisionConflict => return Err(SandboxStoreError::Conflict),
        Advance::SequenceConflict => return Err(SandboxStoreError::SequenceConflict),
    };
    let next = &mutation.agent;
    if !observed(
        Input {
            time_valid: seconds_from_rfc3339(&mutation.appended_at).is_some(),
            generation: mutation.runtime_generation,
            events_present: !mutation.agent_logs.is_empty(),
            same_conversation: current.conversation.conversation_id
                == next.conversation.conversation_id,
        },
        Observed {
            cursor: Cursor {
                revision: current.revision,
                last: current.conversation.last_seq,
            },
            actual_last: actual_last_seq,
            live: current.status.is_live(),
        },
        Replacement {
            cursor: Cursor {
                revision: next.revision,
                last: next.conversation.last_seq,
            },
            live: next.status.is_live(),
        },
        expected,
        proposed,
    ) || InterruptBindReject::RuntimeGeneration.when(!generation(
        mutation.runtime_generation,
        current.conversation.runtime_generation,
        next.conversation.runtime_generation,
    )) || immutable_fields_changed(current, &mutation.agent)
        || mutation.agent.validate_conversation().is_err()
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: core — Check retained lineage before read-only comparisons of rich Agent fields. | conversation_mutation_validation::rules::lineage
fn immutable_fields_changed(current: &Agent, next: &Agent) -> bool {
    !lineage(
        CurrentLineage(project_lineage(current)),
        ReplacementLineage(project_lineage(next)),
    ) || current.profile != next.profile
        || current.capabilities != next.capabilities
        || (current.work != next.work
            && !layer2_core::sandbox::agent_live_skills::is_install_admission(current, next))
        || current.failure != next.failure
        || current.title != next.title
        || current.created_at != next.created_at
        || current.ready_at != next.ready_at
        || current.stopped_at != next.stopped_at
        || current.requested_stop_reason != next.requested_stop_reason
        || current.stop_reason != next.stop_reason
        || current.deleted_at != next.deleted_at
        || current.origin != next.origin
}

// formal: no decision — Borrow the seven existing lineage fields without conversion.
fn project_lineage(agent: &Agent) -> Lineage<'_> {
    Lineage {
        agent: agent.id.as_str(),
        worktree: agent.worktree_id.as_str(),
        workspace: agent.workspace_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        owner: agent.owner.as_str(),
        creation_identity: &agent.creation_key,
        creation_fingerprint: &agent.creation_fingerprint,
    }
}
