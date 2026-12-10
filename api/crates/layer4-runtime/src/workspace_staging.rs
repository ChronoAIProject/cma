//! Contract-4 workspace preparation. The bound operation owns the staging
//! checkpoint and only its admitted publisher can expose the finished checkout.
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspaceCheckpoint, InitializeWorkspacePayload,
    InitializeWorkspaceReceipt, InitializeWorkspaceStage, PublishedWorkspace, WorkspacePlan,
};
use layer3_adapter::{CommandReceipt, WorkspaceRequest};
use serde::{Deserialize, Serialize};

pub(crate) use super::validate_staging_request as validate;
use super::{checked_checkout, discard_unconfirmed, staging_digest};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
pub(crate) use crate::workspace_removal_intent::{can_discard_without_setup_join, discard};
use crate::workspace_removal_intent::{read_cleanup, DiscardRecord, StagingIntent};
use crate::{fs_durability, workspace_source};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Checkpoint {
    pub(crate) request_sha256: String,
    pub(crate) operation: InitializeWorkspaceCheckpoint,
    source_commit: Option<String>,
    device: u64,
    inode: u64,
    pub(crate) setup_running: bool,
    commands: Vec<CommandReceipt>,
}

pub(crate) struct Stage {
    home: PathBuf,
    directory: PathBuf,
    plan: WorkspacePlan,
    checkpoint: Checkpoint,
}

#[cfg(test)]
pub(crate) async fn prepare(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
) -> Result<Stage> {
    use crate::command::{run_shell_commands, CommandLimits};

    prepare_with(config, payload, |cwd| async move {
        let plan = &payload.setup;
        let limits = CommandLimits::install(
            plan.timeout_seconds,
            plan.total_timeout_seconds,
            plan.output_limit_bytes,
        )?;
        run_shell_commands(&plan.commands, &cwd, &config.process_env, limits).await
    })
    .await
}

#[cfg(test)]
pub(crate) async fn prepare_with<F: std::future::Future<Output = Result<Vec<CommandReceipt>>>>(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
    run_setup: impl FnOnce(PathBuf) -> F,
) -> Result<Stage> {
    let mut stage = prepare_checkpoint(config, payload).await?;
    stage.setup(config, &payload.setup, run_setup).await?;
    Ok(stage)
}

#[cfg(test)]
pub(super) async fn prepare_checkpoint(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
) -> Result<Stage> {
    begin(config, payload, |_| async {
        Err(discard_unconfirmed(
            "recovery requires a current mutation permit",
        ))
    })
    .await?
    .map_err(|_| discard_unconfirmed("workspace mutation fence changed"))
}

