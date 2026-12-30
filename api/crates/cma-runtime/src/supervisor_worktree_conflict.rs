use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use cma_runtime_wire::wire::v4::WorktreeTarget;

use super::conflict_evidence::{
    has_locked_worktree_registration, slot_branch_absent, WorktreeConflictCleanupEvidence,
};
use super::{interrupted_git_registration, publish_worktree_with_binding, registration_record};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{ConflictCleanupFence, Fenced, MutationPermit};
use crate::supervisor::agent::receipts::{
    invalid_slot_record, remove_slot_branch, slot_record_io, slot_registration, DirectoryIdentity,
    SlotBinding,
};
use crate::supervisor::Supervisor;
use crate::workspace_removal_paths::{inspect_live, Presence};
use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath};

fn matches_conflict_lineage(current: &SlotBinding, expected: &SlotBinding) -> bool {
    if current.same_writer_lineage(expected) {
        return true;
    }
    if !expected.worktree_conflict_cleanup && current.worktree_conflict_cleanup {
        let mut resumed = expected.clone();
        resumed.worktree_conflict_cleanup = true;
        return current.same_writer_lineage(&resumed);
    }
    false
}

fn matches_publish_lineage(current: &SlotBinding, expected: &SlotBinding) -> bool {
    if matches_conflict_lineage(current, expected) {
        return true;
    }
    let mut candidate = current.clone();
    if candidate.registration.is_none() && expected.registration.is_some() {
        candidate.registration = expected.registration.clone();
    }
    if expected.home_identity.is_none()
        && expected.writer.is_none()
        && candidate.home_adoption.is_none()
    {
        if let Some(adoption) = &expected.home_adoption {
            if candidate.home_identity == Some(adoption.replacement)
                && candidate.home_plan_digest.as_deref() == Some(adoption.plan_digest.as_str())
                && candidate
                    .writer
                    .as_ref()
                    .is_none_or(|writer| writer.operation == expected.operation)
            {
                candidate.home_identity = None;
                candidate.home_plan_digest = None;
                candidate.home_adoption = Some(adoption.clone());
                candidate.writer = None;
            }
        }
    }
    matches_conflict_lineage(&candidate, expected)
}

fn unpopulated_home_stage(
    config: &RuntimeConfig,
    binding: &SlotBinding,
) -> Option<(std::path::PathBuf, DirectoryIdentity)> {
    let adoption = binding.home_adoption.as_ref().filter(|adoption| {
        binding.home_identity.is_none()
            && !adoption.populated
            && adoption.operation == binding.operation
    })?;
    let path = crate::agent_home::adoption_stage_path(
        config,
        binding.slot.as_str(),
        &adoption.operation,
        adoption.stage_attempt,
    );
    Some((path, adoption.replacement))
}

