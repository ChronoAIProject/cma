//! Reserve a Purge, publish a failed startup and hold a startup, each with its own read-back.
use cma_kit_mongo::record_bson;
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackConfirmation};
use layer2_core::sandbox::{
    lifecycle::OpExecPhase,
    store::{AgentStartupClaim, SandboxStoreError},
};
use mongodb::bson::{doc, serialize_to_bson, Document};
use tokio::time::Instant;

use super::{
    attempt::{
        read_back,
        rules::{
            failed_answer, failed_read, held_answer, held_read, reserved_answer, reserved_read,
            FailedAnswer, Reserved, Unanswered,
        },
        StartupSessions, StartupStep, Writer,
    },
    claim::StartupCustody,
    claim_rules::hold_admitted,
    projection::{
        classification::{invalid, unavailable, ApplyError},
        rules::row_written,
        FailedProjection, WITNESS,
    },
    reservation::{ReservedPurge, STARTUP_HOLD},
    worktree_refusal::FailedStartup,
};
use crate::{
    agent_log_segments::{read_observation::ReadPort, transaction_scope::TransactionScope},
    guarded::{check_fence, transition_with_fence_where},
    sandbox_transactions::operation_phase_rules::{confirmed_transition, fence_refusal},
    startup_open::{RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL},
};

struct ReservePurge<'a> {
    custody: &'a StartupCustody<'a>,
    reservation: &'a Document,
}

impl<S: StartupSessions> StartupStep<S> for ReservePurge<'_> {
    type Output = Confirmed<Document>;

    // formal: core — Reserve the Purge in this transaction. | MongoDB driver | The whole answer comes from the reservation. | agent_log_segments::startup_failure::attempt::rules::with_value
    async fn run(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Confirmed<Document>, ApplyError> {
        self.custody
            .write_reservation(store, scope, self.reservation)
            .await
    }
}

struct ReadReservation<'a> {
    custody: &'a StartupCustody<'a>,
    sent: &'a Document,
}

impl<S: StartupSessions> StartupStep<S> for ReadReservation<'_> {
    type Output = Option<Confirmed<ReservedPurge>>;

    // formal: core — Find the reservation in this transaction. | MongoDB driver | The whole answer comes from the reservation. | agent_log_segments::startup_failure::reservation::rules::reservation_kept
    async fn run(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Option<Confirmed<ReservedPurge>>, ApplyError> {
        self.custody.read_reservation(store, scope, self.sent).await
    }
}

impl StartupCustody<'_> {
    // formal: core — Reserve the Purge of this rollback and return what may be sent. | tokio clock and MongoDB driver | A claim of another operation is refused before any session is opened. | agent_log_segments::startup_failure::attempt::rules::reserved_answer
    pub async fn reserve_purge<S: StartupSessions>(
        &self,
        store: &S,
        deadline: Instant,
    ) -> Result<Option<ReservedPurge>, SandboxStoreError> {
        if !self.matches_claim() {
            return Err(SandboxStoreError::InvalidTransaction(
                "Mismatched Agent Purge claim",
            ));
        }
        let reservation = self.reservation().map_err(ApplyError::into_store)?;
        let writer = Writer {
            member: &self.claim.lease.owner_member,
            deadline,
            operation: "startup_purge_reserve",
        };
        let step = ReservePurge {
            custody: self,
            reservation: &reservation,
        };
        let settled = writer.settle(store, &step, self.scope_is_current).await?;
        match reserved_answer(settled, self.scope_is_current) {
            Reserved::Send(stored) => {
                let plan = self.reserved_plan(&stored);
                Ok(Some(plan.map_err(ApplyError::into_store)?))
            }
            Reserved::Nothing => Ok(None),
            Reserved::ReadBack(sent) => self.reconcile_reservation(store, &sent, deadline).await,
        }
    }

    // formal: core — Return the Purge of a reservation whose commit stayed unknown. | tokio clock and MongoDB driver | An operation that ended reads nothing. | agent_log_segments::startup_failure::attempt::rules::reserved_read
    pub async fn reconcile_reservation<S: StartupSessions>(
        &self,
        store: &S,
        sent: &Document,
        deadline: Instant,
    ) -> Result<Option<ReservedPurge>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(None);
        }
        let step = ReadReservation {
            custody: self,
            sent,
        };
        let seen = read_back(store, deadline, &step).await?;
        reserved_read(seen, self.scope_is_current).ok_or_else(|| {
            SandboxStoreError::Unavailable("Agent Purge reservation outcome is unconfirmed".into())
        })
    }
}

struct PublishFailure<'a> {
    failure: &'a FailedStartup<'a>,
    reservation: &'a Document,
}

impl<S: StartupSessions> StartupStep<S> for PublishFailure<'_> {
    type Output = Confirmed<()>;

    // formal: core — Publish the failure in this transaction. | MongoDB driver | The whole answer comes from the last guarded write. | sandbox_transactions::operation_phase_rules::confirmed_transition
    async fn run(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Confirmed<()>, ApplyError> {
        self.failure.apply(store, scope, self.reservation).await
    }
}

