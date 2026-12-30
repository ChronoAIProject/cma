use cma_runtime_wire::agent::AgentSlot;
use cma_runtime_wire::wire::v4::WorktreeTarget;
use std::ffi::CString;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use super::agent::receipts::{
    invalid_slot_record, slot_record_io, slot_registration, DirectoryIdentity, SlotBinding,
};
use super::Supervisor;
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit, MutationScope};
use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath};

pub(super) async fn inspect_staged_worktree(
    config: &RuntimeConfig,
    target: &WorktreeTarget,
    stage: &Path,
    operation: &str,
    expected_base: &str,
) -> Result<Option<crate::worktree::AddedWorktree>> {
    let Some(registration) = slot_registration(&config.home, target, stage, operation)? else {
        return Ok(None);
    };
    let git = crate::git::GitRunner::new(config.allow_local_git);
    let branch = crate::worktree::slot_branch(&target.name, operation);
    let repository = config.home.join(&target.workspace);
    let reference = format!("refs/heads/{branch}");
    if !Supervisor::matches_slot_branch(&git, &repository, &reference, operation, expected_base)
        .await?
    {
        return Err(invalid_slot_record());
    }
    let head = registration.join("HEAD");
    if !crate::worktree::real_file(&head)? {
        return Err(invalid_slot_record());
    }
    let base_commit = crate::workspace_source::resolve_commit(stage, &git, "HEAD").await?;
    if base_commit != expected_base {
        return Err(invalid_slot_record());
    }
    let observed = std::fs::read_to_string(head).map_err(slot_record_io)?;
    if observed.trim_end() == expected_base {
        let status = git
            .checked(
                stage,
                [
                    "--no-optional-locks",
                    "status",
                    "--porcelain",
                    "--untracked-files=all",
                ],
                "verify detached slot checkout",
            )
            .await?;
        if !status.stdout.is_empty() {
            return Err(invalid_slot_record());
        }
        // Git refuses this switch if another checkout has taken the branch.
        git.checked_checkout(
            stage,
            ["switch", "--no-guess", &branch],
            "attach staged slot branch",
        )
        .await?;
        crate::fs_durability::sync_tree(&registration).map_err(slot_record_io)?;
    } else if observed.trim_end() != format!("ref: {reference}") {
        return Err(invalid_slot_record());
    }
    Ok(Some(crate::worktree::AddedWorktree {
        path: stage.to_path_buf(),
        branch,
        base_commit,
    }))
}

