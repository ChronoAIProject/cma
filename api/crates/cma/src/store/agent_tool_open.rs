//! Validate tool attachment against the original or durably dispatched Agent Open.
use crate::store::{
    agent_control_transaction::restart::plan::{
        PinnedRestartDispatch, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
    },
    agents::read_agent,
    sandbox_mongo::{signed, MongoSandboxStore},
};
use cma_core_store::{
    agent_tool_attachment_admission::{
        tool_initial_attachment, tool_live_attachment, InitialOpenAttachment,
    },
    agent_tool_open_admission::{
        tool_open_agent_qualified, tool_open_is_published, tool_open_options_match,
        tool_open_restart_settled, tool_open_runtime_matches, ObservedOpenRuntime, OpenQualification,
    },
    agent_tool_open_fence::{
        tool_open_live_fence, tool_open_pending_fence, tool_open_settled_fence, OpenLease,
        PendingOpenFence,
    },
    agent_tool_open_identity::{
        tool_open_published_row, tool_open_read, tool_open_restart_reply, tool_open_settlement,
        OpenSettlement, RestartOpenReply, ToolOpenRead,
    },
    restart_ready_custody::RetainedRuntime,
};
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AgentStartupReady, SandboxStoreError};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompletePayload, RestartAgentResponse,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;
use serde::de::DeserializeOwned;

use layer2_core::resource_access::ResourceLineage;
use layer2_core::sandbox::{Agent, AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction};

// formal: blocked — Check the original Open before checking its options. | cross-crate call | cma-core-store proves tool_initial_attachment. CMA supplies the original Agent, operation key and lazy option check. | store::agent_access_tools::tests::access_authority_refuses_changed_lineage_provenance_and_open_fence
pub(super) fn matches(lineage: &ResourceLineage, request: &AgentOpenRequest) -> bool {
    let Some(agent) = &lineage.agent else {
        return false;
    };
    tool_initial_attachment(initial_attachment(agent, request), || {
        matches_options(lineage, request)
    })
}

// formal: blocked — Match the digest, original options and requested conversation. | cross-crate call | cma-core-store proves tool_open_options_match. CMA supplies the existing digest validation and lazy runtime options comparison. | store::agent_access_tools::tests::access_authority_refuses_changed_lineage_provenance_and_open_fence
pub(super) fn matches_options(lineage: &ResourceLineage, request: &AgentOpenRequest) -> bool {
    let (Some(agent), Some(tree)) = (&lineage.agent, &lineage.worktree) else {
        return false;
    };
    tool_open_options_match(
        request.has_valid_sha256(),
        &request.options,
        || crate::sandbox::runtime_options(agent, &lineage.sandbox, tree),
        |requested, observed| requested == &observed,
        request.resume_conversation.as_deref(),
        agent.conversation.conversation_id.as_deref(),
    )
}

// formal: blocked — Require the matching Open and its published generation. | cross-crate call | cma-core-store proves tool_open_is_published. CMA supplies attachment validation and the two retained generation fields. | store::agent_access_tools::tests::mongo_agent_access_tools_require_confirmed_open_and_preserve_worker_takeover
pub(super) fn published(lineage: &ResourceLineage, request: &AgentOpenRequest) -> bool {
    let Some(agent) = &lineage.agent else {
        return false;
    };
    tool_open_is_published(matches(lineage, request), || {
        (
            agent.conversation.runtime_generation,
            lineage
                .sandbox
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.provision_generation),
        )
    })
}

// formal: blocked — Read the live start fence only for the original positive request. | cross-crate call | cma-core-store proves tool_live_attachment. CMA supplies the lease and clock observation. | store::agent_access_tools::tests::access_authority_refuses_changed_lineage_provenance_and_open_fence
pub(super) fn valid_fence(agent: &Agent, request: &AgentOpenRequest, fence: u64) -> bool {
    tool_live_attachment(initial_attachment(agent, request), fence, || live_start_fence(agent))
}

