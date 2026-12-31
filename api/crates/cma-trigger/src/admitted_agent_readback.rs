//! Exact durable Agent admission discovery for a partially checkpointed Launch.

use cma_kit_mongo::require_version;
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentOrigin};
use layer2_core::trigger_domain::{Launch, LaunchResolutionError};
use mongodb::bson::{doc, Document};
use mongodb::Collection;

use crate::admitted_agent_readback_rules::{
    admitted_agent_lineage, admitted_agent_receipt, require_admitted_agent, AdmissionAgentIdentity,
    AdmissionAgentOrigin, AdmissionAgentParent, AdmissionAgentReceipt, AdmissionKeyIdentity,
    StoredAdmissionKeyIdentity,
};
use crate::discovery::query_error;

// formal: blocked — MongoDB receipt and Agent reads and serde/SHA-256 receipt key | blocked | admitted_agent_receipt, admitted_agent_lineage and require_admitted_agent | admitted_agent_readback_requires_exact_receipt_and_hierarchy
pub async fn read_key(
    receipts: &Collection<Document>,
    agents: &Collection<Document>,
    launch: &Launch,
    origin: &AgentOrigin,
    key: &str,
    schema_version: i64,
    decode_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<Option<Agent>, LaunchResolutionError> {
    let receipt_id = content_digest(&(launch.owner.as_str(), key))
        .map_err(|error| corrupt(&error.to_string()))?;
    let receipt = receipts
        .find_one(doc! {"_id":&receipt_id})
        .await
        .map_err(|error| LaunchResolutionError::Unavailable(error.to_string()))?;
    let query = if let Some(receipt) = &receipt {
        require_version(receipt, schema_version).map_err(|error| corrupt(&error))?;
        let fingerprint = receipt
            .get_str("fingerprint")
            .map_err(|_| corrupt("Agent admission receipt has no fingerprint"))?;
        if !admitted_agent_receipt(
            AdmissionKeyIdentity {
                id: &receipt_id,
                owner: launch.owner.as_str(),
                key,
            },
            StoredAdmissionKeyIdentity {
                id: receipt.get_str("_id").ok(),
                owner: receipt.get_str("owner").ok(),
                key: receipt.get_str("creation_key").ok(),
                fingerprint: fingerprint.as_bytes(),
            },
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
    let row = agents
        .find_one(query)
        .await
        .map_err(|error| LaunchResolutionError::Unavailable(error.to_string()))?;
    let Some(row) = require_admitted_agent(
        receipt.is_some(),
        row,
        corrupt("Agent admission receipt target is missing"),
    )?
    else {
        return Ok(None);
    };
    let agent =
        decode_agent(&row).map_err(|error| query_error("read committed Launch Agent", error))?;
    if !matches_admission(&agent, launch, origin, key, receipt.as_ref()) {
        return Err(corrupt(
            "committed Agent lineage disagrees with its Launch admission",
        ));
    }
    Ok(Some(agent))
}

// formal: core — Pass the original owner, parents, keys, origins and receipt to the checked identity rule. | admitted_agent_readback_rules::admitted_agent_lineage
fn matches_admission(
    agent: &Agent,
    launch: &Launch,
    origin: &AgentOrigin,
    key: &str,
    receipt: Option<&Document>,
) -> bool {
    macro_rules! admission_origin {
        ($origin:expr) => {
            match $origin {
                AgentOrigin::Manual => AdmissionAgentOrigin::Manual,
                AgentOrigin::Lifecycle { operation_id } => {
                    AdmissionAgentOrigin::Lifecycle(operation_id)
                }
                AgentOrigin::WorkspaceProfile { index } => {
                    AdmissionAgentOrigin::WorkspaceProfile(*index)
                }
                AgentOrigin::Trigger {
                    trigger_id,
                    launch_id,
                } => AdmissionAgentOrigin::Trigger(trigger_id, launch_id),
            }
        };
    }
    admitted_agent_lineage(
        AdmissionAgentParent {
            owner: launch.owner.as_str(),
            sandbox: launch.resolution.sandbox.id().map(|id| id.as_str()),
            workspace: launch.resolution.workspace.id().map(|id| id.as_str()),
        },
        AdmissionAgentIdentity {
            id: agent.id.as_str(),
            owner: agent.owner.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            key: &agent.creation_key,
            origin: admission_origin!(&agent.origin),
        },
        receipt.map(|row| AdmissionAgentReceipt {
            agent: row.get_str("agent_id").ok(),
            sandbox: row.get_str("sandbox_id").ok(),
        }),
        admission_origin!(origin),
        key,
    )
}

// formal: no decision — Carry the supplied detail in the existing corruption refusal.
fn corrupt(detail: &str) -> LaunchResolutionError {
    LaunchResolutionError::Corrupt(detail.into())
}
