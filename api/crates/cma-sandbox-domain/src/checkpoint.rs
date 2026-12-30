//! Durable identity for one complete sandbox recovery point.

use std::collections::BTreeSet;

use cma_runtime_wire::{agent::ConversationSnapshot, checkpoint::CheckpointReceipt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use cma_types::{seconds_from_rfc3339, AgentId};

use crate::SandboxModelError;

#[path = "checkpoint_export.rs"]
mod export;

pub const MAX_SANDBOX_CONVERSATION_SNAPSHOT_BYTES: u64 = 256 * 1024 * 1024;

/// One conversation identity and digest sealed into the whole-home manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCheckpointConversationRef {
    pub agent_id: AgentId,
    pub conversation_id: String,
    pub archive_sha256: String,
}

/// Transient capture evidence. Conversation archive bytes are never serialized.
#[derive(Clone, PartialEq, Eq)]
pub struct SandboxCheckpointConversation {
    agent_id: AgentId,
    conversation_id: String,
    archive_sha256: String,
    archive: Vec<u8>,
}

impl std::fmt::Debug for SandboxCheckpointConversation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SandboxCheckpointConversation")
            .field("agent_id", &self.agent_id)
            .field("conversation_id", &self.conversation_id)
            .field("archive_sha256", &self.archive_sha256)
            .field("archive_bytes", &self.archive.len())
            .finish()
    }
}

impl SandboxCheckpointConversation {
    /// Bind a runtime capture to the conversation the durable Agent expected.
    // formal: open — Prove original conversation identity binding, rejection and byte projection.
    pub fn new(
        agent_id: AgentId,
        expected_conversation_id: impl Into<String>,
        snapshot: ConversationSnapshot,
    ) -> Result<Self, SandboxModelError> {
        let expected_conversation_id = expected_conversation_id.into();
        let capture = Self {
            agent_id,
            conversation_id: snapshot.conversation_id,
            archive_sha256: snapshot.archive_sha256,
            archive: snapshot.archive,
        };
        if capture.conversation_id != expected_conversation_id {
            return Err(invalid_checkpoint());
        }
        capture.reference()?;
        Ok(capture)
    }

    pub fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }

    // formal: open — Prove archive size, bounded identity and exact digest comparison.
    fn reference(&self) -> Result<SandboxCheckpointConversationRef, SandboxModelError> {
        let bytes = u64::try_from(self.archive.len()).unwrap_or(u64::MAX);
        if self.agent_id.as_str().trim().is_empty()
            || self.conversation_id.trim().is_empty()
            || self.conversation_id.len() > 512
            || bytes == 0
            || bytes > MAX_SANDBOX_CONVERSATION_SNAPSHOT_BYTES
            || !valid_sha256(&self.archive_sha256)
            || digest(&self.archive) != self.archive_sha256
        {
            return Err(invalid_checkpoint());
        }
        Ok(SandboxCheckpointConversationRef {
            agent_id: self.agent_id.clone(),
            conversation_id: self.conversation_id.clone(),
            archive_sha256: self.archive_sha256.clone(),
        })
    }
}

/// Immutable whole-home object plus every live conversation captured with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCheckpointRef {
    pub epoch: u64,
    pub object_reference: String,
    pub sha256: String,
    pub conversations: Vec<SandboxCheckpointConversationRef>,
    pub sealed_at: String,
    pub manifest_sha256: String,
}

impl SandboxCheckpointRef {
    /// Seal adapter receipts and content-bearing capture evidence into metadata.
    // formal: open — Prove sorted projection and exact checkpoint field preservation.
    pub fn seal(
        receipt: &CheckpointReceipt,
        conversations: &[SandboxCheckpointConversation],
        sealed_at: impl Into<String>,
    ) -> Result<Self, SandboxModelError> {
        let mut conversation_refs = conversations
            .iter()
            .map(SandboxCheckpointConversation::reference)
            .collect::<Result<Vec<_>, _>>()?;
        conversation_refs.sort_by(|left, right| {
            left.agent_id
                .cmp(&right.agent_id)
                .then_with(|| left.conversation_id.cmp(&right.conversation_id))
        });
        let mut reference = Self {
            epoch: receipt.epoch,
            object_reference: receipt.object_reference.clone(),
            sha256: receipt.sha256.clone(),
            conversations: conversation_refs,
            sealed_at: sealed_at.into(),
            manifest_sha256: String::new(),
        };
        reference.manifest_sha256 = reference.canonical_digest()?;
        reference.validate()?;
        Ok(reference)
    }

    /// Validate durable metadata without trusting the referenced object.
    // formal: open — Prove record shape, distinct ordered conversations and exact manifest match.
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if self.epoch == 0
            || self.object_reference.trim().is_empty()
            || !valid_sha256(&self.sha256)
            || !valid_sha256(&self.manifest_sha256)
            || seconds_from_rfc3339(&self.sealed_at).is_none()
        {
            return Err(invalid_checkpoint());
        }

