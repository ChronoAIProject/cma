//! The stored row of an Agent: its columns, its record and the checks that keep them equal.

use layer2_core::ids::AgentId;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Agent;
use layer2_core::sandbox_shard_id;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::IndexOptions;
use mongodb::{Collection, IndexModel};

use super::agent_operation as operation;
use super::records::{record_bson, require_version, signed};
use crate::agent_log_segments::{require_agent_version, validate_identity};
use crate::agent_stop_evidence::rules::required_value;
use crate::agent_title_state::{initial_title_fields, preserve_title_fields};
use crate::create_rollback::{startup_operation_id, STARTUP_UNCLAIMED};
use crate::workspace_operation_custody::rules::initial_lease_end;
use crate::worktrees::rules::{classify_unmatched_write, WorktreeMiss};
use crate::DOCUMENT_SCHEMA_VERSION;

pub mod rules;
use rules::{
    agent_lease_matches, agent_numbers_match, agent_row_agrees, agent_state_matches,
    agent_texts_match, stored_shard_matches, turn_policy, AgentNumbers, AgentRowColumns,
    AgentTexts, HeldLease, LeaseColumn, StoredLease, StoredShard, TurnPolicyRefusal,
};

/// The column that carries the permanent Trigger binding of a first message.
pub const TRIGGER_BINDING_FIELD: &str = "trigger_first_message_binding";

/// Two repairs of a stored Agent whose owners are not in Core Store yet.
#[derive(Clone, Copy)]
pub struct AgentRowRepairs {
    /// Attach the permanent Trigger binding to the first message.
    pub bind_first_message: fn(&Document, &mut Agent) -> Result<(), SandboxStoreError>,
    /// Fail a queued first message that a completed purge has already failed.
    pub settle_purged_first_message: fn(&Document, &mut Agent),
}

pub const LIVE_STATUSES: &[&str] = &["starting", "ready", "working", "waiting_approval", "paused"];

