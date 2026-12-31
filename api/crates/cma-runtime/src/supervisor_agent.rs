use super::{AgentProcess, Supervisor, MAX_AGENT_SLOTS};
use crate::failure::{Result, RuntimeError};
use crate::mutation_store::ProcessFilter;
use crate::paths::{path_is_directory, path_parts, safe_component};
use cma_runtime::agent_slot_rules::{
    admit_durable_open, slot_admission, slot_home, slot_worktree, valid_agent_command,
    DurableIdentity, HeldSlot, PublishedPath, SlotRefusal,
};
use cma_runtime_wire::agent::{AgentLaunch, AgentSlot};
use std::collections::BTreeMap;
use std::path::Path;

#[path = "supervisor_agent_receipts.rs"]
pub(super) mod receipts;
#[cfg(all(test, target_os = "linux"))]
#[path = "supervisor_agent_resources_tests.rs"]
mod resources_tests;
#[path = "supervisor_slot_v4.rs"]
pub(super) mod slot_v4;

impl AgentProcess {
    pub(super) fn verified_writer_identity(&self) -> Option<(i32, u64)> {
        self.slot.as_ref()?.verified_writer_identity()
    }
}

impl receipts::SlotBinding {
    pub(in crate::supervisor) fn require_resource_paths(
        &self,
        home: &Path,
        slot_root: &Path,
    ) -> Result<()> {
        safe_component(&self.worktree.workspace, "workspace name")?;
        safe_component(&self.worktree.name, "worktree name")?;
        if let Some(resources) = &self.resources {
            let worktree =
                crate::worktree::expected_path(home, &self.worktree.workspace, &self.worktree.name);
            if resources.agent_id != self.slot
                || Path::new(&resources.home) != slot_root.join("home")
                || Path::new(&resources.worktree_path) != worktree
            {
                return Err(receipts::invalid_slot_record());
            }
        }
        Ok(())
    }
}

impl Supervisor {
    pub(in crate::supervisor) async fn clear_slot_writer(
        &self,
        permit: &crate::mutation_ledger::MutationPermit,
        expected: receipts::SlotBinding,
    ) -> crate::mutation_ledger::Fenced<()> {
        let config = self.config.clone();
        self.mutations
            .mutation_ledger()?
            .publish_mutation(permit, move || {
                let mut current = receipts::SlotBinding::read(&config, &expected.slot)?
                    .ok_or_else(receipts::invalid_slot_record)?;
                if !current.same_writer_lineage(&expected) {
                    return Err(receipts::invalid_slot_record());
                }
                current.writer = None;
                current.write(&config)
            })
            .await
    }

