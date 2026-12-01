//! An accepted restart outlives the Agent's current control workflow.
use super::restart::plan::{
    PinnedRestartDispatch, RestartRelayPredecessor, SETTLED_RESTART_DISPATCH,
};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use layer2_core::sandbox::{
    store::{
        AgentControlStoreError, AgentRestartAcceptance, AgentRestartSource, AgentRuntimeLineage,
        AgentStartupReady, SandboxStoreError,
    },
    Agent, Worktree,
};
use layer2_core::{DeterministicKeyTree, OperationClaim};
use layer3_adapter::wire::v4::MutationProvenance;
use layer3_adapter::{AgentOpenRequest, RuntimeStatusRequest};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, Document};
use mongodb::Collection;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use crate::store::{
    durability::majority_collection,
    operation::OPERATIONS,
    sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION},
};

pub(super) fn records(store: &MongoSandboxStore) -> Collection<Document> {
    majority_collection(
        &store.client.database(&store.agents.namespace().db),
        OPERATIONS,
    )
}

pub(super) fn key(claim: &OperationClaim) -> Document {
    doc! {
        "subject": claim.subject().as_str(),
        "operation": claim.operation(),
        "key": claim.key(),
    }
}

pub(super) fn operation_id(claim: &OperationClaim) -> String {
    let mut hash = Sha256::new();
    hash.update(b"cma.agent.restart.operation.v1\0");
    for value in [claim.subject().as_str(), claim.operation(), claim.key()] {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value.as_bytes());
    }
    format!("arst_{:x}", hash.finalize())
}

pub(super) fn encode(
    claim: &OperationClaim,
    acceptance: &AgentRestartAcceptance,
) -> Result<Document, AgentControlStoreError> {
    let outcome = serde_json::to_vec(acceptance).map_err(|_| corrupt())?;
    Ok(doc! {
        "_id": key(claim),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "fingerprint": binary(claim.fingerprint().to_vec()),
        "outcome": binary(outcome),
    })
}

pub(super) fn decode(
    claim: &OperationClaim,
    row: &Document,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    if row.get_document("_id").ok() != Some(&key(claim))
        || row.get_i64("document_schema_version").ok() != Some(DOCUMENT_SCHEMA_VERSION)
    {
        return Err(corrupt());
    }
    if row
        .get_binary_generic("fingerprint")
        .map_err(|_| corrupt())?
        .as_slice()
        != claim.fingerprint()
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let acceptance = decode_outcome(row.get_binary_generic("outcome").map_err(|_| corrupt())?)?;
    if acceptance.operation_id != operation_id(claim) {
        return Err(corrupt());
    }
    Ok(acceptance)
}

fn decode_outcome(bytes: &[u8]) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    if let Ok(acceptance) = serde_json::from_slice::<AgentRestartAcceptance>(bytes) {
        if acceptance.source.is_some() {
            return Ok(acceptance);
        }
    }

    let mut outcome: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| corrupt())?;
    let source = outcome
        .as_object_mut()
        .and_then(|record| record.get_mut("source"))
        .ok_or_else(corrupt)?;
    let historical = source.as_object().ok_or_else(corrupt)?;
    if historical.len() != 7
        || historical
            .get("conversation_id")
            .and_then(|value| value.as_str())
            .is_none_or(str::is_empty)
        || ["runtime", "predecessor_open", "predecessor_close"]
            .iter()
            .any(|field| {
                !historical
                    .get(*field)
                    .is_some_and(serde_json::Value::is_object)
            })
        || [
            "worktree_revision",
            "workspace_revision",
            "sandbox_revision",
        ]
        .iter()
        .any(|field| {
            historical
                .get(*field)
                .and_then(serde_json::Value::as_u64)
                .is_none_or(|revision| revision == 0)
        })
    {
        return Err(corrupt());
    }
    // The public acceptance can replay its original metadata. Historical
    // Open and Close DTOs supply no typed Stop authority for a new effect.
    *source = serde_json::Value::Null;
    serde_json::from_value(outcome).map_err(|_| corrupt())
}

