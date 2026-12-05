use super::{AgentStartupClaim, AgentWorkClaimError, MongoSandboxStore, SandboxStoreError};
use crate::store::{
    agent_worker_transaction::startup_transaction::{self, Outcome},
    sandbox_mongo::{record_bson, TRANSACTION_ATTEMPTS},
};
use layer2_core::agent_ownership::{execution_authority, ScopedCandidate, WorkScope};
use layer2_core::AgentId;
use mongodb::bson::doc;
use std::sync::OnceLock;

use super::claim::guard_error;

pub(super) async fn claim(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    now: &str,
    retry_revision: Option<u64>,
) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
    let observed = OnceLock::new();
    let result = startup_transaction::run(
        store,
        scope.member_instance_id,
        "startup_claim",
        startup_transaction::cutoff(None),
        TRANSACTION_ATTEMPTS,
        &(store, scope, candidate, now, retry_revision, &observed),
        |&(store, scope, candidate, now, retry_revision, observed), transaction| {
            Box::pin(async move {
                let claim = store
                    .try_claim_startup(
                        scope,
                        candidate,
                        now,
                        retry_revision,
                        observed,
                        transaction.release(),
                    )
                    .await?;
                let commit = claim.is_some();
                Ok((claim.map(Box::new), commit))
            })
        },
    )
    .await
    .map_err(AgentWorkClaimError::from)?;
    match result {
        Outcome::Settled(claim) => Ok(claim.map(|claim| *claim)),
        Outcome::Deadline => Ok(None),
        Outcome::Exhausted(_) => Err(SandboxStoreError::Conflict.into()),
        Outcome::Unknown(Some(claim), error) => {
            let predicate = doc! {
                "_id": claim.agent.id.as_str(), "status": "starting",
                "owner": claim.agent.owner.as_str(), "sandbox_id": claim.sandbox.id.as_str(),
                "workspace_id": claim.workspace.id.as_str(), "worktree_id": claim.worktree.id.as_str(),
                "op_lease": record_bson(&claim.lease).map_err(guard_error)?,
                "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(guard_error)?,
                "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            };
            if startup_transaction::confirm_starting_postimage(store, predicate).await?
                && (store.agent_ownership.is_none()
                    || execution_authority().is_some_and(|authority| authority.is_current()))
            {
                Ok(Some(*claim))
            } else {
                Err(guard_error(error))
            }
        }
        Outcome::Unknown(None, error) => Err(guard_error(error)),
    }
}
