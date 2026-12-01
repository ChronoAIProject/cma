use super::*;

pub(super) mod operation_completion;
mod operator_retirement;
pub(in crate::store) use operation_completion::settled_revive_mint;

pub(super) mod launch_grant_repair {
    use super::*;
    use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{Sandbox, SandboxOrigin, SandboxStatus};
    use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
    use mongodb::bson::{self, Bson, Document};

    fn conflict() -> SandboxStoreError {
        SandboxStoreError::Conflict
    }

    pub(in crate::store::sandbox_transactions) async fn observe_parent_write(
        store: &MongoSandboxStore,
        session: &mut ClientSession,
        previous: &Sandbox,
        result: &mongodb::error::Result<mongodb::results::UpdateResult>,
    ) {
        use crate::telemetry::work::lifecycle::{record_cas, CasOutcome, CasWorker};
        use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
        use mongodb::error::{ErrorKind, WriteFailure};

        let outcome = match result {
            Ok(write) if write.matched_count == 1 => CasOutcome::Applied,
            Ok(_) => {
                // A lease-less predecessor has no stored positive fence.
                let expected = previous.operation_lease().map_or(0, |lease| lease.op_fence);
                match check_fence(&store.sandboxes, session, previous.id.as_str(), expected).await {
                    Ok(FenceCheck::StaleFence) => CasOutcome::StaleFence,
                    Ok(FenceCheck::Current | FenceCheck::Superseded) => CasOutcome::Superseded,
                    Err(_) => CasOutcome::Unknown,
                }
            }
            Err(error) => match error.kind.as_ref() {
                ErrorKind::ServerSelection { .. } => return,
                ErrorKind::Command(failure) if failure.code == 112 => CasOutcome::WriteConflict,
                ErrorKind::Write(WriteFailure::WriteError(failure)) if failure.code == 112 => {
                    CasOutcome::WriteConflict
                }
                ErrorKind::Command(_) | ErrorKind::Write(WriteFailure::WriteError(_)) => {
                    CasOutcome::Other
                }
                _ => CasOutcome::Unknown,
            },
        };
        record_cas(CasWorker::Sandbox, outcome);
    }

    fn routed_member(
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
    ) -> Result<String, SandboxStoreError> {
        let bucket = sandbox_shard_id(sandbox.id.as_str());
        store
            .sandbox_admission_routing()
            .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
            .and_then(|view| {
                view.owner_of(bucket)
                    .map(|member| member.instance_id.clone())
            })
            .ok_or_else(|| {
                SandboxStoreError::Unavailable("Sandbox repair placement is unavailable".into())
            })
    }

    fn repair_operation_id(sandbox: &Sandbox, launch_id: &str) -> String {
        let client_key = match sandbox.operation_lease() {
            Some(lease) => format!(
                "{}:{launch_id}:{}:{}",
                launch_id.len(),
                lease.op_fence,
                lease.op_id,
            ),
            None => format!("{}:{launch_id}", launch_id.len()),
        };
        DeterministicKeyTree::ingress_scope_key(
            sandbox.owner.as_str(),
            "sandbox-launch-service-grant-repair",
            &client_key,
        )
    }

    pub(super) async fn propose(
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
        launch_id: &str,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        let now = store.sandbox_phases("failed").server_time_ms().await?;
        ActiveOpLease::successor(
            sandbox.operation_lease(),
            repair_operation_id(sandbox, launch_id),
            MajorOpKind::ProvisionSandbox,
            routed_member(store, sandbox)?,
            now,
        )
        .ok_or_else(conflict)
    }

