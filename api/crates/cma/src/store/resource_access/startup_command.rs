//! Durable authority for the startup input reserved by manual Agent Create.
use layer2_core::{
    resource_access::{ResourceAccessStoreError, ResourceOwner},
    sandbox::{
        agent_io::{
            command_key_digest, AdmissionReceipt, AgentCommand, AgentCommandEnvelope,
            AgentSourceKind,
        },
        lifecycle::{MajorOpKind, OpExecPhase},
        store::AgentStartupReady,
        AgentCreationOrigin, AgentCreationProvenance, AgentOrigin, AgentStatus,
    },
    DeterministicKeyTree,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use crate::store::{
    agent_admission::{command_ids_at, ADMISSION_INPUT},
    agent_commands::read_command,
    agent_provenance,
    agents::{read_agent, startup_operation_id},
    read_transaction,
    sandbox_mongo::{MongoSandboxStore, TRANSACTION_ATTEMPTS},
    transaction_terminal::GuardedTerminal as _,
};

pub(super) async fn is_current(
    store: &MongoSandboxStore,
    envelope: &AgentCommandEnvelope,
) -> Result<bool, ResourceAccessStoreError> {
    let Some(operation) = envelope.startup_command_operation() else {
        return Ok(false);
    };
    use cma_access::startup_authority::{manual_startup_authority, StartupEnvelope};
    let evidence = StartupEnvelope {
        owner: &envelope.owner,
        actor: &envelope.actor,
        api_source: envelope.source.kind == AgentSourceKind::Api,
        message: matches!(&envelope.command, AgentCommand::Message { .. }),
        source_reference: &envelope.source.reference,
        correlation: &envelope.correlation_id,
        continuation: envelope.continuation.is_some(),
        grant_revision: envelope.authorization.grant_revision,
        replay_principal: envelope.authorization.replay_principal.as_deref(),
    };
    if !manual_startup_authority(&evidence, operation) {
        return Ok(false);
    }
    for _ in 0..TRANSACTION_ATTEMPTS {
        let Some(mut session) = read_transaction::open(&store.client, "manual_startup_command")
            .await
            .map_err(|_| ResourceAccessStoreError::Unavailable)?
        else {
            continue;
        };
        let result = read_proof(store, envelope, operation, &mut session).await;
        let _ = session.abort_guarded().await;
        match result {
            Ok(current) => return Ok(current),
            Err(error) if super::is_transient(&error) => {}
            Err(_) => return Err(ResourceAccessStoreError::Unavailable),
        }
    }
    Err(ResourceAccessStoreError::Unavailable)
}

async fn read_proof(
    store: &MongoSandboxStore,
    envelope: &AgentCommandEnvelope,
    operation: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    let Some(agent_row) = store
        .agents
        .find_one(doc! {"_id":envelope.agent_id.as_str()})
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    let Some(creation) = store
        .agent_creation_provenance
        .find_one(doc! {"_id":envelope.agent_id.as_str()})
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    let Ok(creation) = agent_provenance::read(&creation) else {
        return Ok(false);
    };
    let Some(command_row) = store
        .agent_commands
        .find_one(doc! {"_id":envelope.command_id.as_str(), "agent_id":envelope.agent_id.as_str()})
        .session(session)
        .await?
    else {
        return Ok(false);
    };
    Ok(matches_create(
        &agent_row,
        &command_row,
        &creation,
        envelope,
        operation,
    ))
}

fn matches_create(
    agent_row: &Document,
    command_row: &Document,
    creation: &AgentCreationProvenance,
    envelope: &AgentCommandEnvelope,
    operation: &str,
) -> bool {
    let (Ok(agent), Ok(command)) = (read_agent(agent_row), read_command(command_row)) else {
        return false;
    };
    let (Ok(origin), Ok(receipt), Ok(input)) = (
        agent_row.get_document("startup_command_origin"),
        agent_row.get_document("startup_command"),
        agent_row.get_document(ADMISSION_INPUT),
    ) else {
        return false;
    };
    let Ok(originating_fence) = origin.get_i64("originating_fence") else {
        return false;
    };
    let Ok(fence) = u64::try_from(originating_fence) else {
        return false;
    };
    let (command_id, response_id) = command_ids_at(operation, fence, &agent);
    let admission_key = DeterministicKeyTree::new(agent.id.as_str(), operation, fence)
        .supervisor_operation_key("open_agent_complete");
    let identity = doc! {"op_id":operation, "admission_key":admission_key.as_str()};
    if agent.origin != AgentOrigin::Manual
        || creation.schema_version != 1
        || creation.creation_origin != AgentCreationOrigin::Manual
        || creation.provisioning_origin != agent.origin
        || creation.agent_id != agent.id
        || creation.agent_created_at != agent.created_at
        || creation.sandbox_id != agent.sandbox_id
        || creation.workspace_id != agent.workspace_id
        || &creation.worktree_id != agent.creation_worktree_id()
        || creation.creation_fingerprint != agent.creation_fingerprint
        || creation.owner != envelope.owner
        || creation.created_by.as_ref() != Some(&envelope.actor)
        || agent.id != envelope.agent_id
        || agent.creation_key != format!("manual:{}", agent.id)
        || envelope.owner
            != (ResourceOwner::Person {
                subject: agent.owner.clone(),
            })
        || agent.requested_stop_reason.is_some()
        || agent.deleted_at.is_some()
        || startup_operation_id(&agent.origin, &agent.owner, &agent.creation_key) != operation
        || origin.get_str("op_id").ok() != Some(operation)
        || fence == 0
        || command.status.is_terminal()
        || envelope != &command.receipt.envelope
        || envelope.command_id != command_id
        || command.receipt.response_id.as_ref() != Some(&response_id)
        || command_key_digest(operation).ok().as_ref() != Some(&command.key_sha256)
        || mongodb::bson::deserialize_from_document::<AdmissionReceipt>(receipt.clone())
            .ok()
            .as_ref()
            != Some(&command.receipt)
        || input.get_str("origin_key").ok() != Some(agent.creation_key.as_str())
        || input.get_str("command_sha256").ok() != Some(envelope.request_fingerprint.as_str())
        || command_row.get_document("startup_operation").ok() != Some(&identity)
    {
        return false;
    }
    if let Some(lease) = agent.operation_lease() {
        return agent.status == AgentStatus::Starting
            && lease.op_kind == MajorOpKind::StartAgent
            && ((lease.op_id == operation && lease.originating_fence() == fence)
                || (lease.originating_fence() > fence
                    && agent.is_worktree_recovery_startup(lease)))
            && lease.phase == OpExecPhase::Executing
            && lease.lease_until_ms > mongodb::bson::DateTime::now().timestamp_millis()
            && command_row.get_str("status").ok() == Some("pending_startup");
    }
    let (Ok(ready), Ok(settled), Ok(released)) = (
        agent_row.get_document("startup_ready_receipt"),
        agent_row.get_document("agent_settled_operation"),
        command_row.get_i64("startup_release_fence"),
    ) else {
        return false;
    };
    let Some(proof) = ready.get_document("proof").ok().and_then(|proof| {
        mongodb::bson::deserialize_from_document::<AgentStartupReady>(proof.clone()).ok()
    }) else {
        return false;
    };
    let (Ok(release_operation), Ok(release_origin)) = (
        ready.get_str("operation_id"),
        ready.get_i64("originating_fence"),
    ) else {
        return false;
    };
    let Ok(release_origin_fence) = u64::try_from(release_origin) else {
        return false;
    };
    let release_matches = if agent.work.worktree_recoveries.is_empty() {
        release_operation == operation && release_origin_fence == fence
    } else {
        release_origin_fence > fence
            && agent.matches_worktree_recovery_startup(release_operation, release_origin_fence)
    };
    let release_key =
        DeterministicKeyTree::new(agent.id.as_str(), release_operation, release_origin_fence)
            .supervisor_operation_key("open_agent_complete");
    matches!(agent.status, AgentStatus::Ready | AgentStatus::Working)
        && release_matches
        && ready.get_str("agent_created_at").ok() == Some(agent.created_at.as_str())
        && ready.get_document("first_command").ok() == Some(receipt)
        && proof.agent_id == agent.id
        && proof.effect_key == release_key.as_str()
        && Some(proof.runtime_generation) == agent.conversation.runtime_generation
        && Some(proof.conversation_id.as_str()) == agent.conversation.conversation_id.as_deref()
        && settled.get_str("operation_id").ok() == Some(release_operation)
        && settled.get_i64("op_fence").ok() == Some(released)
        && released >= release_origin
        && u64::try_from(released).ok() == Some(agent.operation_fence())
}
