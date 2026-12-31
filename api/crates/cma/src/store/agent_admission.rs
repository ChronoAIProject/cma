//! Atomic Mongo admission for an agent and its owned worktree.

use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionResult, AgentAdmissionStore, SandboxStoreError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::doc;

use super::agent_admission_records::{
    reconcile_created, replay_after_duplicate, AdmissionReceipt, LoadError,
};
use super::agent_log_integrity::{
    prepare_append, AppendCapacity, SemanticCheckpoint, TransactionLogError,
};
use super::sandbox_events::TransactionEventError;
use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, signed, wait_for_reconciliation,
    CommitOutcome, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};
use super::sandboxes::sandbox_replacement_fields;
use super::workspaces::workspace_replacement_fields;

pub(in crate::store) mod helper_error;
pub(in crate::store) mod initial_integrity;

pub(in crate::store) mod attribution;
mod commit;
pub(in crate::store) mod parent_fences;
use cma_core_store::admission_retry as retry;
pub(in crate::store) mod trigger_protocol {
    use super::{AgentAdmission, ApplyError, MongoSandboxStore};
    use cma_trigger::agent_admission_protocol::{
        selected as read_trigger_protocol, ProtocolReadError,
    };
    use layer2_core::trigger_domain::Launch;
    use mongodb::ClientSession;

    pub(in crate::store) async fn selected(
        store: &MongoSandboxStore,
        admission: &AgentAdmission,
        session: &mut ClientSession,
    ) -> Result<Option<Launch>, ApplyError> {
        read_trigger_protocol(
            || store.client.database(&store.agents.namespace().db),
            || crate::store::trigger_first_messages::collection(store),
            &admission.origin,
            session,
            crate::store::trigger_definitions::decode_launch_aggregate,
            crate::store::trigger_definitions::require_input_protocol_document,
            |launch, binding| {
                crate::store::trigger_first_messages::require_launch_binding(launch, binding)
                    .map(|_| ())
            },
        )
        .await
        .map_err(|error| match error {
            ProtocolReadError::Domain(error) => ApplyError::Domain(error),
            ProtocolReadError::Driver(error) => ApplyError::Driver(error),
        })
    }
}

use super::agent_log_segments::{admission::apply_catalogue, transaction_scope::TransactionScope};

#[cfg(test)]
use super::agent_log_segments::admission::apply as apply_admission;

pub(in crate::store) enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
    AgentDuplicate,
}

mod errors;
mod reuse_reconciliation;

pub(in crate::store) fn next_workspace(
    workspace: &layer2_core::sandbox::Workspace,
) -> Result<layer2_core::sandbox::Workspace, ApplyError> {
    let mut next = workspace.clone();
    next.next_worktree_number = next
        .next_worktree_number
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    next.revision = next
        .revision
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    Ok(next)
}

pub(in crate::store) fn classify_aggregate_insert(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::Domain(SandboxStoreError::Duplicate)
    } else {
        ApplyError::Driver(error)
    }
}

pub(in crate::store) fn classify_agent_insert(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::AgentDuplicate
    } else {
        ApplyError::Driver(error)
    }
}

pub(in crate::store) fn classify_log_insert(error: mongodb::error::Error) -> ApplyError {
    // An unknown commit outcome dominates a duplicate key: the earlier write may
    // have applied, so it must reconcile rather than report a sequence conflict.
    if error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT) {
        ApplyError::Driver(error)
    } else if is_duplicate_key(&error) {
        ApplyError::Domain(SandboxStoreError::SequenceConflict)
    } else {
        ApplyError::Driver(error)
    }
}

#[cfg(test)]
#[path = "agent_admission_mongo_integration_tests.rs"]
pub(in crate::store) mod mongo_integration_tests;

pub(super) fn binding_id(admission: &AgentAdmission) -> Result<String, SandboxStoreError> {
    layer2_core::profiles::content_digest(&(
        admission.owner.as_str(),
        admission.creation_key.as_str(),
    ))
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) fn exact_artifact_matches<T: PartialEq>(
    actual: Option<&T>,
    expected: &T,
) -> Result<bool, SandboxStoreError> {
    match actual {
        Some(actual) if actual == expected => Ok(true),
        Some(_) => Err(SandboxStoreError::SequenceConflict),
        None => Ok(false),
    }
}

pub(in crate::store) const ADMISSION_INPUT: &str = "admission_first_input";

pub(in crate::store) fn input_evidence(
    admission: &AgentAdmission,
) -> Result<mongodb::bson::Bson, SandboxStoreError> {
    use crate::store::sandbox_mongo::record_bson;
    use mongodb::bson::Bson;
    let prompt = admission.first_message.as_ref().map(|first| {
        let command_digest = layer2_core::sandbox::agent_io::AgentCommand::message(first.text.clone()).fingerprint()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok::<_, SandboxStoreError>(doc! {
            "purpose": record_bson(&first.purpose).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
            "desktop": first.desktop,
            "origin_key": &first.origin_key,
            "payload_sha256": &first.payload_sha256,
            "command_sha256": command_digest,
        })
    }).transpose()?;
    Ok(prompt.map_or(Bson::Null, Bson::Document))
}

pub(super) fn require_replay_input(
    admission: &AgentAdmission,
    agent: &Agent,
    input_source: &mongodb::bson::Document,
) -> Result<(), SandboxStoreError> {
    if let Some(admitted) = input_source.get(ADMISSION_INPUT) {
        if admitted != &input_evidence(admission)? {
            return Err(SandboxStoreError::AgentCreationConflict);
        }
    } else if let Some(expected) = &admission.first_message {
        if agent
            .conversation
            .first_message
            .as_ref()
            .is_none_or(|stored| {
                expected.purpose != stored.purpose
                    || expected.payload_sha256 != stored.payload_sha256
            })
        {
            return Err(SandboxStoreError::AgentCreationConflict);
        }
    }
    Ok(())
}

pub(in crate::store) fn command_ids_at(
    operation: &str,
    fence: u64,
    agent: &Agent,
) -> (
    layer2_core::ids::AgentCommandId,
    layer2_core::ids::AgentResponseId,
) {
    use layer2_core::ids::{AgentCommandId, AgentResponseId};
    let keys = layer2_core::DeterministicKeyTree::new(agent.id.as_str(), operation, fence);
    (
        AgentCommandId(format!(
            "cmd_{}",
            keys.supervisor_operation_key("first_command")
        )),
        AgentResponseId(format!(
            "resp_{}",
            keys.supervisor_operation_key("first_response")
        )),
    )
}

pub(super) async fn find_at_snapshot(
    collection: &mongodb::Collection<mongodb::bson::Document>,
    filter: mongodb::bson::Document,
    session: &mut mongodb::ClientSession,
) -> Result<Option<mongodb::bson::Document>, SandboxStoreError> {
    collection
        .find_one(filter)
        .read_concern(mongodb::options::ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
}

pub(in crate::store) fn startup_evidence<'a>(
    collection: &'a mongodb::Collection<mongodb::bson::Document>,
    filter: mongodb::bson::Document,
    session: &mongodb::ClientSession,
) -> mongodb::action::FindOne<'a, mongodb::bson::Document> {
    let find = collection.find_one(filter);
    if session.snapshot_time().is_some() {
        find.read_concern(mongodb::options::ReadConcern::snapshot())
    } else {
        find
    }
}