impl Supervisor {
    pub(super) async fn prepare_worktree_stage(
        &self,
        permit: &MutationPermit,
        mut binding: SlotBinding,
        worktree: &tokio::sync::MutexGuard<'_, ()>,
        concurrent_home: Option<(
            &cma_runtime_wire::agent::AgentHomePlan,
            &crate::agent_home::StagedHome,
        )>,
    ) -> Fenced<(SlotBinding, bool)> {
        let ledger = self.mutations.mutation_ledger()?;
        let target = crate::worktree::expected_path(
            &self.config.home,
            &binding.worktree.workspace,
            &binding.worktree.name,
        );
        if DirectoryIdentity::inspect(&self.config.home, &target)?.is_some() {
            if let Err(refusal) = self
                .resume_conflicting_worktree_cleanup(permit, &binding, worktree)
                .await?
            {
                return Ok(Err(refusal));
            }
            return Err(invalid_slot_record());
        }
        let operation = binding.worktree_operation()?.to_owned();
        let base = binding
            .resources
            .as_ref()
            .ok_or_else(invalid_slot_record)?
            .base_commit
            .clone();
        let mut stage = binding.worktree_stage(&self.config.home)?;
        let reserved = match binding.worktree_identity {
            Some(identity) => {
                identity.matches_observed(DirectoryIdentity::inspect(&self.config.home, &stage)?)
            }
            None => false,
        };
        if !reserved {
            let config = self.config.clone();
            binding = match ledger
                .publish_mutation(permit, move || {
                    let mut dirty = std::collections::BTreeSet::new();
                    super::agent::reserve_worktree_stage_dir(&config, &mut binding, &mut dirty)?;
                    binding.write_with_dirty_dirs(&config, dirty)?;
                    Ok(binding)
                })
                .await?
            {
                Ok(binding) => binding,
                Err(refusal) => return Ok(Err(refusal)),
            };
            stage = binding.worktree_stage(&self.config.home)?;
        }
        let identity = binding.worktree_identity.ok_or_else(invalid_slot_record)?;
        identity.require(&self.config.home, &stage)?;
        let mut freshly_staged = false;
        let mut home_populated = false;
        if std::fs::read_dir(&stage)
            .map_err(slot_record_io)?
            .next()
            .is_none()
            && interrupted_git_registration(&self.config, &binding.worktree, &stage, &operation)?
                .is_none()
        {
            let stage_fut = crate::worktree::stage_resource(
                &self.config.home,
                self.config.allow_local_git,
                &binding.worktree,
                &base,
                &operation,
                stage.clone(),
            );
            let staged = if let Some((home_plan, home_stage)) = concurrent_home {
                let home_fut = crate::agent_home::populate_home_stage(
                    &self.config,
                    &self.http,
                    home_plan,
                    home_stage,
                );
                let (stage_res, home_res) = tokio::join!(stage_fut, home_fut);
                let staged = stage_res?;
                home_res?;
                home_populated = true;
                staged
            } else {
                stage_fut.await?
            };
            let expected = binding.resources.as_ref().ok_or_else(invalid_slot_record)?;
            if staged.path != stage
                || staged.base_commit != base
                || staged.branch != expected.branch
            {
                return Err(invalid_slot_record());
            }
            freshly_staged = true;
        }
        if !freshly_staged {
            if let Err(error) =
                inspect_staged_worktree(&self.config, &binding.worktree, &stage, &operation, &base)
                    .await
                    .and_then(|tree| tree.ok_or_else(invalid_slot_record))
            {
                if error.code != "agent_slot_identity_changed" {
                    return Err(error);
                }
                let config = self.config.clone();
                let isolated = ledger
                    .publish_mutation(permit, move || {
                        identity.require(&config.home, &stage)?;
                        let owned = OwnedPath::capture(&config.home, &stage)?;
                        if let Some(registration) = interrupted_git_registration(
                            &config,
                            &binding.worktree,
                            &stage,
                            &operation,
                        )? {
                            atomic_move_to_trash(&config.home, &registration, &operation)?;
                        }
                        atomic_move_to_trash(&config.home, &owned, &operation)?;
                        binding.worktree_identity = None;
                        binding.worktree_stage_attempt = binding
                            .worktree_stage_attempt
                            .checked_add(1)
                            .ok_or_else(invalid_slot_record)?;
                        binding.write(&config)
                    })
                    .await?;
                return match isolated {
                    Ok(()) => Err(RuntimeError::unavailable(
                        "agent_worktree_stage_isolated",
                        "retry the admitted operation after isolating its incomplete Worktree",
                    )),
                    Err(refusal) => Ok(Err(refusal)),
                };
            }
        }
        identity.require(&self.config.home, &stage)?;
        let registration =
            slot_registration(&self.config.home, &binding.worktree, &stage, &operation)?
                .ok_or_else(invalid_slot_record)?;
        let registered = DirectoryIdentity::inspect(&self.config.home, &registration)?
            .ok_or_else(invalid_slot_record)?;
        binding.registration = Some((registration, registered));
        Ok(Ok((binding, home_populated)))
    }

    pub(in crate::supervisor) async fn resolve_slot_base_commit_before_binding(
        &self,
        permit: &MutationPermit,
        operation: &str,
        target: (&AgentSlot, &WorktreeTarget, &str),
        unbound: bool,
        worktree_guard: &tokio::sync::MutexGuard<'_, ()>,
    ) -> Fenced<String> {
        let (agent_id, worktree_target, base) = target;
        let home = self.config.agent_home(agent_id.as_str());
        if DirectoryIdentity::inspect(&self.config.home, &home)?.is_some() {
            return Err(invalid_slot_record());
        }
        let worktree = crate::worktree::expected_path(
            &self.config.home,
            &worktree_target.workspace,
            &worktree_target.name,
        );
        let (occupied, resolved) =
            if DirectoryIdentity::inspect(&self.config.home, &worktree)?.is_some() {
                (Some(worktree.as_path()), Err(invalid_slot_record()))
            } else {
                let repository = self.config.home.join(&worktree_target.workspace);
                let resolved = match crate::paths::validate_selector(base, "worktree base") {
                    Ok(()) => {
                        if let Some(commit) = crate::git::resolve_loose_commit(&repository, base) {
                            Ok(commit)
                        } else {
                            let git = crate::git::GitRunner::new(self.config.allow_local_git);
                            crate::workspace_source::resolve_commit(&repository, &git, base).await
                        }
                    }
                    Err(error) => Err(error),
                };
                (None, resolved)
            };
        match resolved {
            Ok(commit) => Ok(Ok(commit)),
            Err(error) if unbound && !error.retryable => {
                self.refuse_pre_binding_open(permit, operation, occupied, error, worktree_guard)
                    .await
            }
            Err(error) => Err(error),
        }
    }

