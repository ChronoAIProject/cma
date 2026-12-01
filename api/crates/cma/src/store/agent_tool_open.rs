//! Validate tool attachment against the original or durably dispatched Agent Open.
use crate::store::{
    agent_control_transaction::restart::plan::{
        PinnedRestartDispatch, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
    },
    agents::read_agent,
    sandbox_mongo::{signed, MongoSandboxStore},
};
use layer2_core::profiles::content_digest;
use layer2_core::resource_access::ResourceLineage;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, AgentStatus, AgentWorkStep, SandboxStatus, WorkspaceStatus, WorktreeStatus,
};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompletePayload, RestartAgentResponse,
};
use layer3_adapter::{AgentOpenRequest, AgentProcessAction};
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;
use serde::de::DeserializeOwned;

pub(super) fn matches(lineage: &ResourceLineage, request: &AgentOpenRequest) -> bool {
    let (Some(agent), Some(tree)) = (&lineage.agent, &lineage.worktree) else {
        return false;
    };
    initial_attachment(agent, request)
        && request.has_valid_sha256()
        && request.options == crate::sandbox::runtime_options(agent, &lineage.sandbox, tree)
        && request
            .resume_conversation
            .as_ref()
            .is_none_or(|id| agent.conversation.conversation_id.as_ref() == Some(id))
}

pub(super) fn published(lineage: &ResourceLineage, request: &AgentOpenRequest) -> bool {
    lineage.agent.as_ref().is_some_and(|agent| {
        matches(lineage, request)
            && agent.conversation.runtime_generation.is_some()
            && agent.conversation.runtime_generation
                == lineage
                    .sandbox
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.provision_generation)
    })
}

pub(super) fn valid_fence(agent: &Agent, request: &AgentOpenRequest, fence: u64) -> bool {
    initial_attachment(agent, request)
        && fence > 0
        && agent
            .work
            .lease
            .as_ref()
            .map_or(agent.work.next_fence == fence, |lease| {
                lease.fence == fence
                    && layer2_core::seconds_from_rfc3339(&lease.expires_at).is_some_and(|expiry| {
                        std::time::UNIX_EPOCH + std::time::Duration::from_secs(expiry)
                            > std::time::SystemTime::now()
                    })
            })
}

