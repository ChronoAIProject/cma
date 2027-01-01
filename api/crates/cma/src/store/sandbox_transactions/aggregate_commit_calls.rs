//! The port of the Sandbox transactions and the steps that belong to other owners of this store.

use cma_core_store::sandbox_transactions::aggregate_commit::{
    changed_sandbox, revival_admitted_at,
    rules::{CommitWakes, SavePayer},
    AggregateCalls, TransactionPayer,
};
use layer2_core::sandbox::store::{
    SandboxTransaction, SandboxTransactionError, SandboxTransactionOutcome, SandboxTransactionStore,
};

use super::*;
use crate::store::agent_lifecycle_operations::LifecycleRecord;
use crate::store::sandbox_credit_admission_rules::launch_repair_needs_credit;
use crate::telemetry::work::lifecycle::{MajorOpKind, Transaction, TransactionPhase};

fn aggregate_calls() -> AggregateCalls<
    MongoSandboxStore,
    crate::store::outbox_debts::GuardRef,
    LifecycleRecord,
    Transaction,
> {
    AggregateCalls {
        read_sandbox,
        read_agent,
        create_owns_workspace: MongoSandboxStore::create_owns_workspace,
        measure: || Transaction::begin(MajorOpKind::ProvisionSandbox, TransactionPhase::Admission),
        credit: |store, payer| Box::pin(credit_preflight(store, payer)),
        repeatable: crate::store::native_retirement_action::retryable_body_error,
        save: save_calls,
        failure: repository_failure_calls::failure_calls(),
        append_event: |store, session, sandbox_id, at, kind| {
            Box::pin(async move {
                append_in_transaction(store, session, sandbox_id, at, kind)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        read_guard: |store, session, guard| Box::pin(launch_guard_read(store, session, guard)),
        read_seal: repository_failure_calls::read_seal,
        await_readback: |readback| {
            Box::pin(wait_for_reconciliation("sandbox transaction", readback))
        },
    }
}

// formal: blocked — Read the standing of the payer that the rule named. | MongoDB and async function | Decided by cma_core_store::sandbox_transactions::aggregate_commit::rules::save_payer. | launch_grant_repair_checks_fresh_credit_and_replays_without_rechecking
async fn credit_preflight(
    store: &MongoSandboxStore,
    payer: TransactionPayer<'_>,
) -> Option<CreditPreflight> {
    match payer {
        SavePayer::Launch((sandbox, expected_revision)) => {
            launch_credit_preflight(store, sandbox, expected_revision).await
        }
        SavePayer::Command(proof) => command_revival_calls::credit_preflight(store, proof).await,
        SavePayer::Nobody => None,
    }
}

// formal: blocked — Refresh standing outside the transaction for an eligible repair of the exact persisted predecessor. | MongoDB | Apply launch_repair_needs_credit to both owners and origins, the observed and expected revisions, and the aggregate repair result. | launch_grant_repair_checks_fresh_credit_and_replays_without_rechecking
async fn launch_credit_preflight(
    store: &MongoSandboxStore,
    candidate: &layer2_core::sandbox::Sandbox,
    expected_revision: u64,
) -> Option<CreditPreflight> {
    store.credit_standing()?;
    let current = layer2_core::sandbox::store::SandboxStore::get_sandbox(store, &candidate.id)
        .await
        .ok()??;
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

pub(super) fn routed_member(
    store: &MongoSandboxStore,
    sandbox: &layer2_core::sandbox::Sandbox,
) -> Result<String, SandboxStoreError> {
    let bucket = layer2_core::sandbox_shard_id(sandbox.id.as_str());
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
        Ok(Some((member, revival_admitted_at(now)?)))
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
        let now = self.sandbox_phases("failed").server_time_ms().await?;
        cma_core_store::sandbox_transactions::launch_grant_repair::repair_lease(
            sandbox,
            launch_id,
            routed_member(self, sandbox)?,
            now,
        )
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
        let sandbox_id = changed_sandbox(&transaction);
        let wakes = self
            .core()
            .commit_aggregate(self, transaction, aggregate_calls())
            .await?;
        self.wake(&sandbox_id, wakes);
        Ok(SandboxTransactionOutcome::Applied)
    }
}

impl MongoSandboxStore {
    /// A hint grants no authority; discovery and claims still use durable state.
    fn wake(&self, sandbox_id: &layer2_core::SandboxId, wakes: CommitWakes) {
        if wakes.sandbox {
            self.notify_sandbox_admitted(sandbox_id);
        }
        if wakes.agents {
            self.notify_agent_admitted(sandbox_id);
        }
        if wakes.workspaces {
            self.notify_workspace_admitted(sandbox_id);
        }
        if wakes.agents {
            self.agent_parent_ready.notify_waiters();
            self.access_admitted.notify_one();
        }
    }
}
