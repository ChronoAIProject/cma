//! Read exact prepared ownership and any qualified Workspace receiver fence.
use super::same_runtime;
use crate::store::agent_admission::helper_error::HelperError;
use crate::store::native_prepared::{model, model::Record, read_with_workspace_proof};
use crate::store::sandbox_mongo::MongoSandboxStore;
use layer2_core::sandbox::{same_prepared_home, Sandbox, SandboxOrigin};
use mongodb::{bson::doc, ClientSession};

pub(in crate::store::native_prepared) async fn claimed_transaction(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<Option<Record>, HelperError> {
    Ok(claimed_with_workspace_fence(store, sandbox, session)
        .await?
        .map(|(record, _)| record))
}

pub(in crate::store::native_prepared::adoption) async fn claimed_with_workspace_fence(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    session: &mut ClientSession,
) -> Result<Option<(Record, Option<u64>)>, HelperError> {
    let Some(value) = store
        .native_prepared
        .find_one(doc! {"_id":sandbox.id.as_str(),"state":"claimed"})
        .session(session)
        .await
        .map_err(HelperError::Driver)?
    else {
        return Ok(None);
    };
    let (record, proof) = read_with_workspace_proof(&value)?;
    let owned = record
        .ownership
        .as_ref()
        .ok_or_else(|| model::corrupt("claimed ownership missing"))?;
    if sandbox.origin
        != (SandboxOrigin::Lifecycle {
            operation_id: owned.operation_id.clone(),
        })
        || sandbox.owner != owned.owner
        || sandbox.profile != owned.sandbox
        || !same_runtime(&record, sandbox)
        || !same_prepared_home(
            sandbox.lifecycle.home.as_deref(),
            record.payload.home.as_deref(),
        )
    {
        return Ok(None);
    }
    let workspace_fence = proof.and_then(|proof| proof.initialization_fence());
    Ok(Some((record, workspace_fence)))
}
