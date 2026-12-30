use super::*;
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{
    InstallSkillPayload, InstallSkillReceipt, PurgeAgentSlotPayload, PurgeAgentSlotReceipt,
};

impl Supervisor {
    pub(in crate::supervisor) fn pending_conflicting_worktree_bindings(
        &self,
        workspace_id: Option<&str>,
    ) -> Result<Vec<SlotBinding>> {
        let root = self.config.home.join(".cma/agents");
        if !crate::agent_home::existing_parents_are_directories(&self.config.home, &root)? {
            return Ok(Vec::new());
        }
        let mut pending = Vec::new();
        for entry in
            std::fs::read_dir(&root).map_err(super::super::agent::receipts::slot_record_io)?
        {
            let entry = entry.map_err(super::super::agent::receipts::slot_record_io)?;
            if !entry
                .file_type()
                .map_err(super::super::agent::receipts::slot_record_io)?
                .is_dir()
            {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(Some(binding)) = SlotBinding::read(&self.config, &AgentSlot::new(name)) else {
                continue;
            };
            if binding.worktree_conflict_cleanup
                && workspace_id.is_none_or(|workspace| binding.workspace == workspace)
            {
                pending.push(binding);
            }
        }
        pending.sort_by(|left, right| left.slot.cmp(&right.slot));
        Ok(pending)
    }

    pub(in crate::supervisor) async fn retry_workspace_conflicting_worktree_cleanups(
        &self,
        permit: &MutationPermit,
        workspace_id: &str,
    ) -> Fenced<()> {
        let pending = self.pending_conflicting_worktree_bindings(Some(workspace_id))?;
        if pending.is_empty() {
            return Ok(Ok(()));
        }
        let worktree_guard = self.worktree_gate.lock().await;
        for binding in &pending {
            if let Err(refusal) = self
                .resume_conflicting_worktree_cleanup(permit, binding, &worktree_guard)
                .await?
            {
                return Ok(Err(refusal));
            }
        }
        Ok(Ok(()))
    }

    pub(crate) async fn install_skill_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: InstallSkillPayload,
    ) -> Fenced<InstallSkillReceipt> {
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        self.require_credentialed().await?;
        let slot = &request.install.agent_id;
        let workspace = slot_workspace(permit, slot)?;
        let binding = SlotBinding::read(&self.config, slot)?.ok_or_else(invalid_slot_record)?;
        binding.require_workspace(workspace)?;
        let expected_home = binding.home_identity.ok_or_else(invalid_slot_record)?;
        let check = || {
            let current = SlotBinding::read(&self.config, slot)?.ok_or_else(invalid_slot_record)?;
            if !current.same_writer_lineage(&binding)
                || current.home_adoption.is_some()
                || workspace_removal_paths::inspect_live(
                    &self.config.home,
                    workspace,
                    &binding.worktree.workspace,
                )? != Presence::Original
            {
                return Err(invalid_slot_record());
            }
            expected_home.require(&self.config.home, &self.config.agent_home(slot.as_str()))
        };
        let installed = crate::agent_skill_install::install_guarded(
            &self.config,
            &self.http,
            &request.install,
            &check,
        )
        .await?;
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        Ok(Ok(InstallSkillReceipt {
            rt_op_id: request.rt_op_id,
            installed,
        }))
    }

    pub(super) async fn record_checkout_refusal<T>(
        &self,
        permit: &MutationPermit,
        binding: SlotBinding,
        detail: String,
    ) -> Fenced<T> {
        let config = self.config.clone();
        let refusal = CheckoutRefusal {
            authority_fence: permit.accepted_fence(),
            detail: detail.clone(),
        };
        let retained = self
            .mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut current =
                    SlotBinding::read(&config, &binding.slot)?.ok_or_else(invalid_slot_record)?;
                let unexpected_adoption = current.home_adoption.as_ref().is_some_and(|adoption| {
                    adoption.operation != current.operation || adoption.populated
                });
                let home = config.agent_home(current.slot.as_str());
                if current.operation != binding.operation
                    || current.workspace != binding.workspace
                    || current.worktree != binding.worktree
                    || current.registration.is_some()
                    || unexpected_adoption
                    || current.conversation.is_some()
                    || current.writer.is_some()
                    || (current.home_identity.is_none()
                        && DirectoryIdentity::inspect(&config.home, &home)?.is_some())
                {
                    return Err(invalid_slot_record());
                }
                if let Some(home_identity) = current.home_identity.take() {
                    current.home_plan_digest = None;
                    if let Some(owned) = super::super::agent::receipts::owned_if_present(
                        &config.home,
                        &home,
                        Some(home_identity),
                    )? {
                        crate::workspace_source::trash::atomic_move_to_trash(
                            &config.home,
                            &owned,
                            &current.operation,
                        )?;
                    }
                }
                if let Some(adoption) = current.home_adoption.take() {
                    let home_stage = crate::agent_home::adoption_stage_path(
                        &config,
                        current.slot.as_str(),
                        &adoption.operation,
                        adoption.stage_attempt,
                    );
                    if let Some(owned) = super::super::agent::receipts::owned_if_present(
                        &config.home,
                        &home_stage,
                        Some(adoption.replacement),
                    )? {
                        crate::workspace_source::trash::atomic_move_to_trash(
                            &config.home,
                            &owned,
                            &adoption.operation,
                        )?;
                    }
                }
                // Keep this evidence across a lost response or runtime restart.
                current.checkout_refusal = Some(refusal);
                current.write(&config)
            })
            .await?;
        match retained {
            Ok(()) => Err(RuntimeError::rejected(
                "agent_worktree_checkout_retained",
                detail,
            )),
            Err(refusal) => Ok(Err(refusal)),
        }
    }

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
                if DirectoryIdentity::inspect(&self.config.home, &path)?.is_some() {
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
        } else if DirectoryIdentity::inspect(
            &self.config.home,
            &self.config.agent_home(request.slot.as_str()),
        )?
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