// formal: no decision — Project the original operation incarnation, Agent status and active lease kind.
fn initial_attachment(agent: &Agent, request: &AgentOpenRequest) -> InitialOpenAttachment {
    InitialOpenAttachment {
        incarnation: AgentProcessAction::Open.incarnation(agent.id.as_str(), &request.operation_id),
        status: agent.status,
        operation: agent.operation_lease().map(|lease| lease.op_kind),
    }
}

pub(super) fn live_start_fence(agent: &Agent) -> Option<u64> {
    let lease = agent.operation_lease()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    let now = i64::try_from(now).ok()?;
    tool_open_live_fence(agent.status, open_lease_values(lease), now)
}

// formal: no decision — Copy the original operation, phase, time bounds and fence.
fn open_lease_values(lease: &ActiveOpLease) -> OpenLease {
    OpenLease {
        kind: lease.op_kind,
        phase: lease.phase,
        expires_at: lease.lease_until_ms,
        deadline_at: lease.deadline_at_ms,
        fence: lease.op_fence,
    }
}

pub(super) fn settled_initial_fence(agent: &Agent, fence: u64) -> bool {
    tool_open_settled_fence(
        agent.status,
        agent.operation_lease().is_some(),
        agent.operation_fence(),
        fence,
    )
}

/// Open authority carried by the typed dispatch and reused during publication replay.
pub(in crate::store) struct OpenIdentity<'a> {
    pub effect_id: &'a str,
    pub request_sha256: &'a str,
    pub provenance: &'a MutationProvenance,
    pub conversation_id: Option<&'a str>,
    pub write_fence: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::store) enum OpenPublication {
    Pending,
    Published,
}