    async fn refuse_pre_binding_open<T>(
        &self,
        permit: &MutationPermit,
        operation: &str,
        occupied_worktree: Option<&Path>,
        error: RuntimeError,
        _worktree: &tokio::sync::MutexGuard<'_, ()>,
    ) -> Fenced<T> {
        let MutationScope::AgentSlot { slot, .. } = permit.scope() else {
            return Err(error);
        };
        let config = self.config.clone();
        let slot = AgentSlot::new(slot.clone());
        let occupied_worktree = occupied_worktree.map(Path::to_path_buf);
        let expected_op = operation.to_owned();
        if let Err(refusal) = self
            .mutations
            .mutation_ledger()?
            .finish_pre_binding_refusal(
                permit,
                expected_op.clone(),
                error.code.clone(),
                error.detail.clone(),
                move || {
                    let home = config.agent_home(slot.as_str());
                    if SlotBinding::read(&config, &slot)?.is_some()
                        || DirectoryIdentity::inspect(&config.home, &home)?.is_some()
                        || conflict_evidence::WorktreeConflictCleanupEvidence::read(&config, &slot)?
                            .is_some_and(|evidence| evidence.operation == expected_op)
                    {
                        return Err(invalid_slot_record());
                    }
                    if let Some(path) = occupied_worktree.as_deref() {
                        if DirectoryIdentity::inspect(&config.home, path)?.is_none() {
                            return Err(invalid_slot_record());
                        }
                    }
                    Ok(())
                },
            )
            .await?
        {
            return Ok(Err(refusal));
        }
        Err(error)
    }
}

fn interrupted_git_registration(
    config: &RuntimeConfig,
    target: &WorktreeTarget,
    stage: &Path,
    operation: &str,
) -> Result<Option<OwnedPath>> {
    let repository = config.home.join(&target.workspace);
    if !crate::worktree::repository_exists(&repository)? {
        return Ok(None);
    }
    let parent = repository.join(".git/worktrees");
    if !crate::worktree::real_directory_or_absent(&parent)? {
        return Ok(None);
    }
    let forward = stage.join(".git");
    let mut matching = None;
    for entry in std::fs::read_dir(parent).map_err(slot_record_io)? {
        let entry = entry.map_err(slot_record_io)?;
        if !entry.file_type().map_err(slot_record_io)?.is_dir() {
            continue;
        }
        let path = entry.path();
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&path)
            .map_err(slot_record_io)?;
        let Some(reverse) = registration_record(&directory, "gitdir")? else {
            continue;
        };
        if Path::new(reverse.trim_end()) != forward
            || registration_record(&directory, "locked")?
                .is_none_or(|reason| reason.trim_end() != operation)
        {
            continue;
        }
        let identity =
            DirectoryIdentity::inspect(&config.home, &path)?.ok_or_else(invalid_slot_record)?;
        if identity
            != DirectoryIdentity::on_home(
                &config.home,
                &directory.metadata().map_err(slot_record_io)?,
            )?
        {
            return Err(invalid_slot_record());
        }
        if matching.is_some() {
            return Err(invalid_slot_record());
        }
        matching = Some(OwnedPath::capture(&config.home, &path)?);
    }
    Ok(matching)
}

