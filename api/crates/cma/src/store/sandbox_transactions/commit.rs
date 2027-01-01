use super::*;

pub(in crate::store) use takeover_guards::settled_revive_mint;

pub(super) mod launch_grant_repair {
    use super::*;
    use crate::store::sandbox_credit_admission_rules::launch_repair_needs_credit;
    use cma_core_store::guarded::lifecycle_admission_filter;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::SandboxStore;
    use layer2_core::sandbox::{Sandbox, SandboxOrigin, SandboxStatus};
    use layer2_core::{sandbox_shard_id, DeterministicKeyTree};
    use mongodb::bson::{self, Bson, Document};

    fn conflict() -> SandboxStoreError {
        SandboxStoreError::Conflict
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

    // formal: blocked — Refresh standing outside the transaction for an eligible repair of the exact persisted predecessor. | MongoDB | Apply launch_repair_needs_credit to both owners and origins, the observed and expected revisions, and the aggregate repair result. | launch_grant_repair_checks_fresh_credit_and_replays_without_rechecking
    pub(super) async fn credit_preflight(
        store: &MongoSandboxStore,
        candidate: &Sandbox,
        expected_revision: u64,
    ) -> Option<CreditPreflight> {
        store.credit_standing()?;
        let current = store.get_sandbox(&candidate.id).await.ok()??;
        if !launch_repair_needs_credit(
            current.owner.as_str(),
            candidate.owner.as_str(),
            &current.origin,
            &candidate.origin,
            current.revision,
            expected_revision,
            current.service_grant_failure_is_repairable(),
        ) {
            return None;
        }
        store
            .fresh_runtime_credit(&current.owner)
            .await
            .ok()
            .flatten()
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
        let epoch =
            cma_core_store::sandbox_transactions::launch_repair_readback::launch_repair_epoch(
                row.get("owner_epoch"),
                current.operation_lease().is_some(),
            )?;
        let generation = signed(
            current.lifecycle.runtime_generation_high_water,
            "runtime_generation",
        )
        .map_err(SandboxStoreError::Corrupt)?;
        let target =
            cma_core_store::sandbox_transactions::launch_repair_readback::launch_repair_target(
                row, current,
            )?;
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
        .map_err(cma_core_store::sandbox_transactions::operation_phase::guarded_error)?;
        Ok(Some(filter))
    }
}

pub(super) mod takeover_guards;
#[cfg(test)]
mod terminal_fixtures;

use super::abort_attempt;
use crate::telemetry::work::lifecycle::{
    MajorOpKind, Transaction, TransactionOutcome, TransactionPhase,
};
use layer2_core::sandbox::store::{SandboxTransactionError, SandboxTransactionOutcome};

#[async_trait::async_trait]
impl SandboxTransactionStore for MongoSandboxStore {
    async fn command_revival_admission(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<Option<(String, std::time::SystemTime)>, SandboxStoreError> {
        let Some(member) = self.command_revival_member(sandbox)? else {
            return Ok(None);
        };
        let now = self.sandbox_phases("paused").server_time_ms().await?;
        let admitted_at = u64::try_from(now)
            .ok()
            .and_then(|ms| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_millis(ms)))
            .ok_or(SandboxStoreError::InvalidTransaction(
                "invalid revival time",
            ))?;
        Ok(Some((member, admitted_at)))
    }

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
        self.retire_sandbox_by_id(
            &sandbox.owner,
            &sandbox.id,
            requested_at,
            false,
            Some(sandbox),
            |id, _| self.notify_sandbox_admitted(id),
        )
        .await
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
            self.notify_sandbox_admitted(&sandbox.id);
        })
        .await
    }

    async fn try_retire_owned_sandbox_direct(
        &self,
        owner: &layer2_core::SubjectId,
        id: &layer2_core::SandboxId,
        requested_at: &str,
    ) -> Result<Option<layer2_core::sandbox::Sandbox>, SandboxStoreError> {
        self.retire_owner_sandbox_by_id(owner, id, requested_at, true, |_, _| {
            self.notify_sandbox_admitted(id);
        })
        .await
        .map(Some)
    }

    async fn try_retire_owned_sandbox_with_claim(
        &self,
        owner: &layer2_core::SubjectId,
        id: &layer2_core::SandboxId,
        requested_at: &str,
        claim: &layer2_core::OperationClaim,
        encode_outcome: std::sync::Arc<layer2_core::sandbox::store::RetireOutcomeEncoder>,
    ) -> Result<layer2_core::sandbox::store::DirectRetireWithClaim, SandboxStoreError> {
        self.retire_owner_sandbox_with_claim(
            owner,
            id,
            requested_at,
            claim,
            encode_outcome,
            |_, _| {
                self.notify_sandbox_admitted(id);
            },
        )
        .await
    }

    async fn commit(&self, transaction: SandboxTransaction) -> Result<(), SandboxStoreError> {
        Ok(self.commit_with_outcome(transaction).await.map(|_| ())?)
    }

    async fn commit_with_outcome(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<SandboxTransactionOutcome, SandboxTransactionError> {
        let sandbox_id = match &transaction {
            SandboxTransaction::CreateWorktreeAndAgent { agent, .. } => agent.sandbox_id.clone(),
            SandboxTransaction::SaveSandboxAndAppend { sandbox, .. } => sandbox.id.clone(),
            SandboxTransaction::SaveWorkspaceAndAppend { workspace, .. } => {
                workspace.sandbox_id.clone()
            }
        };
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
        let sandbox_became_active = matches!(
            &transaction,
            SandboxTransaction::SaveSandboxAndAppend { sandbox, event, .. }
                if sandbox.status == layer2_core::sandbox::SandboxStatus::Active
                    && sandbox.credential.delivered
                    && matches!(event, SandboxEventKind::StatusChanged { from, to }
                        if *from != layer2_core::sandbox::SandboxStatus::Active
                            && *to == layer2_core::sandbox::SandboxStatus::Active)
        );
        let parent_ready = sandbox_became_active
            || matches!(
                &transaction,
                SandboxTransaction::SaveWorkspaceAndAppend { workspace, event, .. }
                    if workspace.status == WorkspaceStatus::Ready
                        && matches!(event, SandboxEventKind::WorkspaceReady { .. })
            );
        let retirement = self.commit_aggregate_transaction(transaction).await?;
        // The successful return includes positively reconciled ambiguous commits.
        // A hint grants no authority; discovery and claims still use durable state.
        if wake || retirement.is_some() {
            self.notify_sandbox_admitted(&sandbox_id);
        }
        if parent_ready {
            self.notify_agent_admitted(&sandbox_id);
            if sandbox_became_active {
                self.notify_workspace_admitted(&sandbox_id);
            }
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
        let (launch_repair, credit) = match &transaction {
            SandboxTransaction::SaveSandboxAndAppend {
                sandbox,
                expected_revision,
                event:
                    SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Failed,
                        to: SandboxStatus::Provisioning,
                    },
                ..
            } if matches!(&sandbox.origin, SandboxOrigin::Trigger { .. })
                && sandbox.status == SandboxStatus::Provisioning =>
            {
                (
                    true,
                    launch_grant_repair::credit_preflight(self, sandbox, *expected_revision).await,
                )
            }
            SandboxTransaction::SaveSandboxAndAppend {
                command_revival: Some(authorization),
                ..
            } => (
                false,
                command_revival::credit_preflight(self, authorization).await,
            ),
            _ => (false, None),
        };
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
            let measurement = launch_repair.then(|| {
                Transaction::begin(MajorOpKind::ProvisionSandbox, TransactionPhase::Admission)
            });
            let scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) if is_transient(&error) => {
                    finish_aggregate_attempt(measurement, TransactionOutcome::Aborted);
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(error) => {
                    finish_aggregate_attempt(measurement, TransactionOutcome::Unconfirmed);
                    return Err(SandboxStoreError::Unavailable(error.to_string()).into());
                }
            };
            let receipt = match apply_transaction(self, scope, &transaction, credit.as_ref()).await
            {
                Ok(receipt) => receipt,
                Err(ApplyError::Domain(error)) => {
                    let _ =
                        abort_attempt(&mut session, measurement, TransactionOutcome::Refused).await;
                    return Err(error.into());
                }
                Err(ApplyError::Driver(error))
                    if crate::store::native_retirement_action::retryable_body_error(&error) =>
                {
                    let _ =
                        abort_attempt(&mut session, measurement, TransactionOutcome::Aborted).await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Driver(error)) => {
                    let _ =
                        abort_attempt(&mut session, measurement, TransactionOutcome::Unconfirmed)
                            .await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()).into());
                }
            };
            if let Err(error) = command_revival::require_current(&transaction) {
                let _ = abort_attempt(&mut session, measurement, TransactionOutcome::Refused).await;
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
                    finish_aggregate_attempt(measurement, TransactionOutcome::Committed);
                    return Ok(retirement);
                }
                CommitOutcome::Retry(error) => {
                    finish_aggregate_attempt(measurement, TransactionOutcome::Aborted);
                    last_transient = Some(error.to_string());
                }
                CommitOutcome::Unknown(error) => {
                    let Some(snapshot_time) = session.operation_time() else {
                        finish_aggregate_attempt(measurement, TransactionOutcome::Unconfirmed);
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
                    finish_aggregate_attempt(measurement, outcome);
                    return result?;
                }
                CommitOutcome::Failed(error) => {
                    finish_aggregate_attempt(measurement, TransactionOutcome::Unconfirmed);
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

fn finish_aggregate_attempt(measurement: Option<Transaction>, outcome: TransactionOutcome) {
    if let Some(measurement) = measurement {
        measurement.finish(outcome);
    }
}
