//! Names of a conversation write for logs, counters and notices. They change no answer.

use layer2_core::sandbox::{
    agent_live_skills::AgentSkillInstallStatus, store::AgentConversationMutation, AgentLogEntry,
    AgentLogKind, AgentOperationDelivery, AgentOperationKind, FirstMessagePurpose,
};
use sha2::{Digest, Sha256};

use super::rules::{first_turn_end, starts_setup, SetupTurn, TurnEntry};

/// Name the write that starts the setup of a new Agent, and every other one.
// formal: core — Read the turn of the setup message and the turn that the entries start. | Layer 2 types | The name is counted and changes no answer. | conversation_commit::rules::starts_setup
pub fn writer_name(mutation: &AgentConversationMutation) -> &'static str {
    let conversation = &mutation.agent.conversation;
    let fence = mutation.trigger_execution_fence.as_ref();
    let first = conversation.first_message.as_ref();
    let starts = |kind: &AgentLogKind| {
        matches!(kind, AgentLogKind::TurnStarted { turn_sequence, .. }
            if Some(*turn_sequence) == conversation.active_turn)
    };
    if starts_setup(SetupTurn {
        onboarding: fence.is_some_and(|fence| fence.binding().is_onboarding()),
        setup: first.is_some_and(|first| first.purpose == Some(FirstMessagePurpose::Setup)),
        first: first.and_then(|first| first.turn_sequence),
        active: conversation.active_turn,
        starts: mutation.agent_logs.iter().any(starts),
    }) {
        "onboarding_setup"
    } else {
        "conversation"
    }
}

/// Find the entry of a stored write that ends its turn. A waiting reader is woken by it.
// formal: core — Name what each entry says about its turn, and take the first end. | Layer 2 types | turn_entry names one entry. | conversation_commit::rules::first_turn_end
pub fn ended_turn(logs: &[AgentLogEntry]) -> Option<&AgentLogEntry> {
    let entries: Vec<_> = logs.iter().map(|entry| turn_entry(&entry.kind)).collect();
    first_turn_end(&entries).map(|index| &logs[index])
}

// formal: blocked — Name the three ends of a turn. Every other entry is no end. | Layer 2 types | The choice between several entries is decided by conversation_commit::rules::first_turn_end. | conversation_commit::only_the_first_end_of_a_turn_is_announced
fn turn_entry(kind: &AgentLogKind) -> TurnEntry {
    match kind {
        AgentLogKind::TurnCompleted { .. } => TurnEntry::Completed,
        AgentLogKind::TurnFailed { .. } => TurnEntry::Failed,
        AgentLogKind::TurnInterrupted { .. } => TurnEntry::Interrupted,
        _ => TurnEntry::Other,
    }
}

/// Name the operations of an owner whose aborted write is logged.
// formal: blocked — Name a rename, the start of an installation and the sending of new settings. | Layer 2 types | The name is logged and changes no answer. | conversation_commit::three_operations_are_named_after_an_aborted_write
pub fn conflicting_operation(entries: &[AgentLogKind]) -> Option<&'static str> {
    match entries {
        [AgentLogKind::TitleSet { source, .. }] if source == "owner_override" => Some("rename"),
        [AgentLogKind::SkillInstallationChanged {
            status: AgentSkillInstallStatus::Pending,
            ..
        }] => Some("skill_install"),
        [AgentLogKind::OperationDeliveryChanged {
            operation: AgentOperationKind::UpdateSettings,
            state: AgentOperationDelivery::DispatchFenced,
            ..
        }] => Some("settings"),
        _ => None,
    }
}

// formal: no decision — Log a named write whose transaction the server has aborted.
pub(super) fn report_aborted_write(mutation: &AgentConversationMutation) {
    let Some(operation) = conflicting_operation(&mutation.agent_logs) else {
        return;
    };
    let agent = Sha256::digest(mutation.agent.id.as_str().as_bytes());
    tracing::debug!(
        target: "cma::agent_manager::writer_publication",
        parent: None,
        agent_sha256 = %format_args!("{agent:x}"),
        operation,
        failure = "known_aborted_cas",
        "Agent writer publication transaction aborted before retry"
    );
}