pub(super) fn registration_record(directory: &std::fs::File, name: &str) -> Result<Option<String>> {
    super::agent::read_git_record(directory, name)
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn publish_worktree(
    config: &RuntimeConfig,
    binding: &SlotBinding,
    target: &Path,
) -> Result<()> {
    publish_worktree_with_binding(config, binding, target, None)
}

pub(super) fn publish_worktree_with_binding(
    config: &RuntimeConfig,
    binding: &SlotBinding,
    target: &Path,
    staged_binding: Option<super::agent::receipts::StagedSlotRecord>,
) -> Result<()> {
    let stage = binding.worktree_stage(&config.home)?;
    let identity = binding.worktree_identity.ok_or_else(invalid_slot_record)?;
    let prepared = (|| -> Result<Option<(std::fs::File, CString, std::fs::File, bool)>> {
        let (metadata, registered) = binding
            .registration
            .as_ref()
            .ok_or_else(invalid_slot_record)?;
        registered.require(&config.home, metadata)?;
        let canonical = target.join(".git");
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(metadata)
            .map_err(slot_record_io)?;
        registered.require_directory(&config.home, &directory)?;
        let recorded =
            registration_record(&directory, "gitdir")?.ok_or_else(invalid_slot_record)?;
        let linked = Path::new(recorded.trim_end()) == canonical;
        if !linked && Path::new(recorded.trim_end()) != stage.join(".git") {
            return Err(invalid_slot_record());
        }
        let already_moved = DirectoryIdentity::inspect(&config.home, target)?.is_some();
        let checkout = if already_moved { target } else { &stage };
        identity.require(&config.home, checkout)?;
        super::agent::verify_worktree_publication(config, binding, checkout, &directory, metadata)?;
        if linked {
            identity.require(&config.home, target)?;
            return Ok(None);
        }
        let path = canonical.to_str().ok_or_else(invalid_slot_record)?;
        let (name, mut file) = crate::agent_attachment::staging_names("gitdir.cma-stage".into())
            .find_map(|name| {
                match crate::agent_attachment::open_at(
                    &directory,
                    &name,
                    libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                    0o600,
                ) {
                    Ok(file) => Some(Ok((name, file))),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                    Err(error) => Some(Err(slot_record_io(error))),
                }
            })
            .ok_or_else(crate::agent_attachment::staging_exhausted)??;
        writeln!(file, "{path}").map_err(slot_record_io)?;
        let source = CString::new(name).map_err(|_| invalid_slot_record())?;
        Ok(Some((directory, source, file, already_moved)))
    })();
    let (directory, source, file, already_moved) = match prepared {
        Ok(Some(prepared)) => prepared,
        Ok(None) => {
            if let Some(staged) = staged_binding {
                staged.commit()?;
            }
            return Ok(());
        }
        Err(error) => {
            if let Some(staged) = staged_binding {
                let _ = staged.commit();
            }
            return Err(error);
        }
    };
    let slot_record = if let Some(staged) = staged_binding {
        crate::fs_durability::sync_batch(&[&file, &staged.file], |f| f.sync_all())
            .map_err(slot_record_io)?;
        std::fs::rename(&staged.staged, &staged.record).map_err(slot_record_io)?;
        Some(staged.record)
    } else {
        file.sync_all().map_err(slot_record_io)?;
        None
    };
    let slot_parent = slot_record.as_deref().and_then(Path::parent);
    let fd = directory.as_raw_fd();
    if !already_moved {
        if let Err(error) = crate::fs_durability::rename_noreplace_entry(&stage, target) {
            // SAFETY: `source` was just created exclusively inside `directory`.
            unsafe { libc::unlinkat(fd, source.as_ptr(), 0) };
            if let Some(parent) = slot_parent {
                let _ = crate::fs_durability::sync_directory(parent);
            }
            return Err(slot_record_io(error));
        }
    }
    identity.require(&config.home, target)?;
    // Both entries are relative to the verified Git registration directory.
    if unsafe { libc::renameat(fd, source.as_ptr(), fd, c"gitdir".as_ptr()) } != 0 {
        return Err(slot_record_io(std::io::Error::last_os_error()));
    }
    let mut extra = Vec::new();
    if !already_moved {
        let stage_parent = stage.parent().ok_or_else(invalid_slot_record)?;
        let target_parent = target.parent().ok_or_else(invalid_slot_record)?;
        extra.push(target_parent);
        if stage_parent != target_parent {
            extra.push(stage_parent);
        }
    }
    if let Some(parent) = slot_parent.filter(|p| !extra.contains(p)) {
        extra.push(parent);
    }
    crate::fs_durability::sync_file_and_dirs(&directory, &extra).map_err(slot_record_io)
}

#[path = "supervisor_worktree_conflict.rs"]
mod conflict;
#[path = "supervisor_worktree_conflict_evidence.rs"]
pub(in crate::supervisor) mod conflict_evidence;

#[cfg(all(test, target_os = "linux"))]
#[path = "supervisor_agent_validation_tests.rs"]
mod tests;