/// Caller holds the Workspace operation and the live Home writer guard. Only
/// the current mutation permit may dispose of an unpromised private checkout.
pub(crate) async fn begin<F: std::future::Future<Output = crate::mutation_ledger::Fenced<()>>>(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
    recover: impl FnOnce(PathBuf) -> F,
) -> crate::mutation_ledger::Fenced<Stage> {
    validate(payload)?;
    let plan = &payload.workspace;
    let staging = config.home.join(".cma/staging");
    ensure_directory(&config.home, &config.home.join(".cma"))?;
    ensure_directory(&config.home, &staging)?;
    let directory = staging.join(&payload.rt_op_id);
    ensure_directory(&config.home, &directory)?;
    let checkout_root = directory.join("checkout");
    ensure_directory(&config.home, &checkout_root)?;
    let request_sha256 = staging_digest(payload)?;
    let intent_path = directory.join("intent.json");
    let intent = StagingIntent {
        rt_op_id: payload.rt_op_id.clone(),
        request_sha256: request_sha256.clone(),
        tracks_setup: true,
    };
    let prior_intent = read_cleanup::<StagingIntent>(&intent_path)?;
    if prior_intent
        .as_ref()
        .is_some_and(|prior| !prior.matches(&payload.rt_op_id, &request_sha256))
    {
        return Err(discard_unconfirmed(
            "staging intent belongs to another request",
        ));
    }
    let checkout = checkout_root.join(&plan.name);
    let published = config.home.join(&plan.name);
    let record = directory.join("stage.json");
    let discard = read_cleanup::<DiscardRecord>(&directory.join("discarded.json"))?;
    let setup_started = read_cleanup::<StagingIntent>(&directory.join("setup-started.json"))?;
    if prior_intent.is_none() {
        if exists(&checkout)?
            || exists(&published)?
            || exists(&record)?
            || discard.is_some()
            || setup_started.is_some()
        {
            return Err(discard_unconfirmed("staging intent is missing"));
        }
        persist(&intent_path, &intent)?;
    }
    if let Some(discarded) = discard {
        if !discarded.matches(&intent) {
            return Err(discard_unconfirmed("discard record is foreign"));
        }
        return Err(RuntimeError::rejected(
            "workspace_setup_indeterminate",
            "workspace staging was discarded after an uncertain or failed effect",
        ));
    }
    if setup_started
        .as_ref()
        .is_some_and(|saved| !saved.matches(&intent.rt_op_id, &request_sha256))
    {
        return Err(discard_unconfirmed("workspace setup evidence is foreign"));
    }
    let checkpoint = match read_cleanup::<Checkpoint>(&record)? {
        Some(checkpoint) => {
            if checkpoint.request_sha256 != request_sha256
                || checkpoint.operation.rt_op_id != payload.rt_op_id
            {
                return Err(discard_unconfirmed(
                    "staging belongs to a different operation or request",
                ));
            }
            checkpoint
                .validate(&payload.setup)
                .map_err(|error| discard_unconfirmed(error.detail))?;
            if setup_started.is_some()
                && checkpoint.operation.stage == InitializeWorkspaceStage::Cloned
            {
                return Err(setup_indeterminate());
            }
            checkpoint
        }
        None => {
            if setup_started.is_some()
                || (!payload.setup.commands.is_empty()
                    && prior_intent
                        .as_ref()
                        .is_some_and(|prior| !prior.tracks_setup))
            {
                return Err(setup_indeterminate());
            }
            require_absent(&published)?;
            let request = WorkspaceRequest::with_clone_depth(
                &payload.rt_op_id,
                &plan.workspace_id,
                &plan.name,
                plan.source.clone(),
                plan.clone_depth,
            )
            .with_repository_connection(plan.repository_connection_id.clone());
            if prior_intent.is_some() {
                if let Err(refusal) = recover(checkout.clone()).await? {
                    return Ok(Err(refusal));
                }
            }
            let receipt = crate::install::materialize(config, &checkout_root, request).await?;
            let metadata = checked_checkout(&checkout, &plan.workspace_id)?;
            if metadata.dev()
                != std::fs::symlink_metadata(&config.home)
                    .map_err(io_error)?
                    .dev()
            {
                return Err(invalid("workspace checkout is on another filesystem"));
            }
            let checkpoint = Checkpoint {
                request_sha256,
                operation: InitializeWorkspaceCheckpoint {
                    rt_op_id: payload.rt_op_id.clone(),
                    stage: InitializeWorkspaceStage::Cloned,
                    resolved_commit: receipt.resolved_commit,
                },
                source_commit: receipt.source_commit,
                device: metadata.dev(),
                inode: metadata.ino(),
                setup_running: false,
                commands: Vec::new(),
            };
            persist(&record, &checkpoint)?;
            checkpoint.observe("completed");
            checkpoint
        }
    };
    Ok(Ok(Stage {
        home: config.home.clone(),
        directory,
        plan: plan.clone(),
        checkpoint,
    }))
}

/// Invoked by the ledger's fenced publication callback, after writer finality.
pub(crate) fn isolate_incomplete(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
) -> Result<()> {
    let directory = config.home.join(".cma/staging").join(&payload.rt_op_id);
    let checkout_root = directory.join("checkout");
    for path in [
        config.home.join(".cma"),
        config.home.join(".cma/staging"),
        directory.clone(),
        checkout_root.clone(),
    ] {
        ensure_directory(&config.home, &path).map_err(|error| discard_unconfirmed(error.detail))?;
    }
    let intent = read_cleanup::<StagingIntent>(&directory.join("intent.json"))?;
    let digest = staging_digest(payload)?;
    if !intent.is_some_and(|intent| {
        intent.matches(&payload.rt_op_id, &digest)
            && (intent.tracks_setup || payload.setup.commands.is_empty())
    }) || exists(&directory.join("stage.json"))?
        || exists(&directory.join("discarded.json"))?
        || exists(&directory.join("setup-started.json"))?
        || exists(&config.home.join(&payload.workspace.name))?
    {
        return Err(discard_unconfirmed(
            "private checkout no longer precedes its first checkpoint",
        ));
    }
    let path = checkout_root.join(&payload.workspace.name);
    if exists(&path)? {
        use crate::workspace_source::trash::{atomic_move_to_trash, OwnedPath};
        let target = OwnedPath::capture(&config.home, &path)
            .map_err(|error| discard_unconfirmed(error.detail))?;
        atomic_move_to_trash(&config.home, &target, &payload.rt_op_id)
            .map_err(|error| discard_unconfirmed(error.detail))?;
        if exists(&path)? {
            return Err(discard_unconfirmed(
                "private checkout still occupies its staging path",
            ));
        }
    }
    Ok(())
}

