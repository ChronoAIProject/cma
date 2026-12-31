use super::*;
use cma_runtime::slot_purge_plan::{
    purge_absence_result, purge_artifact, purge_binding, purge_check_present, purge_checkout_home,
    purge_checkout_identity, purge_checkout_retained, purge_conflict_binding, purge_inspection,
    purge_pending_conflict, purge_pending_directory, purge_preflight, purge_read_pending,
    purge_receipt, purge_unbound_home, CheckoutIdentity, CheckoutUse, PurgeAbsence, PurgeArtifact,
    PurgeBinding, PurgePreflight, PurgeRetained, PurgeWorktree,
};
use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::{
    InstallSkillPayload, InstallSkillReceipt, PurgeAgentSlotPayload, PurgeAgentSlotReceipt,
};

impl Supervisor {
    // formal: core — Select the pending binding from the observed directory and requested workspace. | slot_purge_plan::purge_pending_conflict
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
            let directory = entry
                .file_type()
                .map_err(super::super::agent::receipts::slot_record_io)?
                .is_dir();
            let Some(name) = purge_pending_directory(directory, || {
                entry.file_name().to_str().map(str::to_owned)
            })
            .and_then(|name| name()) else {
                continue;
            };
            let observed = SlotBinding::read(&self.config, &AgentSlot::new(name));
            let Some(binding) = purge_read_pending(observed) else {
                continue;
            };
            if purge_pending_conflict(
                binding.worktree_conflict_cleanup,
                workspace_id.map(str::as_bytes),
                binding.workspace.as_bytes(),
            ) {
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

    // formal: core — Confirm the exact unused binding before isolating its retained paths. | slot_purge_plan::purge_checkout_identity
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
                let home = config.agent_home(current.slot.as_str());
                let observed = checkout_identity(&current);
                let expected = checkout_identity(&binding);
                let usage = CheckoutUse {
                    registered: current.registration.is_some(),
                    adoption: current
                        .home_adoption
                        .as_ref()
                        .map(|adoption| (adoption.operation.as_bytes(), adoption.populated)),
                    conversation: current.conversation.is_some(),
                    writer: current.writer.is_some(),
                };
                if !purge_checkout_identity(observed, expected, usage) {
                    return Err(invalid_slot_record());
                }
                check_checkout_home(&config.home, &home, &current.home_identity)?;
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
        match purge_checkout_retained(retained, detail) {
            Ok(detail) => Err(RuntimeError::rejected(
                "agent_worktree_checkout_retained",
                detail,
            )),
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    // formal: core — Resolve the bound Worktree before checking publication, stopping its writer and verifying removal. | slot_purge_plan::purge_binding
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
            let retained = current
                .checkout_refusal
                .as_ref()
                .map(|refusal| PurgeRetained {
                    fence: refusal.authority_fence,
                    operation: current.operation.as_str(),
                    detail: refusal.detail.as_str(),
                });
            let decision = purge_binding(
                purge_worktree(&current.worktree),
                request.worktree.as_ref().map(purge_worktree),
                retained,
                permit.originating_fence(),
            );
            match decision {
                PurgeBinding::UseCurrent => {}
                PurgeBinding::TreatAsUnbound => {
                    // The predecessor remains on disk. A replacement must
                    // install its own binding before its first checkout effect.
                    binding = None;
                }
                PurgeBinding::Refuse => return Err(invalid_slot_record()),
                PurgeBinding::CheckoutRetained(operation, detail) => {
                    return Err(RuntimeError::rejected(
                        "agent_purge_checkout_retained",
                        format!("{operation}: {detail}"),
                    ));
                }
            }
        }
        if let Some(target) = purge_inspection(&binding, request.worktree.as_ref()) {
            crate::paths::safe_component(&target.workspace, "workspace name")?;
            crate::paths::safe_component(&target.name, "worktree name")?;
            let path =
                crate::worktree::expected_path(&self.config.home, &target.workspace, &target.name);
            let observed = DirectoryIdentity::inspect(&self.config.home, &path)?;
            if let Some(target) = purge_check_present(observed, target) {
                let observed = self
                    .verify_purge_conflict_cleanup_absence(
                        permit,
                        workspace,
                        &request.slot,
                        &request.rt_op_id,
                        target,
                    )
                    .await?;
                match purge_absence_result(observed) {
                    PurgeAbsence::Continue => {}
                    PurgeAbsence::Refuse => return Err(invalid_slot_record()),
                    PurgeAbsence::Fenced(refusal) => return Ok(Err(refusal)),
                }
            }
        }
        for effect in purge_preflight(permit, &request.slot) {
            let observed = match effect {
                PurgePreflight::CheckPublication(permit) => {
                    self.check_slot_publication(permit).await?
                }
                PurgePreflight::StopWriter(permit, slot) => {
                    self.stop_owned_slot(permit, slot).await?
                }
            };
            if let Err(refusal) = observed {
                return Ok(Err(refusal));
            }
        }
        let conflict = purge_conflict_binding(
            binding
                .as_ref()
                .map(|record| (record, record.worktree_conflict_cleanup)),
        );
        if let Some(conflict) = conflict.cloned() {
            let worktree_guard = self.worktree_gate.lock().await;
            if let Err(refusal) = self
                .resume_conflicting_worktree_cleanup(permit, &conflict, &worktree_guard)
                .await?
            {
                return Ok(Err(refusal));
            }
            binding = SlotBinding::read(&self.config, &request.slot)?;
        }
        match purge_artifact(binding, &request.rt_op_id, &request.slot) {
            PurgeArtifact::Trash(mut binding, operation) => {
                binding.writer = None;
                if let Err(refusal) = self
                    .trash_slot_artifacts(permit, operation, binding)
                    .await?
                {
                    return Ok(Err(refusal));
                }
            }
            PurgeArtifact::InspectHome(slot) => {
                let home = DirectoryIdentity::inspect(
                    &self.config.home,
                    &self.config.agent_home(slot.as_str()),
                )?;
                if !purge_unbound_home(home) {
                    return Err(invalid_slot_record());
                }
            }
        }
        let receipt = purge_receipt(request.rt_op_id, request.slot);
        tracing::info!(
            event = "agent_slot_operation",
            action = "purge",
            boot = self.boot_id,
            slot = receipt.slot.as_str(),
            rt_op_id = receipt.operation,
            live_processes = receipt.live_processes,
        );
        Ok(Ok(PurgeAgentSlotReceipt {
            rt_op_id: receipt.operation,
            slot: receipt.slot,
        }))
    }
}

