//! The steps of a Pause or Revive command that belong to other owners of this store.

use cma_core_store::credit_standing::CreditPreflight;
use cma_core_store::sandbox_transactions::command_successor::{
    CommandSuccession, LifecycleAdmission, ShardOwner,
};
pub(in crate::store) use cma_core_store::sandbox_transactions::lifecycle_command::retained_command_epoch;
use cma_core_store::sandbox_transactions::lifecycle_command::{
    revive_needs_credit, LifecycleCommandCalls, StoredEvent,
};
use cma_core_store::sandbox_transactions::lost_revive::{
    LifecycleCommandReceipt, LostReviveRecords,
};
use futures_util::future::BoxFuture;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::control::SandboxControlRecord;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    SandboxLifecycleCommand, SandboxLifecycleCommandResult, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, Sandbox, SandboxEventKind};
use mongodb::bson::Document;
use mongodb::ClientSession;

use super::admission_calls::pause_calls;
use super::agents::AuditedLog;
use super::credit::GuardedCreditPause;
use super::revive::admission_calls;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::agent_ownership::active_member;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_receiver_pause::RevivePauseProof;
use crate::store::sandbox_events::append_in_transaction;
use crate::store::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};
use crate::store::sandbox_transactions::{check_credit, ApplyError};
use crate::store::sandbox_usage::save::record_saved;
use crate::store::sandboxes::sandbox_replacement_fields;

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;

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

fn await_event(
    reader: BoxFuture<'static, StoredEvent>,
) -> BoxFuture<'static, Result<StoredEvent, String>> {
    Box::pin(wait_for_reconciliation("Sandbox lifecycle command", reader))
}

fn command_calls<'a>(
) -> LifecycleCommandCalls<MongoSandboxStore, AuditedLog, GuardedCreditPause<'a>, RevivePauseProof>
{
    LifecycleCommandCalls {
        credit: |store, current| Box::pin(store.lifecycle_revive_credit(current)),
        open: |store, member| {
            Box::pin(async move {
                store
                    .open_admitted_session(member, store_deadline(), "lost_revive")
                    .await
                    .map_err(AdmittedOpenError::into_conflict::<SandboxStoreError>)
            })
        },
        encode: sandbox_replacement_fields,
        active_member: |store, startup| {
            store.agent_ownership.as_ref()?;
            let (_, _, members) = store.reconciliation_collections();
            Some((members, active_member(startup)))
        },
        check_credit,
        record_saved: |store, session, sandbox, expected_revision| {
            Box::pin(async move {
                record_saved(store, session, sandbox, expected_revision)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        append_event: |store, session, sandbox, at, event| {
            Box::pin(async move {
                append_in_transaction(store, session, sandbox, at, event)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        await_readback: await_event,
        wake: MongoSandboxStore::notify_sandbox_admitted,
        pause: pause_calls(),
        revive: admission_calls(),
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn commit_retained_lifecycle_command(
        &self,
        current: &Sandbox,
        command: &SandboxLifecycleCommand,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
        let authority = LifecycleAdmission::Command;
        self.core()
            .commit_lifecycle_command(self, current, command, authority, &command_calls())
            .await
    }

    pub(in crate::store) async fn admit_after_lost_revive(
        &self,
        current: &Sandbox,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        self.core()
            .admit_after_lost_revive(self, current, scope, &command_calls())
            .await
    }

    pub(super) async fn confirm_lifecycle_command(
        &self,
        session: &ClientSession,
        receipt: LifecycleCommandReceipt,
        error: mongodb::error::Error,
    ) -> Result<(), SandboxStoreError> {
        self.core()
            .confirm_lifecycle_command(session, receipt, error, await_event)
            .await
    }

    // formal: blocked — Read the standing of the payer when the Revive may start a runtime. | MongoDB driver | Decided by cma_sandbox_domain::owner_pause::revive_may_write. A failed read asks again inside the transaction. | durable_revive_reservation_checks_fresh_credit_after_exact_replay
    pub(in crate::store) async fn lifecycle_revive_credit(
        &self,
        current: &Sandbox,
    ) -> Option<CreditPreflight> {
        if !revive_needs_credit(current) {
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
        let authority = LifecycleAdmission::DurableControl(record);
        self.core()
            .stage_lifecycle_command(
                self,
                scope,
                (current, command),
                authority,
                credit,
                &command_calls(),
            )
            .await
            .map(|(outcome, _)| outcome)
    }

    pub(super) async fn mark_lifecycle_command(
        &self,
        session: &mut ClientSession,
        row: &Document,
        sandbox: &Sandbox,
        at: &str,
        kind: SandboxEventKind,
    ) -> Result<LifecycleCommandReceipt, ApplyError> {
        self.core()
            .mark_lifecycle_command(session, row, sandbox, at, kind)
            .await
    }
}
