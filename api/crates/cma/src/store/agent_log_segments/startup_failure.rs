//! Publish a failed Agent startup from exact receiver evidence.
use std::sync::Arc;

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus, SandboxEvent};
use layer3_adapter::wire::v4::MutationProvenance;
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};

use super::transaction_scope::TransactionScope;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceEvidence, QuiescenceTarget,
    RollbackCause, RollbackConfirmation,
};
use crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_worker_transaction::{
    fence_startup_receiver, pin_startup_hierarchy, startup_hierarchy,
};
use crate::store::agents::read_agent;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, record_bson, signed, CommitOutcome, TRANSACTION_ATTEMPTS,
};
use crate::store::startup_open::{
    StartupRollbackProof, RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL,
};
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use crate::store::MongoSandboxStore;

mod lineage;
mod notice;
pub(in crate::store) use lineage::reject_lineage;
pub(crate) use notice::startup_revision_filter;
pub(in crate::store) use notice::{matches_startup_record, record_startup_sign_in_complete};
mod projection;
mod reconcile;
mod reservation;
#[cfg(test)]
pub(crate) mod tests;
mod worktree_refusal;
use projection::{unavailable, ApplyError, FailedProjection};
#[cfg(test)]
use reservation::binding;
use reservation::matches_agent_record;

const WITNESS: &str = "startup_failure_receipt";

pub(crate) struct MongoAgentStartupCustody {
    store: Arc<MongoSandboxStore>,
}

pub(crate) struct ReservedPurge {
    pub(crate) authority_fence: u64,
    pub(crate) provenance: MutationProvenance,
    pub(crate) open_payload_sha256: Option<String>,
}

impl MongoAgentStartupCustody {
    pub(crate) fn new(store: Arc<MongoSandboxStore>) -> Self {
        Self { store }
    }
}

#[derive(Clone, Copy)]
struct Rollback<'a> {
    claim: &'a AgentStartupClaim,
    context: &'a OperationContext,
    scope_is_current: &'a (dyn Fn() -> bool + Sync),
}

impl Rollback<'_> {
    fn matches_claim(&self) -> bool {
        self.matches_claim_in_phase(OpExecPhase::FencingRollback)
    }

    fn matches_claim_in_phase(&self, phase: OpExecPhase) -> bool {
        let Self { claim, context, .. } = self;
        let Some(binding) = claim.sandbox.runtime.as_ref() else {
            return false;
        };
        let mut lease = claim.lease.clone();
        lease.phase = phase;
        lease == context.lease
            && lease.op_kind == MajorOpKind::StartAgent
            && claim.agent.status == AgentStatus::Starting
            && claim.receiver_epoch == Some(context.owner_epoch)
            && claim.sandbox.id == context.sandbox_id
            && claim.agent.sandbox_id == claim.sandbox.id
            && claim.agent.workspace_id == claim.workspace.id
            && claim.agent.worktree_id == claim.worktree.id
            && claim.worktree.agent_id.as_ref() == Some(&claim.agent.id)
            && self.context.resource == OperationResource::Agent(claim.agent.id.to_string())
            && binding.provision_generation == Some(context.runtime_generation)
            && matches!(
                &context.quiescence_target,
                QuiescenceTarget::AgentSlot { runtime_id, boot_id, slot, authority_fence }
                    if runtime_id == &binding.runtime_id &&
                        binding.boot_id.as_ref() == Some(boot_id) &&
                        slot == claim.agent.id.as_str() &&
                        authority_fence == &lease.op_fence
            )
    }

    fn live_filter(&self) -> Result<Document, ApplyError> {
        let mut filter = self.lease_filter()?;
        filter.insert(
            "$and",
            vec![doc! {"$or": startup_revision_filter(self.claim)?}],
        );
        Ok(filter)
    }

    fn lease_filter(&self) -> Result<Document, ApplyError> {
        let claim = self.claim;
        let lease = &self.context.lease;
        let mut stored = serialize_to_document(lease).map_err(invalid)?;
        let phase = stored
            .remove("phase")
            .ok_or_else(|| invalid("Agent lease has no phase"))?;
        let origin = stored
            .remove("admitted_fence")
            .unwrap_or_else(|| Bson::Document(doc! {"$exists": false}));
        let now = doc! {"$toLong": "$$NOW"};
        let mut clock = vec![doc! {"$gt": ["$op_lease.lease_until_ms", &now]}];
        if lease.phase == OpExecPhase::Executing {
            clock.push(doc! {"$lt": [&now, "$op_lease.deadline_at_ms"]});
        }
        Ok(doc! {
            "_id": claim.agent.id.as_str(),
            "owner": claim.agent.owner.as_str(),
            "status": "starting",
            "sandbox_id": claim.sandbox.id.as_str(),
            "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(),
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": "start_agent",
            "op_lease.op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "op_lease.admitted_fence": origin,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.phase": phase,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
            "$expr": {"$and": clock},
        })
    }

    async fn pin_hierarchy(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
    ) -> Result<bool, ApplyError> {
        let claim = self.claim;
        let lease = &self.context.lease;
        let Some(hierarchy) = startup_hierarchy(store, agent, scope.session()).await? else {
            return Ok(false);
        };
        if hierarchy.sandbox_fence != claim.sandbox_fence
            || hierarchy.workspace_fence != claim.workspace_fence
            || hierarchy.sandbox.runtime != claim.sandbox.runtime
            || hierarchy.sandbox.lifecycle.home != claim.sandbox.lifecycle.home
            || hierarchy.workspace != claim.workspace
            || hierarchy.worktree != claim.worktree
            || !(self.scope_is_current)()
        {
            return Ok(false);
        }
        Ok(fence_startup_receiver(
            store,
            &agent.id,
            &lease.owner_member,
            claim.receiver_epoch,
            scope.session(),
        )
        .await?
            && pin_startup_hierarchy(store, &hierarchy, scope.session()).await?)
    }
}