struct ReadFailure<'a> {
    failure: &'a FailedStartup<'a>,
    reservation: &'a Document,
}

impl<S: StartupSessions> StartupStep<S> for ReadFailure<'_> {
    type Output = Option<Confirmed<()>>;

    // formal: core — Find the published failure in this transaction. | MongoDB driver | The whole answer comes from the receipt and its rows. | agent_log_segments::startup_failure::projection::rules::receipt_fits
    async fn run(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Option<Confirmed<()>>, ApplyError> {
        let Self {
            failure,
            reservation,
        } = self;
        failure.read_witness(store, scope, reservation).await
    }
}

impl FailedStartup<'_> {
    // formal: core — End the startup with its proof and its cause. | tokio clock and MongoDB driver | A proof of another operation is refused before any session is opened. | agent_log_segments::startup_failure::attempt::rules::failed_answer
    pub async fn publish<S: StartupSessions>(
        &self,
        store: &S,
        deadline: Instant,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let custody = &self.rollback;
        if !custody.matches_claim() || !self.proof.matches(custody.context) {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent rollback proof does not match custody",
            ));
        }
        let reservation = custody.reservation().map_err(ApplyError::into_store)?;
        self.validate_proof(&reservation)
            .map_err(ApplyError::into_store)?;
        let writer = Writer {
            member: &custody.claim.lease.owner_member,
            deadline,
            operation: "startup_publish_failed",
        };
        let step = PublishFailure {
            failure: self,
            reservation: &reservation,
        };
        let settled = writer
            .settle(store, &step, custody.scope_is_current)
            .await?;
        match failed_answer(settled) {
            FailedAnswer::Known(known) => Ok(known),
            FailedAnswer::ReadBack { commit_unknown } => {
                self.reconcile(store, &reservation, commit_unknown, deadline)
                    .await
            }
        }
    }

    // formal: core — Answer for a failure that may be stored already. | tokio clock and MongoDB driver | An operation that ended reads nothing. | agent_log_segments::startup_failure::attempt::rules::failed_read
    async fn reconcile<S: StartupSessions>(
        &self,
        store: &S,
        reservation: &Document,
        commit_unknown: bool,
        deadline: Instant,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let current = self.rollback.scope_is_current;
        if !current() {
            return Ok(Confirmed::Superseded);
        }
        let step = ReadFailure {
            failure: self,
            reservation,
        };
        let seen = read_back(store, deadline, &step).await?;
        let unanswered = Unanswered {
            conflict: SandboxStoreError::Conflict,
            unconfirmed: SandboxStoreError::Unavailable(
                "Agent startup failure commit remains unconfirmed".into(),
            ),
        };
        failed_read(seen, commit_unknown, current, unanswered)
    }

    // formal: core — Publish the failure of the claimed startup and end its lease. | MongoDB driver | The scope, the fence and the claimed rows are checked before any write. Both guarded writes use this rule. | sandbox_transactions::operation_phase_rules::confirmed_transition
    pub async fn apply<S: StartupSessions>(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<Confirmed<()>, ApplyError> {
        let StartupCustody {
            claim,
            context,
            scope_is_current,
        } = self.rollback;
        if !(scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        let agents = store.agents();
        let id = claim.agent.id.as_str();
        let fence = context.lease.op_fence;
        let held = check_fence(agents, scope.session(), id, fence).await?;
        if let Some(refused) = fence_refusal(held) {
            return Ok(refused);
        }
        let mut filter = self.rollback.live_filter()?;
        let cause = serialize_to_bson(&self.cause).map_err(invalid)?;
        filter.insert("op_rollback_cause", cause);
        let Some(row) = scope.find_one(agents, filter.clone()).await? else {
            return Ok(Confirmed::Superseded);
        };
        let mut reservation = self.rollback.bind_open_pin(&row, reservation)?;
        if !self.bind_terminal_proof(&row, &mut reservation, &mut filter)? {
            return Ok(Confirmed::Superseded);
        }
        let current = S::Reads::read_agent(&row)?;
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
        let witness = projection.witness::<S>(self, &reservation)?;
        let guard = doc! {"$set": {WITNESS: &witness}};
        let guarded = transition_with_fence_where(
            agents,
            scope.session(),
            id,
            fence,
            "starting",
            filter,
            guard,
        )
        .await?;
        let guarded = confirmed_transition(guarded);
        if guarded != Confirmed::Applied(()) {
            return Ok(guarded);
        }
        projection
            .publish_agent(store, scope, &row, &current, context, &witness)
            .await?;
        projection
            .publish_worktree(store, scope, &claim.worktree)
            .await?;
        let event = projection.append_event(store, scope).await?;
        self.settle_command(store, scope, fence, &projection.command_failure)
            .await?;
        let settled = witness
            .get_document(S::SETTLED_OPERATION)
            .map_err(invalid)?;
        let live = doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]};
        let end = doc! {
            "$set": {
                "startup_failure_receipt.sandbox_event": record_bson(&event).map_err(invalid)?,
                (S::SETTLED_OPERATION): settled,
            },
            "$unset": {
                "op_lease.op_id": "", "op_lease.op_kind": "", "op_lease.owner_member": "",
                "op_lease.lease_until_ms": "", "op_lease.deadline_at_ms": "",
                "op_lease.phase": "", "op_lease.admitted_fence": "",
                "startup_receiver_epoch": "", "startup_open_payload": "", "startup_open_provenance": "",
                (RESOLVED_SKILLS): "", (SKILL_FAILURE): "", (WORKTREE_REFUSAL): "",
                "startup_purge_reservation": "", "op_rollback_cause": "",
            },
        };
        let own = doc! {WITNESS: &witness, "$expr": live};
        let ended =
            transition_with_fence_where(agents, scope.session(), id, fence, "failed", own, end)
                .await?;
        Ok(confirmed_transition(ended))
    }
}

