use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::store::{
    agent_log_segments::transaction_scope::{CreditScope, TransactionScope},
    agent_ownership::admission::{store_deadline, AdmittedOpenError},
    contention::backoff,
    sandbox_events,
    sandbox_mongo::{
        commit_transaction, is_confirmed_body_retry, signed, unsigned, wait_for_reconciliation,
        CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
    },
    sandbox_transactions::ApplyError,
    sandboxes::{read_sandbox, sandbox_replacement_fields},
    transaction_terminal::{with_member_permit, GuardedTerminal as _},
};
use cma_core_store::credit_standing::{owner_pause::revive_may_write, CreditPreflight};
use cma_core_store::guarded::lifecycle_admission_filter;
use cma_core_store::retained_provider_readback::settled_loss_rollback;
use cma_core_store::sandbox_transactions::command_successor::{
    command_successor, CommandSuccession, LifecycleAdmission, ShardOwner,
};
use cma_core_store::sandbox_transactions::lost_revive::{
    can_recover_lost_revive, LifecycleCommandReceipt, LostReviveRecords,
};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::control::SandboxControlRecord;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AdmissionRequest, MajorOpKind};
use layer2_core::sandbox::store::{
    apply_sandbox_lifecycle_command, SandboxLifecycleCommand, SandboxLifecycleCommandApplication,
    SandboxLifecycleCommandDisposition, SandboxLifecycleCommandKind,
    SandboxLifecycleCommandOutcome, SandboxLifecycleCommandResult, SandboxLifecyclePauseCause,
    SandboxStoreError,
};
use layer2_core::sandbox::{
    Agent, Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause, SandboxStatus,
};
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;

use super::super::transaction::validate_retained_admission;
use super::admission::PauseCohortStage;
use super::{
    conflict, corrupt, db_unavailable, domain_error, guarded_error, RetainedPause,
    RetainedPauseCause, SameImageRevive,
};

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;

type StagedCommand = (
    SandboxLifecycleCommandResult,
    Option<LifecycleCommandReceipt>,
);

impl LostReviveRecords for MongoSandboxStore {
    fn revive_child_lease(
        &self,
        agent: &Agent,
        revive: &ActiveOpLease,
        abandoned: Option<&ActiveOpLease>,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        crate::store::agents::revive_child_lease(agent, revive, abandoned)
    }
}

impl CommandSuccession for MongoSandboxStore {
    fn shard_owner(&self, shard: u16) -> Option<ShardOwner> {
        let view = self
            .sandbox_admission_routing()?
            .snapshot(tokio::time::Instant::now())?;
        Some(ShardOwner {
            member: view.owner_of(shard)?.instance_id.clone(),
            placement_revision: view.placement_revision(),
        })
    }