fn setup_indeterminate() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_setup_indeterminate",
        "workspace setup completion is unproved",
    )
}

impl Stage {
    fn checkout(&self) -> PathBuf {
        self.directory.join("checkout").join(&self.plan.name)
    }

    fn published(&self) -> PathBuf {
        self.home.join(&self.plan.name)
    }

    fn save(&self) -> Result<()> {
        persist(&self.directory.join("stage.json"), &self.checkpoint)
    }

    fn owns(&self, path: &Path) -> Result<()> {
        let metadata =
            super::checked_staged_checkout(path, &self.plan, &self.checkpoint.source_commit)?;
        if metadata.ino() != self.checkpoint.inode
            || metadata.dev()
                != std::fs::symlink_metadata(&self.home)
                    .map_err(io_error)?
                    .dev()
            || fs_durability::mount_identity(path).map_err(io_error)?
                != fs_durability::mount_identity(&self.home).map_err(io_error)?
        {
            return Err(invalid("workspace directory identity changed"));
        }
        Ok(())
    }

    pub(crate) async fn setup<F: std::future::Future<Output = Result<Vec<CommandReceipt>>>>(
        &mut self,
        config: &RuntimeConfig,
        plan: &CommandPlan,
        run_setup: impl FnOnce(PathBuf) -> F,
    ) -> Result<()> {
        let checkout = self.checkout();
        let published = self.published();
        if self.checkpoint.operation.stage != InitializeWorkspaceStage::Cloned {
            let path = match (
                self.checkpoint.operation.stage,
                exists(&checkout)?,
                exists(&published)?,
            ) {
                (InitializeWorkspaceStage::SetupDone, true, false) => &checkout,
                (_, false, true) => &published,
                _ => {
                    return Err(invalid(
                        "workspace checkpoint has ambiguous directory presence",
                    ));
                }
            };
            self.owns(path)?;
            self.checkpoint.observe("reused");
            return Ok(());
        }
        if self.checkpoint.setup_running {
            return Err(RuntimeError::rejected(
                "workspace_setup_indeterminate",
                "workspace setup completion is unproved",
            ));
        }
        require_absent(&published)?;
        self.owns(&checkout)?;
        let git = crate::git::GitRunner::new(config.allow_local_git);
        if workspace_source::resolve_commit(&checkout, &git, "HEAD").await?
            != self.checkpoint.operation.resolved_commit
        {
            return Err(invalid("staged workspace commit changed before setup"));
        }
        // Persist before executing arbitrary commands. An interrupted setup
        // cannot be replayed automatically, even if the script looks complete.
        if !plan.commands.is_empty() {
            let intent = StagingIntent {
                rt_op_id: self.checkpoint.operation.rt_op_id.clone(),
                request_sha256: self.checkpoint.request_sha256.clone(),
                tracks_setup: true,
            };
            persist(&self.directory.join("setup-started.json"), &intent)?;
        }
        self.checkpoint.setup_running = true;
        self.save()?;
        self.checkpoint.commands = run_setup(checkout.clone()).await?;
        self.owns(&checkout)?;
        fs_durability::sync_tree(&checkout).map_err(io_error)?;
        self.checkpoint.setup_running = false;
        self.checkpoint.operation.stage = InitializeWorkspaceStage::SetupDone;
        self.save()?;
        self.checkpoint.observe("completed");
        Ok(())
    }

