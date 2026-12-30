//! Prepare Agent mutations from a verified retained reopen batch without granting publication authority.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reopen_publication_spec.rs");

/// Prepare every slot outcome before the parent, Agent logs, command
/// settlement, and exact tombstone acknowledgement commit together.
// formal: blocked — Legacy aggregate transitions and ordered verified outcomes; generation, revision and output sequence limits are proved | reopen_publication::reopen_generation_rule
pub fn retained_reopen_agent_mutations(
    verified: &super::publish_active::VerifiedRetainedReopen,
    current_agents: &[layer2_core::sandbox::Agent],
    generation: u64,
    at: &str,
) -> std::result::Result<
    Vec<layer2_core::sandbox::store::SandboxLifecycleAgentMutation>,
    layer2_core::sandbox::store::SandboxStoreError,
> {
    use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
    use layer2_core::sandbox::{AgentLogKind, AgentStatus, TypedFailure};
    use layer3_adapter::wire::v4::AgentReopenOutcome;

    verified
        .outcomes()
        .iter()
        .map(|(position, outcome)| {
            let current = current_agents
                .iter()
                .find(|agent| agent.id == position.id)
                .filter(|agent| position.matches(agent))
                .ok_or(SandboxStoreError::Conflict)?;
            // Agent restarts advance conversation.runtime_generation independently of
            // Sandbox provision_generation, so reopen must strictly advance past the
            // prior conversation generation while staying at least at the new boot's generation.
            let conversation_generation = reopen_generation(
                current.conversation.runtime_generation,
                current.status == AgentStatus::Paused,
                current.conversation.active_turn.is_some(),
                current.conversation.turn_timeout.is_some(),
                generation,
            )
            .ok_or(SandboxStoreError::Conflict)?;

            let mut next = current.clone();
            let mut logs = Vec::with_capacity(2);
            match outcome {
                AgentReopenOutcome::Reopened(opened) => {
                    next.conversation.runtime_generation = Some(conversation_generation);
                    logs.push(AgentLogKind::ConversationOpened {
                        conversation_id: opened.conversation_id.0.to_string(),
                        runtime_generation: conversation_generation,
                    });
                    next.transition(AgentStatus::Ready, at.to_owned(), None)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                }
                AgentReopenOutcome::AgentFault(fault) => {
                    // The failed slot keeps its original conversation and
                    // does not claim the replacement generation.
                    next.status = AgentStatus::Failed;
                    next.failure = Some(TypedFailure {
                        class: fault.code.clone(),
                        detail: fault.detail.clone(),
                    });
                    next.revision =
                        crate::worker::credential_rules::credential_revision(next.revision)
                            .ok_or(SandboxStoreError::Conflict)?;
                    next.updated_at = at.to_owned();
                }
            }
            logs.push(AgentLogKind::StatusChanged {
                from: current.status,
                to: next.status,
            });
            next.conversation.last_seq =
                reopen_sequence(next.conversation.last_seq, logs.len() as u64)
                    .ok_or(SandboxStoreError::SequenceConflict)?;
            next.validate_conversation()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            Ok(SandboxLifecycleAgentMutation {
                expected_revision: current.revision,
                agent: next,
                logs,
            })
        })
        .collect()
}

// Rule — Reopen admits only an idle paused slot with a positive predecessor generation and advances strictly beyond it, at least to the admitted boot generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_generation_rule(previous, paused, active_turn, turn_timeout, boot_generation, result)))]
// The explicit checked branch allows Verus to verify overflow refusal.
#[allow(clippy::question_mark)]
pub fn reopen_generation(
    previous: Option<u64>,
    paused: bool,
    active_turn: bool,
    turn_timeout: bool,
    boot_generation: u64,
) -> Option<u64> {
    if !paused || active_turn || turn_timeout {
        return None;
    }
    let previous = match previous {
        Some(previous) if previous > 0 => previous,
        _ => return None,
    };
    let next = match previous.checked_add(1) {
        Some(value) => value,
        None => return None,
    };
    Some(next.max(boot_generation))
}

// Rule — The durable conversation output position advances by exactly the number of emitted logs, refusing overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopen_sequence_rule(previous, logs, result)))]
pub fn reopen_sequence(previous: u64, logs: u64) -> Option<u64> {
    previous.checked_add(logs)
}
