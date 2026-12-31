//! Publish a failed Agent startup from exact receiver evidence.
use std::sync::Arc;

use cma_core_store::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use layer2_core::sandbox::agent_io::{
    AdmissionReceipt, CommandFailure, TriggerFirstMessageBinding,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentStatus, SandboxEvent, SandboxEventKind};
use layer3_adapter::wire::v4::MutationProvenance;
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};
use mongodb::Collection;

use super::transaction_scope::TransactionScope;
use crate::sandbox::worker::fenced_timeout::{
    confirmed_transition, Confirmed, OperationContext, QuiescenceTarget, RollbackCause,
    RollbackConfirmation,
};
use crate::store::agent_commands::ApplyError as CommandApplyError;
use crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION;
use crate::store::agent_log_integrity::{
    scan_complete_log_with_policy, IntegrityFailurePolicy, LogSummary, TransactionLogError,
};
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_worker_transaction::{
    fence_startup_receiver, pin_startup_hierarchy, startup_hierarchy,
};
use crate::store::agents::read_agent;
use crate::store::sandbox_events::{append_in_transaction, TransactionEventError};
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, record_bson, signed, CommitOutcome, TRANSACTION_ATTEMPTS,
};
use crate::store::startup_open::{
    StartupRollbackProof, RESOLVED_SKILLS, SKILL_FAILURE, WORKTREE_REFUSAL,
};
use crate::store::transaction_terminal::{
    with_member_permit, GuardedTerminal as _, QuarantinedSession,
};
use crate::store::MongoSandboxStore;
use cma_core_store::agent_log_segments::startup_failure::claim::{
    StartupCommandWitness, StartupCustody, StartupHierarchy, StartupStore,
};
use cma_core_store::agent_log_segments::startup_failure::worktree_refusal::FailedStartup;
use cma_core_store::guarded::GuardedWriteError;
use tokio::time::{timeout_at, Instant};

mod lineage;
mod notice;
mod parent;
pub(in crate::store) use lineage::reject_lineage;
pub(crate) use notice::startup_revision_filter;
pub(in crate::store) use notice::{matches_startup_record, record_startup_sign_in_complete};
#[cfg(test)]
pub(crate) use parent::bootstrap_failure;
pub(in crate::store) use parent::fail_bootstrap;
pub(in crate::store) use worktree_refusal::hydrate_purged_first_message;
mod projection;
mod reconcile;
mod reservation;
#[cfg(test)]
pub(crate) mod tests;
mod worktree_refusal;
#[cfg(test)]
use cma_core_store::agent_log_segments::startup_failure::projection::binding;
use projection::{invalid, unavailable, ApplyError, FailedProjection, WITNESS};

pub(crate) struct MongoAgentStartupCustody {
    store: Arc<MongoSandboxStore>,
    #[cfg(test)]
    deadline_override: Option<std::time::Duration>,
}

pub(crate) struct ReservedPurge {
    pub(crate) authority_fence: u64,
    pub(crate) provenance: MutationProvenance,
    pub(crate) open_payload_sha256: Option<String>,
}

impl MongoAgentStartupCustody {
    pub(crate) fn new(store: Arc<MongoSandboxStore>) -> Self {
        Self {
            store,
            #[cfg(test)]
            deadline_override: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_deadline_for_test(mut self, duration: std::time::Duration) -> Self {
        self.deadline_override = Some(duration);
        self
    }

    pub(super) fn deadline(&self) -> Instant {
        #[cfg(test)]
        if let Some(duration) = self.deadline_override {
            return Instant::now() + duration;
        }
        store_deadline()
    }
}

/// The custody of one startup with the steps that have not moved to Core Store yet.
#[derive(Clone, Copy)]
struct Rollback<'a>(StartupCustody<'a>);

impl<'a> std::ops::Deref for Rollback<'a> {
    type Target = StartupCustody<'a>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl StartupStore for MongoSandboxStore {
    const SETTLED_OPERATION: &'static str = SETTLED_OPERATION;

