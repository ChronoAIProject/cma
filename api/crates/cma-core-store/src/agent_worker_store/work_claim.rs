//! Claim the due skill work of an Agent, or ask again for a startup that waited for its Workspace.
use std::time::{Duration, SystemTime};

use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{AgentPlacementTarget, Authority, ScopedCandidate, WorkScope},
    sandbox::{
        store::{AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError, SandboxStoreError},
        Agent,
    },
    sandbox_shard_id, seconds_from_rfc3339, AgentId, SandboxId,
};
use mongodb::bson::{doc, Document};

use crate::{
    agent_failure_pacing::{rules::paced_ready, StoredReaders},
    agent_inspection_park::has_marker,
    agent_worker_transaction::{
        adoption_witness::blocks_claim, pending_adoption::retirement::retire_expired,
    },
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    CoreStore,
};

pub mod rules;
use rules::{
    claim_end, claimable, next_revision, park_holds, read_again, retry_held, retry_placed,
    retry_placement, starts, work_held, ClaimEnd,
};

/// Whether a hint of the application holds this claim back.
pub type HintHolds<S> = for<'a> fn(&'a S, &'a AgentId) -> BoxFuture<'a, bool>;

/// Drop the stored lease of an earlier owner of this Agent.
pub type RecoverWorkOwner<S> =
    for<'a> fn(&'a S, &'a mut Agent) -> BoxFuture<'a, Result<(), SandboxStoreError>>;

/// Write the claimed Agent over exactly this revision.
pub type PersistWorkClaim<S> =
    for<'a> fn(&'a S, u64, Box<Agent>) -> BoxFuture<'a, Result<bool, AgentWorkClaimError>>;

/// What the application adds to the claim of skill work.
pub struct WorkClaimSteps<S> {
    pub readers: StoredReaders,
    /// Agents are parked after a failed inspection.
    pub parking: bool,
    /// Pending publications may be adopted.
    pub adoption: bool,
    pub hint_holds: HintHolds<S>,
    pub recover_owner: RecoverWorkOwner<S>,
    pub persist: PersistWorkClaim<S>,
}

/// One member that asks for the work of one Agent.
#[derive(Clone, Copy)]
pub struct AskedWork<'a> {
    pub id: &'a AgentId,
    pub holder: &'a str,
    pub now: &'a str,
    pub expires_at: &'a str,
}

// formal: core — Give the Sandbox of a retry only below the current authority of its member and Agent. Also decided by agent_worker_store::work_claim::rules::retry_placed. | Layer 2 authority | Ask whether the authority is current before its placement is read. | agent_worker_store::work_claim::rules::retry_held
pub fn retried_sandbox<'a>(
    authority: &Authority,
    placement: impl FnOnce() -> Option<&'a AgentPlacementTarget>,
    asked: &AskedWork<'_>,
) -> Option<&'a SandboxId> {
    if !retry_held(
        authority.is_current(),
        &authority.token.instance_id,
        asked.holder,
    ) {
        return None;
    }
    let target = placement();
    if !retry_placed(
        target.map(|target| target.agent_id.as_str()),
        asked.id.as_str(),
    ) {
        return None;
    }
    target.map(|target| &target.sandbox_id)
}

// formal: core — Ask for the startup of this Agent in the placement of its own member. | Rust system time and the timestamp parser | An unreadable time asks for nothing. | agent_worker_store::work_claim::rules::retry_placement
pub fn retried_startup(
    scope: &WorkScope<'_>,
    sandbox_id: &SandboxId,
    asked: &AskedWork<'_>,
) -> Option<(ScopedCandidate<AgentId>, SystemTime)> {
    let placement_revision = retry_placement(
        scope.member_instance_id,
        scope.placement_revision,
        asked.holder,
    )?;
    let seconds = Duration::from_secs(seconds_from_rfc3339(asked.now)?);
    let now = SystemTime::UNIX_EPOCH.checked_add(seconds)?;
    let candidate = ScopedCandidate {
        id: asked.id.clone(),
        sandbox_id: sandbox_id.clone(),
        shard_id: sandbox_shard_id(sandbox_id.as_str()),
        placement_revision,
    };
    Some((candidate, now))
}

