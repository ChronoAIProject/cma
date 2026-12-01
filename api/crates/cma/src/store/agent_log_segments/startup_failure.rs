//! Publish the terminal result of a proven Agent startup purge.
use std::sync::Arc;

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus, SandboxEvent};
use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompletePayload, RuntimeIdentity};
use mongodb::bson::{
    deserialize_from_bson, doc, serialize_to_bson, serialize_to_document, Bson, Document,
};

use super::transaction_scope::TransactionScope;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceEvidence, QuiescenceProof,
    QuiescenceTarget, RollbackCause,
};
use crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION;
use crate::store::agent_worker_transaction::{
    fence_startup_receiver, pin_startup_hierarchy, startup_hierarchy,
};
use crate::store::agents::read_agent;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, record_bson, signed, CommitOutcome, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::MongoSandboxStore;

mod projection;
#[cfg(test)]
pub(crate) mod tests;
use projection::{unavailable, ApplyError, FailedProjection};

const WITNESS: &str = "startup_failure_receipt";

pub(crate) struct MongoAgentStartupCustody {
    store: Arc<MongoSandboxStore>,
}

pub(crate) struct ReservedPurge {
    pub(crate) authority_fence: u64,
    pub(crate) provenance: MutationProvenance,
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
        let Self { claim, context, .. } = self;
        let Some(binding) = claim.sandbox.runtime.as_ref() else {
            return false;
        };
        let mut lease = claim.lease.clone();
        lease.phase = OpExecPhase::FencingRollback;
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
        let claim = self.claim;
        let lease = &self.context.lease;
        let mut stored = serialize_to_document(lease).map_err(invalid)?;
        let origin = stored
            .remove("admitted_fence")
            .unwrap_or_else(|| Bson::Document(doc! {"$exists": false}));
        Ok(doc! {
            "_id": claim.agent.id.as_str(),
            "owner": claim.agent.owner.as_str(),
            "status": "starting",
            "sandbox_id": claim.sandbox.id.as_str(),
            "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(),
            "revision": signed(claim.agent.revision, "Agent revision").map_err(invalid)?,
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": "start_agent",
            "op_lease.op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "op_lease.admitted_fence": origin,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.phase": "fencing_rollback",
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
            "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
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
    proof: &'a QuiescenceProof,
    cause: RollbackCause,
    appended_at: String,
}

impl Failure<'_> {
    async fn reconcile(
        &self,
        store: &MongoSandboxStore,
        reservation: &Document,
        commit_unknown: bool,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.rollback.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let result = self.read_witness(store, &mut scope, reservation).await;
        let session = scope.release();
        if matches!(result, Ok(Some(Confirmed::Replayed(())))) {
            if matches!(commit_transaction(session).await, CommitOutcome::Committed) {
                return Ok(if (self.rollback.scope_is_current)() {
                    Confirmed::Replayed(())
                } else {
                    Confirmed::Superseded
                });
            }
        } else {
            session.abort_guarded().await.map_err(unavailable)?;
            if let Some(outcome) = result.map_err(ApplyError::into_store)? {
                return Ok(outcome);
            }
            if !commit_unknown {
                return Ok(Confirmed::Superseded);
            }
        }
        Err(SandboxStoreError::Unavailable(
            "Agent startup failure commit remains unconfirmed".into(),
        ))
    }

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
        let reservation = self.rollback.bind_open_pin(&row, reservation)?;
        if row.get_document("startup_purge_reservation").ok() != Some(&reservation) {
            return Ok(Confirmed::Superseded);
        }
        filter.insert("startup_purge_reservation", &reservation);
        let current = read_agent(&row)?;
        if current != claim.agent || !self.rollback.pin_hierarchy(store, scope, &current).await? {
            return Ok(Confirmed::Superseded);
        }
        let projection = FailedProjection::new(&current, &claim.worktree, self)?;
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
            .remove_worktree(store, scope, &claim.worktree)
            .await?;
        let event = projection.append_event(store, scope).await?;
        if let Some(command) = &claim.first_command {
            store
                .settle_startup_failure(
                    scope.session(),
                    fence,
                    command,
                    claim.first_command_hold.as_deref(),
                    &projection.command_failure,
                )
                .await
                .map_err(ApplyError::command)?;
        } else if claim.first_command_hold.is_some() {
            return Err(SandboxStoreError::InvalidTransaction(
                "Startup hold has no original command",
            )
            .into());
        }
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
                    "startup_purge_reservation": "", "op_rollback_cause": "",
                },
            },
        ).await?.into())
    }
}

