use layer3_adapter::wire::v4::WorktreeTarget;
use std::ffi::CString;
use std::fs::OpenOptions;
use std::io::{Read as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::Path;

use super::agent::receipts::{
    invalid_slot_record, slot_record_io, slot_registration, DirectoryIdentity, SlotBinding,
};
use super::Supervisor;
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit};
use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath};

impl super::Supervisor {
    pub(crate) fn validate_retained_worktree_incarnation(incarnation_id: &str) -> Result<()> {
        if incarnation_id.len() != 64
            || !incarnation_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(RuntimeError::rejected(
                "worktree_incarnation_unconfirmed",
                "the tombstone does not name a retained Worktree operation",
            ));
        }
        Ok(())
    }

    pub(crate) fn slot_branch_marker(operation: &str) -> String {
        format!("CMA slot {operation}")
    }

    pub(crate) async fn matches_slot_branch(
        git: &crate::git::GitRunner,
        repository: &Path,
        reference: &str,
        operation: &str,
        base_commit: &str,
    ) -> Result<bool> {
        let expected = format!("{base_commit} {}", Self::slot_branch_marker(operation));
        let observed = git
            .checked(
                repository,
                ["reflog", "show", "-1", "--format=%H %gs", reference],
                "verify the slot branch",
            )
            .await?;
        Ok(observed.stdout.trim() == expected)
    }
}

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
        _worktree: &tokio::sync::MutexGuard<'_, ()>,
    ) -> Fenced<SlotBinding> {
        let ledger = self.mutations.mutation_ledger()?;
        let target = crate::worktree::expected_path(
            &self.config.home,
            &binding.worktree.workspace,
            &binding.worktree.name,
        );
        if DirectoryIdentity::inspect(&target)?.is_some() {
            let config = self.config.clone();
            let expected = binding.clone();
            let cleaned = ledger
                .publish_mutation(permit, move || {
                    let current = SlotBinding::read(&config, &expected.slot)?
                        .ok_or_else(invalid_slot_record)?;
                    if !current.same_writer_lineage(&expected) {
                        return Err(invalid_slot_record());
                    }
                    cleanup_conflicting_worktree_stage(&config, &current, &target)
                })
                .await?;
            match cleaned {
                Ok(true) => {
                    super::agent::receipts::remove_slot_branch(&self.config, &binding).await?;
                }
                Ok(false) => {}
                Err(refusal) => return Ok(Err(refusal)),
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
        let config = self.config.clone();
        let claimed = ledger
            .publish_mutation(permit, move || {
                loop {
                    let stage = binding.worktree_stage(&config.home)?;
                    if let Some(identity) = binding.worktree_identity {
                        if DirectoryIdentity::inspect(&stage)?.is_some() {
                            identity.require(&stage)?;
                            return Ok(binding);
                        }
                        // The prepublication stage was already isolated or removed.
                        binding.worktree_identity = None;
                        binding.worktree_stage_attempt = binding
                            .worktree_stage_attempt
                            .checked_add(1)
                            .ok_or_else(invalid_slot_record)?;
                        continue;
                    }
                    let parent = stage.parent().ok_or_else(invalid_slot_record)?;
                    crate::agent_home::ensure_parents(&config.home, parent)?;
                    match crate::fs_durability::create_dir(&stage) {
                        Ok(()) => {
                            binding.worktree_identity = Some(
                                DirectoryIdentity::inspect(&stage)?
                                    .ok_or_else(invalid_slot_record)?,
                            );
                            binding.write(&config)?;
                            return Ok(binding);
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                            binding.worktree_stage_attempt = binding
                                .worktree_stage_attempt
                                .checked_add(1)
                                .ok_or_else(invalid_slot_record)?;
                        }
                        Err(error) => return Err(slot_record_io(error)),
                    }
                }
            })
            .await?;
        binding = match claimed {
            Ok(binding) => binding,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let stage = binding.worktree_stage(&self.config.home)?;
        let identity = binding.worktree_identity.ok_or_else(invalid_slot_record)?;
        identity.require(&stage)?;
        if std::fs::read_dir(&stage)
            .map_err(slot_record_io)?
            .next()
            .is_none()
            && interrupted_git_registration(&self.config, &binding.worktree, &stage, &operation)?
                .is_none()
        {
            let staged = crate::worktree::stage_resource(
                &self.config.home,
                self.config.allow_local_git,
                &binding.worktree,
                &base,
                &operation,
                stage.clone(),
            )
            .await?;
            let expected = binding.resources.as_ref().ok_or_else(invalid_slot_record)?;
            if staged.path != stage
                || staged.base_commit != base
                || staged.branch != expected.branch
            {
                return Err(invalid_slot_record());
            }
        }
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
                    identity.require(&stage)?;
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
        identity.require(&stage)?;
        let registration =
            slot_registration(&self.config.home, &binding.worktree, &stage, &operation)?
                .ok_or_else(invalid_slot_record)?;
        let registered =
            DirectoryIdentity::inspect(&registration)?.ok_or_else(invalid_slot_record)?;
        binding.registration = Some((registration, registered));
        match self.write_slot_binding(permit, binding.clone()).await? {
            Ok(()) => Ok(Ok(binding)),
            Err(refusal) => Ok(Err(refusal)),
        }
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
        let identity = DirectoryIdentity::inspect(&path)?.ok_or_else(invalid_slot_record)?;
        identity.require_directory(&directory)?;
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

pub(super) fn publish_worktree(
    config: &RuntimeConfig,
    binding: &SlotBinding,
    target: &Path,
) -> Result<()> {
    let stage = binding.worktree_stage(&config.home)?;
    let identity = binding.worktree_identity.ok_or_else(invalid_slot_record)?;
    let (metadata, registered) = binding
        .registration
        .as_ref()
        .ok_or_else(invalid_slot_record)?;
    registered.require(metadata)?;
    let canonical = target.join(".git");
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(metadata)
        .map_err(slot_record_io)?;
    registered.require_directory(&directory)?;
    let reverse = crate::agent_attachment::open_at(
        &directory,
        "gitdir",
        libc::O_RDONLY | libc::O_NONBLOCK,
        0,
    )
    .map_err(slot_record_io)?;
    let stat = reverse.metadata().map_err(slot_record_io)?;
    if !stat.is_file() || stat.nlink() != 1 || stat.len() > 4096 {
        return Err(invalid_slot_record());
    }
    let mut recorded = String::new();
    reverse
        .take(4097)
        .read_to_string(&mut recorded)
        .map_err(slot_record_io)?;
    let linked = Path::new(recorded.trim_end()) == canonical;
    if !linked && Path::new(recorded.trim_end()) != stage.join(".git") {
        return Err(invalid_slot_record());
    }
    let already_moved = DirectoryIdentity::inspect(target)?.is_some();
    let checkout = if already_moved { target } else { &stage };
    identity.require(checkout)?;
    super::agent::verify_worktree_publication(config, binding, checkout, &directory, metadata)?;
    if linked {
        return identity.require(target);
    }
    if !already_moved {
        crate::fs_durability::rename_noreplace(&stage, target).map_err(slot_record_io)?;
    }
    identity.require(target)?;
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
    file.sync_all().map_err(slot_record_io)?;
    let source = CString::new(name).map_err(|_| invalid_slot_record())?;
    let fd = directory.as_raw_fd();
    // Both entries are relative to the verified Git registration directory.
    if unsafe { libc::renameat(fd, source.as_ptr(), fd, c"gitdir".as_ptr()) } != 0 {
        return Err(slot_record_io(std::io::Error::last_os_error()));
    }
    directory.sync_all().map_err(slot_record_io)
}

/// Remove a loser's unpublished staged checkout and Git worktree registration
/// when another slot already owns `target`. Leaves untouched any stage whose
/// target is absent, already matches this binding, or fails custody checks.
pub(super) fn cleanup_conflicting_worktree_stage(
    config: &RuntimeConfig,
    binding: &SlotBinding,
    target: &Path,
) -> Result<bool> {
    let Some(identity) = binding.worktree_identity else {
        return Ok(false);
    };
    let Some(observed_target) = DirectoryIdentity::inspect(target)? else {
        return Ok(false);
    };
    if observed_target == identity
        || binding.writer.is_some()
        || binding.conversation.is_some()
        || binding.home_identity.is_some()
    {
        return Ok(false);
    }
    let stage = binding.worktree_stage(&config.home)?;
    if DirectoryIdentity::inspect(&stage)? != Some(identity) {
        return Ok(false);
    }
    let operation = binding.worktree_operation()?;
    let registration = match &binding.registration {
        Some((metadata, registered)) => {
            if DirectoryIdentity::inspect(metadata)? != Some(*registered)
                || slot_registration(&config.home, &binding.worktree, &stage, operation)?.as_ref()
                    != Some(metadata)
            {
                return Ok(false);
            }
            Some(OwnedPath::capture(&config.home, metadata)?)
        }
        None => interrupted_git_registration(config, &binding.worktree, &stage, operation)?,
    };
    let owned_stage = OwnedPath::capture(&config.home, &stage)?;
    if let Some(registration) = registration {
        atomic_move_to_trash(&config.home, &registration, operation)?;
    }
    atomic_move_to_trash(&config.home, &owned_stage, operation)?;
    if binding.home_adoption.is_none() {
        SlotBinding::remove(config, &binding.slot)?;
    } else {
        let mut updated = binding.clone();
        updated.worktree_identity = None;
        updated.registration = None;
        updated.write(config)?;
    }
    Ok(true)
}

#[cfg(all(test, target_os = "linux"))]
#[path = "supervisor_agent_validation_tests.rs"]
mod tests;