fn binary(bytes: Vec<u8>) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    }
}

fn corrupt() -> AgentControlStoreError {
    AgentControlStoreError::Corrupt("stored Agent restart acceptance is invalid".into())
}

pub(super) fn decode_field<T: DeserializeOwned>(
    row: &Document,
    field: &str,
) -> Result<Option<T>, SandboxStoreError> {
    row.get(field)
        .filter(|value| **value != Bson::Null)
        .cloned()
        .map(mongodb::bson::deserialize_from_bson)
        .transpose()
        .map_err(|error| SandboxStoreError::Corrupt(format!("invalid {field}: {error}")))
}

pub(super) fn relay_predecessor(
    row: &Document,
    agent: &Agent,
    worktree: &Worktree,
    source: &AgentRestartSource,
) -> Result<Option<RestartRelayPredecessor>, SandboxStoreError> {
    let runtime = &source.stop.runtime;
    let conversation = source.conversation_id.as_str();
    let matches_runtime = |provenance: &MutationProvenance| {
        provenance.originating_fence > 0
            && provenance.runtime.sandbox_id == runtime.sandbox_id.as_str()
            && provenance.runtime.generation == runtime.generation
            && provenance.runtime.home_identity == runtime.home_identity
            && provenance.runtime.boot_id == runtime.boot_id
            && provenance.workspace_id.as_deref() == Some(agent.workspace_id.as_str())
    };

    let identity = if let Some(dispatch) =
        decode_field::<PinnedRestartDispatch>(row, SETTLED_RESTART_DISPATCH)?
    {
        let finality = decode_field::<DurableAgentControlReceipt>(row, "agent_restart_finality")?;
        let Some(DurableAgentControlReceipt::Restart {
            provenance,
            response,
        }) = finality
        else {
            return Ok(None);
        };
        let effect = DeterministicKeyTree::new(
            agent.id.as_str(),
            &dispatch.operation_id,
            provenance.originating_fence,
        )
        .supervisor_operation_key("restart_agent");
        let dispatched_conversation: &str = dispatch.payload.agent.conversation_id.0.as_ref();
        if !matches_runtime(&provenance)
            || provenance != dispatch.provenance
            || dispatch.write_fence >= source.stop.originating_fence
            || dispatch.operation_id.is_empty()
            || dispatch.payload.rt_op_id != effect.as_str()
            || dispatch.payload.agent.agent_id.as_str() != agent.id.as_str()
            || dispatched_conversation != conversation
            || dispatch.attachment.operation_id != effect.as_str()
            || dispatch.attachment.options.slot.as_str() != agent.id.as_str()
            || dispatch.attachment.resume_conversation.as_deref() != Some(conversation)
            || !dispatch.attachment.has_valid_sha256()
            || !layer2_core::profiles::content_digest(&dispatch.payload)
                .is_ok_and(|digest| digest == dispatch.payload_sha256)
            || DurableAgentControlReceipt::restart(&dispatch.request(), response).is_err()
        {
            return Ok(None);
        }
        (
            dispatch.payload.rt_op_id,
            dispatch.attachment.request_sha256,
        )
    } else {
        let Some(witness) = decode_field::<Document>(row, "startup_ready_receipt")? else {
            return Ok(None);
        };
        let Some(proof) = decode_field::<AgentStartupReady>(&witness, "proof")? else {
            return Ok(None);
        };
        let Some(provenance) = decode_field::<MutationProvenance>(&witness, "open_provenance")?
        else {
            return Ok(None);
        };
        let operation_id = witness.get_str("operation_id").unwrap_or_default();
        let effect = DeterministicKeyTree::new(
            agent.id.as_str(),
            operation_id,
            provenance.originating_fence,
        )
        .supervisor_operation_key("open_agent_complete");
        if !matches_runtime(&provenance)
            || operation_id.is_empty()
            || witness
                .get_i64("originating_fence")
                .ok()
                .and_then(|value| u64::try_from(value).ok())
                != Some(provenance.originating_fence)
            || proof.authority_fence < provenance.originating_fence
            || proof.authority_fence >= source.stop.originating_fence
            || witness.get_str("agent_created_at").ok() != Some(agent.created_at.as_str())
            || proof.agent_id != agent.id
            || proof.effect_key != effect.as_str()
            || proof.conversation_id != conversation
            || proof.worktree_path != worktree.path
            || proof.worktree_branch != worktree.branch
            || proof.worktree_base_commit != worktree.base_commit
            || witness.get_str("open_request_sha256").ok()
                != Some(proof.open_request_sha256.as_str())
            || proof.open_request_sha256.len() != 64
            || !proof
                .open_request_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Ok(None);
        }
        (proof.effect_key, proof.open_request_sha256)
    };

    Ok(Some(RestartRelayPredecessor {
        effect_id: identity.0,
        request_sha256: identity.1,
        conversation_id: conversation.to_owned(),
        boot_id: runtime.boot_id.clone(),
    }))
}

