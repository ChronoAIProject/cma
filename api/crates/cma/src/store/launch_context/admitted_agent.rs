//! Exact durable Agent admission discovery for a partially checkpointed Launch.
use super::{corrupt, query_error, Agent, LaunchResolutionError, MongoSandboxStore};
use crate::store::agents::read_agent;
use cma_trigger::rules::{valid_admission_lineage, valid_admission_receipt};
use layer2_core::{profiles::content_digest, sandbox::AgentOrigin, trigger_domain::Launch};
use mongodb::bson::doc;

pub(super) async fn read_key(
    store: &MongoSandboxStore,
    launch: &Launch,
    origin: &AgentOrigin,
    key: &str,
) -> Result<Option<Agent>, LaunchResolutionError> {
    let receipt_id = content_digest(&(launch.owner.as_str(), key))
        .map_err(|error| corrupt(&error.to_string()))?;
    let receipt = store
        .agent_reuse_bindings
        .find_one(doc! {"_id":&receipt_id})
        .await
        .map_err(|error| LaunchResolutionError::Unavailable(error.to_string()))?;
    let query = if let Some(receipt) = &receipt {
        crate::store::sandbox_mongo::require_version(receipt).map_err(|error| corrupt(&error))?;
        let fingerprint = receipt
            .get_str("fingerprint")
            .map_err(|_| corrupt("Agent admission receipt has no fingerprint"))?;
        if !valid_admission_receipt(
            receipt.get_str("_id").ok() == Some(receipt_id.as_str()),
            receipt.get_str("owner").ok() == Some(launch.owner.as_str()),
            receipt.get_str("creation_key").ok() == Some(key),
            fingerprint.as_bytes(),
        ) {
            return Err(corrupt(
                "Agent admission receipt identity disagrees with its Launch",
            ));
        }
        let id = receipt
            .get_str("agent_id")
            .map_err(|_| corrupt("Agent admission receipt has no Agent"))?;
        doc! {"_id":id,"owner":launch.owner.as_str()}
    } else {
        doc! {"owner":launch.owner.as_str(),"creation_key":key}
    };
    let Some(row) = store
        .agents
        .find_one(query)
        .await
        .map_err(|error| LaunchResolutionError::Unavailable(error.to_string()))?
    else {
        return if receipt.is_some() {
            Err(corrupt("Agent admission receipt target is missing"))
        } else {
            Ok(None)
        };
    };
    let agent =
        read_agent(&row).map_err(|error| query_error("read committed Launch Agent", error))?;
    if !valid_admission_lineage(
        agent.owner == launch.owner,
        launch.resolution.sandbox.id() == Some(&agent.sandbox_id),
        launch.resolution.workspace.id() == Some(&agent.workspace_id),
        receipt.as_ref().map(|receipt| {
            receipt.get_str("agent_id").ok() == Some(agent.id.as_str())
                && receipt.get_str("sandbox_id").ok() == Some(agent.sandbox_id.as_str())
        }),
        &agent.origin == origin,
        agent.creation_key == key,
    ) {
        return Err(corrupt(
            "committed Agent lineage disagrees with its Launch admission",
        ));
    }
    Ok(Some(agent))
}
