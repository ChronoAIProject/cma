//! Transfer a recovered operation back to ordinary exact-claim effect recovery.
use super::*;
use cma_core_store::agent_inspection_park::settlement::{
    settle_confirmation, AdmittedSession, ClaimedPark,
};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::execution_owner;
use mongodb::error::Error;

pub(in crate::store) async fn confirm(
    store: &MongoSandboxStore,
    claimed: &Agent,
    lease: &ActiveOpLease,
    binding: &RuntimeBinding,
) -> Result<(), SandboxStoreError> {
    if !store.agent_inspection_parking || store.agent_ownership.is_none() {
        return Ok(());
    }
    let Some(confirmation) = store
        .core()
        .inspection_confirmation(claimed, execution_owner().as_ref(), lease, binding)
        .await?
    else {
        return Ok(());
    };
    let park = ClaimedPark {
        store,
        core: store.core(),
        agent: &claimed.id,
        confirmation: &confirmation,
        open,
        fence,
    };
    bounded(settle_confirmation(&park))
        .await
        .map_err(unavailable)
}

fn open<'a>(
    store: &'a MongoSandboxStore,
    agent: &'a AgentId,
) -> BoxFuture<'a, Result<AdmittedSession, Error>> {
    Box::pin(async move {
        let member = store.admitted_owner_member(agent);
        store
            .open_admitted_session(member.as_deref(), store_deadline(), "inspection_confirm")
            .await
            .map_err(|error| match error {
                AdmittedOpenError::Timeout => {
                    Error::custom("member write admission deadline exceeded")
                }
                AdmittedOpenError::Driver(error) => error,
            })
    })
}

fn fence<'a>(
    store: &'a MongoSandboxStore,
    agent: &'a AgentId,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(async move {
        store
            .fence_agent_effect_transaction(agent, session)
            .await
            .map_err(|error| match error {
                FenceError::Domain(error) => ApplyError::Domain(error),
                FenceError::Driver(error) => ApplyError::Driver(error),
            })
    })
}