    pub(in crate::supervisor) async fn trash_slot_artifacts(
        &self,
        permit: &crate::mutation_ledger::MutationPermit,
        operation: &str,
        binding: receipts::SlotBinding,
    ) -> crate::mutation_ledger::Fenced<()> {
        use crate::workspace_source::trash::atomic_move_to_trash;
        use receipts::{invalid_slot_record, owned_if_present, DirectoryIdentity, SlotBinding};

        if binding.writer.is_some()
            || self.agents.read().await.contains_key(&binding.slot)
            || self.dormant_slots.read().await.contains_key(&binding.slot)
        {
            return Err(invalid_slot_record());
        }
        let _worktree = self.worktree_gate.lock().await;
        let ledger = self.mutations.mutation_ledger()?;
        let config = self.config.clone();
        let operation_id = operation.to_owned();
        let isolated = ledger
            .publish_mutation(permit, move || {
                require_stopped_binding(&config, &binding)?;
                let worktree = crate::worktree::expected_path(
                    &config.home,
                    &binding.worktree.workspace,
                    &binding.worktree.name,
                );
                let home = config.agent_home(binding.slot.as_str());
                let stage = binding.worktree_stage(&config.home)?;
                let mut owned = Vec::new();
                owned.extend(owned_if_present(
                    &config.home,
                    &worktree,
                    binding.worktree_identity,
                )?);
                if let Some(worktree_identity) = binding.worktree_identity {
                    owned.extend(owned_if_present(
                        &config.home,
                        &stage,
                        Some(worktree_identity),
                    )?);
                }
                if let Some((path, identity)) = &binding.registration {
                    owned.extend(owned_if_present(&config.home, path, Some(*identity))?);
                }
                let observed_home = DirectoryIdentity::inspect(&config.home, &home)?;
                let home_identity = if let Some(adoption) = &binding.home_adoption {
                    let adoption_stage = crate::agent_home::adoption_stage_path(
                        &config,
                        binding.slot.as_str(),
                        &adoption.operation,
                        adoption.stage_attempt,
                    );
                    let (expected_home, expected_stage) =
                        if adoption.replacement.matches_observed(observed_home) {
                            (Some(adoption.replacement), binding.home_identity)
                        } else {
                            (binding.home_identity, Some(adoption.replacement))
                        };
                    owned.extend(owned_if_present(
                        &config.home,
                        &adoption_stage,
                        expected_stage,
                    )?);
                    expected_home
                } else {
                    if observed_home.is_none() && binding.home_identity.is_some() {
                        let staging = crate::agent_home::staging_path(
                            &config,
                            binding.slot.as_str(),
                            &binding.operation,
                        );
                        owned.extend(owned_if_present(
                            &config.home,
                            &staging,
                            binding.home_identity,
                        )?);
                    }
                    binding.home_identity
                };
                owned.extend(owned_if_present(&config.home, &home, home_identity)?);
                for artifact in owned {
                    atomic_move_to_trash(&config.home, &artifact, &operation_id)?;
                }
                Ok(binding)
            })
            .await?;
        let binding = match isolated {
            Ok(binding) => binding,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if let Err(refusal) = self.check_slot_publication(permit).await? {
            return Ok(Err(refusal));
        }
        receipts::remove_slot_branch(&self.config, &binding).await?;
        let config = self.config.clone();
        ledger
            .publish_mutation(permit, move || {
                require_stopped_binding(&config, &binding)?;
                let home = config.agent_home(binding.slot.as_str());
                if DirectoryIdentity::inspect(&config.home, &home)?.is_some() {
                    return Err(invalid_slot_record());
                }
                SlotBinding::remove(&config, &binding.slot)?;
                super::agent_validation::conflict_evidence::WorktreeConflictCleanupEvidence::remove_if_present(
                    &config,
                    &binding.slot,
                )?;
                if let Some(parent) = home.parent() {
                    let _ = crate::fs_durability::remove_dir(parent);
                }
                Ok(())
            })
            .await
    }

    pub(super) async fn validate_launch(
        &self,
        launch: &AgentLaunch,
        home_published: bool,
        worktree_published: bool,
        excluding_dormant: Option<&AgentSlot>,
    ) -> Result<()> {
        safe_component(launch.agent_id.as_str(), "agent id")?;
        {
            let agents = self.agents.read().await;
            let dormant = self.dormant_slots.read().await;
            let live: Vec<_> = agents
                .iter()
                .map(|(id, agent)| HeldSlot {
                    id: id.as_str(),
                    worktree: &agent.launch.cwd,
                })
                .collect();
            let dormant: Vec<_> = dormant
                .iter()
                .map(|(id, slot)| HeldSlot {
                    id: id.as_str(),
                    worktree: &slot.resources.worktree_path,
                })
                .collect();
            if let Some(refusal) = slot_admission(
                &live,
                &dormant,
                launch.agent_id.as_str(),
                &launch.cwd,
                excluding_dormant.map(AgentSlot::as_str),
                MAX_AGENT_SLOTS,
            ) {
                return Err(match refusal {
                    SlotRefusal::AlreadyOpen => RuntimeError::rejected(
                        "agent_already_open",
                        "agent slot already has a process",
                    ),
                    SlotRefusal::CapacityReached => RuntimeError::rejected(
                        "agent_capacity_reached",
                        format!("runtime already has its maximum {MAX_AGENT_SLOTS} agent slots"),
                    ),
                    SlotRefusal::WorktreeOwned => RuntimeError::rejected(
                        "worktree_agent_exists",
                        "worktree already has an agent process",
                    ),
                });
            }
        }
        let expected_home = self.config.agent_home(launch.agent_id.as_str());
        match slot_home(
            &path_parts(Path::new(&launch.home)),
            &path_parts(&expected_home),
            home_published,
        ) {
            PublishedPath::Proceed => {}
            PublishedPath::CheckDirectory if path_is_directory(&expected_home) => {}
            _ => {
                return Err(RuntimeError::rejected(
                    "agent_home_invalid",
                    "agent launch does not name its materialized home",
                ))
            }
        }
        let cwd = Path::new(&launch.cwd);
        match slot_worktree(
            crate::worktree::parse_path(&self.config.home, cwd),
            worktree_published,
        ) {
            PublishedPath::Proceed => {}
            PublishedPath::CheckDirectory
                if path_is_directory(cwd) && cwd.join(".git").is_file() => {}
            _ => {
                return Err(RuntimeError::rejected(
                    "agent_worktree_invalid",
                    "agent launch cwd is not a prepared worktree",
                ))
            }
        }
        let slot_active = self
            .mutations
            .active(ProcessFilter::Agent(launch.agent_id.as_str().into()))
            .await?;
        admit_durable_open(DurableIdentity::Slot, slot_active)
            .map_err(|(code, detail)| RuntimeError::rejected(code, detail))?;
        let worktree_active = self
            .mutations
            .active(ProcessFilter::Worktree(launch.cwd.clone()))
            .await?;
        admit_durable_open(DurableIdentity::Worktree, worktree_active)
            .map_err(|(code, detail)| RuntimeError::rejected(code, detail))?;
        validate_program(&launch.program, &launch.args)
    }

    pub(super) fn process_environment(
        &self,
        overrides: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>> {
        let mut environment = self.config.process_env.clone();
        for (name, value) in overrides {
            super::validate_environment(name, value)?;
            if (super::reserved(name)
                || (self.config.github_proxy.is_some()
                    && crate::github_proxy::reserved_environment(name)))
                && environment.get(name) != Some(value)
            {
                return Err(RuntimeError::rejected(
                    "agent_environment_conflict",
                    format!("agent environment cannot override reserved variable {name}"),
                ));
            }
            environment.insert(name.clone(), value.clone());
        }
        Ok(environment)
    }
}

// formal: core — Pass the original program and argument bytes to the checked launch rule. | agent_slot_rules::valid_agent_command
pub(super) fn validate_program(program: &str, args: &[String]) -> Result<()> {
    let arguments: Vec<_> = args.iter().map(|argument| argument.as_bytes()).collect();
    if !valid_agent_command(program.as_bytes(), &arguments) {
        return Err(RuntimeError::rejected(
            "agent_program_invalid",
            "agent program or argument contains an invalid value",
        ));
    }
    Ok(())
}

fn require_stopped_binding(
    config: &crate::config::RuntimeConfig,
    expected: &receipts::SlotBinding,
) -> Result<()> {
    let record = receipts::SlotBinding::read(config, &expected.slot)?
        .ok_or_else(receipts::invalid_slot_record)?;
    if record.writer.is_some() || !record.same_writer_lineage(expected) {
        return Err(receipts::invalid_slot_record());
    }
    Ok(())
}

pub(super) fn verify_worktree_publication(
    config: &crate::config::RuntimeConfig,
    binding: &receipts::SlotBinding,
    checkout: &Path,
    registration: &std::fs::File,
    metadata: &Path,
) -> Result<()> {
    use super::agent_validation::registration_record;
    use receipts::{invalid_slot_record, slot_record_io};
    use std::os::unix::fs::OpenOptionsExt;

    let open_directory = |path: &Path| {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(path)
            .map_err(slot_record_io)
    };
    let checkout = open_directory(checkout)?;
    binding
        .worktree_identity
        .ok_or_else(invalid_slot_record)?
        .require_directory(&config.home, &checkout)?;
    let forward = registration_record(&checkout, ".git")?.ok_or_else(invalid_slot_record)?;
    let linked_metadata = forward
        .strip_prefix("gitdir: ")
        .ok_or_else(invalid_slot_record)?;
    let repository = config.home.join(&binding.worktree.workspace).join(".git");
    if Path::new(linked_metadata.trim_end()) != metadata
        || metadata.parent() != Some(repository.join("worktrees").as_path())
    {
        return Err(invalid_slot_record());
    }
    let operation = binding.worktree_operation()?;
    if registration_record(registration, "locked")?
        .as_deref()
        .map(str::trim_end)
        != Some(operation)
    {
        return Err(invalid_slot_record());
    }
    if binding.conversation.is_some() {
        return Ok(());
    }

    let resources = binding.resources.as_ref().ok_or_else(invalid_slot_record)?;
    let reference = format!("refs/heads/{}", resources.branch);
    let head = registration_record(registration, "HEAD")?.ok_or_else(invalid_slot_record)?;
    if head.trim_end() != format!("ref: {reference}") {
        return Err(invalid_slot_record());
    }
    let read_ref = |relative: &Path| {
        let parent = relative.parent().ok_or_else(invalid_slot_record)?;
        let path = repository.join(parent);
        if !crate::agent_home::existing_parents_are_directories(&config.home, &path)? {
            return Err(invalid_slot_record());
        }
        let dir = open_directory(&path)?;
        let name = relative
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(invalid_slot_record)?;
        registration_record(&dir, name)?.ok_or_else(invalid_slot_record)
    };
    let reference = Path::new(&reference);
    let loose_ref = repository.join(reference);
    let tip = match std::fs::symlink_metadata(loose_ref) {
        Ok(_) => read_ref(reference)?.trim_end().to_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if !crate::agent_home::existing_parents_are_directories(&config.home, &repository)? {
                return Err(invalid_slot_record());
            }
            let repository = open_directory(&repository)?;
            let packed = bounded_registration_record(&repository, "packed-refs", 8 * 1024 * 1024)?
                .ok_or_else(invalid_slot_record)?;
            let mut matches = packed.lines().filter_map(|line| {
                let (oid, name) = line.split_once(' ')?;
                (Some(name) == reference.to_str()).then_some(oid)
            });
            let tip = matches.next().ok_or_else(invalid_slot_record)?;
            if matches.next().is_some() {
                return Err(invalid_slot_record());
            }
            tip.to_owned()
        }
        Err(error) => return Err(slot_record_io(error)),
    };
    let reflog = read_ref(&Path::new("logs").join(reference))?;
    let marker = Supervisor::slot_branch_marker(operation);
    let (change, message) = reflog
        .trim_end()
        .rsplit_once('\t')
        .ok_or_else(invalid_slot_record)?;
    let mut fields = change.split_ascii_whitespace();
    let zero = "0".repeat(resources.base_commit.len());
    if tip != resources.base_commit
        || fields.next() != Some(zero.as_str())
        || fields.next() != Some(resources.base_commit.as_str())
        || message != marker
        || reflog.trim_end().lines().count() != 1
    {
        return Err(invalid_slot_record());
    }
    Ok(())
}

pub(in crate::supervisor) fn reserve_worktree_stage_dir(
    config: &crate::config::RuntimeConfig,
    binding: &mut receipts::SlotBinding,
    dirty_parents: &mut std::collections::BTreeSet<std::path::PathBuf>,
) -> Result<()> {
    use receipts::{invalid_slot_record, slot_record_io, DirectoryIdentity};
    loop {
        let stage = binding.worktree_stage(&config.home)?;
        if let Some(identity) = binding.worktree_identity {
            if DirectoryIdentity::inspect(&config.home, &stage)?.is_some() {
                return identity.require(&config.home, &stage);
            }
            binding.worktree_identity = None;
        } else {
            let parent = stage.parent().ok_or_else(invalid_slot_record)?;
            crate::agent_home::ensure_parents_deferred(&config.home, parent, dirty_parents)?;
            match std::fs::create_dir(&stage) {
                Ok(()) => {
                    dirty_parents.insert(parent.to_path_buf());
                    binding.worktree_identity = Some(
                        DirectoryIdentity::inspect(&config.home, &stage)?
                            .ok_or_else(invalid_slot_record)?,
                    );
                    return Ok(());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(slot_record_io(error)),
            }
        }
        binding.worktree_stage_attempt = binding
            .worktree_stage_attempt
            .checked_add(1)
            .ok_or_else(invalid_slot_record)?;
    }
}

pub(super) fn read_git_record(directory: &std::fs::File, name: &str) -> Result<Option<String>> {
    bounded_registration_record(directory, name, 4096)
}

fn bounded_registration_record(
    directory: &std::fs::File,
    name: &str,
    limit: u64,
) -> Result<Option<String>> {
    use receipts::slot_record_io;
    use std::io::Read as _;
    use std::os::unix::fs::MetadataExt as _;

    let file = match crate::agent_attachment::open_at(
        directory,
        name,
        libc::O_RDONLY | libc::O_NONBLOCK,
        0,
    ) {
        Ok(file) => file,
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ELOOP) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(slot_record_io(error)),
    };
    let stat = file.metadata().map_err(slot_record_io)?;
    if !stat.is_file() || stat.nlink() != 1 || stat.len() > limit {
        return Ok(None);
    }
    let mut contents = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut contents)
        .map_err(slot_record_io)?;
    if contents.len() as u64 > limit {
        return Ok(None);
    }
    Ok(String::from_utf8(contents).ok())
}
