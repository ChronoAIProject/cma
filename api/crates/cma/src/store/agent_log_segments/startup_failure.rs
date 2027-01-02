//! Publish a failed Agent startup from exact receiver evidence.
use std::sync::Arc;

use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::operation_rules::startup_failure_rules::{
    startup_failure_step, FailureAuthority, StartupFailure, StartupFailureStep,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus, SandboxEvent};
use layer3_adapter::wire::v4::MutationProvenance;
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};

use super::transaction_scope::TransactionScope;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceEvidence,
    QuiescenceTarget, RollbackCause, RollbackConfirmation,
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
use crate::store::transaction_terminal::{
    with_member_permit, GuardedTerminal as _, QuarantinedSession,
};
use crate::store::MongoSandboxStore;
use tokio::time::{timeout_at, Instant};

mod claim;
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
use projection::{unavailable, ApplyError, FailedProjection};
#[cfg(test)]
use reservation::binding;
use reservation::matches_agent_record;

const WITNESS: &str = "startup_failure_receipt";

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

#[derive(Clone, Copy)]
struct Rollback<'a> {
    claim: &'a AgentStartupClaim,
    context: &'a OperationContext,
    scope_is_current: &'a (dyn Fn() -> bool + Sync),
}

struct Failure<'a> {
    rollback: Rollback<'a>,
    proof: &'a StartupRollbackProof,
    cause: RollbackCause,
    appended_at: String,
}

struct BoundFailure<'a> {
    row: &'a Document,
    filter: Document,
    reservation: Document,
    agent: Agent,
}

struct ConfirmedFailure<'a> {
    bound: &'a BoundFailure<'a>,
    projection: FailedProjection,
    witness: Document,
}

