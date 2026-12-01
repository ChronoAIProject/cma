//! An accepted restart outlives the Agent's current control workflow.
use layer2_core::sandbox::{
    store::{
        AgentControlStoreError, AgentRestartAcceptance, AgentRuntimeLineage, SandboxStoreError,
    },
    Agent,
};
use layer2_core::OperationClaim;
use layer3_adapter::{AgentOpenRequest, RuntimeStatusRequest};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, Document};
use mongodb::Collection;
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
    use layer3_adapter::{AgentProcessAction, AgentSlot, RuntimeOptions};
    use std::time::{Duration, SystemTime};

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
