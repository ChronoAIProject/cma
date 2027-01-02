//! Transfer a recovered operation back to ordinary exact-claim effect recovery.
use super::*;
use cma_core_store::agent_inspection_park::settlement::{confirm_consumed_park, ConsumingClaim};
use mongodb::error::Error;

// formal: no decision — Supply the switch, the sessions and the Agent fence of this store.
pub(in crate::store) async fn confirm(
    store: &MongoSandboxStore,
    claimed: &Agent,
    lease: &ActiveOpLease,
    binding: &RuntimeBinding,
) -> Result<(), SandboxStoreError> {
    let parking = (
        store.agent_inspection_parking,
        store.agent_ownership.is_some(),
    );
    let claim = ConsumingClaim {
        claimed,
        lease,
        binding,
    };
    confirm_consumed_park(store.core(), parking, (store, open, fence), &claim).await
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