/// Isolate a loser's unpublished staged checkout and Git worktree registration
/// while retaining the durable slot record until Git branch deletion succeeds.
/// Resumes cleanly if re-entered after either trash move or a branch error.
fn cleanup_conflicting_worktree_stage(
    config: &RuntimeConfig,
    binding: &SlotBinding,
    target: &Path,
) -> Result<Option<SlotBinding>> {
    if binding.writer.is_some()
        || binding.conversation.is_some()
        || binding.home_identity.is_some()
        || binding.checkout_refusal.is_some()
        || (binding.worktree_identity.is_none() && binding.registration.is_some())
    {
        return Ok(None);
    }
    let observed_target = DirectoryIdentity::inspect(&config.home, target)?;
    if binding
        .worktree_identity
        .is_some_and(|saved| saved.matches_observed(observed_target))
    {
        return Ok(None);
    }
    if !binding.worktree_conflict_cleanup && observed_target.is_none() {
        return Ok(None);
    }
    let stage = binding.worktree_stage(&config.home)?;
    let observed_stage = DirectoryIdentity::inspect(&config.home, &stage)?;
    let owned_stage = match (binding.worktree_identity, observed_stage) {
        (Some(identity), Some(observed)) if identity.matches_observed(Some(observed)) => {
            Some(OwnedPath::capture(&config.home, &stage)?)
        }
        (_, None) => None,
        (_, Some(_)) => return Ok(None),
    };
    let operation = binding.worktree_operation()?;
    let registration = match &binding.registration {
        Some((metadata, registered)) => match DirectoryIdentity::inspect(&config.home, metadata)? {
            Some(observed) if registered.matches_observed(Some(observed)) => {
                let valid = if owned_stage.is_some() {
                    slot_registration(&config.home, &binding.worktree, &stage, operation)?.as_ref()
                        == Some(metadata)
                } else {
                    verified_detached_registration(
                        config,
                        &binding.worktree,
                        metadata,
                        *registered,
                        &stage,
                        operation,
                    )?
                };
                if !valid {
                    return Ok(None);
                }
                Some(OwnedPath::capture(&config.home, metadata)?)
            }
            None => None,
            Some(_)
                if binding.worktree_conflict_cleanup
                    && owned_stage.is_none()
                    && !has_locked_worktree_registration(
                        &config.home.join(&binding.worktree.workspace),
                        operation,
                    )? =>
            {
                None
            }
            Some(_) => return Ok(None),
        },
        None => interrupted_git_registration(config, &binding.worktree, &stage, operation)?,
    };
    let owned_home_stage = match unpopulated_home_stage(config, binding) {
        Some((path, replacement)) => match DirectoryIdentity::inspect(&config.home, &path)? {
            Some(observed) if replacement.matches_observed(Some(observed)) => {
                Some(OwnedPath::capture(&config.home, &path)?)
            }
            None => None,
            Some(_) => return Ok(None),
        },
        None => None,
    };
    let mut updated = binding.clone();
    if !updated.worktree_conflict_cleanup {
        updated.worktree_conflict_cleanup = true;
        updated.write(config)?;
    }
    if let Some(registration) = registration {
        atomic_move_to_trash(&config.home, &registration, operation)?;
    }
    if let Some(owned_stage) = owned_stage {
        atomic_move_to_trash(&config.home, &owned_stage, operation)?;
    }
    if let Some(owned_home_stage) = owned_home_stage {
        atomic_move_to_trash(&config.home, &owned_home_stage, operation)?;
    }
    Ok(Some(updated))
}

fn verified_detached_registration(
    config: &RuntimeConfig,
    target: &WorktreeTarget,
    metadata: &Path,
    registered: DirectoryIdentity,
    stage: &Path,
    operation: &str,
) -> Result<bool> {
    let administrative_parent = config.home.join(&target.workspace).join(".git/worktrees");
    if metadata.parent() != Some(administrative_parent.as_path()) {
        return Ok(false);
    }
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(metadata)
        .map_err(slot_record_io)?;
    registered.require_directory(&config.home, &directory)?;
    let Some(reverse) = registration_record(&directory, "gitdir")? else {
        return Ok(false);
    };
    let Some(locked) = registration_record(&directory, "locked")? else {
        return Ok(false);
    };
    Ok(Path::new(reverse.trim_end()) == stage.join(".git") && locked.trim_end() == operation)
}

async fn remove_conflicting_slot_branch(
    config: &RuntimeConfig,
    binding: &SlotBinding,
) -> Result<()> {
    remove_slot_branch(config, binding).await.map_err(|error| {
        if error.code == "git_failed" {
            RuntimeError::unavailable("slot_branch_cleanup_unavailable", error.detail)
        } else {
            error
        }
    })?;
    if inspect_live(
        &config.home,
        &binding.workspace,
        &binding.worktree.workspace,
    )? != Presence::Original
    {
        return Ok(());
    }
    let branch =
        crate::worktree::slot_branch(&binding.worktree.name, binding.worktree_operation()?);
    let repository = config.home.join(&binding.worktree.workspace);
    let absent = slot_branch_absent(config, &repository, &branch)
        .await
        .map_err(|error| {
            if error.code == "git_failed" {
                RuntimeError::unavailable("slot_branch_cleanup_unavailable", error.detail)
            } else {
                error
            }
        })?;
    if !absent {
        return Err(invalid_slot_record());
    }
    Ok(())
}

