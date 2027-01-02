//! An accepted restart outlives the Agent's current control workflow.
use crate::{
    agent_control_errors::{store_error, unavailable, unknown_control},
    agent_log_codec::{log_id, read_entry},
    agent_log_segments::{
        log_store::AgentLogs,
        read_observation::ReadPort,
        writer_commit::{rules::stored_exactly, Recorded},
    },
    agent_restart_work::{decode_recorded_open, restart_operation_id, HISTORICAL_RUNTIME},
    operation_claims::OPERATIONS,
    restart_acceptance_receipt, DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::majority_collection;
use layer2_core::{
    sandbox::{
        store::{
            AgentControlStoreError, AgentRestartAcceptance, AgentRuntimeLineage, SandboxStoreError,
        },
        Agent, AgentLogEntry, Sandbox,
    },
    OperationClaim,
};
use layer3_adapter::AgentOpenRequest;
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    Client, ClientSession, Collection,
};

#[doc(hidden)]
pub mod rules;
use rules::{recorded_connection, resumes_conversation, retained_runtime, Connection};

/// The Agent field that keeps the last Open of a finished restart.
pub const CONNECTION_FIELD: &str = "control_restart_connection_v1";

/// What a restart published in the log of its Agent.
pub enum RecordedRestart {
    Segmented(Box<Recorded>),
    Legacy(Vec<AgentLogEntry>),
}

impl RecordedRestart {
    // formal: core — Accept the publication of a restart only while each part of it is stored unchanged. | MongoDB driver, BSON codec and Layer 2 log entry | Read the entries in order on the caller's snapshot and stop at the first other one. | agent_log_segments::writer_commit::rules::stored_exactly
    pub async fn verify<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        session: &mut ClientSession,
    ) -> Result<(), AgentControlStoreError> {
        let absent = || unknown_control("restart publication is absent");
        match self {
            Self::Segmented(publication) => {
                let matches = publication
                    .matches(store, session)
                    .await
                    .map_err(store_error)?;
                if !matches {
                    return Err(absent());
                }
            }
            Self::Legacy(entries) => {
                for entry in entries {
                    let row = store
                        .agent_log
                        .find_one(doc! {"_id": log_id(&entry.agent_id, entry.seq)})
                        .read_concern(ReadConcern::snapshot())
                        .session(&mut *session)
                        .await
                        .map_err(unavailable)?;
                    let stored = row
                        .as_ref()
                        .map(read_entry)
                        .transpose()
                        .map_err(store_error)?;
                    if !stored_exactly(stored.as_ref(), entry, <AgentLogEntry as PartialEq>::eq) {
                        return Err(absent());
                    }
                }
            }
        }
        Ok(())
    }
}

/// The application's collections and row readers for one recorded connection.
pub struct RestartConnectionStore<'a> {
    pub client: &'a Client,
    pub agents: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
}

/// Read the last Open of a restarted Agent, when its connection may be used again.
// formal: core — Return the recorded Open of an unchanged, open Agent for its present conversation. | MongoDB driver, BSON codec and Layer 2 Agent | Read the Agent first and its Sandbox only for an older record, both on one snapshot. Also decided by agent_restart_receipt::rules::resumes_conversation. | agent_restart_receipt::rules::recorded_connection
pub async fn load_restart_connection(
    store: RestartConnectionStore<'_>,
    agent: &Agent,
) -> Result<Option<AgentOpenRequest>, SandboxStoreError> {
    // Read the attachment and its parent at the same point in time so rotation
    // cannot supply runtime authority from a different Sandbox revision.
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unanswered)?;
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unanswered)?
        .ok_or(SandboxStoreError::NotFound)?;
    let unchanged = (store.read_agent)(&row)? == *agent;
    let stored = match recorded_connection(unchanged, row.get(CONNECTION_FIELD), agent.status) {
        Connection::Absent => return Ok(None),
        Connection::Refused => return Err(SandboxStoreError::Conflict),
        Connection::Stored(value) => value,
    };
    let older = stored
        .as_document()
        .is_some_and(|open| open.contains_key(HISTORICAL_RUNTIME));
    let runtime = if older {
        Some(present_runtime(&store, agent, &mut session).await?)
    } else {
        None
    };
    let open = decode_recorded_open(stored, agent, runtime.as_ref())?;
    if !resumes_conversation(
        open.resume_conversation.as_deref(),
        agent.conversation.conversation_id.as_deref(),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(open))
}

/// Read the runtime that the Sandbox of this Agent has now.
// formal: core — Name the present runtime only with its generation, its boot and its attached Home. | MongoDB driver, BSON codec and Layer 2 Sandbox | Read the Sandbox of the same owner, and form the Home identity last. | agent_restart_receipt::rules::retained_runtime
async fn present_runtime(
    store: &RestartConnectionStore<'_>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<AgentRuntimeLineage, SandboxStoreError> {
    let parent = store
        .sandboxes
        .find_one(doc! {"_id": agent.sandbox_id.as_str(), "owner": agent.owner.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(unanswered)?
        .ok_or(SandboxStoreError::Conflict)?;
    let sandbox = (store.read_sandbox)(&parent)?;
    let binding = sandbox.runtime.as_ref();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment());
    let (generation, boot, home) = retained_runtime(
        binding.and_then(|binding| binding.provision_generation),
        binding.and_then(|binding| binding.boot_id.as_deref()),
        home,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    let home_identity = home
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(AgentRuntimeLineage {
        generation,
        boot_id: boot.into(),
        home_identity,
        sandbox_id: sandbox.id,
    })
}

// formal: no decision — Open the operation receipts in the database of the Agent log, with majority durability.
pub fn records<A: Sync, P: ReadPort>(store: AgentLogs<'_, A, P>) -> Collection<Document> {
    majority_collection(
        &store.client.database(&store.agents.namespace().db),
        OPERATIONS,
    )
}

// formal: no decision — Decode a receipt with the stored format of this store and the operation ID of its claim.
pub fn decode(
    claim: &OperationClaim,
    row: &Document,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    restart_acceptance_receipt::decode(claim, row, DOCUMENT_SCHEMA_VERSION, || {
        restart_operation_id(claim)
    })
}

// formal: blocked — Report a driver error with its own text. | MongoDB driver error and Rust formatting | The text is copied unchanged. | restart_receipt::a_connection_needs_an_unchanged_open_agent
fn unanswered(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