        let mut agent_ids = BTreeSet::new();
        let mut conversation_ids = BTreeSet::new();
        let mut previous_agent: Option<&AgentId> = None;
        for conversation in &self.conversations {
            if conversation.agent_id.as_str().trim().is_empty()
                || conversation.conversation_id.trim().is_empty()
                || conversation.conversation_id.len() > 512
                || !valid_sha256(&conversation.archive_sha256)
                || previous_agent.is_some_and(|previous| previous >= &conversation.agent_id)
                || !agent_ids.insert(&conversation.agent_id)
                || !conversation_ids.insert(conversation.conversation_id.as_str())
            {
                return Err(invalid_checkpoint());
            }
            previous_agent = Some(&conversation.agent_id);
        }
        if self.canonical_digest()? != self.manifest_sha256 {
            return Err(invalid_checkpoint());
        }
        Ok(())
    }

    /// Verify the exact adapter receipt and conversation bytes used to seal this ref.
    // formal: open — Prove exact supplied receipt and sorted conversation evidence.
    pub fn validate_capture(
        &self,
        receipt: &CheckpointReceipt,
        conversations: &[SandboxCheckpointConversation],
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if receipt.epoch != self.epoch
            || receipt.object_reference != self.object_reference
            || receipt.sha256 != self.sha256
            || !valid_sha256(&receipt.sha256)
        {
            return Err(invalid_checkpoint());
        }
        let mut observed = conversations
            .iter()
            .map(SandboxCheckpointConversation::reference)
            .collect::<Result<Vec<_>, _>>()?;
        observed.sort_by(|left, right| left.agent_id.cmp(&right.agent_id));
        if observed != self.conversations {
            return Err(invalid_checkpoint());
        }
        Ok(())
    }

    // formal: open — Prove the exact ordered manifest frame passed to SHA-256.
    fn canonical_digest(&self) -> Result<String, SandboxModelError> {
        let mut digest = Sha256::new();
        digest.update(b"cma-sandbox-checkpoint-v1\0");
        digest.update(self.epoch.to_be_bytes());
        hash_text(&mut digest, &self.object_reference)?;
        hash_text(&mut digest, &self.sha256)?;
        digest.update(
            u64::try_from(self.conversations.len())
                .map_err(|_| invalid_checkpoint())?
                .to_be_bytes(),
        );
        for conversation in &self.conversations {
            hash_text(&mut digest, conversation.agent_id.as_str())?;
            hash_text(&mut digest, &conversation.conversation_id)?;
            hash_text(&mut digest, &conversation.archive_sha256)?;
        }
        hash_text(&mut digest, &self.sealed_at)?;
        Ok(hex(&digest.finalize()))
    }
}

/// Latest recovery point, accepting a legacy previous generation until publication.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCheckpointHistory {
    pub latest: Option<SandboxCheckpointRef>,
    pub previous: Option<SandboxCheckpointRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxCheckpointPublication {
    Replayed,
    Published { evicted: Vec<SandboxCheckpointRef> },
}

impl SandboxCheckpointHistory {
    // formal: open — Prove record shape, distinct ordered conversations and exact manifest match.
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if self.latest.is_none() && self.previous.is_some() {
            return Err(invalid_checkpoint());
        }
        if let Some(latest) = self.latest.as_ref() {
            latest.validate()?;
        }
        if let Some(previous) = self.previous.as_ref() {
            previous.validate()?;
            if self
                .latest
                .as_ref()
                .is_none_or(|latest| previous.epoch >= latest.epoch)
            {
                return Err(invalid_checkpoint());
            }
        }
        Ok(())
    }

    /// Publish monotonically, evicting old generations only with a complete replacement.
    // formal: open — Prove replay, increasing epoch, and eviction order.
    pub fn publish(
        &mut self,
        checkpoint: SandboxCheckpointRef,
    ) -> Result<SandboxCheckpointPublication, SandboxModelError> {
        self.validate()?;
        checkpoint.validate()?;
        if self.latest.as_ref() == Some(&checkpoint) {
            return Ok(SandboxCheckpointPublication::Replayed);
        }
        if self
            .latest
            .as_ref()
            .is_some_and(|latest| checkpoint.epoch <= latest.epoch)
        {
            return Err(invalid_checkpoint());
        }
        let evicted = self
            .previous
            .take()
            .into_iter()
            .chain(self.latest.replace(checkpoint))
            .collect();
        self.validate()?;
        Ok(SandboxCheckpointPublication::Published { evicted })
    }
}

// formal: open — Use a proved exact lowercase digest grammar.
fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

// formal: open — Prove the length-prefixed byte frame supplied to SHA-256.
fn hash_text(digest: &mut Sha256, value: &str) -> Result<(), SandboxModelError> {
    digest.update(
        u64::try_from(value.len())
            .map_err(|_| invalid_checkpoint())?
            .to_be_bytes(),
    );
    digest.update(value.as_bytes());
    Ok(())
}

// formal: open — Prove complete input and the lowercase encoding of its resulting digest.
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// formal: open — Prove lowercase two-digit encoding against the digest bytes.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

const fn invalid_checkpoint() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.checkpoint")
}
