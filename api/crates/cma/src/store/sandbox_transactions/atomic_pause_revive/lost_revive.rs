use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{AgentStatus, Sandbox, SandboxStatus};
use layer3_adapter::{RuntimeTransitionAction, RuntimeTransitionPermit};
use mongodb::bson::{self, doc, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::super::{conflict, corrupt, db_unavailable, guarded_error, ReviveBatchDispatch};

pub(super) fn can_recover(sandbox: &Sandbox) -> bool {
    sandbox.status == SandboxStatus::Paused
        && sandbox.runtime.is_none()
        && sandbox.in_flight_operation().is_none()
        && sandbox.operation_lease().is_some_and(|lease| {
            lease.phase == OpExecPhase::FencingRollback && sandbox.is_runtime_loss_revive(lease)
        })
}

impl MongoSandboxStore {
    /// The parked child leases follow the automatic parent successor. Compare
    /// each child independently so Stop or Delete can win without being preempted.
    pub(super) async fn readmit_lost_revive_agents(
        &self,
        session: &mut ClientSession,
        previous: &Sandbox,
        revive: &ActiveOpLease,
    ) -> Result<(), ApplyError> {
        let abandoned = previous.operation_lease().ok_or_else(conflict)?;
        let encode = |error: bson::error::Error| corrupt(error.to_string());
        let duration =
            i64::try_from(revive.op_kind.hard_deadline().as_millis()).map_err(|_| conflict())?;
        let admitted_at = revive
            .deadline_at_ms
            .checked_sub(duration)
            .ok_or_else(conflict)?;
        for agent in self.read_paused_revive_agents(previous, session).await? {
            let Some(parked) = agent.operation_lease().filter(|parked| {
                parked.op_kind == abandoned.op_kind && parked.op_id == abandoned.op_id
            }) else {
                continue;
            };
            let successor = ActiveOpLease::successor(
                Some(parked),
                revive.op_id.clone(),
                revive.op_kind,
                revive.owner_member.clone(),
                admitted_at,
            )
            .ok_or_else(conflict)?;
            let filter = lifecycle_admission_filter(
                agent.id.as_str(),
                Some(parked.op_fence),
                AgentStatus::Paused.as_str(),
                doc! {
                    "sandbox_id": previous.id.as_str(),
                    "owner": previous.owner.as_str(),
                    "revision": signed(agent.revision, "Agent revision").map_err(corrupt)?,
                    "op_lease": bson::serialize_to_document(parked).map_err(encode)?,
                },
            )
            .map_err(guarded_error)?;
            let installed = self.agents
                .update_one(
                    filter,
                    doc! { "$set": { "op_lease": bson::serialize_to_document(&successor).map_err(encode)? } },
                )
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            if installed.matched_count != 1 {
                return Err(conflict());
            }
        }
        Ok(())
    }

    pub(crate) async fn dispatched_revive_rollback_due(
        &self,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
    ) -> Result<bool, SandboxStoreError> {
        if sandbox.status != SandboxStatus::Reviving
            || sandbox.runtime.is_some()
            || sandbox.in_flight_operation() != Some(lease)
            || !sandbox.is_runtime_loss_revive(lease)
        {
            return Ok(false);
        }
        let revision =
            signed(sandbox.revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
        let fence = signed(lease.op_fence, "Sandbox fence").map_err(SandboxStoreError::Corrupt)?;
        Ok(self
            .sandboxes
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
            .map_err(db_unavailable)?
            .is_some())
    }

    pub(super) async fn confirm_lifecycle_command(
        &self,
        session: &ClientSession,
        receipt: super::LifecycleCommandReceipt,
        error: mongodb::error::Error,
    ) -> Result<(), SandboxStoreError> {
        let at = session
            .operation_time()
            .ok_or_else(|| db_unavailable(error.clone()))?;
        let client = self.client.clone();
        let events = self.sandbox_events.clone();
        let predicate = doc! {
            "_id": crate::store::sandbox_events::event_id(&receipt.event.sandbox_id, receipt.event.seq),
            "lifecycle_command_receipt": &receipt.digest,
        };
        let row = crate::store::sandbox_mongo::wait_for_reconciliation(
            "Sandbox lifecycle command",
            async move {
                let mut session = client.start_session().await?;
                session.advance_operation_time(at);
                events
                    .find_one(predicate)
                    .session(&mut session)
                    .read_concern(ReadConcern::majority())
                    .await
            },
        )
        .await
        .map_err(SandboxStoreError::Unavailable)?
        .map_err(db_unavailable)?
        .filter(|row| receipt.matches_digest(row))
        .ok_or_else(|| db_unavailable(error))?;
        if crate::store::sandbox_events::read_event(&row)? != receipt.event {
            return Err(SandboxStoreError::Corrupt(
                "Sandbox lifecycle receipt disagrees with its event".into(),
            ));
        }
        Ok(())
    }
}

/// The terminal Op 7 write records the abandoned dispatch and advances the
/// suspended binding to the attempted generation only after proving no compute
/// survives there. The Resume permit still identifies the earlier predecessor.
pub(super) fn settled_loss_rollback(sandbox: &Sandbox, row: &Document) -> Result<bool, ApplyError> {
    if row.get_str("op_committed_phase").ok() != Some("fencing_rollback")
        || row.get_str("op_revive_rollback_sha256").is_err()
    {
        return Ok(false);
    }
    if !row.contains_key("op_runtime_transition_permit")
        && !row.contains_key("op_revive_dispatch")
        && !row.contains_key("op_revive_rollback_suspend_permit")
    {
        // Rollback proved the retained source stopped before any Resume was issued.
        let Some(source) = sandbox.lifecycle.suspended_runtime.as_deref() else {
            return Ok(false);
        };
        return Ok(row.get_str("op_rollback_cause").ok() == Some("deadline")
            && row.get_str("runtime_image").ok() == Some(source.runtime_version.as_str())
            && sandbox.retained_home_recovery().is_some_and(|home| {
                Some(home.source_generation) == source.provision_generation
                    && home.source_generation < sandbox.lifecycle.runtime_generation_high_water
            }));
    }
    let (Some(stopped), Some(home), Some(dispatch), Some(permit)) = (
        sandbox.lifecycle.suspended_runtime.as_deref(),
        sandbox.retained_home_recovery(),
        row.get("op_revive_dispatch"),
        row.get("op_runtime_transition_permit"),
    ) else {
        return Ok(false);
    };
    let decode = |error: bson::error::Error| corrupt(error.to_string());
    let dispatch: ReviveBatchDispatch =
        bson::deserialize_from_bson(dispatch.clone()).map_err(decode)?;
    let permit: RuntimeTransitionPermit =
        bson::deserialize_from_bson(permit.clone()).map_err(decode)?;
    let generation = sandbox.lifecycle.runtime_generation_high_water;
    Ok(stopped.provision_generation == Some(generation)
        && stopped.boot_id.is_none()
        && home.source_generation == generation
        && home.home_identity == dispatch.home_identity
        && !dispatch.boot_id.is_empty()
        && stopped.runtime_id == dispatch.runtime_id
        && permit.runtime.0 == dispatch.runtime_id
        && permit.action == RuntimeTransitionAction::Resume
        && permit.generation < generation)
}