/// Read the exact dispatch or settled witness in the caller's lineage session.
/// Callers that write must still fence that lineage in the same transaction.
pub(in crate::store) async fn read_verified(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> Result<Option<OpenPublication>, SandboxStoreError> {
    read_verified_mode(store, session, lineage, expected, false).await
}

pub(in crate::store) async fn read_verified_setup(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> Result<Option<OpenPublication>, SandboxStoreError> {
    read_verified_mode(store, session, lineage, expected, true).await
}

async fn read_verified_mode(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
    allow_starting_takeover: bool,
) -> Result<Option<OpenPublication>, SandboxStoreError> {
    let Some(agent) = qualified_agent(lineage, expected) else {
        return Ok(None);
    };
    let revision =
        signed(agent.revision, "Open witness revision").map_err(SandboxStoreError::Corrupt)?;
    let result = store.agents.aggregate([
        doc! {"$match": {
            "_id": agent.id.as_str(), "owner": agent.owner.as_str(),
            "sandbox_id": agent.sandbox_id.as_str(),
            "workspace_id": agent.workspace_id.as_str(), "worktree_id": agent.worktree_id.as_str(),
            "revision": revision, "status": agent.status.name(),
            "channel_reuse_cleanup_execution": {"$exists": false},
            "channel_history_seal": {"$exists": false},
        }},
        doc! {"$set": {"open_read_clock_ms": {"$toLong": "$$NOW"}}},
    ]).session(&mut *session).await.map_err(unavailable)?;
    let mut cursor = result;
    if !cursor.advance(&mut *session).await.map_err(unavailable)? {
        return Ok(None);
    }
    let row: Document = cursor.deserialize_current().map_err(unavailable)?;
    match tool_open_read(agent.status) {
        ToolOpenRead::Pending if read_agent(&row)? == *agent => {
            pending(&row, lineage, expected, allow_starting_takeover)
        }
        ToolOpenRead::Published => verify_published_row(&row, lineage, expected),
        ToolOpenRead::Pending | ToolOpenRead::Absent => Ok(None),
    }
}

/// Verify settlement over the Agent and lineage from one already-read snapshot.
pub(in crate::store) fn verify_published_row(
    row: &Document,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> Result<Option<OpenPublication>, SandboxStoreError> {
    let Some(agent) = qualified_agent(lineage, expected) else {
        return Ok(None);
    };
    if !tool_open_published_row(
        agent.status,
        row.contains_key("channel_reuse_cleanup_execution"),
        row.contains_key("channel_history_seal"),
    ) || read_agent(row)? != *agent
    {
        return Ok(None);
    }
    settled(row, lineage, expected)
}

// formal: blocked — Qualify the original Agent and current Open evidence. | cross-crate call | cma-core-store proves tool_open_agent_qualified. CMA supplies the Worktree lineage and lazy runtime observation. | store::agent_access_tools::tests::numbered_open::tool_open_requires_dispatched_successor_or_completed_receipt
fn qualified_agent<'a>(
    lineage: &'a ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> Option<&'a Agent> {
    let agent = lineage.agent.as_ref()?;
    tool_open_agent_qualified(
        OpenQualification {
            lineage_valid: lineage.validate_worktree_agent(agent).is_ok(),
            stop_requested: agent.requested_stop_reason.is_some(),
            workspace_status: lineage.workspace.as_ref().map(|workspace| workspace.status),
            sandbox_status: lineage.sandbox.status,
            originating_fence: expected.provenance.originating_fence,
            write_fence: expected.write_fence,
            effect_id: expected.effect_id.as_bytes(),
            request_digest: expected.request_sha256.as_bytes(),
        },
        || matches_runtime(lineage, expected.provenance),
    )
    .then_some(agent)
}

// formal: blocked — Match the exact Workspace, runtime binding, boot and Home. | cross-crate call | cma-core-store proves tool_open_runtime_matches. CMA supplies the original binding and lazy Home codec. | store::agent_access_tools::tests::numbered_open::tool_open_requires_dispatched_successor_or_completed_receipt
fn matches_runtime(lineage: &ResourceLineage, provenance: &MutationProvenance) -> bool {
    let parent = &lineage.sandbox;
    let runtime = &provenance.runtime;
    tool_open_runtime_matches(
        provenance.workspace_id.as_deref(),
        lineage.workspace.as_ref().map(|workspace| workspace.id.as_str()),
        RetainedRuntime {
            sandbox: runtime.sandbox_id.as_str(),
            generation: runtime.generation,
            boot: runtime.boot_id.as_str(),
        },
        runtime.home_identity.as_str(),
        || {
            parent.runtime.as_ref().map(|binding| ObservedOpenRuntime {
                sandbox: parent.id.as_str(),
                generation: binding.provision_generation,
                boot: binding.boot_id.as_deref(),
            })
        },
        || {
            parent.lifecycle.home.as_ref()
                .and_then(|home| home.attachment())
                .and_then(|attachment| attachment.identity().ok())
        },
    )
}

fn pending(
    row: &Document,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
    allow_starting_takeover: bool,
) -> Result<Option<OpenPublication>, SandboxStoreError> {
    let agent = lineage.agent.as_ref().expect("qualified lineage");
    let tree = lineage.worktree.as_ref().expect("qualified lineage");
    let Some(lease) = field::<ActiveOpLease>(row, "op_lease")? else {
        return Ok(None);
    };
    let now = row.get_i64("open_read_clock_ms").map_err(corrupt)?;
    if !tool_open_pending_fence(
        agent.status,
        open_lease_values(&lease),
        now,
        PendingOpenFence {
            allow_starting_takeover,
            current_origin: lease.originating_fence(),
            expected_origin: expected.provenance.originating_fence,
            expected_write: expected.write_fence,
        },
    ) {
        return Ok(None);
    }
    let qualified = match lease.op_kind {
        MajorOpKind::StartAgent if agent.status == AgentStatus::Starting => {
            let Some(payload) = field::<OpenAgentCompletePayload>(row, "startup_open_payload")?
            else {
                return Ok(None);
            };
            let pinned = field::<MutationProvenance>(row, "startup_open_provenance")?;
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
                && content_digest(&payload).map_err(corrupt)? == expected.request_sha256
        }
        MajorOpKind::RestartAgent if agent.status == AgentStatus::Restarting => {
            let Some(dispatch) = field::<PinnedRestartDispatch>(row, PINNED_RESTART_DISPATCH)?
            else {
                return Ok(None);
            };
            dispatch.operation_id == lease.op_id && restart_matches(lineage, expected, &dispatch)?
        }
        _ => false,
    };
    Ok(qualified.then_some(OpenPublication::Pending))
}

// formal: blocked — Qualify restart settlement before publishing the Open. | cross-crate call | cma-core-store proves tool_open_restart_settled. CMA decodes the lease, dispatch and finality and reads the separate startup witness. | store::agent_access_tools::tests::numbered_open::tool_open_requires_dispatched_successor_or_completed_receipt
fn settled(
    row: &Document,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> Result<Option<OpenPublication>, SandboxStoreError> {
    let agent = lineage.agent.as_ref().expect("qualified lineage");
    let tree = lineage.worktree.as_ref().expect("qualified lineage");
    if tree.status != WorktreeStatus::Ready
        || expected.conversation_id.is_none()
        || agent.conversation.conversation_id.as_deref() != expected.conversation_id
    {
        return Ok(None);
    }
    let Ok(lease) = row.get_document("op_lease") else {
        return Ok(None);
    };
    if number(lease, "op_fence") != Some(expected.write_fence) {
        return Ok(None);
    }
    let settlement = row.get_document("agent_settled_operation").ok();
    if lease.get_str("op_kind").ok() == Some("restart_agent") {
        let Some(settlement) = settlement else {
            return Ok(None);
        };
        let Some(dispatch) = field::<PinnedRestartDispatch>(row, SETTLED_RESTART_DISPATCH)? else {
            return Ok(None);
        };
        let operation_id = dispatch.operation_id.as_str();
        let qualified = tool_open_restart_settled(
            lease.get_str("op_id").ok(),
            operation_id,
            expected.write_fence,
            agent.revision,
            || settlement_values(settlement),
            || restart_matches(lineage, expected, &dispatch),
            || restart_finality(row, expected, agent),
        )?;
        return Ok(qualified.then_some(OpenPublication::Published));
    }
    // Startup clears the active lease fields after writing its own Ready receipt.
    if lease.contains_key("op_id") || lease.contains_key("op_kind") {
        return Ok(None);
    }
    let Ok(witness) = row.get_document("startup_ready_receipt") else {
        return Ok(None);
    };
    let Some(proof) = field::<AgentStartupReady>(witness, "proof")? else {
        return Ok(None);
    };
    let pinned = field::<MutationProvenance>(witness, "open_provenance")?;
    let operation_id = witness.get_str("operation_id").map_err(corrupt)?;
    let effect = DeterministicKeyTree::new(
        agent.id.as_str(),
        operation_id,
        expected.provenance.originating_fence,
    )
    .supervisor_operation_key("open_agent_complete");
    let settlement_matches = settlement.is_none_or(|settlement| {
        tool_open_settlement(
            settlement_values(settlement),
            operation_id,
            expected.write_fence,
            agent.revision,
        )
    });
    let qualified = !operation_id.is_empty()
        && settlement_matches
        && number(witness, "originating_fence") == Some(expected.provenance.originating_fence)
        && witness.get_str("open_request_sha256").ok() == Some(expected.request_sha256)
        && witness.get_str("agent_created_at").ok() == Some(agent.created_at.as_str())
        && pinned.as_ref() == Some(expected.provenance)
        && proof.agent_id == agent.id
        && proof.effect_key == expected.effect_id
        && effect.as_str() == expected.effect_id
        && proof.open_request_sha256 == expected.request_sha256
        && proof.authority_fence == expected.write_fence
        && Some(proof.conversation_id.as_str()) == expected.conversation_id
        && Some(proof.runtime_generation) == agent.conversation.runtime_generation
        && proof.worktree_path == tree.path
        && proof.worktree_branch == tree.branch
        && proof.worktree_base_commit == tree.base_commit;
    Ok(qualified.then_some(OpenPublication::Published))
}

// formal: no decision — Project the optional existing operation, fence and observation fields.
fn settlement_values(settlement: &Document) -> OpenSettlement<'_> {
    OpenSettlement {
        operation: settlement.get_str("operation_id").ok(),
        fence: number(settlement, "op_fence"),
        generation: number(settlement, "observation_generation"),
    }
}

fn restart_matches(
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
    dispatch: &PinnedRestartDispatch,
) -> Result<bool, SandboxStoreError> {
    let agent = lineage.agent.as_ref().expect("qualified lineage");
    let tree = lineage.worktree.as_ref().expect("qualified lineage");
    let effect = DeterministicKeyTree::new(
        agent.id.as_str(),
        &dispatch.operation_id,
        expected.provenance.originating_fence,
    )
    .supervisor_operation_key("restart_agent");
    Ok(tree.status == WorktreeStatus::Ready
        && dispatch.write_fence == expected.write_fence
        && dispatch.provenance == *expected.provenance
        && dispatch.payload.rt_op_id == expected.effect_id
        && effect.as_str() == expected.effect_id
        && dispatch.payload_sha256 == expected.request_sha256
        && content_digest(&dispatch.payload).map_err(corrupt)? == expected.request_sha256
        && dispatch.payload.agent.agent_id.as_str() == agent.id.as_str()
        && Some(dispatch.payload.agent.conversation_id.0.as_ref()) == expected.conversation_id
        && agent.conversation.conversation_id.as_deref() == expected.conversation_id
        && dispatch.attachment.operation_id == expected.effect_id
        && dispatch.attachment.resume_conversation.as_deref() == expected.conversation_id
        && dispatch.attachment.has_valid_sha256()
        && dispatch.attachment.options
            == crate::sandbox::runtime_options(agent, &lineage.sandbox, tree))
}

fn restart_finality(
    row: &Document,
    expected: &OpenIdentity<'_>,
    agent: &Agent,
) -> Result<bool, SandboxStoreError> {
    let Ok(witness) = row.get_document("agent_restart_finality") else {
        return Ok(false);
    };
    let Some(reply) = field::<RestartAgentResponse>(witness, "response")? else {
        return Ok(false);
    };
    Ok(witness.get_str("operation").ok() == Some("restart")
        && field::<MutationProvenance>(witness, "provenance")?.as_ref()
            == Some(expected.provenance)
        && tool_open_restart_reply(
            RestartOpenReply {
                fence: reply.authority_fence,
                effect: &reply.receipt.rt_op_id,
                agent: reply.receipt.reopened.agent_id.as_str(),
                conversation: Some(reply.receipt.reopened.conversation_id.0.as_ref()),
            },
            RestartOpenReply {
                fence: expected.write_fence,
                effect: expected.effect_id,
                agent: agent.id.as_str(),
                conversation: expected.conversation_id,
            },
        ))
}

fn field<T: DeserializeOwned>(
    document: &Document,
    name: &str,
) -> Result<Option<T>, SandboxStoreError> {
    document
        .get(name)
        .cloned()
        .map(mongodb::bson::deserialize_from_bson)
        .transpose()
        .map_err(corrupt)
}

fn number(document: &Document, name: &str) -> Option<u64> {
    let value = match document.get(name)? {
        Bson::Int64(value) => *value,
        Bson::Int32(value) => i64::from(*value),
        _ => return None,
    };
    u64::try_from(value).ok().filter(|value| *value > 0)
}

fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(format!("invalid Agent Open witness: {error}"))
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
