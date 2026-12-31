//! Open the transactions that record, consume and confirm an Agent inspection park.
use super::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use super::agent_ownership::FenceError;
use super::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};
use super::sandbox_transactions::ApplyError;
use super::sandboxes::read_sandbox;
use super::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use cma_core_store::agent_inspection_park::{
    self as core_park, agent_hash, ClaimStep, NumberedPark,
};
use layer2_core::agent_ownership::{
    bounded, OwnershipError, OwnershipFailure, OwnershipStore, OwnershipToken,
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
pub(super) use cma_core_store::agent_inspection_park::{has_marker, ClaimPark, CLAIM_PROOF, FIELD};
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
pub(super) async fn for_claim(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    parent: &Sandbox,
    successor: &ActiveOpLease,
    session: &mut ClientSession,
) -> Result<ClaimPark, SandboxStoreError> {
    match core_park::for_claim(
        store.agent_inspection_parking,
        row,
        current,
        parent,
        successor,
    )? {
        ClaimStep::Settled(claim) => Ok(claim),
        ClaimStep::Probe(probe) => {
            let observed =
                super::agent_failure_pacing::ownership::server_row(store, &current.id, session)
                    .await?;
            probe.settle(observed.map(|(_, now)| now))
        }
    }
}

pub(super) async fn park(
    store: &MongoSandboxStore,
    owner: &OwnershipToken,
    claimed: &Agent,
    lease: &ActiveOpLease,
    binding: &RuntimeBinding,
    failure: OwnershipFailure,
) -> Result<bool, SandboxStoreError> {
    if !store.agent_inspection_parking {
        return Ok(false);
    }
    let Some(ownership) = &store.agent_ownership else {
        return Ok(false);
    };
    let Some(park) = NumberedPark::new(owner, claimed, lease, failure)? else {
        return Ok(false);
    };
    let result = bounded(async {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let (mut session, admission) = store
                .open_admitted_session(
                    Some(owner.instance_id.as_str()),
                    store_deadline(),
                    "inspection_park",
                )
                .await
                .map_err(|error| match error {
                    AdmittedOpenError::Timeout => OwnershipError::Unavailable(
                        "member write admission deadline exceeded".into(),
                    ),
                    AdmittedOpenError::Driver(error) => ownership_unavailable(error),
                })?;
            let step = with_member_permit(admission, async {
                start_transaction(&mut session)
                    .await
                    .map_err(ownership_unavailable)?;
                let settlement = async {
                    ownership
                        .fence_transaction_typed(owner, &mut session)
                        .await?;
                    store
                        .core()
                        .park_inspected_work(claimed, binding, &park, read_sandbox, &mut session)
                        .await
                        .map_err(fence_error)
                }
                .await;
                match settlement {
                    Ok(Some(id)) => match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => Ok(Some(Ok(Some(id)))),
                        CommitOutcome::Retry(_) => Ok(None),
                        CommitOutcome::Unknown(error) => Ok(Some(Err((id, error)))),
                        CommitOutcome::Failed(error) => Err(ownership_unavailable(error)),
                    },
                    outcome => {
                        session
                            .abort_guarded()
                            .await
                            .map_err(ownership_unavailable)?;
                        match outcome {
                            Ok(None) | Err(FenceError::Domain(SandboxStoreError::Conflict)) => {
                                Ok(Some(Ok(None)))
                            }
                            Err(FenceError::Driver(ref error)) if is_transient(error) => Ok(None),
                            Ok(Some(_)) => unreachable!(),
                            Err(error) => Err(ownership_unavailable(error.into_store())),
                        }
                    }
                }
            })
            .await?;
            match step {
                None => continue,
                Some(Ok(done)) => return Ok(done),
                Some(Err((id, error))) => {
                    let matches = store
                        .core()
                        .inspection_park_recorded(&park, &id)
                        .await
                        .map_err(ownership_unavailable)?;
                    return match ownership.check(owner).await {
                        Err(OwnershipError::Stale) => Ok(None),
                        Err(error) => Err(error),
                        Ok(()) if matches => Ok(Some(id)),
                        Ok(()) => Err(OwnershipError::Unavailable(format!(
                            "inspection park commit remained unknown: {error}"
                        ))),
                    };
                }
            }
        }
        Err(OwnershipError::Unavailable(
            "inspection park transaction did not settle".into(),
        ))
    })
    .await
    .map_err(unavailable)?;
    if let Some(id) = &result {
        tracing::warn!(
            agent_hash = %agent_hash(&claimed.id), epoch = park.epoch, park_id = %id,
            operation = ?lease.op_kind, phase = failure.phase.as_str(),
            reason = failure.reason.as_str(), http_status = failure.http_status,
            "Agent runtime inspection parked"
        );
    }
    Ok(result.is_some())
}

fn fence_error(error: ApplyError) -> FenceError {
    match error {
        ApplyError::Domain(error) => FenceError::Domain(error),
        ApplyError::Driver(error) => FenceError::Driver(error),
    }
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn ownership_unavailable(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Unavailable(error.to_string())
}