// formal: no decision — Project the recorded Worktree components as bytes.
fn purge_worktree(worktree: &cma_runtime_wire::wire::v4::WorktreeTarget) -> PurgeWorktree<'_> {
    PurgeWorktree {
        workspace: worktree.workspace.as_bytes(),
        name: worktree.name.as_bytes(),
    }
}

// formal: no decision — Project the retained checkout identity and original operation.
fn checkout_identity(binding: &SlotBinding) -> CheckoutIdentity<'_> {
    CheckoutIdentity {
        operation: binding.operation.as_bytes(),
        workspace: binding.workspace.as_bytes(),
        worktree: purge_worktree(&binding.worktree),
    }
}

// formal: core — Inspect only an unbound Home and apply the checked absence rule. | slot_purge_plan::purge_unbound_home
fn check_checkout_home(
    root: &std::path::Path,
    home: &std::path::Path,
    retained: &Option<DirectoryIdentity>,
) -> Result<()> {
    if purge_checkout_home(retained) {
        let observed = DirectoryIdentity::inspect(root, home)?;
        if !purge_unbound_home(observed) {
            return Err(invalid_slot_record());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkout_refusal_requires_an_unbound_home_to_be_absent() {
        let root = std::env::temp_dir().join(format!("cma-slot-checkout-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let home = root.join("home");

        let absent = check_checkout_home(&root, &home, &None);
        std::fs::create_dir(&home).unwrap();
        let occupied = check_checkout_home(&root, &home, &None);
        let retained = DirectoryIdentity::inspect(&root, &home).unwrap();
        let marker = root.join("marker");
        std::fs::write(&marker, []).unwrap();
        let inaccessible = marker.join("home");
        let inspection_error = check_checkout_home(&root, &inaccessible, &None);
        let skip_inspection = check_checkout_home(&root, &inaccessible, &retained);
        std::fs::remove_dir_all(root).unwrap();

        assert!(absent.is_ok());
        assert_eq!(occupied.unwrap_err().code, "agent_slot_identity_changed");
        assert_eq!(
            inspection_error.unwrap_err().code,
            "agent_slot_record_unavailable"
        );
        assert!(retained.is_some());
        assert!(skip_inspection.is_ok());
    }
}
