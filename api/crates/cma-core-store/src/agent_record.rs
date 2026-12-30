//! Validate the query mirrors on a retained Agent aggregate.

use crate::{agent_operation, rules::retained_text};
use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use layer2_core::sandbox_shard_id;
use mongodb::bson::{Bson, Document};

pub mod rules;
use rules::{shard_matches, signed_mirror_matches, StoredNumber};

// formal: core — Require the retained query mirrors to identify the decoded Agent and its exact work custody. | BSON and Layer 2 Agent | Apply the exact signed mirror, retained identity and shard checks to the stored fields. | agent_record::rules::signed_mirror_matches
pub fn validate_query_mirrors(document: &Document, agent: &Agent) -> Result<(), SandboxStoreError> {
    let text_matches =
        |field: &str, expected: &str| retained_text(document.get_str(field).ok(), expected).is_ok();
    let status = record_bson(&agent.status).map_err(SandboxStoreError::Corrupt)?;
    let runtime_generation =
        record_bson(&agent.conversation.runtime_generation).map_err(SandboxStoreError::Corrupt)?;
    let revision = signed(agent.revision, "agent revision").map_err(SandboxStoreError::Corrupt)?;
    let last_seq = signed(agent.conversation.last_seq, "agent log sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    let lease = agent.work.lease.as_ref();
    let lease_holder = lease
        .map(|lease| Bson::String(lease.holder.clone()))
        .unwrap_or(Bson::Null);
    let lease_fence = lease
        .map(|lease| signed(lease.fence, "agent work lease fence"))
        .transpose()
        .map_err(SandboxStoreError::Corrupt)?;
    let lease_expires_at = lease
        .map(|lease| Bson::String(lease.expires_at.clone()))
        .unwrap_or(Bson::Null);
    let next_fence = signed(agent.work.next_fence, "agent work next fence")
        .map_err(SandboxStoreError::Corrupt)?;
    if !text_matches("_id", agent.id.as_str())
        || !text_matches("owner", agent.owner.as_str())
        || !text_matches("sandbox_id", agent.sandbox_id.as_str())
        || !valid_shard_projection(document, sandbox_shard_id(agent.sandbox_id.as_str()))
        || !text_matches("workspace_id", agent.workspace_id.as_str())
        || !text_matches("worktree_id", agent.worktree_id.as_str())
        || !text_matches("creation_key", &agent.creation_key)
        || !text_matches("creation_fingerprint", &agent.creation_fingerprint)
        || document.get("status") != Some(&status)
        || document
            .get("runtime_generation")
            .is_some_and(|stored| stored != &runtime_generation)
        || !text_matches("updated_at", &agent.updated_at)
        || document.get_bool("work_pending").ok() != Some(agent_operation::work_pending(agent))
        || !text_matches("work_ready_at", &agent.work.ready_at)
        || document.get("work_lease_holder") != Some(&lease_holder)
        || !signed_mirror_matches(stored_signed(document.get("work_lease_fence")), lease_fence)
        || document.get("work_lease_expires_at") != Some(&lease_expires_at)
        || !signed_mirror_matches(
            stored_signed(document.get("work_next_fence")),
            Some(next_fence),
        )
        || !signed_mirror_matches(stored_signed(document.get("revision")), Some(revision))
        || !signed_mirror_matches(stored_signed(document.get("last_seq")), Some(last_seq))
    {
        return Err(SandboxStoreError::Corrupt(
            "agent query fields disagree with its aggregate".into(),
        ));
    }
    Ok(())
}

// formal: core — Keep pre-backfill Agent rows readable while refusing invalid stored shards. | BSON | Preserve both BSON integer widths and distinguish a missing field from BSON null. | agent_record::rules::shard_matches
pub fn valid_shard_projection(document: &Document, bucket: u16) -> bool {
    let stored = match document.get("shard_id") {
        Some(Bson::Int32(shard)) => StoredNumber::Signed(i64::from(*shard)),
        other => stored_signed(other),
    };
    shard_matches(stored, bucket)
}

// formal: core — Observe the exact shape of a signed BSON mirror. | BSON | Keep signed Int64, explicit null, absence and other BSON types distinct. | agent_record::rules::signed_mirror_matches
fn stored_signed(value: Option<&Bson>) -> StoredNumber {
    match value {
        None => StoredNumber::Missing,
        Some(Bson::Null) => StoredNumber::Null,
        Some(Bson::Int64(value)) => StoredNumber::Signed(*value),
        Some(_) => StoredNumber::Other,
    }
}
