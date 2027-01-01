//! Read exact prepared ownership and any qualified Workspace receiver fence.
use super::belongs_to;
use crate::store::agent_admission::helper_error::HelperError;
use crate::store::native_prepared::{model, model::Record, read_with_workspace_proof};
use crate::store::sandbox_mongo::MongoSandboxStore;
use layer2_core::sandbox::Sandbox;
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

// formal: blocked — Return the claimed member only to the Sandbox whose Create took it. | mongodb::ClientSession and BSON | cma_pools::member_custody::member_belongs decides through belongs_to. A missing row is no member, and a claimed row without its owner is corrupt. | store::native_prepared::tests::agent_replay_tests::native_prepared_agent_pair_refuses_changed_boot_owner_profile_home_and_debt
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
    if !belongs_to(&record, owned, sandbox) {
        return Ok(None);
    }
    let workspace_fence = proof.and_then(|proof| proof.initialization_fence());
    Ok(Some((record, workspace_fence)))
}
