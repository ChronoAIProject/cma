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
    application::{ClaimedRows, CommandFailed, StartingLog, StartupEnd},
    attempt::{
        read_back,
        rules::{
            failed_answer, failed_read, held_answer, held_read, reserved_answer, reserved_read,
            FailedAnswer, Reserved, Unanswered,
        },
        ReadSessions, StartupStep, StepAnswer, WriteSessions, Writer,
    },
    claim::StartupCustody,
    claim_rules::hold_admitted,
    projection::{
        classification::{invalid, unavailable, ApplyError},
        rules::row_written,
        FailedProjection, FailureReads, WITNESS,
    },
    reservation::{HoldSteps, ReservedPurge, STARTUP_HOLD},
    worktree_refusal::FailedStartup,
};
use crate::{
    agent_failure_pacing::ownership::SETTLED_OPERATION,
    agent_log_segments::{
        log_store::SegmentLogStore,
        read_observation::ReadPort,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::PublicationStore,
    },
    agent_log_storage::legacy_proof::LegacyProofStore,
    guarded::{check_fence, transition_with_fence_where},
    sandbox_transactions::operation_phase_rules::{confirmed_transition, fence_refusal},
    startup_open::{RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL},
};

/// What the end of a failed startup asks of the application.
pub struct FailureSteps<S> {
    pub claimed: ClaimedRows<S>,
    pub end: StartupEnd<S>,
    pub command_failed: CommandFailed<S>,
}

struct ReservePurge<'a, S> {
    custody: &'a StartupCustody<'a>,
    claimed: &'a ClaimedRows<S>,
    reservation: &'a Document,
}

impl<S: SegmentLogStore> StartupStep<S> for ReservePurge<'_, S> {
    type Output = Confirmed<Document>;

    // formal: core — Reserve the Purge in this transaction. | MongoDB driver | The whole answer comes from the reservation. | agent_log_segments::startup_failure::attempt::rules::with_value
    fn run<'a>(
        &'a self,
        store: &'a S,
        scope: &'a mut TransactionScope<'_>,
    ) -> StepAnswer<'a, Confirmed<Document>> {
        let (claimed, reservation) = (self.claimed, self.reservation);
        let written = self
            .custody
            .write_reservation(store, claimed, scope, reservation);
        Box::pin(written)
    }
}

struct ReadReservation<'a, S> {
    custody: &'a StartupCustody<'a>,
    claimed: &'a ClaimedRows<S>,
    sent: &'a Document,
}

impl<S: SegmentLogStore> StartupStep<S> for ReadReservation<'_, S> {
    type Output = Option<Confirmed<ReservedPurge>>;

    // formal: core — Find the reservation in this transaction. | MongoDB driver | The whole answer comes from the reservation. | agent_log_segments::startup_failure::reservation::rules::reservation_kept
    fn run<'a>(
        &'a self,
        store: &'a S,
        scope: &'a mut TransactionScope<'_>,
    ) -> StepAnswer<'a, Option<Confirmed<ReservedPurge>>> {
        let (claimed, sent) = (self.claimed, self.sent);
        Box::pin(self.custody.read_reservation(store, claimed, scope, sent))
    }
}

impl StartupCustody<'_> {
    // formal: core — Reserve the Purge of this rollback and return what may be sent. | tokio clock and MongoDB driver | A claim of another operation is refused before any session is opened. | agent_log_segments::startup_failure::attempt::rules::reserved_answer
    pub async fn reserve_purge<S: SegmentLogStore>(
        &self,
        store: &S,
        sessions: &WriteSessions<S, Document, ReservedPurge>,
        claimed: &ClaimedRows<S>,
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
            claimed,
            reservation: &reservation,
        };
        let settled = writer
            .settle(store, sessions, &step, self.scope_is_current)
            .await?;
        match reserved_answer(settled, self.scope_is_current) {
            Reserved::Send(stored) => {
                let plan = self.reserved_plan(&stored);
                Ok(Some(plan.map_err(ApplyError::into_store)?))
            }
            Reserved::Nothing => Ok(None),
            Reserved::ReadBack(sent) => {
                let sessions = &sessions.read_back;
                self.reconcile_reservation(store, sessions, claimed, &sent, deadline)
                    .await
            }
        }
    }

    // formal: core — Return the Purge of a reservation whose commit stayed unknown. | tokio clock and MongoDB driver | An operation that ended reads nothing. | agent_log_segments::startup_failure::attempt::rules::reserved_read
    pub async fn reconcile_reservation<S: SegmentLogStore>(
        &self,
        store: &S,
        sessions: &ReadSessions<S, ReservedPurge>,
        claimed: &ClaimedRows<S>,
        sent: &Document,
        deadline: Instant,
    ) -> Result<Option<ReservedPurge>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(None);
        }
        let step = ReadReservation {
            custody: self,
            claimed,
            sent,
        };
        let seen = read_back(store, sessions, deadline, &step).await?;
        reserved_read(seen, self.scope_is_current).ok_or_else(|| {
            SandboxStoreError::Unavailable("Agent Purge reservation outcome is unconfirmed".into())
        })
    }
}

