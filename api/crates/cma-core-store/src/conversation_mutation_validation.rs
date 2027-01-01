//! Validate an exact conversation append before the caller writes its transaction.

use layer2_core::{
    sandbox::{
        agent_io::InterruptBindReject,
        agent_live_skills::is_install_admission,
        store::{AgentConversationMutation, SandboxStoreError},
        Agent,
    },
    seconds_from_rfc3339,
};

pub mod rules;

use rules::{
    advance, generation, history, lineage, mutation_step, observed, retained, work_change, Advance,
    Cursor, History, Input, Lineage, MutationCheck, MutationStep, Observed, Replacement,
    RetainedValues,
};

/// Accept only an append that continues the observed Agent and its real log.
// formal: core — Compare the observed Agent, its real last sequence and the proposed Agent with the expected and the next position. | Layer 2 Agent and time decoder | The runtime generation, the retained values and the conversation shape follow in the order of rules::mutation_step; each failure is a conflict. | conversation_mutation_validation::rules::observed
pub fn validate_mutation(
    current: &Agent,
    actual_last_seq: u64,
    mutation: &AgentConversationMutation,
) -> Result<(), SandboxStoreError> {
    let expected = Cursor {
        revision: mutation.expected_agent_revision,
        last: mutation.expected_last_seq,
    };
    let (candidate, events) = next_position(expected, mutation.agent_logs.len())?;
    let next = &mutation.agent;
    let mut last = None;
    loop {
        let check = match mutation_step(last) {
            MutationStep::Check(check) => check,
            MutationStep::Accept => return Ok(()),
            MutationStep::Refuse => return Err(SandboxStoreError::Conflict),
        };
        let passed = match check {
            MutationCheck::Position => observed(
                Input {
                    time_valid: seconds_from_rfc3339(&mutation.appended_at).is_some(),
                    generation: mutation.runtime_generation,
                    events,
                },
                Observed {
                    cursor: Cursor {
                        revision: current.revision,
                        last: current.conversation.last_seq,
                    },
                    actual_last: actual_last_seq,
                    live: current.status.is_live(),
                    conversation: current.conversation.conversation_id.as_deref(),
                },
                Replacement {
                    cursor: Cursor {
                        revision: next.revision,
                        last: next.conversation.last_seq,
                    },
                    live: next.status.is_live(),
                    conversation: next.conversation.conversation_id.as_deref(),
                },
                expected,
                candidate,
            ),
            // The rejection records itself, so it is asked only when the position matches.
            MutationCheck::Generation => !InterruptBindReject::RuntimeGeneration.when(!generation(
                mutation.runtime_generation,
                current.conversation.runtime_generation,
                next.conversation.runtime_generation,
            )),
            MutationCheck::Retained => keeps_retained_values(current, next),
            MutationCheck::Shape => next.validate_conversation().is_ok(),
        };
        last = Some((check, passed));
    }
}

// formal: core — Advance the expected position by the number of supplied log entries. An exhausted revision is a conflict, and an exhausted sequence or an uncountable append is a sequence conflict. | conversation_mutation_validation::rules::advance
fn next_position(expected: Cursor, logs: usize) -> Result<(Cursor, u64), SandboxStoreError> {
    let events = u64::try_from(logs).ok();
    match advance(expected, events) {
        Advance::Candidate(candidate) => Ok((candidate, events.unwrap_or_default())),
        Advance::RevisionConflict => Err(SandboxStoreError::Conflict),
        Advance::SequenceConflict => Err(SandboxStoreError::SequenceConflict),
    }
}

/// Whether a proposed Agent keeps every value that a conversation write does not own.
// formal: core — Compare the lineage, the history and the remaining values of both Agents. | Layer 2 Agent | Borrow each text of the same Agent under its own name. | conversation_mutation_validation::rules::retained
pub fn keeps_retained_values(current: &Agent, next: &Agent) -> bool {
    retained(
        lineage(agent_lineage(current), agent_lineage(next)),
        history(agent_history(current), agent_history(next)),
        retained_values(current, next),
    )
}

// formal: no decision — Borrow the seven lineage fields without conversion.
fn agent_lineage(agent: &Agent) -> Lineage<'_> {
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

// formal: no decision — Borrow the title and the four times without conversion.
fn agent_history(agent: &Agent) -> History<'_> {
    History {
        title: agent.title.as_deref(),
        created_at: &agent.created_at,
        ready_at: agent.ready_at.as_deref(),
        stopped_at: agent.stopped_at.as_deref(),
        deleted_at: agent.deleted_at.as_deref(),
    }
}

/// Compare the values that only Layer 2 can compare.
// formal: blocked — Compare the profile, the abilities, the failure, the stop reasons, the origin and the work of two Agents. | Layer 2 equality and the exact skill admission | The verifier does not see derived equality of these types; rules::work_change names the change of the work, and the test changes one value at a time and admits one skill. | conversation_mutation_validation::each_retained_value_is_compared
pub fn retained_values(current: &Agent, next: &Agent) -> RetainedValues {
    RetainedValues {
        profile: current.profile == next.profile,
        capabilities: current.capabilities == next.capabilities,
        failure: current.failure == next.failure,
        requested_stop_reason: current.requested_stop_reason == next.requested_stop_reason,
        stop_reason: current.stop_reason == next.stop_reason,
        origin: current.origin == next.origin,
        work: work_change(current.work == next.work, || {
            is_install_admission(current, next)
        }),
    }
}
