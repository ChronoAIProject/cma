//! Reserve the Stop that ends an unfinished Restart, under the lease that the worker still holds.
use cma_operation_runner::fenced_timeout::{RollbackCause, RESTART_AGENT_ROLLBACK_HEADROOM_MS};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, OpExecPhase},
    store::SandboxStoreError,
    Agent, AgentStatus,
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
};

use super::{
    number,
    rules::{
        guard_terms, reservation_plan, reserved_lease, reserved_until, rollback_end,
        stop_authority, ReservationGuard, RollbackEnd,
    },
    unavailable, RESTART_ROLLBACK_RESERVATION,
};
use crate::{
    agent_control_attempt::{Body, BodyError, Completion},
    agent_control_transaction::insert_renewed_lease_filter,
    agent_log_segments::transaction_scope::TransactionScope,
    agent_restart_dispatch::live_lease_expression,
    agent_stop_evidence::{required, rules::required_value, RESTART_ROLLBACK_STOP},
    agent_worker_transaction::{
        owner_stop::FenceEffect, publication_parents::rules::lease_settled,
    },
    guarded::{transition_with_fence_where, TransitionOutcome},
    CoreStore,
};

/// The phase of a Restart whose Stop is reserved, as the row stores it.
const FENCING_ROLLBACK: &str = "fencing_rollback";

/// One reservation as it is written, and the lease that its holder has afterwards.
pub struct PlannedReservation<'a> {
    agent: &'a Agent,
    lease: &'a ActiveOpLease,
    fence: i64,
    reservation: Document,
    predicate: Document,
    update: Document,
    held: ActiveOpLease,
}

/// Plan the reservation of a rollback for this cause, or report a conflict.
// formal: core — Reserve the Stop with the next fence, and extend the lease only for a new rollback. | Layer 2 effect key, BSON and the clock of the database | The clock is read last, and only when the lease is extended. Also decided by agent_control_transaction::restart_rollback::rules::stop_authority, agent_control_transaction::restart_rollback::rules::reserved_until and agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_rollback::rules::reservation_plan
pub async fn plan<'a>(
    core: &CoreStore,
    agent: &'a Agent,
    lease: &'a ActiveOpLease,
    cause: Option<RollbackCause>,
) -> Result<PlannedReservation<'a>, SandboxStoreError> {
    let conflict = || SandboxStoreError::Conflict;
    let plan = required_value(
        reservation_plan(lease.op_kind, lease.phase, cause),
        conflict(),
    )?;
    let authority = required_value(stop_authority(lease.op_fence), conflict())?;
    let fence = number(lease.op_fence, "Restart fence")?;
    let origin = number(lease.originating_fence(), "original Restart fence")?;
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key(RESTART_ROLLBACK_STOP);
    let reservation = doc! {
        "operation_id": &lease.op_id,
        "originating_fence": origin,
        "write_fence": fence,
        "authority_fence": number(authority, "Restart rollback authority")?,
        "action_key": effect.as_str(),
    };
    let mut predicate = doc! {
        "owner": agent.owner.as_str(),
        "sandbox_id": agent.sandbox_id.as_str(),
        "workspace_id": agent.workspace_id.as_str(),
        "worktree_id": agent.worktree_id.as_str(),
        "revision": number(agent.revision, "Agent revision")?,
    };
    let lease_min = insert_renewed_lease_filter(&mut predicate, lease)?;
    let [live, cutoff] = guard_expressions(plan.guard);
    predicate.insert("$expr", doc! {"$and": [live, cutoff, lease_min]});
    let mut update = doc! {"$set": {
        "op_lease.phase": FENCING_ROLLBACK,
        (RESTART_ROLLBACK_RESERVATION): &reservation,
    }};
    let mut held = lease.clone();
    if plan.extends {
        let now = core.server_time_ms().await?;
        let duration = ActiveOpLease::LEASE_DURATION.as_millis();
        let duration = i64::try_from(duration).map_err(|_| conflict())?;
        let until = reserved_until(now, duration, lease.lease_until_ms);
        update.insert("$max", doc! {"op_lease.lease_until_ms": until});
        held.phase = OpExecPhase::FencingRollback;
        held.lease_until_ms = until;
    }
    Ok(PlannedReservation {
        agent,
        lease,
        fence,
        reservation,
        predicate,
        update,
        held,
    })
}

