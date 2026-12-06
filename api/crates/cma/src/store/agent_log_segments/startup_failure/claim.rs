use super::*;

impl Rollback<'_> {
    pub(super) fn matches_claim(&self) -> bool {
        self.matches_claim_in_phase(OpExecPhase::FencingRollback)
    }

    pub(super) fn matches_claim_in_phase(&self, phase: OpExecPhase) -> bool {
        let Self { claim, context, .. } = self;
        let Some(binding) = claim.sandbox.runtime.as_ref() else {
            return false;
        };
        let mut lease = claim.lease.clone();
        lease.phase = phase;
        lease == context.lease
            && lease.op_kind == MajorOpKind::StartAgent
            && claim.agent.status == AgentStatus::Starting
            && claim.receiver_epoch == Some(context.owner_epoch)
            && claim.sandbox.id == context.sandbox_id
            && claim.agent.sandbox_id == claim.sandbox.id
            && claim.agent.workspace_id == claim.workspace.id
            && claim.agent.worktree_id == claim.worktree.id
            && claim.worktree.agent_id.as_ref() == Some(&claim.agent.id)
            && self.context.resource == OperationResource::Agent(claim.agent.id.to_string())
            && binding.provision_generation == Some(context.runtime_generation)
            && matches!(
                &context.quiescence_target,
                QuiescenceTarget::AgentSlot { runtime_id, boot_id, slot, authority_fence }
                    if runtime_id == &binding.runtime_id &&
                        binding.boot_id.as_ref() == Some(boot_id) &&
                        slot == claim.agent.id.as_str() &&
                        authority_fence == &lease.op_fence
            )
    }

    pub(super) fn live_filter(&self) -> Result<Document, ApplyError> {
        let mut filter = self.lease_filter()?;
        filter.insert(
            "$and",
            vec![doc! {"$or": startup_revision_filter(self.claim)?}],
        );
        Ok(filter)
    }

    pub(super) fn lease_filter(&self) -> Result<Document, ApplyError> {
        let claim = self.claim;
        let lease = &self.context.lease;
        let mut stored = serialize_to_document(lease).map_err(invalid)?;
        let phase = stored
            .remove("phase")
            .ok_or_else(|| invalid("Agent lease has no phase"))?;
        let origin = stored
            .remove("admitted_fence")
            .unwrap_or_else(|| Bson::Document(doc! {"$exists": false}));
        let now = doc! {"$toLong": "$$NOW"};
        let mut clock = vec![doc! {"$gt": ["$op_lease.lease_until_ms", &now]}];
        if lease.phase == OpExecPhase::Executing {
            clock.push(doc! {"$lt": [&now, "$op_lease.deadline_at_ms"]});
        }
        Ok(doc! {
            "_id": claim.agent.id.as_str(),
            "owner": claim.agent.owner.as_str(),
            "status": "starting",
            "sandbox_id": claim.sandbox.id.as_str(),
            "workspace_id": claim.workspace.id.as_str(),
            "worktree_id": claim.worktree.id.as_str(),
            "op_lease.op_id": &lease.op_id,
            "op_lease.op_kind": "start_agent",
            "op_lease.op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "op_lease.admitted_fence": origin,
            "op_lease.owner_member": &lease.owner_member,
            "op_lease.phase": phase,
            "op_lease.deadline_at_ms": lease.deadline_at_ms,
            "startup_receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
            "$expr": {"$and": clock},
        })
    }

    pub(super) async fn pin_hierarchy(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        agent: &Agent,
    ) -> Result<bool, ApplyError> {
        let claim = self.claim;
        let lease = &self.context.lease;
        let Some(hierarchy) = startup_hierarchy(store, agent, scope.session()).await? else {
            return Ok(false);
        };
        if hierarchy.sandbox_fence != claim.sandbox_fence
            || hierarchy.workspace_fence != claim.workspace_fence
            || hierarchy.sandbox.runtime != claim.sandbox.runtime
            || hierarchy.sandbox.lifecycle.home != claim.sandbox.lifecycle.home
            || hierarchy.workspace != claim.workspace
            || hierarchy.worktree != claim.worktree
            || !(self.scope_is_current)()
        {
            return Ok(false);
        }
        Ok(fence_startup_receiver(
            store,
            &agent.id,
            &lease.owner_member,
            claim.receiver_epoch,
            scope.session(),
        )
        .await?
            && pin_startup_hierarchy(store, &hierarchy, scope.session()).await?)
    }
}
