use cma_conversation_domain::checkpoint_output::{
    checkpoint_accepted, checkpoint_digest_valid, CheckpointOutput,
};
use cma_conversation_domain::message_checkpoint::{
    appended_row_valid, checkpoint_advance, checkpoint_current, checkpoint_reanchors,
    checkpoint_shape_valid, CheckpointAdvance, CheckpointAnchor, CheckpointShape,
    ConversationPosition,
};

use crate::sandbox::{
    Agent, AgentMessageAssembly, AgentUpdateOutcome, MAX_DURABLE_AGENT_MESSAGE_BYTES,
};

use super::{SandboxStoreError, MAX_AGENT_LOG_BATCH_SIZE};

/// Private persistence sidecar. This never changes the public Agent record or log schema.
/// The last bounded update receipt permits exact recovery after an uncertain store reply.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentMessageCheckpoint {
    pub version: u32,
    pub update_id: String,
    pub update_fingerprint: String,
    pub native_conversation_id: String,
    pub runtime_generation: u64,
    pub active_turn: Option<u64>,
    pub after_seq: u64,
    pub assembly: AgentMessageAssembly,
    pub outcome: AgentUpdateOutcome,
    /// Survives turn boundaries; scoped to this native conversation and generation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<layer3_adapter::RuntimeOutputSource>,
}

impl AgentMessageCheckpoint {
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        let invalid = || SandboxStoreError::Corrupt("invalid agent message checkpoint".into());
        let shape = CheckpointShape {
            version: self.version,
            update_id_valid: uuid::Uuid::parse_str(&self.update_id).is_ok(),
            fingerprint_valid: checkpoint_digest_valid(&self.update_fingerprint),
            conversation_id_bytes: self.native_conversation_id.len(),
            runtime_generation: self.runtime_generation,
            active_turn: self.active_turn,
            message_bytes: self.assembly.content.len(),
            text_published: self.assembly.text_published,
            message_id_bytes: self.assembly.message_id.as_ref().map(String::len),
            working_state: self.assembly.pending_update.is_some()
                || self.assembly.output_state.is_some(),
            appended_rows: self.outcome.appended.len(),
        };
        if !checkpoint_shape_valid(
            shape,
            MAX_DURABLE_AGENT_MESSAGE_BYTES,
            MAX_AGENT_LOG_BATCH_SIZE,
        ) {
            return Err(invalid());
        }
        let mut previous = None;
        for entry in &self.outcome.appended {
            if !appended_row_valid(previous, entry.seq, self.after_seq) {
                return Err(invalid());
            }
            previous = Some(entry.seq);
        }
        let output = self.output.as_ref().map(|output| CheckpointOutput {
            conversation_id: &output.native_conversation_id,
            stream_id_valid: uuid::Uuid::parse_str(&output.stream_id).is_ok(),
            cursor: output.cursor,
            digest: &output.payload_sha256,
        });
        let encoded_bytes = || serde_json::to_vec(self).ok().map(|encoded| encoded.len());
        if !checkpoint_accepted(&self.native_conversation_id, output, encoded_bytes) {
            return Err(invalid());
        }
        Ok(())
    }

    /// Where this checkpoint was taken, as the Conversation Domain rules read it.
    pub(in crate::sandbox) fn anchor(&self) -> CheckpointAnchor<'_> {
        CheckpointAnchor {
            conversation_id: &self.native_conversation_id,
            runtime_generation: self.runtime_generation,
            active_turn: self.active_turn,
            after_sequence: self.after_seq,
            empty: self.assembly.is_empty(),
            text_published: self.assembly.text_published,
        }
    }

    pub fn matches(&self, agent: &Agent) -> bool {
        checkpoint_current(self.anchor(), conversation_position(agent))
    }

    /// Candidate anchor-only repair after the recorder verifies the intervening log.
    /// Preserve the exact update receipt and prefix; never cross a turn or identity.
    pub fn reanchored(&self, agent: &Agent) -> Option<Self> {
        checkpoint_reanchors(self.anchor(), conversation_position(agent)).then(|| {
            let mut next = self.clone();
            next.after_seq = agent.conversation.last_seq;
            next
        })
    }

    /// Other semantic writes may append control evidence while the same message is active.
    /// Carry its anchor in that transaction, but never carry a prefix into a different turn.
    ///
    /// A lifecycle recorder may already own replacement-generation output, and publication
    /// carries that exact durable cursor into ordinary recording. A runtime reconnect can
    /// advance the generation while the same turn remains active, so already-published text
    /// stays and turn close can still emit the closing AgentMessage. A new turn right after an
    /// empty checkpoint keeps its anchor, so stale-turn checks do not reject a prior idle one.
    pub fn advance(&self, current: &Agent, next: &Agent) -> Option<Self> {
        let mut checkpoint = self.clone();
        match checkpoint_advance(
            self.anchor(),
            conversation_position(current),
            conversation_position(next),
        ) {
            CheckpointAdvance::Keep => {}
            CheckpointAdvance::Follow => {
                checkpoint.active_turn = next.conversation.active_turn;
                checkpoint.after_seq = next.conversation.last_seq;
            }
            CheckpointAdvance::Reconnect {
                runtime_generation,
                after_sequence,
            } => {
                checkpoint.runtime_generation = runtime_generation;
                checkpoint.after_seq = after_sequence;
                checkpoint.output = None;
            }
            CheckpointAdvance::DropMessage { keep_output } => {
                checkpoint.assembly = AgentMessageAssembly::default();
                if !keep_output {
                    checkpoint.output = None;
                }
            }
        }
        Some(checkpoint)
    }
}

/// Where the Agent stands, as the Conversation Domain rules read it.
pub(in crate::sandbox) fn conversation_position(agent: &Agent) -> ConversationPosition<'_> {
    let conversation = &agent.conversation;
    ConversationPosition {
        conversation_id: conversation.conversation_id.as_deref(),
        runtime_generation: conversation.runtime_generation,
        active_turn: conversation.active_turn,
        last_sequence: conversation.last_seq,
    }
}

/// Agent and private checkpoint from one storage snapshot. Callers must still
/// use the commit CAS: semantic history can advance after this read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentMessageSnapshot {
    pub agent: Agent,
    pub checkpoint: Option<AgentMessageCheckpoint>,
}

#[cfg(test)]
#[path = "agent_message_checkpoint_tests.rs"]
mod tests;
