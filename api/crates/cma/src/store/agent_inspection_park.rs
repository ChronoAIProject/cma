//! Lend this store's sessions and owner rows to the inspection parks of Core Store.
use super::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use super::agent_ownership::{FenceError, MongoAgentOwnership};
use super::sandbox_mongo::MongoSandboxStore;
use super::sandbox_transactions::ApplyError;
use super::sandboxes::read_sandbox;
use cma_core_store::agent_inspection_park::{
    self as core_park,
    parking::{park_refused_inspection, ParkSteps, RefusedInspection},
    settlement::AdmittedSession,
    ParkedClaim,
};
use cma_core_store::work_publication::FenceError as CoreFenceError;
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::{
    OwnershipError, OwnershipFailure, OwnershipStore, OwnershipToken,
};
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::SandboxStoreError, Agent, RuntimeBinding, Sandbox,
};
use layer2_core::AgentId;
use mongodb::bson::Document;
use mongodb::ClientSession;

mod confirm;
pub(super) use confirm::confirm;
pub(super) mod recovery;
pub(super) use cma_core_store::agent_inspection_park::{ClaimPark, CLAIM_PROOF, FIELD};
pub(crate) use recovery::command;

impl MongoSandboxStore {
    pub(crate) fn with_agent_inspection_parking(mut self, enabled: bool) -> Self {
        self.agent_inspection_parking = enabled;
        self
    }
}

pub(super) fn filter(store: &MongoSandboxStore, matching: bool) -> Vec<Document> {
    core_park::filter(store.agent_inspection_parking, matching)
}

pub(super) async fn parked(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<bool, SandboxStoreError> {
    store
        .core()
        .inspection_parked(store.agent_inspection_parking, id)
        .await
}

/// Bind an admitted retry to the new work fence in the claim transaction.
// formal: no decision — Supply the switch and the clock of this store.
pub(super) async fn for_claim(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    parent: &Sandbox,
    successor: &ActiveOpLease,
    session: &mut ClientSession,
) -> Result<ClaimPark, SandboxStoreError> {
    let server_time: core_park::ReadServerTime<MongoSandboxStore> = |store, id, session| {
        Box::pin(async move {
            let row = super::agent_failure_pacing::ownership::server_row(store, id, session);
            Ok(row.await?.map(|(_, now)| now))
        })
    };
    let claim = ParkedClaim {
        row,
        current,
        parent,
        successor,
    };
    let enabled = store.agent_inspection_parking;
    core_park::claim_in_session(enabled, &claim, (store, server_time), session).await
}

/// This store with the owner rows of its Agents.
type OwnedStore<'s> = (&'s MongoSandboxStore, &'s MongoAgentOwnership);

// formal: no decision — Supply the switch, the sessions and the owner rows of this store.
pub(super) async fn park(
    store: &MongoSandboxStore,
    owner: &OwnershipToken,
    claimed: &Agent,
    lease: &ActiveOpLease,
    binding: &RuntimeBinding,
    failure: OwnershipFailure,
) -> Result<bool, SandboxStoreError> {
    let steps = ParkSteps {
        open,
        fence,
        check: |(_, ownership): &OwnedStore<'_>, owner| Box::pin(ownership.check(owner)),
        read_sandbox,
    };
    let owned = store.agent_ownership.as_deref();
    let owned = owned.map(|ownership| (store, ownership));
    let application = owned.as_ref().map(|owned| (owned, &steps));
    let refused = RefusedInspection {
        owner,
        claimed,
        lease,
        binding,
        failure,
    };
    let enabled = store.agent_inspection_parking;
    park_refused_inspection(store.core(), enabled, application, &refused).await
}

// formal: no decision — Open the admitted session of this owner; each refusal keeps its text.
fn open<'a>(
    (store, _): &'a OwnedStore<'_>,
    owner: &'a OwnershipToken,
) -> BoxFuture<'a, Result<AdmittedSession, OwnershipError>> {
    Box::pin(async move {
        let member = Some(owner.instance_id.as_str());
        let opened = store.open_admitted_session(member, store_deadline(), "inspection_park");
        opened.await.map_err(|error| match error {
            AdmittedOpenError::Timeout => {
                OwnershipError::Unavailable("member write admission deadline exceeded".into())
            }
            AdmittedOpenError::Driver(error) => OwnershipError::Unavailable(error.to_string()),
        })
    })
}

// formal: no decision — Write the owner row with the store's typed fence; each refusal keeps its category.
fn fence<'a>(
    (_, ownership): &'a OwnedStore<'_>,
    owner: &'a OwnershipToken,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), CoreFenceError>> {
    Box::pin(async move {
        let fenced = ownership.fence_transaction_typed(owner, session).await;
        fenced.map_err(|error| match error {
            FenceError::Domain(error) => CoreFenceError::Domain(error),
            FenceError::Driver(error) => CoreFenceError::Driver(error),
        })
    })
}