    fn worktrees(&self) -> &Collection<Document> {
        &self.worktrees
    }

    fn sandbox_events(&self) -> &Collection<Document> {
        &self.sandbox_events
    }

    async fn complete_log<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<(LogSummary, Vec<AgentLogEntry>), TransactionLogError> {
        let mut entries = Vec::new();
        let summary = scan_complete_log_with_policy(
            ScanCaller::Other,
            self,
            &agent.id,
            agent.conversation.last_seq,
            session,
            IntegrityFailurePolicy::ReportOnly,
            |entry| {
                entries.push(entry);
                Ok(())
            },
        )
        .await?;
        Ok((summary, entries))
    }

    async fn append_event<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        sandbox: &'a layer2_core::SandboxId,
        at: String,
        kind: SandboxEventKind,
    ) -> Result<SandboxEvent, TransactionEventError> {
        append_in_transaction(self, session, sandbox, at, kind).await
    }

    async fn first_message_binding<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<Option<TriggerFirstMessageBinding>, SandboxStoreError> {
        crate::store::trigger_first_messages::require_receipt(self, agent, session).await
    }

    async fn failed_command_matches<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        startup: &'a Document,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> Result<bool, CommandApplyError> {
        self.startup_failure_matches(session, startup, fence, command, hold, failure)
            .await
    }

    async fn startup_hierarchy<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
        startup_hierarchy(self, agent, session).await
    }

    async fn fence_startup_receiver<'a>(
        &'a self,
        agent: &'a layer2_core::AgentId,
        member: &'a str,
        epoch: Option<u64>,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        fence_startup_receiver(self, agent, member, epoch, session).await
    }

    async fn pin_startup_hierarchy<'a>(
        &'a self,
        hierarchy: &'a StartupHierarchy,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        pin_startup_hierarchy(self, hierarchy, session).await
    }

    async fn startup_command<'a>(
        &'a self,
        row: &'a Document,
        agent: &'a Agent,
        session: &'a mut mongodb::ClientSession,
    ) -> Result<StartupCommandWitness, GuardedWriteError> {
        super::admission::first_message::command_witness(self, row, agent, session).await
    }

    async fn settle_startup_failure<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
        fence: u64,
        command: &'a AdmissionReceipt,
        hold: Option<&'a str>,
        failure: &'a CommandFailure,
    ) -> Result<(), CommandApplyError> {
        // The inherent method of the command store, not this trait method.
        MongoSandboxStore::settle_startup_failure(self, session, fence, command, hold, failure)
            .await
    }
}

/// The failed startup with the steps that have not moved to Core Store yet.
struct Failure<'a>(FailedStartup<'a>);

impl<'a> std::ops::Deref for Failure<'a> {
    type Target = FailedStartup<'a>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'a> Failure<'a> {
    fn rollback(&self) -> Rollback<'a> {
        Rollback(self.0.rollback)
    }
}