struct Failure<'a> {
    rollback: Rollback<'a>,
    proof: &'a StartupRollbackProof,
    cause: RollbackCause,
    appended_at: String,
}

impl Failure<'_> {
    async fn apply(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<Confirmed<()>, ApplyError> {
        let Rollback {
            claim,
            context,
            scope_is_current,
        } = self.rollback;
        if !(scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let id = claim.agent.id.as_str();
        let fence = context.lease.op_fence;
        match check_fence(&store.agents, scope.session(), id, fence).await? {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
        }
        let mut filter = self.rollback.live_filter()?;
        filter.insert(
            "op_rollback_cause",
            serialize_to_bson(&self.cause).map_err(invalid)?,
        );
        let Some(row) = scope.find_one(&store.agents, filter.clone()).await? else {
            return Ok(Confirmed::Superseded);
        };
        let mut reservation = self.rollback.bind_open_pin(&row, reservation)?;
        if !self.bind_terminal_proof(&row, &mut reservation, &mut filter)? {
            return Ok(Confirmed::Superseded);
        }
        let current = read_agent(&row)?;
        if !self
            .rollback
            .matches_claimed_agent(store, scope, &row, &current)
            .await?
            || !self.rollback.pin_hierarchy(store, scope, &current).await?
        {
            return Ok(Confirmed::Superseded);
        }
        self.check_startup_command(store, scope, &row, &current)
            .await?;
        let projection = FailedProjection::new(&current, &claim.worktree, self, &reservation)?;
        let witness = projection.witness(self, &reservation)?;

        let guarded = transition_with_fence_where(
            &store.agents,
            scope.session(),
            id,
            fence,
            "starting",
            filter,
            doc! {"$set": {WITNESS: &witness}},
        )
        .await?;
        if guarded != TransitionOutcome::Applied {
            return Ok(Confirmed::from(guarded));
        }
        projection
            .publish_agent(store, scope, &row, &current, context, &witness)
            .await?;
        projection
            .publish_worktree(store, scope, &claim.worktree)
            .await?;
        let event = projection.append_event(store, scope).await?;
        self.settle_command(store, scope, fence, &projection)
            .await?;
        Ok(transition_with_fence_where(
            &store.agents, scope.session(), id, fence, "failed",
            doc! {WITNESS: &witness, "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}},
            doc! {
                "$set": {"startup_failure_receipt.sandbox_event": record_bson(&event).map_err(invalid)?,
                    (SETTLED_OPERATION): witness.get_document(SETTLED_OPERATION).map_err(invalid)?},
                "$unset": {
                    "op_lease.op_id": "", "op_lease.op_kind": "", "op_lease.owner_member": "",
                    "op_lease.lease_until_ms": "", "op_lease.deadline_at_ms": "",
                    "op_lease.phase": "", "op_lease.admitted_fence": "",
                    "startup_receiver_epoch": "", "startup_open_payload": "", "startup_open_provenance": "",
                    (RESOLVED_SKILLS): "", (SKILL_FAILURE): "", (WORKTREE_REFUSAL): "",
                    "startup_purge_reservation": "", "op_rollback_cause": "",
                },
            },
        ).await?.into())
    }
}

impl MongoAgentStartupCustody {
    pub(crate) async fn reserve_startup_purge(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<ReservedPurge>, SandboxStoreError> {
        enum ReserveStep {
            Retry,
            Done(Option<ReservedPurge>),
            Unknown(Document),
        }

        let rollback = Rollback {
            claim,
            context,
            scope_is_current,
        };
        if !rollback.matches_claim() {
            return Err(SandboxStoreError::InvalidTransaction(
                "Mismatched Agent Purge claim",
            ));
        }
        let reservation = rollback.reservation().map_err(ApplyError::into_store)?;
        let deadline = store_deadline();
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if tokio::time::timeout_at(deadline, crate::store::contention::backoff(attempt))
                .await
                .is_err()
                || tokio::time::Instant::now() >= deadline
            {
                return Err(SandboxStoreError::Conflict);
            }
            let (mut session, admission) = self
                .store
                .open_admitted_session(
                    Some(&claim.lease.owner_member),
                    deadline,
                    "startup_purge_reserve",
                )
                .await
                .map_err(AdmittedOpenError::into_conflict)?;
            let outcome = with_member_permit(admission, async {
                if tokio::time::Instant::now() >= deadline {
                    return Err(SandboxStoreError::Conflict);
                }
                let mut scope = TransactionScope::start(&mut session)
                    .await
                    .map_err(unavailable)?;
                let result = rollback
                    .reserve(&self.store, &mut scope, &reservation)
                    .await;
                let session = scope.release();
                let (transition, bound_reservation) = match result {
                    Ok(result) => result,
                    Err(ApplyError::Driver(error)) if is_transient(&error) => {
                        let _ = session.abort_guarded().await;
                        return Ok(ReserveStep::Retry);
                    }
                    Err(error) => {
                        session.abort_guarded().await.map_err(unavailable)?;
                        return Err(error.into_store());
                    }
                };
                if transition != TransitionOutcome::Applied || !scope_is_current() {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Ok(ReserveStep::Done(None));
                }
                let Some(bound_reservation) = bound_reservation else {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Ok(ReserveStep::Done(None));
                };
                match commit_transaction(session).await {
                    CommitOutcome::Committed if scope_is_current() => {
                        let mut plan = rollback.purge_plan().map_err(ApplyError::into_store)?;
                        plan.open_payload_sha256 = bound_reservation
                            .get_str("open_payload_sha256")
                            .ok()
                            .map(str::to_owned);
                        Ok(ReserveStep::Done(Some(plan)))
                    }
                    CommitOutcome::Committed => Ok(ReserveStep::Done(None)),
                    CommitOutcome::Retry(_) => Ok(ReserveStep::Retry),
                    CommitOutcome::Unknown(_) => Ok(ReserveStep::Unknown(bound_reservation)),
                    CommitOutcome::Failed(error) => Err(unavailable(error)),
                }
            })
            .await?;
            match outcome {
                ReserveStep::Retry => continue,
                ReserveStep::Done(plan) => return Ok(plan),
                ReserveStep::Unknown(bound_reservation) => {
                    return rollback
                        .reconcile_reservation(&self.store, &bound_reservation)
                        .await;
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    pub(crate) async fn publish_failed_startup(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        proof: &StartupRollbackProof,
        cause: RollbackCause,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let failure = Failure {
            rollback: Rollback {
                claim,
                context,
                scope_is_current,
            },
            proof,
            cause,
            appended_at: layer2_core::now_rfc3339(),
        };
        if !failure.rollback.matches_claim() || !proof.matches(context) {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent rollback proof does not match custody",
            ));
        }
        let reservation = failure
            .rollback
            .reservation()
            .map_err(ApplyError::into_store)?;
        failure
            .validate_proof(&reservation)
            .map_err(ApplyError::into_store)?;
        let deadline = store_deadline();
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if tokio::time::timeout_at(deadline, crate::store::contention::backoff(attempt))
                .await
                .is_err()
                || tokio::time::Instant::now() >= deadline
            {
                return Err(SandboxStoreError::Conflict);
            }
            let (mut session, admission) = self
                .store
                .open_admitted_session(
                    Some(&claim.lease.owner_member),
                    deadline,
                    "startup_publish_failed",
                )
                .await
                .map_err(AdmittedOpenError::into_conflict)?;
            let outcome = with_member_permit(admission, async {
                if tokio::time::Instant::now() >= deadline {
                    return Err(SandboxStoreError::Conflict);
                }
                let mut scope = TransactionScope::start(&mut session)
                    .await
                    .map_err(unavailable)?;
                let result = failure.apply(&self.store, &mut scope, &reservation).await;
                let session = scope.release();
                match result {
                    Ok(Confirmed::Applied(())) if scope_is_current() => {}
                    Ok(Confirmed::Applied(())) => {
                        session.abort_guarded().await.map_err(unavailable)?;
                        return Ok(Some(Ok(Confirmed::Superseded)));
                    }
                    Ok(Confirmed::Superseded) => {
                        session.abort_guarded().await.map_err(unavailable)?;
                        return Ok(Some(Err(false)));
                    }
                    outcome => {
                        session.abort_guarded().await.map_err(unavailable)?;
                        if matches!(&outcome, Err(ApplyError::Driver(error)) if is_transient(error))
                        {
                            return Ok(None);
                        }
                        return outcome.map(|v| Some(Ok(v))).map_err(ApplyError::into_store);
                    }
                }
                match commit_transaction(session).await {
                    CommitOutcome::Committed => Ok(Some(Ok(Confirmed::Applied(())))),
                    CommitOutcome::Retry(_) => Ok(None),
                    CommitOutcome::Unknown(_) => Ok(Some(Err(true))),
                    CommitOutcome::Failed(error) => Err(unavailable(error)),
                }
            })
            .await?;
            match outcome {
                None => continue,
                Some(Ok(confirmed)) => return Ok(confirmed),
                Some(Err(unknown_commit)) => {
                    return failure
                        .reconcile(&self.store, &reservation, unknown_commit)
                        .await;
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}

fn invalid(error: impl std::fmt::Display) -> ApplyError {
    SandboxStoreError::Corrupt(error.to_string()).into()
}

fn event_error(error: crate::store::sandbox_events::TransactionEventError) -> ApplyError {
    use crate::store::sandbox_events::TransactionEventError;
    match error {
        TransactionEventError::Driver(error) => ApplyError::Driver(error),
        TransactionEventError::Domain(error) => ApplyError::Domain(error),
    }
}

async fn recorded_event_matches(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    event: &SandboxEvent,
) -> Result<bool, ApplyError> {
    use crate::store::sandbox_events::{event_id, read_event};
    let filter = doc! {"_id": event_id(&event.sandbox_id, event.seq)};
    let row = scope.find_one(&store.sandbox_events, filter).await?;
    Ok(row.as_ref().map(read_event).transpose()?.as_ref() == Some(event))
}
