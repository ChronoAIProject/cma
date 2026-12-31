//! Check the persisted Trigger input before any Agent selection or replay.

use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{store::SandboxStoreError, AgentOrigin};
use layer2_core::trigger_domain::{Launch, LaunchStoreError};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection, Database};

use crate::agent_admission_protocol_rules::selected_trigger_launch;

#[derive(Debug)]
pub enum ProtocolReadError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

/// Read the aggregate, immutable input and first-message binding in the caller's transaction.
// formal: blocked — MongoDB session reads and BSON receipt codecs | blocked | selected_trigger_launch | trigger_admission_protocol_requires_a_retained_aggregate_for_any_evidence
pub async fn selected(
    database: impl FnOnce() -> Database,
    bindings: impl FnOnce() -> Collection<Document>,
    origin: &AgentOrigin,
    session: &mut ClientSession,
    decode_launch: fn(&Document) -> Result<Launch, LaunchStoreError>,
    require_input: impl FnOnce(&Launch, Option<Document>) -> Result<(), LaunchStoreError>,
    require_binding: impl FnOnce(&Launch, Option<&Document>) -> Result<(), SandboxStoreError>,
) -> Result<Option<Launch>, ProtocolReadError> {
    let AgentOrigin::Trigger { launch_id, .. } = origin else {
        return Ok(None);
    };
    let database = database();
    let launches = majority_collection::<Document>(&database, "trigger_launches");
    let document = launches
        .find_one(doc! {"_id":launch_id})
        .session(&mut *session)
        .await
        .map_err(ProtocolReadError::Driver)?;
    let receipts = majority_collection::<Document>(&database, "trigger_launch_input_protocols");
    let receipt = receipts
        .find_one(doc! {"_id":launch_id})
        .session(&mut *session)
        .await
        .map_err(ProtocolReadError::Driver)?;
    let binding = bindings()
        .find_one(doc! {"_id":launch_id})
        .session(&mut *session)
        .await
        .map_err(ProtocolReadError::Driver)?;
    let Some(document) = selected_trigger_launch(
        document,
        receipt.is_some(),
        binding.is_some(),
        SandboxStoreError::Conflict,
    )
    .map_err(ProtocolReadError::Domain)?
    else {
        return Ok(None);
    };
    let launch = decode_launch(&document).map_err(|error| {
        ProtocolReadError::Domain(SandboxStoreError::Corrupt(error.to_string()))
    })?;
    require_input(&launch, receipt).map_err(|error| {
        ProtocolReadError::Domain(SandboxStoreError::Corrupt(error.to_string()))
    })?;
    require_binding(&launch, binding.as_ref()).map_err(ProtocolReadError::Domain)?;
    Ok(Some(launch))
}
