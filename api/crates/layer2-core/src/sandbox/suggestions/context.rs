//! Read the stored Agent, Sandbox and log for the Conversation Domain suggestion rules.
use cma_conversation_domain::suggestions::{
    AgentStanding, AnswerScope, LatestOperation, SuggestionRecord,
};
use sha2::{Digest, Sha256};

use super::*;
use crate::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentStatus, QueuedMessageState,
    Sandbox,
};

impl AnswerScope for AnswerContext {
    fn of(turn_sequence: u64, answer_sequence: u64) -> Self {
        Self {
            turn_sequence,
            answer_sequence,
        }
    }

    fn turn_sequence(&self) -> u64 {
        self.turn_sequence
    }
}

impl SuggestionRecord for AgentLogEntry {
    fn text(&self) -> &str {
        match &self.kind {
            AgentLogKind::OwnerMessage { content } | AgentLogKind::AgentMessage { content } => {
                content
            }
            _ => "",
        }
    }

    fn opens_conversation(&self) -> bool {
        matches!(self.kind, AgentLogKind::ConversationOpened { .. })
    }
}

pub fn authority_digest(agent: &Agent, sandbox: &Sandbox) -> String {
    let identity = serde_json::json!([
        agent.owner,
        agent.sandbox_id,
        agent.workspace_id,
        agent.worktree_id,
        agent.profile,
        agent.conversation.preferences,
        agent.conversation.conversation_id,
        agent.conversation.runtime_generation,
        sandbox.owner,
        sandbox.runtime,
        sandbox.credential.current,
        sandbox.credential.reaches,
        sandbox.credential.service_grants,
        sandbox.profile.content.model_access,
    ]);
    format!("{:x}", Sha256::digest(identity.to_string().as_bytes()))
}

pub fn work_from_turn(
    agent: &Agent,
    sandbox: &Sandbox,
    entries: &[AgentLogEntry],
) -> Option<SuggestionWork> {
    cma_conversation_domain::suggestions::work_from_turn(
        &agent.owner,
        &agent.id,
        agent.owner == sandbox.owner,
        entries,
        authority_digest(agent, sandbox),
        unix_millis(),
    )
}

pub fn work_is_current(
    work: &SuggestionWork,
    agent: &Agent,
    sandbox: &Sandbox,
    tail: &[AgentLogEntry],
    newer_admission: bool,
) -> bool {
    let conversation = &agent.conversation;
    let standing = AgentStanding {
        in_sandbox: agent.sandbox_id == sandbox.id,
        ready: agent.status == AgentStatus::Ready,
        sandbox_accepts_work: sandbox.status.accepts_work(),
        turn_active: conversation.active_turn.is_some(),
        operation: conversation
            .operation
            .as_ref()
            .map(|operation| LatestOperation {
                observed: operation.state == AgentOperationDelivery::ExecutionObserved,
                same_generation: Some(operation.runtime_generation)
                    == conversation.runtime_generation,
                turn_sequence: operation.turn_sequence,
                sequence: operation.sequence,
            }),
        queue_delivered: conversation
            .queued_messages
            .iter()
            .all(|message| message.state == QueuedMessageState::Delivered),
        last_sequence: conversation.last_seq,
    };
    work.is_current(
        &agent.id,
        &agent.owner,
        &authority_digest(agent, sandbox),
        standing,
        tail,
        newer_admission,
    )
}