// formal: no decision — Return the existing literal index models.
pub fn agent_indexes() -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "owner": 1, "status": 1, "updated_at": -1 })
            .options(
                IndexOptions::builder()
                    .name("agents_owner_status_updated".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "creation_key": 1 })
            .options(
                IndexOptions::builder()
                    .name("agents_owner_creation_key".to_string())
                    .unique(true)
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "sandbox_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("agents_sandbox".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {"shard_id": 1, "status": 1, "op_lease.op_kind": 1, "work_ready_at": 1, "_id": 1})
            .options(IndexOptions::builder().name("agents_scoped_startup".to_owned()).build())
            .build(),
        IndexModel::builder()
            .keys(doc! { "workspace_id": 1, "status": 1 })
            .options(
                IndexOptions::builder()
                    .name("agents_workspace_status".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {
                "work_pending": 1,
                "work_ready_at": 1,
                "work_lease_expires_at": 1,
                "_id": 1,
            })
            .options(
                IndexOptions::builder()
                    .name("agents_due_work".to_string())
                    .build(),
            )
            .build(),
        // Changed parents can wake a paced retry before its ordinary ready_at.
        IndexModel::builder()
            .keys(
                doc! { "work_pending": 1, "worker_failure_pacing_v1.until": 1,
                "work_lease_expires_at": 1, "_id": 1 },
            )
            .options(
                IndexOptions::builder()
                    .name("agents_paced_work".to_string())
                    .partial_filter_expression(
                        doc! {"worker_failure_pacing_v1.until": {"$exists": true}},
                    )
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "status": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("agents_live_connections".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "worktree_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("agents_live_worktree".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "status": { "$in": LIVE_STATUSES } })
                    .build(),
            )
            .build(),
        // Preparation checks both authority and its lookup projection, so a
        // malformed projection cannot hide a live child or force a full scan.
        IndexModel::builder()
            .keys(doc! { "record.sandbox_id": 1 })
            .build(),
    ]
}

// formal: no decision — Return the retained update time.
pub fn agent_updated_at(agent: &Agent) -> &str {
    &agent.updated_at
}

// formal: core — Store the unclaimed startup lease, which expires when it is admitted. Without a lease it is a conflict. | Layer 2 lease and BSON encoder | The domain forms the lease, the clock gives its time. Also decided by workspace_operation_custody::rules::initial_lease_end. | agent_stop_evidence::rules::required_value
pub fn insert_startup_lease(
    agent: &Agent,
    document: &mut Document,
) -> Result<ActiveOpLease, SandboxStoreError> {
    let op_id = startup_operation_id(&agent.origin, &agent.owner, &agent.creation_key);
    let admitted_at_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let lease = ActiveOpLease::successor(
        None,
        op_id,
        MajorOpKind::StartAgent,
        STARTUP_UNCLAIMED.to_owned(),
        admitted_at_ms,
    );
    let mut lease = required_value(lease, SandboxStoreError::Conflict)?;
    lease.lease_until_ms = initial_lease_end(admitted_at_ms);
    document.insert(
        "op_lease",
        record_bson(&lease).map_err(SandboxStoreError::Corrupt)?,
    );
    Ok(lease)
}

// formal: core — Store the Agent beside its columns, with the work hint its status and Skill require. | sandbox_storage::agent_operation::rules::agent_work_pending
pub fn agent_document(agent: &Agent) -> Result<Document, SandboxStoreError> {
    agent
        .validate_worktree_recoveries()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    agent
        .work
        .validate_resolved_skills(&agent.profile.content.skills)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let lease = agent.work.lease.as_ref();
    let runtime_generation = agent
        .conversation
        .runtime_generation
        .map(|generation| signed(generation, "agent runtime generation"))
        .transpose()
        .map_err(SandboxStoreError::Corrupt)?;
    let mut document = doc! {
        "_id": agent.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "owner": agent.owner.as_str(),
        "sandbox_id": agent.sandbox_id.as_str(),
        "shard_id": i32::from(sandbox_shard_id(agent.sandbox_id.as_str())),
        "workspace_id": agent.workspace_id.as_str(),
        "worktree_id": agent.worktree_id.as_str(),
        "creation_key": &agent.creation_key,
        "creation_fingerprint": &agent.creation_fingerprint,
        "status": record_bson(&agent.status).map_err(SandboxStoreError::Corrupt)?,
        "runtime_generation": runtime_generation,
        "updated_at": agent_updated_at(agent),
        "work_pending": operation::work_pending(agent),
        "work_ready_at": &agent.work.ready_at,
        "work_lease_holder": lease
            .map(|lease| Bson::String(lease.holder.clone()))
            .unwrap_or(Bson::Null),
        "work_lease_fence": lease
            .map(|lease| signed(lease.fence, "agent work lease fence"))
            .transpose()
            .map_err(SandboxStoreError::Corrupt)?
            .map(Bson::Int64)
            .unwrap_or(Bson::Null),
        "work_lease_expires_at": lease
            .map(|lease| Bson::String(lease.expires_at.clone()))
            .unwrap_or(Bson::Null),
        "work_next_fence": signed(agent.work.next_fence, "agent work next fence")
            .map_err(SandboxStoreError::Corrupt)?,
        "revision": signed(agent.revision, "agent revision")
            .map_err(SandboxStoreError::Corrupt)?,
        "last_seq": signed(agent.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(agent).map_err(SandboxStoreError::Corrupt)?,
    };
    if let Some(binding) = agent
        .conversation
        .first_message
        .as_ref()
        .and_then(|first| first.common_binding.as_ref())
    {
        document.insert(
            TRIGGER_BINDING_FIELD,
            record_bson(binding).map_err(SandboxStoreError::Corrupt)?,
        );
    }
    document.extend(initial_title_fields(agent)?);
    Ok(document)
}

// formal: core — Decode the record of a known version, and accept it only when its text columns agree. | sandbox_storage::agent_records::rules::agent_texts_match
pub fn read_agent(
    document: &Document,
    repairs: AgentRowRepairs,
) -> Result<Agent, SandboxStoreError> {
    require_agent_version(document).map_err(SandboxStoreError::Corrupt)?;
    let agent: Agent = mongodb::bson::deserialize_from_bson(
        document
            .get("record")
            .cloned()
            .ok_or_else(|| SandboxStoreError::Corrupt("Agent record missing".into()))?,
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    validate_agent_record(document, agent, repairs)
}

// formal: core — Refuse a decoded Agent when any column of its row says something else. | BSON Document | Read each column in its stored type. Also decided by sandbox_storage::agent_records::rules::agent_texts_match, sandbox_storage::agent_records::rules::agent_state_matches, sandbox_storage::agent_records::rules::agent_lease_matches, sandbox_storage::agent_records::rules::agent_numbers_match. | sandbox_storage::agent_records::rules::agent_row_agrees
pub fn validate_agent_record(
    document: &Document,
    mut agent: Agent,
    repairs: AgentRowRepairs,
) -> Result<Agent, SandboxStoreError> {
    validate_identity(document, &agent)?;
    (repairs.bind_first_message)(document, &mut agent)?;
    operation::hydrate(document, &mut agent)?;
    if let Some(timeout) = &agent.conversation.turn_timeout {
        turn_policy(
            timeout,
            &agent,
            |timeout| timeout.validate().is_ok(),
            |timeout, agent| timeout.binding().matches_incarnation(agent),
        )
        .map_err(|refusal| match refusal {
            TurnPolicyRefusal::Invalid => SandboxStoreError::Corrupt("invalid turn policy".into()),
            TurnPolicyRefusal::OtherIncarnation => SandboxStoreError::Conflict,
        })?;
    }
    agent
        .validate_worktree_recoveries()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    agent
        .work
        .validate_resolved_skills(&agent.profile.content.skills)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let status = record_bson(&agent.status).map_err(SandboxStoreError::Corrupt)?;
    let runtime_generation =
        record_bson(&agent.conversation.runtime_generation).map_err(SandboxStoreError::Corrupt)?;
    let revision = signed(agent.revision, "agent revision").map_err(SandboxStoreError::Corrupt)?;
    let last_seq = signed(agent.conversation.last_seq, "agent log sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    let lease = agent.work.lease.as_ref();
    let lease_fence = lease
        .map(|lease| signed(lease.fence, "agent work lease fence"))
        .transpose()
        .map_err(SandboxStoreError::Corrupt)?;
    let next_fence = signed(agent.work.next_fence, "agent work next fence")
        .map_err(SandboxStoreError::Corrupt)?;
    let text = |field| document.get_str(field).ok();
    let number = |field| document.get_i64(field).ok();
    let columns = AgentRowColumns {
        texts: agent_texts_match(
            AgentTexts {
                id: text("_id"),
                owner: text("owner"),
                sandbox: text("sandbox_id"),
                workspace: text("workspace_id"),
                worktree: text("worktree_id"),
                creation_key: text("creation_key"),
                creation_fingerprint: text("creation_fingerprint"),
                updated_at: text("updated_at"),
                work_ready_at: text("work_ready_at"),
            },
            AgentTexts {
                id: agent.id.as_str(),
                owner: agent.owner.as_str(),
                sandbox: agent.sandbox_id.as_str(),
                workspace: agent.workspace_id.as_str(),
                worktree: agent.worktree_id.as_str(),
                creation_key: &agent.creation_key,
                creation_fingerprint: &agent.creation_fingerprint,
                updated_at: agent_updated_at(&agent),
                work_ready_at: &agent.work.ready_at,
            },
        ),
        shard: valid_shard_projection(document, sandbox_shard_id(agent.sandbox_id.as_str())),
        state: agent_state_matches(
            document.get("status"),
            &status,
            document.get_bool("work_pending").ok(),
            operation::work_pending(&agent),
            document.get("runtime_generation"),
            &runtime_generation,
            Bson::eq,
        ),
        lease: agent_lease_matches(
            StoredLease {
                holder: lease_column(document, "work_lease_holder"),
                fence: lease_column(document, "work_lease_fence"),
                expires_at: lease_column(document, "work_lease_expires_at"),
            },
            lease.zip(lease_fence).map(|(lease, fence)| HeldLease {
                holder: &lease.holder,
                fence,
                expires_at: &lease.expires_at,
            }),
        ),
        numbers: agent_numbers_match(
            AgentNumbers {
                next_fence: number("work_next_fence"),
                revision: number("revision"),
                last_seq: number("last_seq"),
            },
            AgentNumbers {
                next_fence,
                revision,
                last_seq,
            },
        ),
    };
    if !agent_row_agrees(columns) {
        return Err(SandboxStoreError::Corrupt(
            "agent query fields disagree with its aggregate".into(),
        ));
    }
    (repairs.settle_purged_first_message)(document, &mut agent);
    Ok(agent)
}

#[doc(hidden)]
// formal: blocked — Read one lease column with its exact stored type. | MongoDB BSON Document | Preserve absence, null, string, Int64 and other driver variants. | agent_records::agent_columns_preserve_every_bson_type
pub fn lease_column<'a>(document: &'a Document, field: &str) -> LeaseColumn<'a> {
    match document.get(field) {
        None => LeaseColumn::Missing,
        Some(Bson::Null) => LeaseColumn::Null,
        Some(Bson::String(text)) => LeaseColumn::Text(text),
        Some(Bson::Int64(number)) => LeaseColumn::Signed(*number),
        Some(_) => LeaseColumn::Other,
    }
}

// formal: blocked — Encode the Agent without the fields that a replacement keeps. | BSON document | Remove the id, log sequence, format and title fields from the encoded row. | agent_log_writer_commit::an_unread_source_is_never_published
pub fn agent_replacement_fields(agent: &Agent) -> Result<Document, SandboxStoreError> {
    let mut document = agent_document(agent)?;
    document.remove("_id");
    document.remove("last_seq");
    // Revision-only replacements must retain the durable format discriminator.
    document.remove("document_schema_version");
    preserve_title_fields(&mut document);
    Ok(document)
}

// formal: core — Report a missing Agent, a changed Agent, or a row whose version is unknown. | worktrees::rules::classify_unmatched_write
pub async fn classify_agent_miss(
    collection: &Collection<Document>,
    id: &AgentId,
) -> Result<SandboxStoreError, SandboxStoreError> {
    let retained = collection
        .find_one(doc! { "_id": id.as_str() })
        .projection(doc! { "document_schema_version": 1 })
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .map(|document| require_version(&document));
    match classify_unmatched_write(retained).map_err(SandboxStoreError::Corrupt)? {
        WorktreeMiss::Missing => Ok(SandboxStoreError::NotFound),
        WorktreeMiss::Conflict => Ok(SandboxStoreError::Conflict),
    }
}

// formal: core — Accept the bucket of the Sandbox in either integer width, or an older row without one. | sandbox_storage::agent_records::rules::stored_shard_matches
fn valid_shard_projection(document: &Document, bucket: u16) -> bool {
    // Historical rows remain readable before backfill. Scoped work requires
    // the persisted bucket in its query and cannot claim a missing shard.
    stored_shard_matches(shard_column(document.get("shard_id")), bucket)
}

#[doc(hidden)]
// formal: blocked — Read the shard column in its stored BSON width. | MongoDB BSON | Preserve the exact integer width, missing field and other driver variants. | agent_records::agent_columns_preserve_every_bson_type
pub fn shard_column(stored: Option<&Bson>) -> StoredShard {
    match stored {
        None => StoredShard::Missing,
        Some(Bson::Int32(shard)) => StoredShard::Narrow(*shard),
        Some(Bson::Int64(shard)) => StoredShard::Wide(*shard),
        Some(_) => StoredShard::Other,
    }
}

#[cfg(test)]
#[test]
fn agent_shard_projection_validates_stored_bucket_and_type() {
    assert!(valid_shard_projection(&doc! {}, 37));
    assert!(valid_shard_projection(&doc! {"shard_id": 37_i32}, 37));
    assert!(valid_shard_projection(&doc! {"shard_id": 37_i64}, 37));
    assert!(!valid_shard_projection(&doc! {"shard_id": 38_i32}, 37));
    assert!(!valid_shard_projection(&doc! {"shard_id": "37"}, 37));
}

#[cfg(test)]
mod tests;
