//! Legacy Agent log lineage and raw BSON tail identity.
use super::*;

#[cfg(test)]
pub(super) use cma_core_store::agent_log_storage::parse_semantic;
pub(in crate::store) use cma_core_store::agent_log_storage::{parse_integrity, LogIntegrity};

pub(super) fn hash_raw(raw: &[u8]) -> [u8; HASH_BYTES] {
    #[cfg(test)]
    let _ = super::tests::HASH_CALLS.try_with(|count| count.set(count.get() + 1));
    let mut digest = Sha256::new();
    digest.update(b"cma.agent-log.head.v1\0");
    digest.update(raw);
    digest.finalize().into()
}

fn update_hash_material(digest: &mut Sha256, value: &str) {
    digest.update((value.len() as u64).to_le_bytes());
    digest.update(value.as_bytes());
}

pub(super) fn history_identity(agent: &Agent) -> [u8; HASH_BYTES] {
    let mut digest = Sha256::new();
    digest.update(b"cma.agent-log.history.v1\0");
    for value in [
        agent.id.as_str(),
        agent.creation_key.as_str(),
        agent.creation_fingerprint.as_str(),
        agent.created_at.as_str(),
        agent.workspace_id.as_str(),
        agent.creation_worktree_id().as_str(),
    ] {
        update_hash_material(&mut digest, value);
    }
    digest.finalize().into()
}