fn finalize_conflicting_worktree_binding(
    config: &RuntimeConfig,
    expected: &SlotBinding,
    fence: ConflictCleanupFence,
) -> Result<()> {
    let current = SlotBinding::read(config, &expected.slot)?.ok_or_else(invalid_slot_record)?;
    if !current.same_writer_lineage(expected)
        || !current.worktree_conflict_cleanup
        || current.writer.is_some()
        || current.conversation.is_some()
        || current.home_identity.is_some()
        || current.checkout_refusal.is_some()
    {
        return Err(invalid_slot_record());
    }
    let target = crate::worktree::expected_path(
        &config.home,
        &current.worktree.workspace,
        &current.worktree.name,
    );
    let observed = DirectoryIdentity::inspect(&config.home, &target)?;
    if current
        .worktree_identity
        .is_some_and(|saved| saved.matches_observed(observed))
    {
        return Err(invalid_slot_record());
    }
    let stage = current.worktree_stage(&config.home)?;
    if DirectoryIdentity::inspect(&config.home, &stage)?.is_some() {
        return Err(invalid_slot_record());
    }
    match &current.registration {
        Some((metadata, registered)) => {
            if registered.matches_observed(DirectoryIdentity::inspect(&config.home, metadata)?) {
                return Err(invalid_slot_record());
            }
        }
        None => {
            if interrupted_git_registration(
                config,
                &current.worktree,
                &stage,
                current.worktree_operation()?,
            )?
            .is_some()
            {
                return Err(invalid_slot_record());
            }
        }
    }
    let repository = config.home.join(&current.worktree.workspace);
    if inspect_live(
        &config.home,
        &current.workspace,
        &current.worktree.workspace,
    )? == Presence::Original
        && has_locked_worktree_registration(&repository, current.worktree_operation()?)?
    {
        return Err(invalid_slot_record());
    }
    let unpopulated_home = unpopulated_home_stage(config, &current);
    if let Some((home_stage, replacement)) = &unpopulated_home {
        if replacement.matches_observed(DirectoryIdentity::inspect(&config.home, home_stage)?) {
            return Err(invalid_slot_record());
        }
    }
    if current.home_adoption.is_none() || unpopulated_home.is_some() {
        let evidence = WorktreeConflictCleanupEvidence::from_binding(config, &current, fence)?;
        evidence.write(config)?;
        SlotBinding::remove(config, &current.slot)
    } else {
        let mut updated = current;
        updated.worktree_identity = None;
        updated.registration = None;
        updated.worktree_conflict_cleanup = false;
        updated.write(config)
    }
}

impl Supervisor {
    #[cfg(test)]
    pub(in crate::supervisor) async fn publish_slot_worktree(
        &self,
        permit: &MutationPermit,
        binding: &SlotBinding,
    ) -> Fenced<()> {
        let worktree_guard = self.worktree_gate.lock().await;
        self.publish_slot_worktree_locked(permit, binding, &worktree_guard)
            .await
    }

