//! Recover a Revive whose runtime was lost and confirm its command receipt.

use super::lost_revive_rules::{
    command_receipt_named, lost_revive_child, lost_revive_recoverable, previous_admission_fence,
    revive_rollback_dispatch, LostReviveChild, LostReviveLease,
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
    // formal: blocked — Without the receipt the commit stays unknown. An event that differs from its receipt is corrupt. | BSON event record | Decided by sandbox_transactions::lost_revive_rules::command_receipt_named and lifecycle_transaction::readback_rules::recorded_effect_confirmed. | lost_revive::an_unknown_commit_is_confirmed_only_by_its_own_event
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
    // formal: blocked — Replace each parked child lease only at its exact revision, fence and lease, and keep one that already follows this Revive. | MongoDB driver, BSON and Agent aggregates | Decided by sandbox_transactions::lost_revive_rules::lost_revive_child, sandbox_transactions::lost_revive_rules::previous_admission_fence and worktrees::rules::cas_matched_one. | unanswered_reads::an_unread_parent_does_not_continue_a_lost_revive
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
            match lost_revive_child(
                agent.operation_lease(),
                &successor,
                |parked: &ActiveOpLease, successor: &ActiveOpLease| parked == successor,
            ) {
                LostReviveChild::Keep => continue,
                LostReviveChild::Install => {}
                LostReviveChild::Replace(parked) => {
                    predicate.insert(
                        "op_lease",
                        bson::serialize_to_document(parked).map_err(corrupt)?,
                    );
                }
            }
            let filter = lifecycle_admission_filter(
                agent.id.as_str(),
                previous_admission_fence(agent.operation_fence()),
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
    // formal: blocked — Ask MongoDB for the exact dispatched lease and compare its deadline with the server clock. | MongoDB driver, server clock and Sandbox aggregate | Decided by sandbox_transactions::lost_revive_rules::revive_rollback_dispatch. | unanswered_reads::an_unread_parent_does_not_continue_a_lost_revive
    pub async fn dispatched_revive_rollback_due(
        &self,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
    ) -> Result<bool, SandboxStoreError> {
        if !revive_rollback_dispatch(
            sandbox.status,
            sandbox.runtime.is_some(),
            sandbox.in_flight_operation(),
            lease,
            |current: &ActiveOpLease, dispatched: &ActiveOpLease| current == dispatched,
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
    // formal: no decision — Read the event that names this receipt.
    pub fn lifecycle_command_reader(
        &self,
        receipt: &LifecycleCommandReceipt,
        session: &ClientSession,
        error: &mongodb::error::Error,
    ) -> Result<
        impl Future<Output = mongodb::error::Result<Option<Document>>> + Send + 'static,
        SandboxStoreError,
    > {
        self.commit_reader(
            self.sandbox_events(),
            session,
            recorded_event_filter(receipt),
            error,
        )
    }
}

// formal: no decision — Construct the existing unavailable error.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: blocked — Name the event of a command with its receipt. | BSON | No choice here. The filter holds the comparison. | lost_revive::the_readback_names_the_event_and_its_receipt
#[doc(hidden)]
pub fn recorded_event_filter(receipt: &LifecycleCommandReceipt) -> Document {
    doc! {
        "_id": event_id(&receipt.event.sandbox_id, receipt.event.seq),
        "lifecycle_command_receipt": &receipt.digest,
    }
}