impl CoreStore {
    /// Claim the due skill work of one Agent. A write that lost its race reads the Agent again.
    // formal: core — Claim only a ready Agent whose skill is due and that nothing else holds. Also decided by agent_worker_store::work_claim::rules::starts, agent_worker_store::work_claim::rules::park_holds, agent_worker_store::work_claim::rules::read_again, agent_worker_store::work_claim::rules::work_held, agent_failure_pacing::rules::paced_ready, agent_worker_store::work_claim::rules::next_revision, agent_worker_store::work_claim::rules::claim_end. | MongoDB and the Layer 2 Agent | Read the row, its park, its adoption, the hint, the owner and the pacing in this order, then write. | agent_worker_store::work_claim::rules::claimable
    pub async fn claim_work<S>(
        &self,
        (store, steps): (&S, &WorkClaimSteps<S>),
        asked: &AskedWork<'_>,
    ) -> Result<Option<Agent>, AgentWorkClaimError> {
        let AskedWork {
            id,
            holder,
            now,
            expires_at,
        } = *asked;
        let read_agent = steps.readers.agent;
        for _ in 0..TRANSACTION_ATTEMPTS {
            let found = self.agents().find_one(doc! {"_id": id.as_str()}).await;
            let Some(row) = found
                .map_err(|error| read_failure(SandboxStoreError::Unavailable(error.to_string())))?
            else {
                return Ok(None);
            };
            if starts(stored_operation(&row)) {
                return Ok(None);
            }
            let named = has_marker(&row);
            let active = if named {
                self.inspection_parked(steps.parking, id).await?
            } else {
                false
            };
            if park_holds(named, active) {
                return Ok(None);
            }
            let mut agent = read_agent(&row)?;
            if blocks_claim(steps.adoption, &row, &agent).map_err(custody_failure)? {
                let retired = retire_expired(self, &row, &agent, read_agent, now)
                    .await
                    .map_err(custody_failure)?;
                if read_again(retired, steps.adoption) {
                    continue;
                }
                return Ok(None);
            }
            if (steps.hint_holds)(store, id).await {
                return Ok(None);
            }
            (steps.recover_owner)(store, &mut agent)
                .await
                .map_err(read_failure)?;
            let until = agent.work.lease.as_ref();
            let until = until.map(|lease| lease.expires_at.as_str());
            if work_held(until.as_ref(), &now, |until, now| until > now) {
                return Ok(None);
            }
            let decision = self
                .failure_pacing_decision(steps.readers, &row, &agent, now)
                .await
                .map_err(read_failure)?;
            let Some(ready_at) = paced_ready(decision, agent.work.ready_at.as_str(), now) else {
                return Ok(None);
            };
            agent.work.ready_at = ready_at.to_string();
            let stop_requested = agent.requested_stop_reason.is_some();
            if !claimable(agent.status, stop_requested, agent.work.skill_is_due(now)) {
                return Ok(None);
            }
            let expected = agent.revision;
            agent
                .work
                .claim_skill(holder.to_string(), now, expires_at.to_string())
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            agent.revision = next_revision(expected).ok_or(SandboxStoreError::Conflict)?;
            let written = (steps.persist)(store, expected, Box::new(agent.clone())).await;
            match claim_end(written, |error| {
                matches!(error.store_error, SandboxStoreError::Conflict)
            }) {
                ClaimEnd::Claimed => return Ok(Some(agent)),
                ClaimEnd::Refused => return Ok(None),
                ClaimEnd::Again => tokio::task::yield_now().await,
                ClaimEnd::Failed(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict.into())
    }
}

// formal: blocked — Read the kind of the stored operation. | BSON document | Decided by agent_worker_store::work_claim::rules::starts. | work_claim::a_startup_is_not_claimed_as_work
fn stored_operation(row: &Document) -> Option<&str> {
    row.get_document("op_lease").ok()?.get_str("op_kind").ok()
}

// formal: no decision — Name the read that failed.
fn read_failure(error: SandboxStoreError) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(error, ClaimDetail::Read)
}

// formal: no decision — Name the custody of a publication that failed.
fn custody_failure(error: SandboxStoreError) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody)
}
