use super::*;
use layer2_core::sandbox::{store::AgentProvenanceSnapshot, SandboxStatus};
use mongodb::bson::{Bson, Document};

pub(in crate::store) async fn validate_lineage_transaction(
    store: &MongoSandboxStore,
    identity: &AgentAccessRequester,
    session: &mut ClientSession,
    require_runtime: bool,
) -> TxResult<AgentProvenanceSnapshot> {
    let snapshot = crate::store::agent_provenance::read_access_grant_snapshot(
        store,
        &identity.agent_id,
        session,
    )
    .await
    .map_err(provenance_error)?;
    let lineage = &snapshot.resource.lineage;
    let agent = lineage.agent.as_ref().ok_or(AgentAccessError::NotFound)?;
    let creation = snapshot
        .creation_provenance(&identity.agent_id)
        .map_err(|_| AgentAccessError::NotFound)?;
    if creation != identity.creation
        || agent.owner != identity.owner
        || lineage.sandbox.owner != identity.owner
        || lineage.sandbox.id != identity.sandbox_id
        || !agent.status.is_live()
        || agent.requested_stop_reason.is_some()
        || agent.conversation.conversation_id.as_deref() != Some(&identity.conversation)
        || lineage.sandbox.status == SandboxStatus::Retired
        || !matches!(creation.owner, layer2_core::resource_access::ResourceOwner::Person { ref subject } if subject == &identity.owner)
        || (require_runtime
            && (lineage.sandbox.runtime.as_ref() != Some(&identity.runtime)
                || lineage.sandbox.status != SandboxStatus::Active))
    {
        return Err(AgentAccessError::NotFound.into());
    }
    if require_runtime
        && read_current_conversation_generation(store, &snapshot, session)
            .await?
            .is_none()
    {
        return Err(AgentAccessError::NotFound.into());
    }
    Ok(snapshot)
}

pub(super) async fn read_current_conversation_generation(
    store: &MongoSandboxStore,
    snapshot: &AgentProvenanceSnapshot,
    session: &mut ClientSession,
) -> TxResult<Option<u64>> {
    let lineage = &snapshot.resource.lineage;
    let Some(agent) = &lineage.agent else {
        return Ok(None);
    };
    let Some(runtime) = &lineage.sandbox.runtime else {
        return Ok(None);
    };
    let (Some(conversation_id), Some(conversation_generation), Some(provision_generation)) = (
        agent.conversation.conversation_id.as_deref(),
        agent
            .conversation
            .runtime_generation
            .filter(|value| *value > 0),
        runtime.provision_generation.filter(|value| *value > 0),
    ) else {
        return Ok(None);
    };
    let revision = i64::try_from(agent.revision).map_err(|_| AgentAccessError::Unavailable)?;
    let Some(row) = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str(), "revision": revision})
        .projection(
            doc! {"runtime_attachment": 1, "agent_restart_open_qualification": 1,
            "agent_restart_finality": 1, "op_lease.op_kind": 1},
        )
        .session(&mut *session)
        .await?
    else {
        return Ok(None);
    };
    let matched = match row.get("runtime_attachment") {
        Some(Bson::Document(attachment)) => {
            positive_integer(attachment, "version") == Some(1)
                && attachment.get_str("runtime_id").ok() == Some(runtime.runtime_id.as_str())
                && positive_integer(attachment, "provision_generation")
                    == Some(provision_generation)
                && runtime.valid_boot_id()
                && attachment.get_str("boot_id").ok() == runtime.boot_id.as_deref()
                && attachment
                    .get_str("rt_op_id")
                    .is_ok_and(|id| !id.is_empty())
                && positive_integer(attachment, "authority_fence").is_some()
                && attachment.get_str("conversation_id").ok() == Some(conversation_id)
                && positive_integer(attachment, "conversation_generation")
                    == Some(conversation_generation)
        }
        // Original rows used the provision generation for the initial
        // conversation. A numbered Restart always publishes an attachment.
        None => {
            conversation_generation == provision_generation
                && !row.contains_key("agent_restart_open_qualification")
                && !row.contains_key("agent_restart_finality")
                && row
                    .get_document("op_lease")
                    .ok()
                    .and_then(|lease| lease.get_str("op_kind").ok())
                    != Some("restart_agent")
        }
        Some(_) => false,
    };
    Ok(matched.then_some(conversation_generation))
}

fn positive_integer(row: &Document, field: &str) -> Option<u64> {
    let value = match row.get(field)? {
        Bson::Int32(value) => i64::from(*value),
        Bson::Int64(value) => *value,
        _ => return None,
    };
    u64::try_from(value).ok().filter(|value| *value > 0)
}
