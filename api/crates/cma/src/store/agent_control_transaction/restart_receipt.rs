//! An accepted restart outlives the Agent's current control workflow.
use layer2_core::sandbox::{
    store::{
        AgentControlStoreError, AgentRestartAcceptance, AgentRuntimeLineage, SandboxStoreError,
    },
    Agent, AgentLogEntry, AgentStatus,
};
use layer2_core::OperationClaim;
use layer3_adapter::AgentOpenRequest;
use mongodb::bson::{doc, Document};
use mongodb::{options::ReadConcern, ClientSession, Collection};

use cma_core_store::agent_restart_work::{decode_recorded_open, HISTORICAL_RUNTIME};
pub(super) use cma_core_store::agent_restart_work::{
    encode_acceptance as encode, receipt_key as key, restart_operation_id as operation_id,
};

use crate::store::{
    agent_log::{log_id, read_entry},
    agent_log_segments::writer_commit::Recorded,
    agent_worker_transaction::restart_ready::CONNECTION_FIELD,
    agents::read_agent,
    durability::majority_collection,
    operation::OPERATIONS,
    sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION},
    sandboxes::read_sandbox,
};

pub(in crate::store) enum RecordedRestart {
    Segmented(Box<Recorded>),
    Legacy(Vec<AgentLogEntry>),
}

impl RecordedRestart {
    pub(in crate::store) async fn verify(
        &self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
    ) -> Result<(), AgentControlStoreError> {
        use super::{store_error, unavailable, unknown_control};

        let matches = match self {
            Self::Segmented(publication) => publication
                .matches(store, session)
                .await
                .map_err(store_error)?,
            Self::Legacy(entries) => {
                for entry in entries {
                    let row = store
                        .agent_log
                        .find_one(doc! {"_id": log_id(&entry.agent_id, entry.seq)})
                        .read_concern(ReadConcern::snapshot())
                        .session(&mut *session)
                        .await
                        .map_err(unavailable)?;
                    if row
                        .as_ref()
                        .map(read_entry)
                        .transpose()
                        .map_err(store_error)?
                        .as_ref()
                        != Some(entry)
                    {
                        return Err(unknown_control("restart publication is absent"));
                    }
                }
                true
            }
        };
        if !matches {
            return Err(unknown_control("restart publication is absent"));
        }
        Ok(())
    }
}

pub(in crate::store) async fn load_restart_connection(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> Result<Option<AgentOpenRequest>, SandboxStoreError> {
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    // Read the attachment and its parent at the same point in time so rotation
    // cannot supply runtime authority from a different Sandbox revision.
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    if read_agent(&row)? != *agent {
        return Err(SandboxStoreError::Conflict);
    }
    let Some(value) = row.get(CONNECTION_FIELD) else {
        return Ok(None);
    };
    if !matches!(
        agent.status,
        AgentStatus::Ready
            | AgentStatus::Working
            | AgentStatus::WaitingApproval
            | AgentStatus::Paused
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let open = if !value
        .as_document()
        .is_some_and(|open| open.contains_key(HISTORICAL_RUNTIME))
    {
        decode_recorded_open(value, agent, None)?
    } else {
        let parent = store
            .sandboxes
            .find_one(doc! {"_id": agent.sandbox_id.as_str(), "owner": agent.owner.as_str()})
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::Conflict)?;
        let sandbox = read_sandbox(&parent)?;
        let binding = sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let home = sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or(SandboxStoreError::Conflict)?;
        let retained = AgentRuntimeLineage {
            sandbox_id: sandbox.id,
            generation: binding
                .provision_generation
                .ok_or(SandboxStoreError::Conflict)?,
            boot_id: binding.boot_id.clone().ok_or(SandboxStoreError::Conflict)?,
            home_identity: home
                .identity()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        };
        decode_recorded_open(value, agent, Some(&retained))?
    };
    if open.resume_conversation.is_none()
        || open.resume_conversation != agent.conversation.conversation_id
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(open))
}

pub(super) fn records(store: &MongoSandboxStore) -> Collection<Document> {
    majority_collection(
        &store.client.database(&store.agents.namespace().db),
        OPERATIONS,
    )
}

// formal: core — Decode the retained Restart record with the original schema and derive its operation ID only after outcome decode. | cma_core_store::restart_acceptance_receipt::decode
pub(super) fn decode(
    claim: &OperationClaim,
    row: &Document,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    cma_core_store::restart_acceptance_receipt::decode(claim, row, DOCUMENT_SCHEMA_VERSION, || {
        operation_id(claim)
    })
}