    // Reapply the aggregate transition to the transaction's predecessor. The
    // proposed lease has no authority until this guarded write and event commit.
    pub(in crate::store::sandbox_transactions) fn guard(
        store: &MongoSandboxStore,
        row: &Document,
        current: &Sandbox,
        next: &Sandbox,
        event: (&str, &SandboxEventKind),
        fields: &mut Document,
        predicate: Document,
    ) -> Result<Option<Document>, SandboxStoreError> {
        if current.status != SandboxStatus::Failed || next.status != SandboxStatus::Provisioning {
            return Ok(None);
        }
        let SandboxOrigin::Trigger { launch_id } = &current.origin else {
            return Ok(None);
        };
        let lease = next.operation_lease().ok_or_else(conflict)?;
        if !matches!(
            event.1,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Failed,
                to: SandboxStatus::Provisioning
            }
        ) || lease.owner_member != routed_member(store, current)?
            || lease.op_id != repair_operation_id(current, launch_id)
        {
            return Err(conflict());
        }
        let mut expected = current.clone();
        expected
            .repair_service_grant_failure(launch_id, event.0.to_owned(), lease.clone())
            .map_err(|_| conflict())?;
        if &expected != next {
            return Err(conflict());
        }
        let epoch = super::super::readback::launch_repair_epoch(
            row.get("owner_epoch"),
            current.operation_lease().is_some(),
        )?;
        let generation = signed(
            current.lifecycle.runtime_generation_high_water,
            "runtime_generation",
        )
        .map_err(SandboxStoreError::Corrupt)?;
        let target = super::super::readback::launch_repair_target(row, current)?;
        let serialize = |error: bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
        fields.insert(
            "op_lease",
            bson::serialize_to_document(lease).map_err(serialize)?,
        );
        fields.insert("shard_id", i32::from(sandbox_shard_id(next.id.as_str())));
        fields.insert("owner_epoch", epoch);
        fields.insert("runtime_generation", generation);
        fields.insert(
            "op_quiescence_target",
            bson::serialize_to_document(&target).map_err(serialize)?,
        );
        fields.insert("op_attempt", 0_i64);
        let predecessor = current.operation_lease().map(|lease| lease.op_fence);
        let admission_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
            .expect("the fixed lease duration fits in i64");
        let filter = lifecycle_admission_filter(
            next.id.as_str(),
            predecessor,
            "failed",
            doc! { "$and": [
                predicate,
                doc! {
                    "op_lease": row.get("op_lease").cloned().unwrap_or(Bson::Null),
                    "owner_epoch": row.get("owner_epoch").cloned().unwrap_or(Bson::Null),
                    "$expr": { "$and": [
                        { "$lt": [{ "$toLong": "$$NOW" }, lease.lease_until_ms] },
                        { "$lte": [lease.lease_until_ms, { "$add": [{ "$toLong": "$$NOW" }, admission_ms] }] },
                    ] },
                },
            ] },
        )
        .map_err(super::super::sandbox_save::operation_phase::guarded_error)?;
        Ok(Some(filter))
    }
}

mod operation_claims;

use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::telemetry::work::lifecycle::{
    MajorOpKind, Transaction, TransactionOutcome, TransactionPhase,
};
use layer2_core::sandbox::store::{SandboxTransactionError, SandboxTransactionOutcome};
use mongodb::ClientSession;

pub(super) async fn begin_phase_attempt(
    session: &mut ClientSession,
    kind: MajorOpKind,
    phase: TransactionPhase,
) -> Result<Transaction, SandboxStoreError> {
    let transaction = Transaction::begin(kind, phase);
    if let Err(error) = start_transaction(session).await {
        transaction.finish(TransactionOutcome::Aborted);
        return Err(SandboxStoreError::Unavailable(error.to_string()));
    }
    Ok(transaction)
}

pub(super) async fn finish_phase_attempt<T: Send, F>(
    mut session: ClientSession,
    transaction: Transaction,
    staged: Result<Confirmed<T>, SandboxStoreError>,
    readback: impl FnOnce(ClientSession, mongodb::error::Error, T) -> F + Send,
) -> Result<Confirmed<T>, SandboxStoreError>
where
    F: std::future::Future<Output = Result<Confirmed<T>, SandboxStoreError>> + Send,
{
    let value = match staged {
        Ok(Confirmed::Applied(value)) => value,
        other => {
            let aborted = session.abort_guarded().await;
            transaction.finish(match (&aborted, &other) {
                (Err(_), _) => TransactionOutcome::Unconfirmed,
                (Ok(()), Ok(Confirmed::Replayed(_))) => TransactionOutcome::ConfirmedByReadback,
                (Ok(()), Ok(_)) => TransactionOutcome::Refused,
                (Ok(()), Err(_)) => TransactionOutcome::Aborted,
            });
            aborted.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            return other;
        }
    };
    let (result, outcome) = match commit_transaction(&mut session).await {
        CommitOutcome::Committed => (Ok(Confirmed::Applied(value)), TransactionOutcome::Committed),
        CommitOutcome::Unknown(error) => {
            let result = readback(session, error, value).await;
            let outcome = if matches!(result, Ok(Confirmed::Replayed(_))) {
                TransactionOutcome::ConfirmedByReadback
            } else {
                TransactionOutcome::Unconfirmed
            };
            (result, outcome)
        }
        CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => (
            Err(SandboxStoreError::Unavailable(error.to_string())),
            TransactionOutcome::Aborted,
        ),
    };
    transaction.finish(outcome);
    result
}