impl Rollback<'_> {
    fn purge_plan(&self) -> Result<ReservedPurge, ApplyError> {
        let lease = &self.context.lease;
        let QuiescenceTarget::AgentSlot { boot_id, .. } = &self.context.quiescence_target else {
            return Err(invalid("Agent rollback requires a slot target"));
        };
        let home = self
            .claim
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(|| invalid("Agent rollback requires its original home"))?;
        Ok(ReservedPurge {
            authority_fence: lease
                .op_fence
                .checked_add(1)
                .ok_or_else(|| invalid("Purge fence overflow"))?,
            provenance: MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: self.context.sandbox_id.to_string(),
                    generation: self.context.runtime_generation,
                    home_identity: home.identity().map_err(invalid)?,
                    boot_id: boot_id.clone(),
                },
                workspace_id: Some(self.claim.workspace.id.to_string()),
            },
        })
    }

    fn reservation(&self) -> Result<Document, ApplyError> {
        let lease = &self.context.lease;
        let QuiescenceTarget::AgentSlot { runtime_id, .. } = &self.context.quiescence_target else {
            return Err(invalid("Agent rollback requires a slot target"));
        };
        let plan = self.purge_plan()?;
        Ok(doc! {
            "operation_id": &lease.op_id,
            "originating_fence": signed(lease.originating_fence(), "original Agent fence").map_err(invalid)?,
            "write_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "authority_fence": signed(plan.authority_fence, "Purge fence").map_err(invalid)?,
            "receiver_epoch": signed(self.context.owner_epoch, "receiver epoch").map_err(invalid)?,
            "action_key": self.context.quiescence_key().as_str(),
            "runtime_id": runtime_id,
            "open_receiver": serialize_to_bson(&plan.provenance).map_err(invalid)?,
            "open_action_key": self.context.keys().supervisor_operation_key("open_agent_complete").as_str(),
            "slot": self.claim.agent.id.as_str(),
        })
    }

    fn bind_open_pin(
        &self,
        row: &Document,
        reservation: &Document,
    ) -> Result<Document, ApplyError> {
        let digest = match (
            row.get("startup_open_payload"),
            row.get("startup_open_provenance"),
        ) {
            (None, None) => Bson::Null,
            (Some(payload), Some(provenance)) => {
                let payload: OpenAgentCompletePayload =
                    deserialize_from_bson(payload.clone()).map_err(invalid)?;
                let provenance: MutationProvenance =
                    deserialize_from_bson(provenance.clone()).map_err(invalid)?;
                let claim = self.claim;
                if provenance != self.purge_plan()?.provenance
                    || !matches!(reservation.get_str("open_action_key"), Ok(key) if payload.rt_op_id == key)
                    || payload.resources.agent_id.as_str() != claim.agent.id.as_str()
                    || payload.resources.worktree.workspace != claim.workspace.name
                    || payload.resources.worktree.name != claim.worktree.name
                    || claim.workspace.resolved_commit.as_deref()
                        != Some(payload.resources.base.as_str())
                {
                    return Err(invalid("Agent Open pin does not match the Purge target"));
                }
                Bson::String(layer2_core::profiles::content_digest(&payload).map_err(invalid)?)
            }
            _ => return Err(invalid("Agent Open pin is incomplete")),
        };
        let mut reservation = reservation.clone();
        reservation.insert("open_payload_sha256", digest);
        Ok(reservation)
    }

    async fn reserve(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<TransitionOutcome, ApplyError> {
        if !(self.scope_is_current)() {
            return Ok(TransitionOutcome::Superseded);
        }
        let lease = &self.context.lease;
        let id = self.claim.agent.id.as_str();
        let mut filter = self.live_filter()?;
        filter.insert("op_rollback_cause", doc! {"$exists": true});
        match check_fence(&store.agents, scope.session(), id, lease.op_fence).await? {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        let Some(row) = scope.find_one(&store.agents, filter.clone()).await? else {
            return Ok(TransitionOutcome::Superseded);
        };
        let reservation = self.bind_open_pin(&row, reservation)?;
        let current = read_agent(&row)?;
        if current != self.claim.agent || !self.pin_hierarchy(store, scope, &current).await? {
            return Ok(TransitionOutcome::Superseded);
        }
        // Allow an incumbent to reuse the exact reservation and a successor
        // for the same rollback to advance its receiver authority.
        filter.insert("$or", vec![
            doc! {"startup_purge_reservation": {"$exists": false}},
            doc! {"startup_purge_reservation": &reservation},
            doc! {"startup_purge_reservation.operation_id": &lease.op_id,
                "startup_purge_reservation.runtime_id": reservation.get_str("runtime_id").map_err(invalid)?,
                "startup_purge_reservation.open_receiver": reservation.get("open_receiver").ok_or_else(|| invalid("Missing reserved receiver"))?,
                "startup_purge_reservation.open_action_key": reservation.get_str("open_action_key").map_err(invalid)?,
                "startup_purge_reservation.slot": id,
                "startup_purge_reservation.open_payload_sha256": reservation.get("open_payload_sha256").ok_or_else(|| invalid("Missing reserved Open digest"))?,
                "startup_purge_reservation.write_fence": {"$lt": signed(lease.op_fence, "Agent fence").map_err(invalid)?}},
        ]);
        Ok(transition_with_fence_where(
            &store.agents,
            scope.session(),
            id,
            lease.op_fence,
            "starting",
            filter,
            doc! {"$set": {"startup_purge_reservation": reservation}},
        )
        .await?)
    }
}

impl MongoAgentStartupCustody {
    pub(crate) async fn reserve_startup_purge(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<ReservedPurge>, SandboxStoreError> {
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
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let result = rollback
            .reserve(&self.store, &mut scope, &reservation)
            .await;
        let session = scope.release();
        if !matches!(result, Ok(TransitionOutcome::Applied)) || !scope_is_current() {
            session.abort_guarded().await.map_err(unavailable)?;
            result.map_err(ApplyError::into_store)?;
            return Ok(None);
        }
        match commit_transaction(session).await {
            CommitOutcome::Committed if scope_is_current() => rollback
                .purge_plan()
                .map(Some)
                .map_err(ApplyError::into_store),
            CommitOutcome::Committed => Ok(None),
            CommitOutcome::Retry(_) => Err(SandboxStoreError::Conflict),
            CommitOutcome::Unknown(_) => Err(SandboxStoreError::Unavailable(
                "Agent Purge reservation outcome is unconfirmed".into(),
            )),
            CommitOutcome::Failed(error) => Err(unavailable(error)),
        }
    }

    pub(crate) async fn publish_failed_startup(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        proof: &QuiescenceProof,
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
        let QuiescenceEvidence::AgentSlot {
            authority_fence, ..
        } = proof.observation()
        else {
            return Err(SandboxStoreError::InvalidTransaction(
                "Missing Agent slot Purge proof",
            ));
        };
        if reservation.get_i64("authority_fence").ok() != i64::try_from(*authority_fence).ok() {
            return Err(SandboxStoreError::InvalidTransaction(
                "Purge proof does not match reservation",
            ));
        }
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let mut session = self
                .store
                .client
                .start_session()
                .await
                .map_err(unavailable)?;
            let mut scope = TransactionScope::start(&mut session)
                .await
                .map_err(unavailable)?;
            let result = failure.apply(&self.store, &mut scope, &reservation).await;
            let session = scope.release();
            match result {
                Ok(Confirmed::Applied(())) if scope_is_current() => {}
                Ok(Confirmed::Applied(())) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Ok(Confirmed::Superseded);
                }
                Ok(Confirmed::Superseded) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return failure.reconcile(&self.store, &reservation, false).await;
                }
                outcome => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    if matches!(&outcome, Err(ApplyError::Driver(error)) if is_transient(error)) {
                        continue;
                    }
                    return outcome.map_err(ApplyError::into_store);
                }
            }
            match commit_transaction(session).await {
                CommitOutcome::Committed => return Ok(Confirmed::Applied(())),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(_) => {
                    return failure.reconcile(&self.store, &reservation, true).await
                }
                CommitOutcome::Failed(error) => return Err(unavailable(error)),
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
