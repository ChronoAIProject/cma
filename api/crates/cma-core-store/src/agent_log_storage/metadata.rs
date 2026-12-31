//! Legacy Agent log lineage and raw BSON tail identity.
use super::INTEGRITY_HASH_BYTES as HASH_BYTES;
use crate::agent_log_segments::codec_rules::framed_digest_bytes;
use layer2_core::sandbox::Agent;
use sha2::{Digest, Sha256};

#[doc(hidden)]
#[path = "metadata_rules.rs"]
pub mod rules;

// formal: core — Hash the legacy head domain followed by the unmodified raw BSON. | SHA-256 | Feed the planned domain and the original bytes in that order. | agent_log_storage::metadata::rules::head_digest_input
pub fn hash_raw(raw: &[u8]) -> [u8; HASH_BYTES] {
    let (domain, raw) = rules::head_digest_input(raw);
    let mut digest = Sha256::new();
    digest.update(domain.as_bytes());
    digest.update(raw);
    digest.finalize().into()
}

// formal: core — Feed the original byte count as an unsigned little-endian prefix, then the field bytes. | SHA-256 and standard little-endian encoding | Encode the planned byte count in little-endian order before the unchanged field. | agent_log_segments::codec_rules::framed_digest_bytes
fn update_hash_material(digest: &mut Sha256, value: &str) {
    let (length, bytes) = framed_digest_bytes(value.as_bytes());
    digest.update(length.to_le_bytes());
    digest.update(bytes);
}

// formal: core — Hash the exact creation identity in the original field order. | layer2_core Agent and SHA-256 | Use the creation Worktree and apply the planned legacy field framing. | agent_log_storage::metadata::rules::history_digest_input
pub fn history_identity(agent: &Agent) -> [u8; HASH_BYTES] {
    let (domain, fields) = rules::history_digest_input(
        agent.id.as_str(),
        &agent.creation_key,
        &agent.creation_fingerprint,
        &agent.created_at,
        agent.workspace_id.as_str(),
        agent.creation_worktree_id().as_str(),
    );
    let mut digest = Sha256::new();
    digest.update(domain.as_bytes());
    for field in fields {
        update_hash_material(&mut digest, field);
    }
    digest.finalize().into()
}