impl Failure<'_> {
    async fn apply(
        &self,
        store: &MongoSandboxStore,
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
        let mut reservation = self.rollback().bind_open_pin(&row, reservation)?;
        if !self.bind_terminal_proof(&row, &mut reservation, &mut filter)? {
            return Ok(Confirmed::Superseded);
        }
        let current = read_agent(&row)?;
        if !self
            .rollback()
            .matches_claimed_agent(store, scope, &row, &current)
            .await?
            || !self.rollback.pin_hierarchy(store, scope, &current).await?
        {
            return Ok(Confirmed::Superseded);
        }
        self.check_startup_command(store, scope, &row, &current)
            .await?;
        let projection = FailedProjection::new(&current, &claim.worktree, self, &reservation)?;
        let witness = projection.witness::<MongoSandboxStore>(self, &reservation)?;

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
            return Ok(confirmed_transition(guarded));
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
        let settled = transition_with_fence_where(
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
        ).await?;
        Ok(confirmed_transition(settled))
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

        let rollback = Rollback(StartupCustody {
            claim,
            context,
            scope_is_current,
        });
        if !rollback.matches_claim() {
            return Err(SandboxStoreError::InvalidTransaction(
                "Mismatched Agent Purge claim",
            ));
        }
        let reservation = rollback.reservation().map_err(ApplyError::into_store)?;
        let deadline = self.deadline();
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if timeout_at(deadline, crate::store::contention::backoff(attempt))
                .await
                .is_err()
                || Instant::now() >= deadline
            {
                return Err(SandboxStoreError::Conflict);
            }
            let (mut session, isolated, quarantine) = reconcile::open_quarantined_admitted_session(
                &self.store,
                &claim.lease.owner_member,
                deadline,
                "startup_purge_reserve",
            )
            .await?;
            let outcome = crate::store::work_publication::scope_if_active(
                &isolated,
                quarantine.run(async {
                    if Instant::now() >= deadline {
                        return Err(SandboxStoreError::Conflict);
                    }
                    session.arm();
                    let mut scope =
                        match timeout_at(deadline, TransactionScope::start(session.as_mut())).await
                        {
                            Ok(Ok(scope)) => scope,
                            Ok(Err(error)) => {
                                session.disarm();
                                return Err(unavailable(error));
                            }
                            Err(_) => {
                                session.quarantine();
                                return Err(SandboxStoreError::Conflict);
                            }
                        };
                    let result = timeout_at(
                        deadline,
                        rollback.reserve(&isolated, &mut scope, &reservation),
                    )
                    .await;
                    let _ = scope.release();
                    let (transition, bound_reservation) = match result {
                        Ok(Ok(result)) => result,
                        Err(_) => {
                            session.quarantine();
                            return Err(SandboxStoreError::Conflict);
                        }
                        Ok(Err(ApplyError::Driver(error))) if is_transient(&error) => {
                            reconcile::abort_before_deadline(&mut session, deadline).await?;
                            return Ok(ReserveStep::Retry);
                        }
                        Ok(Err(error)) => {
                            reconcile::abort_before_deadline(&mut session, deadline).await?;
                            return Err(error.into_store());
                        }
                    };
                    if transition != TransitionOutcome::Applied || !scope_is_current() {
                        reconcile::abort_before_deadline(&mut session, deadline).await?;
                        return Ok(ReserveStep::Done(None));
                    }
                    let Some(bound_reservation) = bound_reservation else {
                        reconcile::abort_before_deadline(&mut session, deadline).await?;
                        return Ok(ReserveStep::Done(None));
                    };
                    if Instant::now() >= deadline {
                        session.quarantine();
                        return Err(SandboxStoreError::Conflict);
                    }
                    match reconcile::commit_before_deadline(&mut session, deadline).await {
                        Some(CommitOutcome::Committed) if scope_is_current() => {
                            let mut plan = rollback.purge_plan().map_err(ApplyError::into_store)?;
                            plan.open_payload_sha256 = bound_reservation
                                .get_str("open_payload_sha256")
                                .ok()
                                .map(str::to_owned);
                            Ok(ReserveStep::Done(Some(plan)))
                        }
                        Some(CommitOutcome::Committed) => Ok(ReserveStep::Done(None)),
                        Some(CommitOutcome::Retry(_)) => Ok(ReserveStep::Retry),
                        Some(CommitOutcome::Unknown(_)) | None => {
                            Ok(ReserveStep::Unknown(bound_reservation))
                        }
                        Some(CommitOutcome::Failed(error)) => Err(unavailable(error)),
                    }
                }),
            )
            .await?;
            drop(isolated);
            drop(session);
            match outcome {
                ReserveStep::Retry => continue,
                ReserveStep::Done(plan) => return Ok(plan),
                ReserveStep::Unknown(bound_reservation) => {
                    return rollback
                        .reconcile_reservation(&self.store, &bound_reservation, deadline)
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
        let failure = Failure(FailedStartup {
            rollback: StartupCustody {
                claim,
                context,
                scope_is_current,
            },
            proof,
            cause,
            appended_at: layer2_core::now_rfc3339(),
        });
        if !failure.rollback.matches_claim() || !proof.matches(context) {
            return Err(SandboxStoreError::InvalidTransaction(
                "Agent rollback proof does not match custody",
            ));
        }
        let reservation = failure
            .rollback()
            .reservation()
            .map_err(ApplyError::into_store)?;
        failure
            .validate_proof(&reservation)
            .map_err(ApplyError::into_store)?;
        let deadline = self.deadline();
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if timeout_at(deadline, crate::store::contention::backoff(attempt))
                .await
                .is_err()
                || Instant::now() >= deadline
            {
                return Err(SandboxStoreError::Conflict);
            }
            let (mut session, isolated, quarantine) = reconcile::open_quarantined_admitted_session(
                &self.store,
                &claim.lease.owner_member,
                deadline,
                "startup_publish_failed",
            )
            .await?;
            let outcome = crate::store::work_publication::scope_if_active(
                &isolated,
                quarantine.run(async {
                    if Instant::now() >= deadline {
                        return Err(SandboxStoreError::Conflict);
                    }
                    session.arm();
                    let mut scope =
                        match timeout_at(deadline, TransactionScope::start(session.as_mut())).await
                        {
                            Ok(Ok(scope)) => scope,
                            Ok(Err(error)) => {
                                session.disarm();
                                return Err(unavailable(error));
                            }
                            Err(_) => {
                                session.quarantine();
                                return Err(SandboxStoreError::Conflict);
                            }
                        };
                    let result = timeout_at(
                        deadline,
                        failure.apply(&isolated, &mut scope, &reservation),
                    )
                    .await;
                    let _ = scope.release();
                    let result = match result {
                        Ok(result) => result,
                        Err(_) => {
                            session.quarantine();
                            return Err(SandboxStoreError::Conflict);
                        }
                    };
                    match result {
                        Ok(Confirmed::Applied(())) if scope_is_current() => {}
                        Ok(Confirmed::Applied(())) => {
                            reconcile::abort_before_deadline(&mut session, deadline).await?;
                            return Ok(Some(Ok(Confirmed::Superseded)));
                        }
                        Ok(Confirmed::Superseded) => {
                            reconcile::abort_before_deadline(&mut session, deadline).await?;
                            return Ok(Some(Err(false)));
                        }
                        outcome => {
                            reconcile::abort_before_deadline(&mut session, deadline).await?;
                            if matches!(&outcome, Err(ApplyError::Driver(error)) if is_transient(error))
                            {
                                return Ok(None);
                            }
                            return outcome.map(|v| Some(Ok(v))).map_err(ApplyError::into_store);
                        }
                    }
                    if Instant::now() >= deadline {
                        session.quarantine();
                        return Err(SandboxStoreError::Conflict);
                    }
                    match reconcile::commit_before_deadline(&mut session, deadline).await {
                        Some(CommitOutcome::Committed) => Ok(Some(Ok(Confirmed::Applied(())))),
                        Some(CommitOutcome::Retry(_)) => Ok(None),
                        Some(CommitOutcome::Unknown(_)) | None => Ok(Some(Err(true))),
                        Some(CommitOutcome::Failed(error)) => Err(unavailable(error)),
                    }
                }),
            )
            .await?;
            drop(isolated);
            drop(session);
            match outcome {
                None => continue,
                Some(Ok(confirmed)) => return Ok(confirmed),
                Some(Err(unknown_commit)) => {
                    return failure
                        .reconcile(&self.store, &reservation, unknown_commit, deadline)
                        .await;
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}