struct HoldStartup<'a> {
    custody: &'a StartupCustody<'a>,
    retry_not_before_ms: i64,
}

impl<S: StartupSessions> StartupStep<S> for HoldStartup<'_> {
    type Output = Confirmed<Document>;

    // formal: core — Hold the startup in this transaction. | MongoDB driver | The whole answer comes from the hold. | agent_log_segments::startup_failure::reservation::rules::hold_step
    async fn run(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Confirmed<Document>, ApplyError> {
        self.custody
            .write_hold(store, scope, self.retry_not_before_ms)
            .await
    }
}

/// The hold that a startup wrote, with the claim and the scope of its operation.
struct ReadHold<'a> {
    claim: &'a AgentStartupClaim,
    expected: &'a Document,
    scope_is_current: &'a (dyn Fn() -> bool + Sync),
}

impl<S: StartupSessions> StartupStep<S> for ReadHold<'_> {
    type Output = Option<Confirmed<()>>;

    // formal: core — Find the written hold with every field that it named. | BSON and MongoDB driver | The fence is read before the scope is asked. Both come before the row. | agent_log_segments::startup_failure::projection::rules::row_written
    async fn run(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Option<Confirmed<()>>, ApplyError> {
        let id = self.claim.agent.id.as_str();
        let fence = self.claim.lease.op_fence;
        let held = check_fence(store.agents(), scope.session(), id, fence).await?;
        if let Some(refused) = fence_refusal(held) {
            return Ok(Some(refused));
        }
        if !(self.scope_is_current)() {
            return Ok(Some(Confirmed::Superseded));
        }
        let row = scope
            .find_one(store.agents(), self.expected.clone())
            .await?;
        let same = |row: &Document, expected: &Document| {
            row.get(STARTUP_HOLD) == expected.get(STARTUP_HOLD)
        };
        Ok(row_written(row.as_ref(), self.expected, same).then_some(Confirmed::Replayed(())))
    }
}

impl StartupCustody<'_> {
    // formal: core — Hold the running startup until its next attempt. | tokio clock and MongoDB driver | The admission of a hold names its own rule, hold_admitted. A hold is committed without another look at the scope. | agent_log_segments::startup_failure::attempt::rules::held_answer
    pub async fn schedule_hold<S: StartupSessions>(
        &self,
        store: &S,
        retry_not_before_ms: i64,
        deadline: Instant,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let lease = &self.context.lease;
        let same_lease = || *lease == self.claim.lease;
        let claimed = || {
            let mut context = self.context.clone();
            context.lease.phase = OpExecPhase::FencingRollback;
            let rollback = StartupCustody {
                context: &context,
                ..*self
            };
            rollback.matches_claim()
        };
        if !hold_admitted(lease.phase, same_lease, claimed, self.scope_is_current) {
            return Ok(Confirmed::Superseded);
        }
        let writer = Writer {
            member: &self.claim.lease.owner_member,
            deadline,
            operation: "startup_hold",
        };
        let step = HoldStartup {
            custody: self,
            retry_not_before_ms,
        };
        let settled = writer.settle(store, &step, || true).await?;
        let (expected, error) = match held_answer(settled) {
            Ok(known) => return Ok(known),
            Err(unknown) => unknown,
        };
        let seen = reconcile_hold(
            store,
            self.claim,
            &expected,
            self.scope_is_current,
            deadline,
        )
        .await?;
        seen.ok_or_else(|| match error {
            Some(error) => unavailable(error),
            None => SandboxStoreError::Unavailable(
                "Agent startup hold commit remains unconfirmed".into(),
            ),
        })
    }
}

// formal: core — Answer for a hold whose commit stayed unknown. | tokio clock and MongoDB driver | No answer means that the hold was not found in time. | agent_log_segments::startup_failure::attempt::rules::held_read
pub async fn reconcile_hold<S: StartupSessions>(
    store: &S,
    claim: &AgentStartupClaim,
    expected: &Document,
    scope_is_current: &(dyn Fn() -> bool + Sync),
    deadline: Instant,
) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
    let step = ReadHold {
        claim,
        expected,
        scope_is_current,
    };
    let seen = read_back(store, deadline, &step).await?;
    held_read(seen, scope_is_current).map_err(unavailable)
}