/// The two conditions on the lease and on the deadline, both against the clock of the server.
// formal: core — Write the time conditions of each guard. | BSON and MongoDB aggregation expressions | The guard comes from the checked plan, and the server compares both conditions with its clock. | agent_control_transaction::restart_rollback::rules::guard_terms
fn guard_expressions(guard: ReservationGuard) -> [Document; 2] {
    let terms = guard_terms(guard, RESTART_AGENT_ROLLBACK_HEADROOM_MS);
    let mut lease = live_lease_expression();
    if terms.until_deadline {
        lease = doc! {"$or": [
            lease,
            {"$gte": ["$op_lease.lease_until_ms", "$op_lease.deadline_at_ms"]},
        ]};
    }
    let cutoff = match terms.headroom_ms {
        None => doc! {"$literal": true},
        Some(headroom) => doc! {"$lte": [
            {"$subtract": ["$op_lease.deadline_at_ms", headroom]},
            {"$toLong": "$$NOW"},
        ]},
    };
    [lease, cutoff]
}

impl PlannedReservation<'_> {
    /// Write the reservation in the caller's transaction.
    // formal: core — Report the reservation as written only after an applied write. | MongoDB driver | The ownership is held before the write. | agent_worker_transaction::publication_parents::rules::lease_settled
    pub async fn reserve<S>(
        &self,
        (store, core): (&S, &CoreStore),
        fence_effect: FenceEffect<S>,
        scope: TransactionScope<'_>,
    ) -> Result<Body<TransitionOutcome, ()>, BodyError> {
        let tx = scope.release();
        fence_effect(store, &self.agent.id, tx).await?;
        let written = transition_with_fence_where(
            &core.agents(),
            tx,
            self.agent.id.as_str(),
            self.lease.op_fence,
            AgentStatus::Restarting.as_str(),
            self.predicate.clone(),
            self.update.clone(),
        )
        .await?;
        if !lease_settled(written) {
            return Ok(Body::Unchanged(written));
        }
        Ok(Body::Write(()))
    }

    /// Answer the caller with the lease it holds, and read it back after a commit without an answer.
    // formal: core — Give the lease back only for a written reservation. | MongoDB driver and Serde decoder | An unknown commit is applied only when a majority keeps this reservation; the stored lease is returned then. Also decided by agent_control_transaction::restart_rollback::rules::reserved_lease and agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_rollback::rules::rollback_end
    pub async fn finish(
        self,
        core: &CoreStore,
        completion: Completion<TransitionOutcome, ()>,
    ) -> Result<(TransitionOutcome, Option<ActiveOpLease>), SandboxStoreError> {
        if let RollbackEnd::Answer(outcome) = rollback_end(completion) {
            return Ok((outcome, reserved_lease(outcome, self.held)));
        }
        let stored = core
            .agents()
            .find_one(doc! {
                "_id": self.agent.id.as_str(),
                "op_lease.op_fence": self.fence,
                "op_lease.op_id": &self.lease.op_id,
                "op_lease.phase": FENCING_ROLLBACK,
                (RESTART_ROLLBACK_RESERVATION): self.reservation,
            })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        let unconfirmed = "Restart rollback reservation is unconfirmed".into();
        let row = required_value(stored, SandboxStoreError::Unavailable(unconfirmed))?;
        let held = required(&row, "op_lease")?;
        Ok((TransitionOutcome::Applied, Some(held)))
    }
}
