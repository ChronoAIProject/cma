//! Recover a Revive whose runtime was lost and confirm its command receipt.

use super::lost_revive_rules::{
    command_receipt_named, lost_revive_child, lost_revive_recoverable, revive_rollback_dispatch,
    LostReviveChild, LostReviveLease,
};
use super::{conflict, corrupt, ApplyError};
use crate::guarded::lifecycle_admission_filter;
use crate::lifecycle_transaction::readback_rules::recorded_effect_confirmed;
use crate::retained_provider_readback::revive_readback::RetainedReviveRecords;
use crate::sandbox_storage::event_records::{event_id, read_event};
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;
use cma_kit_mongo::signed;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, SandboxEvent, SandboxStatus};
use mongodb::bson::{self, doc, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;
use std::future::Future;

/// Whether a paused Sandbox still holds the rollback of its lost runtime.
// formal: core — Observe the parked parent and its retained rollback lease. | sandbox_transactions::lost_revive_rules::lost_revive_recoverable
pub fn can_recover_lost_revive(sandbox: &Sandbox) -> bool {
    lost_revive_recoverable(
        sandbox.status == SandboxStatus::Paused,
        sandbox.runtime.is_some(),
        sandbox.in_flight_operation().is_some(),
        sandbox.operation_lease().map(|lease| LostReviveLease {
            phase: lease.phase,
            runtime_lost: sandbox.is_runtime_loss_revive(lease),
        }),
    )
}

/// The decoders of a retained Revive and the lease of its paused children.
pub trait LostReviveRecords: RetainedReviveRecords {
    /// The child lease under this Revive. Only the abandoned one may be replaced.
    fn revive_child_lease(
        &self,
        agent: &Agent,
        revive: &ActiveOpLease,
        abandoned: Option<&ActiveOpLease>,
    ) -> Result<ActiveOpLease, SandboxStoreError>;
}

/// The event and digest that one lifecycle command stored with its transaction.
pub struct LifecycleCommandReceipt {
    pub event: SandboxEvent,
    pub digest: String,
}

impl LifecycleCommandReceipt {
    // formal: core — Compare the stored digest string with this receipt. | sandbox_transactions::lost_revive_rules::command_receipt_named
    pub fn matches_digest(&self, row: &Document) -> bool {
        command_receipt_named(row.get_str("lifecycle_command_receipt").ok(), &self.digest)
    }

    /// Accept an unknown commit only from the stored event with this exact receipt.
    // formal: blocked — Without the receipt the commit stays unknown. An event that differs from its receipt is corrupt. | BSON event record | sandbox_transactions::lost_revive_rules::command_receipt_named, lifecycle_transaction::readback_rules::recorded_effect_confirmed
    pub fn confirm(
        &self,
        row: Option<Document>,
        error: mongodb::error::Error,
    ) -> Result<(), SandboxStoreError> {
        let row = row
            .filter(|row| self.matches_digest(row))
            .ok_or_else(|| unavailable(error))?;
        if !recorded_effect_confirmed(Some(read_event(&row)? == self.event)) {
            return Err(SandboxStoreError::Corrupt(
                "Sandbox lifecycle receipt disagrees with its event".into(),
            ));
        }
        Ok(())
    }
}

impl CoreStore {
    /// The parked child leases follow the automatic parent successor. Compare
    /// each child independently so Stop or Delete can win without being preempted.
    // formal: blocked — Replace each parked child lease only at its exact revision, fence and lease, and keep one that already follows this Revive. | MongoDB driver, BSON and Agent aggregates | sandbox_transactions::lost_revive_rules::lost_revive_child, worktrees::rules::cas_matched_one
    pub async fn readmit_lost_revive_agents(
        &self,
        records: &impl LostReviveRecords,
        session: &mut ClientSession,
        previous: &Sandbox,
        revive: &ActiveOpLease,
    ) -> Result<(), ApplyError> {
        let abandoned = previous.operation_lease().ok_or_else(conflict)?;
        let agents = self
            .read_paused_revive_agents(records, previous, session)
            .await?;
        for agent in agents {
            let successor = records
                .revive_child_lease(&agent, revive, Some(abandoned))
                .map_err(ApplyError::Domain)?;
            let mut predicate = doc! {
                "sandbox_id": previous.id.as_str(),
                "owner": previous.owner.as_str(),
                "revision": signed(agent.revision, "Agent revision").map_err(corrupt)?,
            };
            let parked = agent.operation_lease();
            match lost_revive_child(parked.map(|parked| *parked == successor)) {
                LostReviveChild::Keep => continue,
                LostReviveChild::Install => {}
                LostReviveChild::Replace => {
                    let parked = parked.ok_or_else(conflict)?;
                    predicate.insert(
                        "op_lease",
                        bson::serialize_to_document(parked).map_err(corrupt)?,
                    );
                }
            }
            let previous_fence = agent.operation_fence();
            let filter = lifecycle_admission_filter(
                agent.id.as_str(),
                (previous_fence != 0).then_some(previous_fence),
                AgentStatus::Paused.as_str(),
                predicate,
            )?;
            let lease = bson::serialize_to_document(&successor).map_err(corrupt)?;
            let installed = self
                .agents()
                .update_one(filter, doc! { "$set": { "op_lease": lease } })
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if !cas_matched_one(installed.matched_count) {
                return Err(conflict());
            }
        }
        Ok(())
    }

    /// Whether the dispatched Revive of a lost runtime must roll back now.
    // formal: blocked — Ask MongoDB for the exact dispatched lease and compare its deadline with the server clock. | MongoDB driver, server clock and Sandbox aggregate | sandbox_transactions::lost_revive_rules::revive_rollback_dispatch
    pub async fn dispatched_revive_rollback_due(
        &self,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
    ) -> Result<bool, SandboxStoreError> {
        if !revive_rollback_dispatch(
            sandbox.status == SandboxStatus::Reviving,
            sandbox.runtime.is_some(),
            sandbox.in_flight_operation() == Some(lease),
            sandbox.is_runtime_loss_revive(lease),
        ) {
            return Ok(false);
        }
        let revision =
            signed(sandbox.revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
        let fence = signed(lease.op_fence, "Sandbox fence").map_err(SandboxStoreError::Corrupt)?;
        Ok(self
            .sandboxes()
            .find_one(doc! {
                "_id": sandbox.id.as_str(),
                "revision": revision,
                "status": SandboxStatus::Reviving.as_str(),
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": fence,
                "op_revive_dispatch": { "$type": "object" },
                "$or": [
                    doc! { "op_lease.phase": "fencing_rollback" },
                    doc! { "op_lease.phase": "executing", "$expr": {
                        "$lte": ["$op_lease.deadline_at_ms", { "$toLong": "$$NOW" }]
                    }},
                ],
            })
            .projection(doc! { "_id": 1 })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .is_some())
    }

    /// Read the event of an unknown commit at its operation time. The caller bounds the wait.
    // formal: no decision — Without an operation time the original error is returned. Otherwise read the event that names this receipt.
    pub fn lifecycle_command_reader(
        &self,
        receipt: &LifecycleCommandReceipt,
        session: &ClientSession,
        error: &mongodb::error::Error,
    ) -> Result<
        impl Future<Output = mongodb::error::Result<Option<Document>>> + Send + 'static,
        SandboxStoreError,
    > {
        let at = session
            .operation_time()
            .ok_or_else(|| unavailable(error.clone()))?;
        let client = self.database().client().clone();
        let events = self.sandbox_events();
        let predicate = doc! {
            "_id": event_id(&receipt.event.sandbox_id, receipt.event.seq),
            "lifecycle_command_receipt": &receipt.digest,
        };
        Ok(async move {
            let mut session = client.start_session().await?;
            session.advance_operation_time(at);
            events
                .find_one(predicate)
                .session(&mut session)
                .read_concern(ReadConcern::majority())
                .await
        })
    }
}

// formal: no decision — Construct the existing unavailable error.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