struct PublishFailure<'a, S> {
    failure: &'a FailedStartup<'a>,
    steps: &'a FailureSteps<S>,
    reservation: &'a Document,
}

impl<S> StartupStep<S> for PublishFailure<'_, S>
where
    S: PublicationStore<Identity = TransactionIdentity>,
{
    type Output = Confirmed<()>;

    // formal: core — Publish the failure in this transaction. | MongoDB driver | The whole answer comes from the last guarded write. | sandbox_transactions::operation_phase_rules::confirmed_transition
    fn run<'a>(
        &'a self,
        store: &'a S,
        scope: &'a mut TransactionScope<'_>,
    ) -> StepAnswer<'a, Confirmed<()>> {
        let (steps, reservation) = (self.steps, self.reservation);
        Box::pin(self.failure.apply(store, steps, scope, reservation))
    }
}

struct ReadFailure<'a, S> {
    failure: &'a FailedStartup<'a>,
    reads: FailureReads<S>,
    reservation: &'a Document,
}

impl<S: LegacyProofStore> StartupStep<S> for ReadFailure<'_, S> {
    type Output = Option<Confirmed<()>>;

    // formal: core — Find the published failure in this transaction. | MongoDB driver | The whole answer comes from the receipt and its rows. | agent_log_segments::startup_failure::projection::rules::receipt_fits
    fn run<'a>(
        &'a self,
        store: &'a S,
        scope: &'a mut TransactionScope<'_>,
    ) -> StepAnswer<'a, Option<Confirmed<()>>> {
        let Self {
            failure,
            reads,
            reservation,
        } = self;
        Box::pin(failure.read_witness(store, reads, scope, reservation))
    }
}

impl FailedStartup<'_> {
    // formal: core — End the startup with its proof and its cause. | tokio clock and MongoDB driver | A proof of another operation is refused before any session is opened. | agent_log_segments::startup_failure::attempt::rules::failed_answer
    pub async fn publish<S>(
        &self,
        store: &S,
        sessions: &WriteSessions<S, (), ()>,
        steps: &FailureSteps<S>,
        deadline: Instant,
    ) -> Result<Confirmed<()>, SandboxStoreError>
    where
        S: PublicationStore<Identity = TransactionIdentity>,
    {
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
            steps,
            reservation: &reservation,
        };
        let settled = writer
            .settle(store, sessions, &step, custody.scope_is_current)
            .await?;
        match failed_answer(settled) {
            FailedAnswer::Known(known) => Ok(known),
            FailedAnswer::ReadBack { commit_unknown } => {
                let step = ReadFailure {
                    failure: self,
                    reads: FailureReads {
                        read_binding: steps.claimed.agent.read_binding,
                        read_command: steps.end.read_command,
                        command_failed: steps.command_failed,
                    },
                    reservation: &reservation,
                };
                let sessions = &sessions.read_back;
                self.reconcile(store, sessions, &step, commit_unknown, deadline)
                    .await
            }
        }
    }

    // formal: core — Answer for a failure that may be stored already. | tokio clock and MongoDB driver | An operation that ended reads nothing. | agent_log_segments::startup_failure::attempt::rules::failed_read
    async fn reconcile<S: LegacyProofStore>(
        &self,
        store: &S,
        sessions: &ReadSessions<S, ()>,
        step: &ReadFailure<'_, S>,
        commit_unknown: bool,
        deadline: Instant,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let current = self.rollback.scope_is_current;
        if !current() {
            return Ok(Confirmed::Superseded);
        }
        let seen = read_back(store, sessions, deadline, step).await?;
        let unanswered = Unanswered {
            conflict: SandboxStoreError::Conflict,
            unconfirmed: SandboxStoreError::Unavailable(
                "Agent startup failure commit remains unconfirmed".into(),
            ),
        };
        failed_read(seen, commit_unknown, current, unanswered)
    }

    // formal: core — Publish the failure of the claimed startup and end its lease. | MongoDB driver | The scope, the fence and the claimed rows are checked before any write. Both guarded writes use this rule. | sandbox_transactions::operation_phase_rules::confirmed_transition
    pub async fn apply<S>(
        &self,
        store: &S,
        steps: &FailureSteps<S>,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<Confirmed<()>, ApplyError>
    where
        S: PublicationStore<Identity = TransactionIdentity>,
    {
        let FailureSteps { claimed, end, .. } = steps;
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
            .matches_claimed_agent(store, &claimed.agent, scope, &row, &current)
            .await?
            || !self
                .rollback
                .pin_hierarchy(store, &claimed.parents, scope, &current)
                .await?
        {
            return Ok(Confirmed::Superseded);
        }
        self.check_startup_command(store, end.read_command, scope, &row, &current)
            .await?;
        let projection = FailedProjection::new(&current, &claim.worktree, self, &reservation)?;
        let witness = projection.witness(self, &reservation)?;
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
        let log = StartingLog {
            store,
            complete: end.complete_log,
        };
        projection
            .publish_agent(&log, scope, &row, &current, context, &witness)
            .await?;
        projection
            .publish_worktree(store, scope, &claim.worktree)
            .await?;
        let event = projection
            .append_event(store, end.append_event, scope)
            .await?;
        let failure = &projection.command_failure;
        self.settle_command(store, end.fail_command, scope, fence, failure)
            .await?;
        let settled = witness.get_document(SETTLED_OPERATION).map_err(invalid)?;
        let live = doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]};
        let ended = doc! {
            "$set": {
                "startup_failure_receipt.sandbox_event": record_bson(&event).map_err(invalid)?,
                (SETTLED_OPERATION): settled,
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
            transition_with_fence_where(agents, scope.session(), id, fence, "failed", own, ended)
                .await?;
        Ok(confirmed_transition(ended))
    }
}

