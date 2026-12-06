use super::*;
use layer3_adapter::wire::v4::{PurgeAgentSlotPayload, PurgeAgentSlotReceipt};

impl Supervisor {
    pub(crate) async fn purge_agent_slot_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: PurgeAgentSlotPayload,
    ) -> Fenced<PurgeAgentSlotReceipt> {
        let workspace = slot_workspace(permit, &request.slot)?;
        let mut binding = SlotBinding::read(&self.config, &request.slot)?;
        if let Some(current) = &binding {
            current.require_workspace(workspace)?;
            let different_worktree = request
                .worktree
                .as_ref()
                .filter(|target| *target != &current.worktree);
            match (&current.checkout_refusal, different_worktree) {
                (Some(refusal), Some(target))
                    if permit.originating_fence() > refusal.authority_fence
                        && target.workspace == current.worktree.workspace =>
                {
                    // The predecessor remains on disk. A replacement must
                    // install its own binding before its first checkout effect.
                    binding = None;
                }
                (_, Some(_)) => return Err(invalid_slot_record()),
                (Some(refusal), None) => {
                    return Err(RuntimeError::rejected(
                        "agent_purge_checkout_retained",
                        format!("{}: {}", current.operation, refusal.detail),
                    ));
                }
                (None, None) => {}
            }
        }
        if binding.is_none() {
            if let Some(target) = &request.worktree {
                crate::paths::safe_component(&target.workspace, "workspace name")?;
                crate::paths::safe_component(&target.name, "worktree name")?;
                let path = crate::worktree::expected_path(
                    &self.config.home,
                    &target.workspace,
                    &target.name,
                );
                if DirectoryIdentity::inspect(&path)?.is_some() {
                    match self
                        .verify_purge_conflict_cleanup_absence(
                            permit,
                            workspace,
                            &request.slot,
                            &request.rt_op_id,
                            target,
                        )
                        .await?
                    {
                        Ok(true) => {}
                        Ok(false) => return Err(invalid_slot_record()),
                        Err(refusal) => return Ok(Err(refusal)),
                    }
                }
            }
        }
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        if let Err(refusal) = self.stop_owned_slot(permit, &request.slot).await? {
            return Ok(Err(refusal));
        }
        if let Some(conflict) = binding
            .as_ref()
            .filter(|current| current.worktree_conflict_cleanup)
            .cloned()
        {
            let worktree_guard = self.worktree_gate.lock().await;
            if let Err(refusal) = self
                .resume_conflicting_worktree_cleanup(permit, &conflict, &worktree_guard)
                .await?
            {
                return Ok(Err(refusal));
            }
            binding = SlotBinding::read(&self.config, &request.slot)?;
        }
        if let Some(mut binding) = binding {
            binding.writer = None;
            if let Err(refusal) = self
                .trash_slot_artifacts(permit, &request.rt_op_id, binding)
                .await?
            {
                return Ok(Err(refusal));
            }
        } else if DirectoryIdentity::inspect(&self.config.agent_home(request.slot.as_str()))?
            .is_some()
        {
            return Err(invalid_slot_record());
        }
        tracing::info!(
            event = "agent_slot_operation",
            action = "purge",
            boot = self.boot_id,
            slot = request.slot.as_str(),
            rt_op_id = request.rt_op_id,
            live_processes = 0,
        );
        Ok(Ok(PurgeAgentSlotReceipt {
            rt_op_id: request.rt_op_id,
            slot: request.slot,
        }))
    }
}