    pub(in crate::supervisor) async fn publish_slot_worktree_locked(
        &self,
        permit: &MutationPermit,
        binding: &SlotBinding,
        worktree_guard: &tokio::sync::MutexGuard<'_, ()>,
    ) -> Fenced<()> {
        let config = self.config.clone();
        let expected = binding.clone();
        let outcome = self
            .mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut current =
                    SlotBinding::read(&config, &expected.slot)?.ok_or_else(invalid_slot_record)?;
                if !matches_publish_lineage(&current, &expected) {
                    return Err(invalid_slot_record());
                }
                let worktree = crate::worktree::expected_path(
                    &config.home,
                    &current.worktree.workspace,
                    &current.worktree.name,
                );
                if current.worktree_conflict_cleanup {
                    return match cleanup_conflicting_worktree_stage(&config, &current, &worktree)? {
                        Some(cleaned) => Ok(Some((cleaned, invalid_slot_record()))),
                        None => Err(invalid_slot_record()),
                    };
                }
                let staged_binding =
                    if current.registration.is_none() && expected.registration.is_some() {
                        current.registration = expected.registration.clone();
                        Some(current.stage_write(&config)?)
                    } else {
                        None
                    };
                match publish_worktree_with_binding(&config, &current, &worktree, staged_binding) {
                    Ok(()) => Ok(None),
                    Err(error) => {
                        if let Some(cleaned) =
                            cleanup_conflicting_worktree_stage(&config, &current, &worktree)?
                        {
                            Ok(Some((cleaned, error)))
                        } else {
                            Err(error)
                        }
                    }
                }
            })
            .await?;
        match outcome {
            Ok(None) => Ok(Ok(())),
            Ok(Some((cleaned, error))) => {
                if let Err(refusal) = self
                    .finish_conflicting_worktree_cleanup(permit, cleaned, worktree_guard)
                    .await?
                {
                    return Ok(Err(refusal));
                }
                Err(error)
            }
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    async fn finish_conflicting_worktree_cleanup(
        &self,
        permit: &MutationPermit,
        binding: SlotBinding,
        _worktree: &tokio::sync::MutexGuard<'_, ()>,
    ) -> Fenced<()> {
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        remove_conflicting_slot_branch(&self.config, &binding).await?;
        let config = self.config.clone();
        let workspace_id = binding.workspace.clone();
        let slot = binding.slot.as_str().to_owned();
        let operation = binding.operation.clone();
        self.mutations
            .mutation_ledger()?
            .publish_conflict_cleanup(permit, workspace_id, slot, operation, move |fence| {
                finalize_conflicting_worktree_binding(&config, &binding, fence)
            })
            .await
    }

    pub(in crate::supervisor) async fn resume_conflicting_worktree_cleanup(
        &self,
        permit: &MutationPermit,
        binding: &SlotBinding,
        worktree: &tokio::sync::MutexGuard<'_, ()>,
    ) -> Fenced<()> {
        let config = self.config.clone();
        let expected = binding.clone();
        let cleaned = self
            .mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let current =
                    SlotBinding::read(&config, &expected.slot)?.ok_or_else(invalid_slot_record)?;
                if !matches_conflict_lineage(&current, &expected) {
                    return Err(invalid_slot_record());
                }
                let target = crate::worktree::expected_path(
                    &config.home,
                    &current.worktree.workspace,
                    &current.worktree.name,
                );
                cleanup_conflicting_worktree_stage(&config, &current, &target)
            })
            .await?;
        match cleaned {
            Ok(Some(cleaned)) => {
                self.finish_conflicting_worktree_cleanup(permit, cleaned, worktree)
                    .await
            }
            Ok(None) => Ok(Ok(())),
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    pub(in crate::supervisor) async fn recover_conflicting_worktree_binding(
        &self,
        expected: &SlotBinding,
        _worktree: &tokio::sync::MutexGuard<'_, ()>,
    ) -> Result<()> {
        let Some(current) = SlotBinding::read(&self.config, &expected.slot)? else {
            return Ok(());
        };
        if !current.same_writer_lineage(expected) || !current.worktree_conflict_cleanup {
            return Ok(());
        }
        let target = crate::worktree::expected_path(
            &self.config.home,
            &current.worktree.workspace,
            &current.worktree.name,
        );
        if let Some(cleaned) = cleanup_conflicting_worktree_stage(&self.config, &current, &target)?
        {
            remove_conflicting_slot_branch(&self.config, &cleaned).await?;
            let fence = self
                .mutations
                .mutation_ledger()?
                .read_conflict_cleanup_fence(
                    cleaned.workspace.clone(),
                    cleaned.slot.as_str().to_owned(),
                    cleaned.operation.clone(),
                )
                .await?;
            finalize_conflicting_worktree_binding(&self.config, &cleaned, fence)?;
        }
        Ok(())
    }
}