pub(super) fn decode_recorded_open(
    value: &Bson,
    agent: &Agent,
    retained: Option<&AgentRuntimeLineage>,
) -> Result<AgentOpenRequest, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("stored Agent restart Open is invalid".into());
    let mut document = value.as_document().ok_or_else(invalid)?.clone();
    if let Some(authority) = document.remove("restart_runtime") {
        let authority = authority.as_document().ok_or_else(invalid)?;
        let boot = authority.get_str("boot_id").map_err(|_| invalid())?;
        let runtime: RuntimeStatusRequest = mongodb::bson::deserialize_from_document(
            authority
                .get_document("runtime")
                .map_err(|_| invalid())?
                .clone(),
        )
        .map_err(|_| invalid())?;
        if authority.len() != 2
            || runtime.validate().is_err()
            || runtime.sandbox_id != agent.sandbox_id.as_str()
            || boot.len() != 32
            || !boot
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || retained.is_some_and(|retained| {
                runtime.generation != retained.generation
                    || runtime.home_identity != retained.home_identity
                    || boot != retained.boot_id
            })
        {
            return Err(invalid());
        }
    }
    let open: AgentOpenRequest =
        mongodb::bson::deserialize_from_document(document).map_err(|_| invalid())?;
    if open.options.slot.as_str() != agent.id.as_str() || !open.has_valid_sha256() {
        return Err(invalid());
    }
    Ok(open)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_log_segments::mongo_tests::fixtures;
    use layer2_core::sandbox::{store::AgentStopReceipt, WorktreeStatus};
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, ReopenAgent, Reopened, RestartAgentPayload, RestartAgentReceipt,
        RestartAgentResponse, RuntimeIdentity,
    };
    use layer3_adapter::{AgentProcessAction, AgentSlot, RuntimeOptions};
    use std::time::{Duration, SystemTime};

    #[test]
    fn relay_predecessor_prefers_the_last_completed_restart_and_requires_its_boot() {
        let agent = fixtures::agent();
        let worktree = Worktree {
            id: agent.worktree_id.clone(),
            agent_id: Some(agent.id.clone()),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            owner: agent.owner.clone(),
            name: "wt-1".into(),
            path: "/home/cma/project/.worktrees/wt-1".into(),
            branch: "cma/wt-1".into(),
            base_commit: "f".repeat(40),
            status: WorktreeStatus::Ready,
            revision: 4,
        };
        let runtime = AgentRuntimeLineage {
            sandbox_id: agent.sandbox_id.clone(),
            generation: 3,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
        };
        let source = AgentRestartSource {
            conversation_id: "retained-conversation".into(),
            stop: AgentStopReceipt {
                agent_id: agent.id.clone(),
                workspace_id: agent.workspace_id.clone(),
                runtime: runtime.clone(),
                operation_id: "current-stop".into(),
                originating_fence: 22,
                completed_at: agent.updated_at.clone(),
            },
            worktree_revision: worktree.revision,
            workspace_revision: 1,
            sandbox_revision: 1,
        };
        let startup_provenance = MutationProvenance {
            originating_fence: 3,
            runtime: RuntimeIdentity {
                sandbox_id: runtime.sandbox_id.to_string(),
                generation: runtime.generation,
                home_identity: runtime.home_identity.clone(),
                boot_id: runtime.boot_id.clone(),
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        };
        let startup_key = DeterministicKeyTree::new(agent.id.as_str(), "startup", 3)
            .supervisor_operation_key("open_agent_complete")
            .to_string();
        let startup_proof = AgentStartupReady {
            agent_id: agent.id.clone(),
            effect_key: startup_key.clone(),
            open_request_sha256: "4".repeat(64),
            authority_fence: 4,
            runtime_generation: 3,
            conversation_id: source.conversation_id.clone(),
            worktree_path: worktree.path.clone(),
            worktree_branch: worktree.branch.clone(),
            worktree_base_commit: worktree.base_commit.clone(),
        };
        let mut row = doc! {"startup_ready_receipt": {
            "operation_id": "startup",
            "originating_fence": 3_i64,
            "agent_created_at": &agent.created_at,
            "open_request_sha256": &startup_proof.open_request_sha256,
            "proof": mongodb::bson::serialize_to_bson(&startup_proof).unwrap(),
            "open_provenance": mongodb::bson::serialize_to_bson(&startup_provenance).unwrap(),
        }};
        let predecessor = || RestartRelayPredecessor {
            effect_id: startup_key.clone(),
            request_sha256: startup_proof.open_request_sha256.clone(),
            conversation_id: source.conversation_id.clone(),
            boot_id: runtime.boot_id.clone(),
        };
        assert_eq!(
            relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
            Some(predecessor())
        );

        let operation_id = "previous-restart";
        let effect = DeterministicKeyTree::new(agent.id.as_str(), operation_id, 18)
            .supervisor_operation_key("restart_agent")
            .to_string();
        let slot = AgentSlot::new(agent.id.as_str());
        let conversation_id = layer3_adapter::ConversationId::new(source.conversation_id.clone());
        let payload = RestartAgentPayload {
            rt_op_id: effect.clone(),
            agent: ReopenAgent {
                agent_id: slot.clone(),
                conversation_id: conversation_id.clone(),
                cwd: worktree.path.clone(),
                home: "/home/cma/.cma/agents/fixture/home".into(),
                launch: AgentProcessPlan {
                    program: "fixture".into(),
                    args: Vec::new(),
                    env: Default::default(),
                },
            },
        };
        let dispatch = PinnedRestartDispatch {
            operation_id: operation_id.into(),
            write_fence: 19,
            payload_sha256: layer2_core::profiles::content_digest(&payload).unwrap(),
            payload,
            provenance: MutationProvenance {
                originating_fence: 18,
                ..startup_provenance
            },
            attachment: AgentOpenRequest::new(
                effect.clone(),
                RuntimeOptions {
                    slot: slot.clone(),
                    ..RuntimeOptions::default()
                },
                Some(source.conversation_id.clone()),
            ),
            stream_id: None,
        };
        let response = RestartAgentResponse {
            authority_fence: 19,
            receipt: RestartAgentReceipt {
                rt_op_id: effect.clone(),
                reopened: Reopened {
                    agent_id: slot,
                    conversation_id,
                },
            },
        };
        let finality = DurableAgentControlReceipt::restart(&dispatch.request(), response).unwrap();
        row.insert(
            SETTLED_RESTART_DISPATCH,
            mongodb::bson::serialize_to_bson(&dispatch).unwrap(),
        );
        row.insert(
            "agent_restart_finality",
            mongodb::bson::serialize_to_bson(&finality).unwrap(),
        );
        assert_eq!(
            relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
            Some(RestartRelayPredecessor {
                effect_id: effect,
                request_sha256: dispatch.attachment.request_sha256,
                ..predecessor()
            })
        );

        row.get_document_mut("agent_restart_finality")
            .unwrap()
            .get_document_mut("provenance")
            .unwrap()
            .get_document_mut("runtime")
            .unwrap()
            .insert("boot_id", "c".repeat(32));
        assert_eq!(
            relay_predecessor(&row, &agent, &worktree, &source).unwrap(),
            None
        );
    }

    #[test]
    fn historical_acceptance_replays_the_original_outcome_metadata() {
        let claim = OperationClaim::new(
            layer2_core::SubjectId::new("synthetic-owner"),
            "agent:owner-restart:synthetic-agent".into(),
            "synthetic-restart-key".into(),
            [0x12; 32],
            SystemTime::UNIX_EPOCH,
            Duration::ZERO,
        );
        let original_operation = operation_id(&claim);
        let outcome = serde_json::json!({
            "operation_id": original_operation,
            "agent_id": "synthetic-agent",
            "worktree_id": "synthetic-worktree",
            "revision": 7,
            "accepted_at": "2026-01-01T00:00:00Z",
            "next_incarnation": 3,
            "predecessor_stop_operation": "ctl_a1b2",
            "source": {
                "conversation_id": "retained-conversation",
                "runtime": {
                    "runtime": {"sandbox_id": "synthetic-sandbox", "generation": 1, "home_identity": "synthetic-home"},
                    "boot_id": "0123456789abcdef0123456789abcdef"
                },
                "predecessor_open": {"step": "open_conversation", "operation_id": "old-open", "request_sha256": "before", "completed_at": "2025-12-31T23:59:57Z"},
                "predecessor_close": {"step": "close_process", "operation_id": "old-close", "request_sha256": "after", "completed_at": "2025-12-31T23:59:59Z"},
                "worktree_revision": 4,
                "workspace_revision": 5,
                "sandbox_revision": 6
            }
        });
        let mut row = doc! {
            "_id": key(&claim),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "fingerprint": binary(claim.fingerprint().to_vec()),
            "outcome": binary(serde_json::to_vec(&outcome).unwrap()),
        };
        let accepted = decode(&claim, &row).unwrap();
        assert_eq!(accepted.operation_id, original_operation);
        assert_eq!(accepted.revision, 7);
        assert_eq!(accepted.next_incarnation, 3);
        assert_eq!(accepted.predecessor_stop_operation, "ctl_a1b2");
        assert!(accepted.source.is_none());
        row.insert("fingerprint", binary(vec![0x34; 32]));
        assert_eq!(decode(&claim, &row), Err(AgentControlStoreError::Conflict));
    }

    #[test]
    fn numbered_open_keeps_its_original_identity_after_the_receiver_cutover() {
        let agent = fixtures::agent();
        let retained = AgentRuntimeLineage {
            sandbox_id: agent.sandbox_id.clone(),
            generation: 3,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
        };
        let open = AgentOpenRequest::new(
            AgentProcessAction::Open.operation_id(agent.id.as_str(), 2),
            RuntimeOptions {
                slot: AgentSlot::new(agent.id.as_str()),
                working_directory: "/home/cma/project/.worktrees/fixture".into(),
                home_directory: "/home/cma/.cma/agents/fixture/home".into(),
                ..RuntimeOptions::default()
            },
            Some("retained-conversation".into()),
        );
        let mut historical = mongodb::bson::serialize_to_document(&open).unwrap();
        historical.insert(
            "restart_runtime",
            doc! {
                "runtime": {
                    "sandbox_id": agent.sandbox_id.as_str(),
                    "generation": 3_i64,
                    "home_identity": &retained.home_identity,
                },
                "boot_id": &retained.boot_id,
            },
        );
        let decoded =
            decode_recorded_open(&Bson::Document(historical.clone()), &agent, Some(&retained))
                .unwrap();
        assert_eq!(decoded, open);
        assert_eq!(
            AgentProcessAction::Open.incarnation(agent.id.as_str(), &decoded.operation_id),
            Some(2)
        );

        historical
            .get_document_mut("restart_runtime")
            .unwrap()
            .insert("boot_id", "c".repeat(32));
        assert!(
            decode_recorded_open(&Bson::Document(historical), &agent, Some(&retained)).is_err()
        );
    }
}