    /// Invoke this inside A2's durable fenced publication callback.
    pub(crate) fn publish(mut self) -> Result<InitializeWorkspaceReceipt> {
        let checkout = self.checkout();
        let published = self.published();
        match self.checkpoint.operation.stage {
            InitializeWorkspaceStage::Cloned => {
                return Err(invalid("workspace setup has not committed"));
            }
            InitializeWorkspaceStage::SetupDone => {
                if exists(&checkout)? {
                    self.owns(&checkout)?;
                    require_absent(&published)?;
                    fs_durability::rename_noreplace(&checkout, &published).map_err(io_error)?;
                }
                self.owns(&published)?;
                fs_durability::sync_parent(&checkout).map_err(io_error)?;
                fs_durability::sync_parent(&published).map_err(io_error)?;
                self.checkpoint.operation.stage = InitializeWorkspaceStage::Published;
                self.save()?;
                self.checkpoint.observe("completed");
            }
            InitializeWorkspaceStage::Published => {
                require_absent(&checkout)?;
                self.owns(&published)?;
            }
        }
        Ok(InitializeWorkspaceReceipt {
            rt_op_id: self.checkpoint.operation.rt_op_id,
            workspace: PublishedWorkspace {
                workspace_id: self.plan.workspace_id,
                name: self.plan.name,
                path: published.to_string_lossy().into_owned(),
                resolved_commit: self.checkpoint.operation.resolved_commit,
                source_commit: self.checkpoint.source_commit,
            },
            setup_commands: self.checkpoint.commands,
        })
    }
}

impl Checkpoint {
    pub(crate) fn identity(&self) -> (u64, u64) {
        (self.device, self.inode)
    }

    pub(crate) fn validate(&self, plan: &CommandPlan) -> Result<()> {
        let hex = |id: &str, length: usize| {
            id.len() == length && id.bytes().all(|b| b.is_ascii_hexdigit())
        };
        let commit = |id: &str| hex(id, 40) || hex(id, 64);
        let valid_receipts = self.commands.len() == plan.commands.len()
            && self.commands.iter().enumerate().all(|(index, command)| {
                command.index as usize == index
                    && command.exit_code == 0
                    && hex(&command.stdout_sha256, 64)
                    && hex(&command.stderr_sha256, 64)
            });
        let valid_phase = match self.operation.stage {
            InitializeWorkspaceStage::Cloned => self.commands.is_empty(),
            _ => !self.setup_running && valid_receipts,
        };
        if !commit(&self.operation.resolved_commit)
            || !self.source_commit.as_deref().is_none_or(commit)
            || !valid_phase
        {
            return Err(invalid(
                "workspace checkpoint has inconsistent phase evidence",
            ));
        }
        Ok(())
    }

    fn observe(&self, outcome: &str) {
        tracing::debug!(event = "workspace_phase", rt_op_id = %self.operation.rt_op_id,
            stage = ?self.operation.stage, resolved_commit = %self.operation.resolved_commit,
            outcome, "workspace checkpoint transition");
    }
}

pub(crate) fn ensure_directory(home: &Path, path: &Path) -> Result<()> {
    let home_metadata = fs::symlink_metadata(home).map_err(io_error)?;
    if !home_metadata.is_dir() {
        return Err(invalid("workspace home is unsafe"));
    }
    if !exists(path)? {
        fs_durability::create_dir_all(path).map_err(io_error)?;
    }
    let metadata = fs::symlink_metadata(path).map_err(io_error)?;
    if !metadata.is_dir()
        || metadata.dev() != home_metadata.dev()
        || fs_durability::mount_identity(path).map_err(io_error)?
            != fs_durability::mount_identity(home).map_err(io_error)?
    {
        return Err(invalid("workspace staging is not a real home directory"));
    }
    fs_durability::sync_parent(path).map_err(io_error)
}

pub(crate) fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_error(error)),
    }
}

fn require_absent(path: &Path) -> Result<()> {
    if exists(path)? {
        Err(invalid("workspace path already exists"))
    } else {
        Ok(())
    }
}

fn persist(path: &Path, checkpoint: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(checkpoint)
        .map_err(|_| invalid("workspace checkpoint cannot be encoded"))?;
    fs_durability::write_atomic(path, &bytes).map_err(io_error)
}

fn invalid(detail: &str) -> RuntimeError {
    RuntimeError::rejected("workspace_stage_invalid", detail)
}
fn io_error(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_stage_io_failed", error.to_string())
}