#[async_trait::async_trait]
impl SandboxTransactionStore for MongoSandboxStore {
    async fn commit_sandbox_lifecycle_command(
        &self,
        current: &layer2_core::sandbox::Sandbox,
        command: &layer2_core::sandbox::store::SandboxLifecycleCommand,
    ) -> Result<layer2_core::sandbox::store::SandboxLifecycleCommandResult, SandboxStoreError> {
        self.commit_retained_lifecycle_command(current, command)
            .await
    }

    async fn admit_operator_retirement(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        requested_at: &str,
    ) -> Result<layer2_core::sandbox::Sandbox, SandboxStoreError> {
        operator_retirement::admit(self, sandbox, requested_at).await
    }

    async fn launch_grant_repair_lease(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        launch_id: &str,
        _requested_at: &str,
    ) -> Result<layer2_core::sandbox::lifecycle::ActiveOpLease, SandboxStoreError> {
        launch_grant_repair::propose(self, sandbox, launch_id).await
    }

    async fn retire_owned_sandbox(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        requested_at: &str,
    ) -> Result<layer2_core::sandbox::Sandbox, SandboxStoreError> {
        self.retire_owner_sandbox(sandbox, requested_at, |_, _| {
            self.sandbox_admitted.notify_one();
        })
        .await
    }

    async fn commit(&self, transaction: SandboxTransaction) -> Result<(), SandboxStoreError> {
        Ok(self.commit_with_outcome(transaction).await.map(|_| ())?)
    }