struct HoldStartup<'a, S> {
    custody: &'a StartupCustody<'a>,
    steps: &'a HoldSteps<S>,
    retry_not_before_ms: i64,
}

impl<S> StartupStep<S> for HoldStartup<'_, S>
where
    S: PublicationStore<Identity = TransactionIdentity>,
{
    type Output = Confirmed<Document>;

    // formal: core — Hold the startup in this transaction. | MongoDB driver | The whole answer comes from the hold. | agent_log_segments::startup_failure::reservation::rules::hold_step
    fn run<'a>(
        &'a self,
        store: &'a S,
        scope: &'a mut TransactionScope<'_>,
    ) -> StepAnswer<'a, Confirmed<Document>> {
        let (steps, until) = (self.steps, self.retry_not_before_ms);
        Box::pin(self.custody.write_hold(store, steps, scope, until))
    }
}

/// The hold that a startup wrote, with the claim and the scope of its operation.
struct ReadHold<'a> {
    claim: &'a AgentStartupClaim,
    expected: &'a Document,
    scope_is_current: &'a (dyn Fn() -> bool + Sync),
}

impl<S: SegmentLogStore> StartupStep<S> for ReadHold<'_> {
    type Output = Option<Confirmed<()>>;

    // formal: core — Find the written hold with every field that it named. | BSON and MongoDB driver | The fence is read before the scope is asked. Both come before the row. | agent_log_segments::startup_failure::projection::rules::row_written
    fn run<'a>(
        &'a self,
        store: &'a S,
        scope: &'a mut TransactionScope<'_>,
    ) -> StepAnswer<'a, Option<Confirmed<()>>> {
        Box::pin(async move {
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
        })
    }
}

impl StartupCustody<'_> {
    // formal: core — Hold the running startup until its next attempt. | tokio clock and MongoDB driver | The admission of a hold names its own rule, hold_admitted. A hold is committed without another look at the scope. | agent_log_segments::startup_failure::attempt::rules::held_answer
    pub async fn schedule_hold<S>(
        &self,
        store: &S,
        sessions: &WriteSessions<S, Document, ()>,
        steps: &HoldSteps<S>,
        retry_not_before_ms: i64,
        deadline: Instant,
    ) -> Result<Confirmed<()>, SandboxStoreError>
    where
        S: PublicationStore<Identity = TransactionIdentity>,
    {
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
            steps,
            retry_not_before_ms,
        };
        let settled = writer.settle(store, sessions, &step, &|| true).await?;
        let (expected, error) = match held_answer(settled) {
            Ok(known) => return Ok(known),
            Err(unknown) => unknown,
        };
        let seen = reconcile_hold(
            store,
            &sessions.read_back,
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
pub async fn reconcile_hold<S: SegmentLogStore>(
    store: &S,
    sessions: &ReadSessions<S, ()>,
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
    let seen = read_back(store, sessions, deadline, &step).await?;
    held_read(seen, scope_is_current).map_err(unavailable)
}
