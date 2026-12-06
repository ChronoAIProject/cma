//! Single-snapshot read-only MCP setup discovery without transaction abort overhead.
use futures_util::TryStreamExt;
use layer2_core::profiles::content_digest;
use layer2_core::resource_access::{
    ResourceAccessSnapshot, ResourceLineage, ResourceTarget, MAX_ACTIVE_RESOURCE_SHARES,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::AgentProvenanceSnapshot;
use layer2_core::sandbox::{Agent, AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompletePayload};
use mongodb::bson::Bson;
use mongodb::options::ReadConcern;
use serde::de::DeserializeOwned;
use tokio::time::{timeout_at, Instant};

use super::execution::remaining_until;
use super::operations::require_conversation;
use super::*;
use crate::store::agent_log::read_entry;
use crate::store::agent_provenance::read as read_creation;
use crate::store::agent_tool_open::{verify_published_row, OpenIdentity};
use crate::store::agents::read_agent;
use crate::store::resource_access::records::{read_policy, read_share};
use crate::store::sandbox_mongo::{
    AGENTS, AGENT_LOG, RESOURCE_POLICIES, RESOURCE_SHARES, SANDBOXES, WORKSPACES, WORKTREES,
};
use crate::store::sandboxes::read_sandbox;
use crate::store::workspaces::read_workspace;
use crate::store::worktrees::read_worktree;

const BATCH_DOCUMENT_BYTES: i32 = 64 * 1024;
const JOINED_FIELDS: [&str; 8] = [
    "agent",
    "worktree",
    "workspace",
    "sandbox",
    "policy",
    "shares",
    "creation",
    "first_log",
];

pub(super) enum FastSetup {
    Confirmed,
    Refused,
    Erasing,
    Unavailable(&'static str),
    Fallback,
}

fn bounded_document() -> Document {
    let oversized = doc! {"$gt": [{"$bsonSize": "$$ROOT"}, BATCH_DOCUMENT_BYTES]};
    doc! {
        "oversized": oversized.clone(),
        "document": {"$cond": [oversized, Bson::Null, "$$ROOT"]},
    }
}

fn lookup(collection: &str, local: &str, name: &str) -> Document {
    doc! {"$lookup": {
        "from": collection, "localField": local, "foreignField": "_id", "as": name,
        "pipeline": [{"$limit": 2}, {"$replaceWith": bounded_document()}],
    }}
}

fn selector_matches(var: &str) -> Document {
    doc! {"$cond": [
        {"$isArray": "$selector_id"},
        {"$in": [var, "$selector_id"]},
        {"$eq": ["$selector_id", var]},
    ]}
}

fn setup_pipeline(record_id: &str) -> Vec<Document> {
    vec![
        doc! {"$match": {"_id": record_id}},
        doc! {"$replaceWith": {"tool": bounded_document(), "agent_id": "$agent_id"}},
        doc! {"$lookup": {
            "from": AGENTS, "localField": "agent_id", "foreignField": "_id", "as": "agent",
            "pipeline": [
                {"$limit": 2},
                {"$set": {"open_read_clock_ms": {"$toLong": "$$NOW"}}},
                {"$replaceWith": bounded_document()},
            ],
        }},
        doc! {"$set": {"_agent0": {"$arrayElemAt": ["$agent", 0]}}},
        lookup(WORKTREES, "_agent0.document.record.worktree_id", "worktree"),
        lookup(
            WORKSPACES,
            "_agent0.document.record.workspace_id",
            "workspace",
        ),
        lookup(SANDBOXES, "_agent0.document.record.sandbox_id", "sandbox"),
        lookup(
            RESOURCE_POLICIES,
            "_agent0.document.record.sandbox_id",
            "policy",
        ),
        doc! {"$lookup": {
            "from": RESOURCE_SHARES,
            "localField": "_agent0.document.record.sandbox_id", "foreignField": "sandbox_id",
            "let": {"sandbox_id": "$_agent0.document.record.sandbox_id", "agent_id": "$agent_id"},
            "as": "shares",
            "pipeline": [
                {"$match": {"revoked": false, "$or": [
                    {"selector_kind": "agent", "$expr": selector_matches("$$agent_id")},
                    {"selector_kind": "sandbox", "$expr": selector_matches("$$sandbox_id")},
                ]}},
                {"$sort": {"_id": 1}},
                {"$limit": MAX_ACTIVE_RESOURCE_SHARES as i64 + 1},
                {"$replaceWith": bounded_document()},
            ],
        }},
        lookup("agent_creation_provenance", "agent_id", "creation"),
        doc! {"$lookup": {
            "from": AGENT_LOG, "localField": "agent_id", "foreignField": "agent_id",
            "as": "first_log",
            "pipeline": [
                {"$match": {"seq": 1_i64}}, {"$limit": 2},
                {"$replaceWith": bounded_document()},
            ],
        }},
        doc! {"$unset": "_agent0"},
    ]
}

impl MongoAgentAccessToolSource {
    pub(super) async fn setup_fast(&self, capability: &str, deadline: Instant) -> FastSetup {
        let Some(remaining) = remaining_until(deadline) else {
            return FastSetup::Unavailable("deadline_exceeded");
        };
        let pipeline = setup_pipeline(&records::hash(capability));
        let row = match timeout_at(deadline, async {
            let mut cursor = self
                .store
                .agent_access_tools
                .aggregate(pipeline)
                .read_concern(ReadConcern::snapshot())
                .max_time(remaining)
                .await?;
            cursor.try_next().await
        })
        .await
        {
            Ok(Ok(Some(row))) => row,
            Ok(Ok(None)) => return FastSetup::Refused,
            Ok(Err(_)) => return FastSetup::Fallback,
            Err(_) => return FastSetup::Unavailable("deadline_exceeded"),
        };
        let Ok(tool) = row.get_document("tool") else {
            return FastSetup::Fallback;
        };
        if matches!(tool.get_bool("oversized"), Ok(true)) || has_oversized(&row) {
            return FastSetup::Fallback;
        }
        let Ok(tool_doc) = tool.get_document("document") else {
            return FastSetup::Refused;
        };
        let Ok(record) = self.records.read(tool_doc) else {
            return FastSetup::Refused;
        };
        let Some(agent_doc) = single(&row, "agent").ok().flatten() else {
            return FastSetup::Refused;
        };
        let Some(snapshot) = decode_snapshot(&record.scope.creation.agent_id, &row, agent_doc)
        else {
            return FastSetup::Refused;
        };
        let Ok(scope) = validation::scope(
            &snapshot,
            &RuntimeHandle(record.scope.runtime.runtime_id.clone()),
        ) else {
            return FastSetup::Refused;
        };
        match self
            .require_owner_available(&snapshot.resource.lineage.sandbox.owner)
            .await
        {
            Ok(()) => {}
            Err(Error::Erasing) => return FastSetup::Erasing,
            Err(Error::Unavailable) => return FastSetup::Unavailable("storage_unavailable"),
            Err(_) => return FastSetup::Refused,
        }
        if scope != record.scope {
            return FastSetup::Refused;
        }
        let lineage = &snapshot.resource.lineage;
        if let Some(numbered) = record.numbered.as_ref() {
            let (Some(agent), Some(tree)) = (lineage.agent.as_ref(), lineage.worktree.as_ref())
            else {
                return FastSetup::Refused;
            };
            if record.request.options
                != crate::sandbox::runtime_options(agent, &lineage.sandbox, tree)
                || !record.request.has_valid_sha256()
            {
                return FastSetup::Refused;
            }
            let conversation = if agent.status == AgentStatus::Starting {
                record.request.resume_conversation.as_deref()
            } else {
                record
                    .request
                    .resume_conversation
                    .as_deref()
                    .or(record.conversation.as_deref())
            };
            let expected = OpenIdentity {
                effect_id: &record.request.operation_id,
                request_sha256: &numbered.payload_sha256,
                provenance: &numbered.provenance,
                conversation_id: conversation,
                write_fence: record.fence,
            };
            return match agent.status {
                AgentStatus::Starting => {
                    if matches_agent_index(agent_doc, agent)
                        && verify_starting_row(agent_doc, lineage, &expected)
                    {
                        FastSetup::Confirmed
                    } else {
                        FastSetup::Refused
                    }
                }
                AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval => {
                    if matches_agent_index(agent_doc, agent)
                        && matches!(
                            verify_published_row(agent_doc, lineage, &expected),
                            Ok(Some(_))
                        )
                    {
                        FastSetup::Confirmed
                    } else {
                        FastSetup::Refused
                    }
                }
                AgentStatus::Restarting => FastSetup::Fallback,
                _ => FastSetup::Refused,
            };
        }
        if Self::is_restart_attachment(&record.request) {
            return FastSetup::Fallback;
        }
        let valid = if record.conversation.is_none() {
            validation::request(&snapshot, &record.request, record.fence).is_ok()
        } else {
            require_conversation(&snapshot, record.conversation.as_deref(), false).is_ok()
        };
        if valid {
            FastSetup::Confirmed
        } else {
            FastSetup::Refused
        }
    }
}

fn has_oversized(row: &Document) -> bool {
    JOINED_FIELDS.iter().any(|field| {
        row.get_array(field).is_ok_and(|values| {
            values.iter().any(|value| {
                value
                    .as_document()
                    .is_some_and(|doc| matches!(doc.get_bool("oversized"), Ok(true)))
            })
        })
    })
}

fn decode_snapshot(
    id: &AgentId,
    row: &Document,
    agent_doc: &Document,
) -> Option<AgentProvenanceSnapshot> {
    let agent = read_agent(agent_doc).ok()?;
    let worktree = read_worktree(single(row, "worktree").ok()??).ok()?;
    let workspace = read_workspace(single(row, "workspace").ok()??).ok()?;
    let sandbox = read_sandbox(single(row, "sandbox").ok()??).ok()?;
    let lineage = ResourceLineage {
        sandbox,
        workspace: Some(workspace),
        worktree: Some(worktree),
        agent: Some(agent),
    };
    let target = ResourceTarget::Agent {
        agent_id: id.clone(),
    };
    lineage.validate(&target).ok()?;
    let policy = single(row, "policy")
        .ok()?
        .map(read_policy)
        .transpose()
        .ok()?;
    let mut shares = Vec::new();
    for value in row.get_array("shares").ok()? {
        shares.push(read_share(&lineage.sandbox.id, wrapped(value).ok()?).ok()?);
        if shares.len() > MAX_ACTIVE_RESOURCE_SHARES {
            return None;
        }
    }
    let resource = ResourceAccessSnapshot {
        lineage,
        policy,
        shares,
    };
    resource.scope(&target).ok()?;
    let creation = single(row, "creation")
        .ok()?
        .map(read_creation)
        .transpose()
        .ok()?;
    let first_log = single(row, "first_log")
        .ok()?
        .map(read_entry)
        .transpose()
        .ok()?;
    Some(AgentProvenanceSnapshot {
        resource,
        creation,
        first_log,
    })
}

fn matches_agent_index(row: &Document, agent: &Agent) -> bool {
    let rev_matches = match row.get("revision") {
        Some(Bson::Int64(value)) => u64::try_from(*value).ok() == Some(agent.revision),
        Some(Bson::Int32(value)) => u64::try_from(*value).ok() == Some(agent.revision),
        _ => false,
    };
    rev_matches
        && row.get_str("_id").ok() == Some(agent.id.as_str())
        && row.get_str("owner").ok() == Some(agent.owner.as_str())
        && row.get_str("sandbox_id").ok() == Some(agent.sandbox_id.as_str())
        && row.get_str("workspace_id").ok() == Some(agent.workspace_id.as_str())
        && row.get_str("worktree_id").ok() == Some(agent.worktree_id.as_str())
        && row.get_str("status").ok() == Some(agent.status.name())
        && !row.contains_key("channel_reuse_cleanup_execution")
        && !row.contains_key("channel_history_seal")
}

fn verify_starting_row(
    row: &Document,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> bool {
    let (Some(agent), Some(tree), Some(workspace)) = (
        lineage.agent.as_ref(),
        lineage.worktree.as_ref(),
        lineage.workspace.as_ref(),
    ) else {
        return false;
    };
    let parent = &lineage.sandbox;
    let runtime = &expected.provenance.runtime;
    if lineage.validate_worktree_agent(agent).is_err()
        || agent.requested_stop_reason.is_some()
        || workspace.status != WorkspaceStatus::Ready
        || parent.status != SandboxStatus::Active
        || expected.provenance.workspace_id.as_deref() != Some(workspace.id.as_str())
        || runtime.sandbox_id != parent.id.as_str()
        || runtime.generation == 0
        || !parent.runtime.as_ref().is_some_and(|binding| {
            binding.provision_generation == Some(runtime.generation)
                && binding.valid_boot_id()
                && binding.boot_id.as_deref() == Some(runtime.boot_id.as_str())
        })
        || parent
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|attachment| attachment.identity().ok())
            .as_deref()
            != Some(runtime.home_identity.as_str())
        || expected.provenance.originating_fence == 0
        || expected.provenance.originating_fence > expected.write_fence
        || !is_hex_digest(expected.effect_id)
        || !is_hex_digest(expected.request_sha256)
    {
        return false;
    }
    let Some(lease) = bson_field::<ActiveOpLease>(row, "op_lease") else {
        return false;
    };
    let Ok(now) = row.get_i64("open_read_clock_ms") else {
        return false;
    };
    if lease.phase != OpExecPhase::Executing
        || lease.op_kind != MajorOpKind::StartAgent
        || lease.op_fence != expected.write_fence
        || lease.originating_fence() != expected.provenance.originating_fence
        || lease.lease_until_ms <= now
        || lease.deadline_at_ms <= now
    {
        return false;
    }
    let Some(payload) = bson_field::<OpenAgentCompletePayload>(row, "startup_open_payload") else {
        return false;
    };
    let pinned = bson_field::<MutationProvenance>(row, "startup_open_provenance");
    expected.conversation_id.is_none()
        && tree.status == WorktreeStatus::Creating
        && pinned.as_ref() == Some(expected.provenance)
        && payload.resources.agent_id.as_str() == agent.id.as_str()
        && payload.resources.worktree.name == tree.name
        && payload.rt_op_id == expected.effect_id
        && lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .as_str()
            == expected.effect_id
        && content_digest(&payload).ok().as_deref() == Some(expected.request_sha256)
}

fn bson_field<T: DeserializeOwned>(document: &Document, name: &str) -> Option<T> {
    mongodb::bson::deserialize_from_bson(document.get(name)?.clone()).ok()
}

fn is_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

struct DecodeError;

fn wrapped(value: &Bson) -> std::result::Result<&Document, DecodeError> {
    value
        .as_document()
        .and_then(|wrapper| wrapper.get_document("document").ok())
        .ok_or(DecodeError)
}

fn single<'a>(
    row: &'a Document,
    field: &str,
) -> std::result::Result<Option<&'a Document>, DecodeError> {
    match row.get_array(field).map_err(|_| DecodeError)?.as_slice() {
        [] => Ok(None),
        [value] => wrapped(value).map(Some),
        _ => Err(DecodeError),
    }
}