    async fn commit_with_outcome(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<SandboxTransactionOutcome, SandboxTransactionError> {
        let wake = matches!(
            &transaction,
            SandboxTransaction::SaveSandboxAndAppend { sandbox, .. }
                if sandbox.in_flight_operation().is_some()
        ) || matches!(
            &transaction,
            SandboxTransaction::SaveWorkspaceAndAppend {
                repository_runtime: Some(_),
                ..
            }
        );
        let parent_ready = match &transaction {
            SandboxTransaction::SaveSandboxAndAppend { sandbox, event, .. } => {
                sandbox.status == layer2_core::sandbox::SandboxStatus::Active
                    && sandbox.credential.delivered
                    && matches!(event, SandboxEventKind::StatusChanged { from, to }
                        if *from != layer2_core::sandbox::SandboxStatus::Active
                            && *to == layer2_core::sandbox::SandboxStatus::Active)
            }
            SandboxTransaction::SaveWorkspaceAndAppend {
                workspace, event, ..
            } => {
                workspace.status == WorkspaceStatus::Ready
                    && matches!(event, SandboxEventKind::WorkspaceReady { .. })
            }
            _ => false,
        };
        let retirement = self.commit_aggregate_transaction(transaction).await?;
        // The successful return includes positively reconciled ambiguous commits.
        // A hint grants no authority; discovery and claims still use durable state.
        if wake || retirement.is_some() {
            self.sandbox_admitted.notify_one();
        }
        if parent_ready {
            self.agent_admitted.notify_one();
            self.agent_parent_ready.notify_waiters();
            self.access_admitted.notify_one();
        }
        Ok(SandboxTransactionOutcome::Applied)
    }
}

impl MongoSandboxStore {
    async fn commit_aggregate_transaction(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<Option<RetirementReceipt>, SandboxTransactionError> {
        validate_transaction(&transaction)?;
        use layer2_core::sandbox::{SandboxOrigin, SandboxStatus};
        let launch_repair = matches!(
            &transaction,
            SandboxTransaction::SaveSandboxAndAppend { sandbox, event, .. }
                if matches!(&sandbox.origin, SandboxOrigin::Trigger { .. })
                    && sandbox.status == SandboxStatus::Provisioning
                    && matches!(event, SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Failed, to: SandboxStatus::Provisioning
                    })
        );
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let mut session = match self.client.start_session().await {
                Ok(session) => session,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string()).into()),
            };
            let measure = launch_repair.then(|| {
                Transaction::begin(MajorOpKind::ProvisionSandbox, TransactionPhase::Admission)
            });
            if let Err(error) = start_transaction(&mut session).await {
                finish_if_measured(measure, TransactionOutcome::Aborted);
                if is_transient(&error) {
                    last_transient = Some(error.to_string());
                    continue;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()).into());
            }
            let receipt = match apply_transaction(self, &mut session, &transaction).await {
                Ok(receipt) => receipt,
                Err(ApplyError::Domain(error)) => {
                    abort_aggregate_attempt(&mut session, measure, TransactionOutcome::Refused)
                        .await;
                    return Err(error.into());
                }
                Err(ApplyError::Driver(error))
                    if crate::store::native_retirement_action::retryable_body_error(&error) =>
                {
                    abort_aggregate_attempt(&mut session, measure, TransactionOutcome::Aborted)
                        .await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Driver(error)) => {
                    abort_aggregate_attempt(&mut session, measure, TransactionOutcome::Aborted)
                        .await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()).into());
                }
            };
            if let Err(error) = command_revival::require_current(&transaction) {
                abort_aggregate_attempt(&mut session, measure, TransactionOutcome::Refused).await;
                return Err(error.into());
            }
            let mut retirement = match &receipt {
                Receipt::SaveWorkspace(_, Some(RetirementOutcome::Sealed(receipt))) => {
                    Some(receipt.clone())
                }
                _ => None,
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    finish_if_measured(measure, TransactionOutcome::Committed);
                    return Ok(retirement);
                }
                CommitOutcome::Retry(error) => {
                    finish_if_measured(measure, TransactionOutcome::Aborted);
                    last_transient = Some(error.to_string());
                }
                CommitOutcome::Unknown(error) => {
                    let Some(snapshot_time) = session.operation_time() else {
                        finish_if_measured(measure, TransactionOutcome::Unconfirmed);
                        return Err(SandboxTransactionError::Unresolved(format!(
                            "sandbox transaction commit remained unknown without an operation time: {error}"
                        )));
                    };
                    let commit_error = error.to_string();
                    let unresolved = commit_error.clone();
                    let store = self.clone();
                    let result = wait_for_reconciliation("sandbox transaction", async move {
                        if reconcile(
                            &store,
                            &transaction,
                            &receipt,
                            snapshot_time,
                            &mut retirement,
                        )
                        .await
                        .map_err(|error| SandboxTransactionError::Unresolved(error.to_string()))?
                        {
                            Ok(retirement)
                        } else {
                            Err(SandboxTransactionError::Unresolved(format!(
                                "sandbox transaction commit remained unknown: {unresolved}"
                            )))
                        }
                    })
                    .await
                    .map_err(|deadline| {
                        SandboxTransactionError::Unresolved(format!(
                            "{deadline}; ambiguous commit: {commit_error}"
                        ))
                    });
                    let outcome = if matches!(result, Ok(Ok(_))) {
                        TransactionOutcome::ConfirmedByReadback
                    } else {
                        TransactionOutcome::Unconfirmed
                    };
                    finish_if_measured(measure, outcome);
                    return result?;
                }
                CommitOutcome::Failed(error) => {
                    finish_if_measured(measure, TransactionOutcome::Aborted);
                    return Err(SandboxTransactionError::Unresolved(error.to_string()));
                }
            }
        }
        Err(SandboxTransactionError::Aborted(format!(
            "sandbox transaction exhausted its retry budget: {}",
            last_transient.unwrap_or_else(|| "no driver result".into())
        )))
    }
}

async fn abort_aggregate_attempt(
    session: &mut ClientSession,
    measure: Option<Transaction>,
    outcome: TransactionOutcome,
) {
    let outcome = match session.abort_guarded().await {
        Ok(()) => outcome,
        Err(_) => TransactionOutcome::Unconfirmed,
    };
    finish_if_measured(measure, outcome);
}

fn finish_if_measured(measure: Option<Transaction>, outcome: TransactionOutcome) {
    if let Some(measure) = measure {
        measure.finish(outcome);
    }
}