fn initial_attachment(agent: &Agent, request: &AgentOpenRequest) -> bool {
    AgentProcessAction::Open.incarnation(agent.id.as_str(), &request.operation_id) == Some(1)
        && !matches!(
            agent.work.step,
            AgentWorkStep::RestartConversation | AgentWorkStep::RestartTeardown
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
    match agent.status.name() {
        "starting" | "restarting" if read_agent(&row)? == *agent => {
            pending(&row, lineage, expected)
        }
        "ready" | "working" | "waiting_approval" => verify_published_row(&row, lineage, expected),
        _ => Ok(None),
    }
}

/// Verify settlement from the caller's single snapshot.
pub(in crate::store) fn verify_published_row(
    row: &Document,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> Result<Option<OpenPublication>, SandboxStoreError> {
    let Some(agent) = qualified_agent(lineage, expected) else {
        return Ok(None);
    };
    if !matches!(
        agent.status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) || row.contains_key("channel_reuse_cleanup_execution")
        || row.contains_key("channel_history_seal")
        || read_agent(row)? != *agent
    {
        return Ok(None);
    }
    settled(row, lineage, expected)
}

fn qualified_agent<'a>(
    lineage: &'a ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> Option<&'a Agent> {
    let agent = lineage.agent.as_ref()?;
    (lineage.validate_worktree_agent(agent).is_ok()
        && agent.requested_stop_reason.is_none()
        && lineage
            .workspace
            .as_ref()
            .is_some_and(|workspace| workspace.status == WorkspaceStatus::Ready)
        && lineage.sandbox.status == SandboxStatus::Active
        && matches_runtime(lineage, expected.provenance)
        && expected.provenance.originating_fence > 0
        && expected.provenance.originating_fence <= expected.write_fence
        && digest(expected.effect_id)
        && digest(expected.request_sha256))
    .then_some(agent)
}

fn matches_runtime(lineage: &ResourceLineage, provenance: &MutationProvenance) -> bool {
    let parent = &lineage.sandbox;
    let runtime = &provenance.runtime;
    lineage
        .workspace
        .as_ref()
        .is_some_and(|workspace| provenance.workspace_id.as_deref() == Some(workspace.id.as_str()))
        && runtime.sandbox_id == parent.id.as_str()
        && runtime.generation > 0
        && parent.runtime.as_ref().is_some_and(|binding| {
            binding.provision_generation == Some(runtime.generation)
                && binding.valid_boot_id()
                && binding.boot_id.as_deref() == Some(runtime.boot_id.as_str())
        })
        && parent
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|attachment| attachment.identity().ok())
            .as_deref()
            == Some(runtime.home_identity.as_str())
}

fn pending(
    row: &Document,
    lineage: &ResourceLineage,
    expected: &OpenIdentity<'_>,
) -> Result<Option<OpenPublication>, SandboxStoreError> {
    let agent = lineage.agent.as_ref().expect("qualified lineage");
    let tree = lineage.worktree.as_ref().expect("qualified lineage");
    let Some(lease) = field::<ActiveOpLease>(row, "op_lease")? else {
        return Ok(None);
    };
    let now = row.get_i64("open_read_clock_ms").map_err(corrupt)?;
    if lease.phase != OpExecPhase::Executing
        || lease.op_fence != expected.write_fence
        || lease.originating_fence() != expected.provenance.originating_fence
        || lease.lease_until_ms <= now
        || lease.deadline_at_ms <= now
    {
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
                && lineage.workspace.as_ref().is_some_and(|workspace| {
                    payload.resources.worktree.workspace == workspace.name
                        && workspace.resolved_commit.as_ref() == Some(&payload.resources.base)
                })
                && payload.resources.worktree.name == tree.name
                && payload.rt_op_id == expected.effect_id
                && lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("open_agent_complete")
                    .as_str()
                    == expected.effect_id
                && content_digest(&payload).map_err(corrupt)? == expected.request_sha256
        }
        MajorOpKind::RestartAgent => {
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
    if lease.get_str("op_kind").ok() == Some("restart_agent") {
        let Some(dispatch) = field::<PinnedRestartDispatch>(row, SETTLED_RESTART_DISPATCH)? else {
            return Ok(None);
        };
        let runtime = lineage.sandbox.runtime.as_ref().expect("qualified runtime");
        let operation_id = dispatch.operation_id.as_str();
        let qualified = lease.get_str("op_id").ok() == Some(operation_id)
            && matches_settlement(row, operation_id, expected.write_fence, agent.revision)
            && restart_matches(lineage, expected, &dispatch)?
            && restart_finality(row, expected, agent)?
            && restart_attachment_matches(
                row,
                expected,
                &runtime.runtime_id,
                agent.conversation.runtime_generation,
            );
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
    let qualified = !operation_id.is_empty()
        && matches_settlement(row, operation_id, expected.write_fence, agent.revision)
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

fn matches_settlement(row: &Document, operation_id: &str, fence: u64, revision: u64) -> bool {
    row.get_document("agent_settled_operation")
        .is_ok_and(|settlement| {
            settlement.get_str("operation_id").ok() == Some(operation_id)
                && number(settlement, "op_fence") == Some(fence)
                && number(settlement, "observation_generation")
                    .is_some_and(|observed| observed <= revision)
        })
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
        && reply.authority_fence == expected.write_fence
        && reply.receipt.rt_op_id == expected.effect_id
        && reply.receipt.reopened.agent_id.as_str() == agent.id.as_str()
        && Some(reply.receipt.reopened.conversation_id.0.as_ref()) == expected.conversation_id)
}

fn restart_attachment_matches(
    row: &Document,
    expected: &OpenIdentity<'_>,
    runtime_id: &str,
    conversation_generation: Option<u64>,
) -> bool {
    row.get_document("runtime_attachment")
        .is_ok_and(|attachment| {
            number(attachment, "version") == Some(1)
                && attachment.get_str("runtime_id").ok() == Some(runtime_id)
                && number(attachment, "provision_generation")
                    == Some(expected.provenance.runtime.generation)
                && attachment.get_str("boot_id").ok()
                    == Some(expected.provenance.runtime.boot_id.as_str())
                && attachment.get_str("rt_op_id").ok() == Some(expected.effect_id)
                && number(attachment, "authority_fence") == Some(expected.write_fence)
                && attachment.get_str("conversation_id").ok() == expected.conversation_id
                && conversation_generation.is_some_and(|generation| {
                    number(attachment, "conversation_generation") == Some(generation)
                })
        })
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

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(format!("invalid Agent Open witness: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{matches_settlement, restart_attachment_matches, OpenIdentity};
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity};
    use mongodb::bson::{doc, Document};

    #[test]
    fn restart_checks_independent_runtime_and_conversation_generations() {
        let provenance = MutationProvenance {
            originating_fence: 1,
            runtime: RuntimeIdentity {
                sandbox_id: "sandbox".into(),
                generation: 1,
                boot_id: "boot".into(),
                home_identity: "home".into(),
            },
            workspace_id: Some("workspace".into()),
        };
        let expected = OpenIdentity {
            effect_id: "restart",
            request_sha256: "digest",
            provenance: &provenance,
            conversation_id: Some("conversation"),
            write_fence: 2,
        };
        let row = doc! {"runtime_attachment": {
            "version": 1, "runtime_id": "runtime", "provision_generation": 1,
            "boot_id": "boot", "rt_op_id": "restart", "authority_fence": 2,
            "conversation_id": "conversation", "conversation_generation": 3,
        }};
        for (runtime, generation, accepted) in [
            ("runtime", Some(3), true),
            ("runtime", Some(1), false),
            ("old-runtime", Some(3), false),
        ] {
            let matched = restart_attachment_matches(&row, &expected, runtime, generation);
            assert_eq!(matched, accepted);
        }
    }

    #[test]
    fn open_requires_the_exact_settlement_under_the_observed_revision() {
        let row = doc! { "agent_settled_operation": {
            "operation_id": "startup", "op_fence": 2_i64, "observation_generation": 3_i64,
        }};
        assert!(matches_settlement(&row, "startup", 2, 3));
        assert!(matches_settlement(&row, "startup", 2, 4));
        assert!(!matches_settlement(&row, "restart", 2, 4));
        assert!(!matches_settlement(&row, "startup", 1, 4));
        assert!(!matches_settlement(&row, "startup", 2, 2));
        assert!(!matches_settlement(&Document::new(), "startup", 2, 4));
        assert!(!matches_settlement(
            &doc! { "agent_settled_operation": "invalid" },
            "startup",
            2,
            4,
        ));
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