impl Failure<'_> {
    // formal: blocked — Perform the ordered guarded failure writes. | MongoDB session and BSON | startup_failure_step orders the reads, guarded writes, original command settlement and lease end using their actual results. | sandbox::agent_worker_tests::lifecycle_mongo::c3_failed_startup_settles_exact_custody_atomically
    async fn apply(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<Confirmed<()>, ApplyError> {
        use std::sync::OnceLock;

        let Rollback {
            claim,
            context,
            scope_is_current,
        } = self.rollback;
        let id = claim.agent.id.as_str();
        let fence = context.lease.op_fence;
        let scope_current = (scope_is_current)();
        let found = OnceLock::<Option<(Document, Document)>>::new();
        let bound = OnceLock::<Option<BoundFailure<'_>>>::new();
        let projected = OnceLock::<ConfirmedFailure<'_>>::new();
        let event = OnceLock::<SandboxEvent>::new();
        let mut fenced = None;
        let mut agent_matches = None;
        let mut parents_pinned = None;
        let mut command_checked = false;
        let mut guarded = None;
        let mut agent_written = false;
        let mut worktree_written = false;
        let mut command_settled = false;
        let mut ended = None;
        loop {
            let step = startup_failure_step(&StartupFailure {
                scope_current,
                fence: fenced,
                row: found.get().map(Option::as_ref),
                proof: bound.get().map(Option::as_ref),
                agent: agent_matches,
                parents_pinned,
                command_checked,
                projection: projected.get(),
                guarded,
                agent_written,
                worktree_written,
                event: event.get(),
                command_settled,
                ended,
            });
            match step {
                StartupFailureStep::CheckFence => {
                    let answer = check_fence(&store.agents, scope.session(), id, fence).await?;
                    fenced = Some(match answer {
                        FenceCheck::Current => FailureAuthority::Current,
                        FenceCheck::StaleFence => FailureAuthority::StaleFence,
                        FenceCheck::Superseded => FailureAuthority::Superseded,
                    });
                }
                StartupFailureStep::ReadRow => {
                    let mut filter = self.rollback.live_filter()?;
                    filter.insert(
                        "op_rollback_cause",
                        serialize_to_bson(&self.cause).map_err(invalid)?,
                    );
                    let row = scope.find_one(&store.agents, filter.clone()).await?;
                    let _ = found.set(row.map(|row| (row, filter)));
                }
                StartupFailureStep::BindProof((row, filter)) => {
                    let mut reservation = self.rollback.bind_open_pin(row, reservation)?;
                    let mut filter = filter.clone();
                    let checked = if self.bind_terminal_proof(row, &mut reservation, &mut filter)? {
                        Some(BoundFailure {
                            row,
                            filter,
                            reservation,
                            agent: read_agent(row)?,
                        })
                    } else {
                        None
                    };
                    let _ = bound.set(checked);
                }
                StartupFailureStep::CheckAgent(bound) => {
                    let matches = self
                        .rollback
                        .matches_claimed_agent(store, scope, bound.row, &bound.agent)
                        .await?;
                    agent_matches = Some(matches.then_some(bound));
                }
                StartupFailureStep::PinParents(bound) => {
                    parents_pinned = Some(
                        self.rollback
                            .pin_hierarchy(store, scope, &bound.agent)
                            .await?,
                    );
                }
                StartupFailureStep::CheckCommand(bound) => {
                    self.check_startup_command(store, scope, bound.row, &bound.agent)
                        .await?;
                    command_checked = true;
                }
                StartupFailureStep::BuildProjection(bound) => {
                    let projection = FailedProjection::new(
                        &bound.agent,
                        &claim.worktree,
                        self,
                        &bound.reservation,
                    )?;
                    let witness = projection.witness(self, &bound.reservation)?;
                    let _ = projected.set(ConfirmedFailure {
                        bound,
                        projection,
                        witness,
                    });
                }
                StartupFailureStep::GuardWrite(projected) => {
                    let answer = transition_with_fence_where(
                        &store.agents,
                        scope.session(),
                        id,
                        fence,
                        "starting",
                        projected.bound.filter.clone(),
                        doc! {"$set": {WITNESS: &projected.witness}},
                    )
                    .await?;
                    guarded = Some(failure_authority(answer));
                }
                StartupFailureStep::WriteAgent(projected) => {
                    projected
                        .projection
                        .publish_agent(
                            store,
                            scope,
                            projected.bound.row,
                            &projected.bound.agent,
                            context,
                            &projected.witness,
                        )
                        .await?;
                    agent_written = true;
                }
                StartupFailureStep::WriteWorktree(projected) => {
                    projected
                        .projection
                        .publish_worktree(store, scope, &claim.worktree)
                        .await?;
                    worktree_written = true;
                }
                StartupFailureStep::AppendEvent(projected) => {
                    let _ = event.set(projected.projection.append_event(store, scope).await?);
                }
                StartupFailureStep::SettleCommand(projected) => {
                    self.settle_command(store, scope, fence, &projected.projection)
                        .await?;
                    command_settled = true;
                }
                StartupFailureStep::EndLease(projected, event) => {
                    let witness = &projected.witness;
                    let settled = transition_with_fence_where(
                        &store.agents, scope.session(), id, fence, "failed",
                        doc! {WITNESS: witness, "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}},
                        doc! {
                            "$set": {"startup_failure_receipt.sandbox_event": record_bson(event).map_err(invalid)?,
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
                    ended = Some(failure_authority(settled));
                }
                StartupFailureStep::Answer(authority) => {
                    return Ok(match authority {
                        FailureAuthority::Current => Confirmed::Applied(()),
                        FailureAuthority::StaleFence => Confirmed::StaleFence,
                        FailureAuthority::Superseded => Confirmed::Superseded,
                    });
                }
            }
        }
    }
}

fn failure_authority(transition: TransitionOutcome) -> FailureAuthority {
    match transition {
        TransitionOutcome::Applied => FailureAuthority::Current,
        TransitionOutcome::StaleFence => FailureAuthority::StaleFence,
        TransitionOutcome::Superseded => FailureAuthority::Superseded,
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