    fn retained_successor<'a>(
        &'a self,
        row: &'a Document,
        kind: MajorOpKind,
        operation_id: &'a str,
        member: &'a str,
    ) -> BoxFuture<'a, Result<ActiveOpLease, ApplyError>> {
        Box::pin(MongoSandboxStore::retained_successor(
            self,
            row,
            kind,
            operation_id,
            member,
            None,
        ))
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn commit_retained_lifecycle_command(
        &self,
        current: &Sandbox,
        command: &SandboxLifecycleCommand,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
        self.commit_lifecycle_command(current, command, LifecycleAdmission::Command)
            .await
    }

    pub(in crate::store) async fn admit_after_lost_revive(
        &self,
        current: &Sandbox,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        if !can_recover_lost_revive(current) {
            return Ok(false);
        }
        let command = SandboxLifecycleCommand::revive(
            current.id.clone(),
            current.owner.clone(),
            layer2_core::now_rfc3339(),
            SandboxReviveCause::RuntimeLost,
        )
        .at_revision(current.revision);
        match self
            .commit_lifecycle_command(current, &command, LifecycleAdmission::LostRevive(scope))
            .await
        {
            Ok(SandboxLifecycleCommandResult::Accepted(outcome)) => {
                Ok(outcome.disposition == SandboxLifecycleCommandDisposition::Scheduled)
            }
            Ok(_) => Ok(false),
            Err(error) => Err(error),
        }
    }

    async fn commit_lifecycle_command(
        &self,
        current: &Sandbox,
        command: &SandboxLifecycleCommand,
        authority: LifecycleAdmission<'_, '_>,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
        let credit = match &command.kind {
            SandboxLifecycleCommandKind::Revive { .. } => {
                self.lifecycle_revive_credit(current).await
            }
            SandboxLifecycleCommandKind::Pause { .. } => None,
        };
        let (limit, member) = match authority {
            LifecycleAdmission::LostRevive(scope) => {
                (TRANSACTION_ATTEMPTS, Some(scope.member_instance_id))
            }
            LifecycleAdmission::Command | LifecycleAdmission::DurableControl(_) => (1, None),
        };
        for attempt in 0..limit {
            backoff(attempt).await;
            let (mut session, admission) = self
                .open_admitted_session(member, store_deadline(), "lost_revive")
                .await
                .map_err(AdmittedOpenError::into_conflict)?;
            let outcome = with_member_permit(admission, async {
                let scope = TransactionScope::start(&mut session)
                    .await
                    .map_err(db_unavailable)?;
                let (result, receipt) = match self
                    .stage_lifecycle_command(scope, current, command, authority, credit.as_ref())
                    .await
                {
                    Ok(staged) => staged,
                    Err(error) => {
                        let _ = session.abort_guarded().await;
                        return if matches!(&error, ApplyError::Driver(e) if is_confirmed_body_retry(e))
                        {
                            Ok(None)
                        } else {
                            Err(domain_error(error))
                        };
                    }
                };
                let Some(receipt) = receipt else {
                    session.abort_guarded().await.map_err(db_unavailable)?;
                    return Ok(Some((result, None)));
                };
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Ok(Some((result, Some(Ok(()))))),
                    CommitOutcome::Retry(_) => Ok(None),
                    CommitOutcome::Failed(error) => Err(db_unavailable(error)),
                    CommitOutcome::Unknown(error) => {
                        Ok(Some((result, Some(Err((receipt, error))))))
                    }
                }
            })
            .await?;
            match outcome {
                None => continue,
                Some((result, None)) => return Ok(result),
                Some((result, Some(status))) => {
                    if let Err((receipt, error)) = status {
                        self.confirm_lifecycle_command(&session, receipt, error)
                            .await?;
                    }
                    self.notify_sandbox_admitted(&current.id);
                    return Ok(result);
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    pub(super) async fn confirm_lifecycle_command(
        &self,
        session: &ClientSession,
        receipt: LifecycleCommandReceipt,
        error: mongodb::error::Error,
    ) -> Result<(), SandboxStoreError> {
        let reader = self
            .core()
            .lifecycle_command_reader(&receipt, session, &error)?;
        let row = wait_for_reconciliation("Sandbox lifecycle command", reader)
            .await
            .map_err(SandboxStoreError::Unavailable)?
            .map_err(db_unavailable)?;
        receipt.confirm(row, error)
    }

    // formal: blocked — Refresh standing for the retained owner when a Revive can write. | Sandbox aggregate and async standing port | Pass the current status, phase, runtime presence and pending pause to revive_may_write before reading the original owner. | store::sandbox_mongo_integration_tests::command_ledger_tests::sandbox_controls_tests::retained::restricted_direct_revive_leaves_the_retained_sandbox_and_events_unchanged
    pub(in crate::store) async fn lifecycle_revive_credit(
        &self,
        current: &Sandbox,
    ) -> Option<CreditPreflight> {
        let phase = current.in_flight_operation().map(|lease| lease.phase);
        let resume_pause = current
            .retained_home_recovery()
            .and_then(|source| source.resume_pause.as_ref());
        if !revive_may_write(
            current.status,
            phase,
            current.runtime.is_some(),
            resume_pause.is_some(),
        ) {
            return None;
        }
        self.fresh_runtime_credit(&current.owner)
            .await
            .ok()
            .flatten()
    }

    pub(in crate::store) async fn stage_owner_lifecycle_command(
        &self,
        scope: TransactionScope<'_>,
        current: &Sandbox,
        record: &SandboxControlRecord,
        command: &SandboxLifecycleCommand,
        credit: Option<&CreditPreflight>,
    ) -> Result<SandboxLifecycleCommandResult, ApplyError> {
        self.stage_lifecycle_command(
            scope,
            current,
            command,
            LifecycleAdmission::DurableControl(record),
            credit,
        )
        .await
        .map(|(outcome, _)| outcome)
    }

    async fn stage_lifecycle_command(
        &self,
        mut scope: TransactionScope<'_>,
        expected: &Sandbox,
        command: &SandboxLifecycleCommand,
        authority: LifecycleAdmission<'_, '_>,
        credit: Option<&CreditPreflight>,
    ) -> Result<StagedCommand, ApplyError> {
        if expected.id != command.sandbox_id || expected.owner != command.owner {
            return Err(ApplyError::Domain(SandboxStoreError::NotFound));
        }
        if command
            .expected_revision
            .is_some_and(|revision| revision != expected.revision)
        {
            return Err(conflict());
        }
        let row = scope
            .find_one(
                &self.sandboxes,
                doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() },
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        let durable = read_sandbox(&row).map_err(ApplyError::Domain)?;
        if durable != *expected {
            return Err(conflict());
        }
        if let LifecycleAdmission::LostRevive(startup) = authority {
            if !settled_loss_rollback(expected, &row).map_err(ApplyError::Domain)? {
                return Ok((
                    SandboxLifecycleCommandResult::NotEligible(expected.clone()),
                    None,
                ));
            }
            if self.agent_ownership.is_some() {
                let (_, _, members) = self.reconciliation_collections();
                let locked = scope
                    .update_one(
                        &members,
                        crate::store::agent_ownership::active_member(startup),
                        doc! {"$inc": {"effect_revision": 1_i64}},
                    )
                    .await
                    .map_err(ApplyError::Driver)?;
                if locked.matched_count != 1 {
                    return Err(conflict());
                }
            }
        }
        let fresh = match (&command.kind, expected.status) {
            (SandboxLifecycleCommandKind::Pause { .. }, SandboxStatus::Active) => {
                if expected.pause_eligibility().is_err() {
                    return Ok((
                        SandboxLifecycleCommandResult::NotEligible(expected.clone()),
                        None,
                    ));
                }
                Some((AdmissionRequest::Pause, MajorOpKind::PauseSandbox))
            }
            (SandboxLifecycleCommandKind::Revive { .. }, SandboxStatus::Paused) => {
                if expected.revive_eligibility().is_err() {
                    return Ok((
                        SandboxLifecycleCommandResult::NotEligible(expected.clone()),
                        None,
                    ));
                }
                Some((AdmissionRequest::Revive, MajorOpKind::ReviveSandbox))
            }
            _ => None,
        };
        let lease = if let Some((_, kind)) = fresh {
            Some(command_successor(self, &row, expected, kind, authority).await?)
        } else {
            None
        };
        let (candidate, event) =
            match apply_sandbox_lifecycle_command(expected.clone(), command, lease.clone())
                .map_err(ApplyError::Domain)?
            {
                SandboxLifecycleCommandApplication::Accepted(outcome) => {
                    return Ok((SandboxLifecycleCommandResult::Accepted(outcome), None));
                }
                SandboxLifecycleCommandApplication::NotEligible(sandbox) => {
                    return Ok((SandboxLifecycleCommandResult::NotEligible(sandbox), None));
                }
                SandboxLifecycleCommandApplication::Commit { sandbox, event, .. } => {
                    (sandbox, event)
                }
            };
        if let Some((admission, _)) = fresh {
            validate_retained_admission(&row, &durable, admission)?;
        }
        // An accepted replay returns above. Every fresh Revive mutation uses the
        // current payer on this session, including either cancellation form.
        if matches!(&command.kind, SandboxLifecycleCommandKind::Revive { .. }) {
            scope
                .check_fresh_runtime_credit(self, &durable, credit)
                .await
                .map_err(ApplyError::Driver)?
                .map_err(ApplyError::Domain)?;
        }
        let (session, sandbox) = if let (Some(_), Some(lease)) = (fresh, lease) {
            match &command.kind {
                SandboxLifecycleCommandKind::Pause { notice, cause } => {
                    let epoch = match retained_command_epoch(&row)? {
                        0 if expected.operation_lease().is_none() => 1,
                        0 => return Err(conflict()),
                        epoch => epoch,
                    };
                    let cohort = self
                        .stage_pause_cohort(
                            scope,
                            expected,
                            &row,
                            RetainedPause {
                                operation_id: &lease.op_id,
                                owner_member: &lease.owner_member,
                                owner_epoch: epoch,
                                at: &command.requested_at,
                                cause: match cause {
                                    SandboxLifecyclePauseCause::Manual => {
                                        RetainedPauseCause::Manual
                                    }
                                    SandboxLifecyclePauseCause::PrepaidFunding => {
                                        RetainedPauseCause::PrepaidFunding
                                    }
                                },
                                notice: notice.clone(),
                            },
                            &lease,
                        )
                        .await?;
                    match cohort {
                        PauseCohortStage::Staged(session, pausing) => (session, pausing),
                        PauseCohortStage::Busy
                            if matches!(authority, LifecycleAdmission::DurableControl(_)) =>
                        {
                            return Ok((
                                SandboxLifecycleCommandResult::NotEligible(expected.clone()),
                                None,
                            ));
                        }
                        _ => return Err(conflict()),
                    }
                }
                SandboxLifecycleCommandKind::Revive { cause } => {
                    let session = scope.release();
                    let reviving = self
                        .stage_same_image_revive(
                            session,
                            expected,
                            &row,
                            SameImageRevive {
                                operation_id: &lease.op_id,
                                owner_member: &lease.owner_member,
                                owner_epoch: retained_command_epoch(&row)?,
                                cause: *cause,
                                at: &command.requested_at,
                                pending_followup_update: None,
                            },
                            &lease,
                        )
                        .await?;
                    if matches!(authority, LifecycleAdmission::LostRevive(_)) {
                        self.core()
                            .readmit_lost_revive_agents(self, session, expected, &lease)
                            .await?;
                    }
                    (session, reviving)
                }
            }
        } else {
            let session = scope.release();
            self.stage_lifecycle_cancellation(session, &row, expected, &candidate, &event)
                .await?;
            (session, candidate)
        };
        let receipt = self
            .mark_lifecycle_command(session, &row, &sandbox, &command.requested_at, event)
            .await?;
        let outcome = SandboxLifecycleCommandOutcome {
            sandbox,
            disposition: SandboxLifecycleCommandDisposition::Scheduled,
        };
        Ok((
            SandboxLifecycleCommandResult::Accepted(outcome),
            Some(receipt),
        ))
    }

    pub(super) async fn mark_lifecycle_command(
        &self,
        session: &mut ClientSession,
        row: &Document,
        sandbox: &Sandbox,
        at: &str,
        kind: SandboxEventKind,
    ) -> Result<LifecycleCommandReceipt, ApplyError> {
        let previous = row
            .get_i64("last_seq")
            .map_err(|error| corrupt(error.to_string()))?;
        let seq = unsigned(previous, "sandbox event sequence")
            .map_err(corrupt)?
            .checked_add(1)
            .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
        let event = SandboxEvent {
            sandbox_id: sandbox.id.clone(),
            seq,
            appended_at: at.to_owned(),
            kind,
        };
        // Keep the exact result in the event's durable receipt so a worker
        // can advance the Sandbox while an ambiguous commit is reconciled.
        let digest =
            layer2_core::profiles::content_digest(&(sandbox, sandbox.operation_lease(), &event))
                .map_err(|error| corrupt(error.to_string()))?;
        let marked = self
            .sandbox_events
            .update_one(
                doc! { "_id": sandbox_events::event_id(&event.sandbox_id, event.seq) },
                doc! { "$set": { "lifecycle_command_receipt": &digest } },
            )
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        if marked.matched_count != 1 {
            return Err(ApplyError::Domain(SandboxStoreError::SequenceConflict));
        }
        Ok(LifecycleCommandReceipt { event, digest })
    }

    async fn stage_lifecycle_cancellation(
        &self,
        session: &mut ClientSession,
        row: &Document,
        expected: &Sandbox,
        next: &Sandbox,
        event: &SandboxEventKind,
    ) -> Result<(), ApplyError> {
        let old_lease = expected.in_flight_operation().ok_or_else(conflict)?;
        let new_lease = next.in_flight_operation().ok_or_else(conflict)?;
        let old_custody = row.get("op_lease").cloned().ok_or_else(conflict)?;
        let predicate = lifecycle_admission_filter(
            expected.id.as_str(),
            Some(old_lease.op_fence),
            expected.status.as_str(),
            doc! {
                "owner": expected.owner.as_str(),
                "revision": signed(expected.revision, "predecessor revision").map_err(corrupt)?,
                "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
                "op_lease": old_custody,
                "channel_reuse_cleanup_execution": { "$exists": false },
            },
        )
        .map_err(guarded_error)?;
        let predicate = crate::store::work_publication::sandbox(predicate, expected.id.as_str())
            .map_err(ApplyError::Domain)?;
        let mut fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
        if matches!(event, SandboxEventKind::PauseCancellationRequested { .. }) {
            fields.insert(
                "op_lease.phase",
                bson::serialize_to_bson(&new_lease.phase)
                    .map_err(|error| corrupt(error.to_string()))?,
            );
            fields.insert(
                "op_rollback_cause",
                bson::serialize_to_bson(&RollbackCause::EffectRefused)
                    .map_err(|error| corrupt(error.to_string()))?,
            );
        }
        let advanced = self
            .sandboxes
            .update_one(
                crate::store::work_schema::query(predicate),
                doc! { "$set": fields },
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if advanced.matched_count != 1 {
            return Err(conflict());
        }
        crate::store::sandbox_usage::save::record_saved(self, session, next, expected.revision)
            .await?;
        sandbox_events::append_in_transaction(
            self,
            session,
            &next.id,
            next.updated_at.clone(),
            event.clone(),
        )
        .await?;
        Ok(())
    }
}

pub(in crate::store) fn retained_command_epoch(row: &Document) -> Result<u64, ApplyError> {
    cma_core_store::sandbox_transactions::receiver_incarnation::read_epoch(row)
        .map(|epoch| epoch.map_or(0, |value| value as u64))
        .map_err(ApplyError::Domain)
}
