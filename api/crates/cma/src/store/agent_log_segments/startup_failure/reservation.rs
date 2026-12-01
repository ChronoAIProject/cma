use layer3_adapter::wire::v4::{OpenAgentCompletePayload, RuntimeIdentity};
use mongodb::bson::deserialize_from_bson;

use super::*;

impl Rollback<'_> {
    pub(super) fn purge_plan(&self) -> Result<ReservedPurge, ApplyError> {
        let lease = &self.context.lease;
        let QuiescenceTarget::AgentSlot { boot_id, .. } = &self.context.quiescence_target else {
            return Err(invalid("Agent rollback requires a slot target"));
        };
        let home = self
            .claim
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(|| invalid("Agent rollback requires its original home"))?;
        Ok(ReservedPurge {
            authority_fence: lease
                .op_fence
                .checked_add(1)
                .ok_or_else(|| invalid("Purge fence overflow"))?,
            provenance: MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: self.context.sandbox_id.to_string(),
                    generation: self.context.runtime_generation,
                    home_identity: home.identity().map_err(invalid)?,
                    boot_id: boot_id.clone(),
                },
                workspace_id: Some(self.claim.workspace.id.to_string()),
            },
        })
    }

    pub(super) fn reservation(&self) -> Result<Document, ApplyError> {
        let lease = &self.context.lease;
        let QuiescenceTarget::AgentSlot { runtime_id, .. } = &self.context.quiescence_target else {
            return Err(invalid("Agent rollback requires a slot target"));
        };
        let plan = self.purge_plan()?;
        Ok(doc! {
            "operation_id": &lease.op_id,
            "originating_fence": signed(lease.originating_fence(), "original Agent fence").map_err(invalid)?,
            "write_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "authority_fence": signed(plan.authority_fence, "Purge fence").map_err(invalid)?,
            "receiver_epoch": signed(self.context.owner_epoch, "receiver epoch").map_err(invalid)?,
            "action_key": self.context.quiescence_key().as_str(),
            "runtime_id": runtime_id,
            "open_receiver": serialize_to_bson(&plan.provenance).map_err(invalid)?,
            "open_action_key": self.context.keys().supervisor_operation_key("open_agent_complete").as_str(),
            "slot": self.claim.agent.id.as_str(),
        })
    }

    pub(super) fn bind_open_pin(
        &self,
        row: &Document,
        reservation: &Document,
    ) -> Result<Document, ApplyError> {
        let digest = match (
            row.get("startup_open_payload"),
            row.get("startup_open_provenance"),
        ) {
            (None, None) => Bson::Null,
            (Some(payload), Some(provenance)) => {
                let payload: OpenAgentCompletePayload =
                    deserialize_from_bson(payload.clone()).map_err(invalid)?;
                let provenance: MutationProvenance =
                    deserialize_from_bson(provenance.clone()).map_err(invalid)?;
                let claim = self.claim;
                if provenance != self.purge_plan()?.provenance
                    || !matches!(reservation.get_str("open_action_key"), Ok(key) if payload.rt_op_id == key)
                    || payload.resources.agent_id.as_str() != claim.agent.id.as_str()
                    || payload.resources.worktree.workspace != claim.workspace.name
                    || payload.resources.worktree.name != claim.worktree.name
                    || claim.workspace.resolved_commit.as_deref()
                        != Some(payload.resources.base.as_str())
                {
                    return Err(invalid("Agent Open pin does not match the Purge target"));
                }
                Bson::String(layer2_core::profiles::content_digest(&payload).map_err(invalid)?)
            }
            _ => return Err(invalid("Agent Open pin is incomplete")),
        };
        let mut reservation = reservation.clone();
        reservation.insert("open_payload_sha256", digest);
        Ok(reservation)
    }

    pub(super) async fn reserve(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<TransitionOutcome, ApplyError> {
        if !(self.scope_is_current)() {
            return Ok(TransitionOutcome::Superseded);
        }
        let lease = &self.context.lease;
        let id = self.claim.agent.id.as_str();
        let mut filter = self.live_filter()?;
        filter.insert("op_rollback_cause", doc! {"$exists": true});
        match check_fence(&store.agents, scope.session(), id, lease.op_fence).await? {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        let Some(row) = scope.find_one(&store.agents, filter.clone()).await? else {
            return Ok(TransitionOutcome::Superseded);
        };
        let reservation = self.bind_open_pin(&row, reservation)?;
        let current = read_agent(&row)?;
        if !self.matches_agent_record(&current)?
            || !self.pin_hierarchy(store, scope, &current).await?
        {
            return Ok(TransitionOutcome::Superseded);
        }
        // Allow an incumbent to reuse the exact reservation and a successor
        // for the same rollback to advance its receiver authority.
        filter.insert("$or", vec![
            doc! {"startup_purge_reservation": {"$exists": false}},
            doc! {"startup_purge_reservation": &reservation},
            doc! {"startup_purge_reservation.operation_id": &lease.op_id,
                "startup_purge_reservation.runtime_id": reservation.get_str("runtime_id").map_err(invalid)?,
                "startup_purge_reservation.open_receiver": reservation.get("open_receiver").ok_or_else(|| invalid("Missing reserved receiver"))?,
                "startup_purge_reservation.open_action_key": reservation.get_str("open_action_key").map_err(invalid)?,
                "startup_purge_reservation.slot": id,
                "startup_purge_reservation.open_payload_sha256": reservation.get("open_payload_sha256").ok_or_else(|| invalid("Missing reserved Open digest"))?,
                "startup_purge_reservation.write_fence": {"$lt": signed(lease.op_fence, "Agent fence").map_err(invalid)?}},
        ]);
        Ok(transition_with_fence_where(
            &store.agents,
            scope.session(),
            id,
            lease.op_fence,
            "starting",
            filter,
            doc! {"$set": {"startup_purge_reservation": reservation}},
        )
        .await?)
    }
}
