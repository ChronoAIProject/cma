//! Contract-4 workspace preparation. The bound operation owns the staging
//! checkpoint and only its admitted publisher can expose the finished checkout.
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use cma_runtime::filesystem_rules::{
    agent_home_presence, workspace_removal_directory, workspace_removal_identity,
    workspace_staging_clear, workspace_staging_commit, workspace_staging_phase,
    workspace_staging_publication, WorkspaceStagingCommand, WorkspaceStagingPhase,
    WorkspaceStagingPublication,
};
use cma_runtime_wire::runtime::CommandReceipt;
use cma_runtime_wire::wire::v4::{
    CommandPlan, InitializeWorkspaceCheckpoint, InitializeWorkspacePayload,
    InitializeWorkspaceReceipt, InitializeWorkspaceStage, PublishedWorkspace, WorkspacePlan,
};
use cma_runtime_wire::workspace::{WorkspaceRequest, WorkspaceSource};
use serde::{Deserialize, Serialize};

pub(crate) use super::validate_staging_request as validate;
use super::{checked_checkout, discard_unconfirmed, staging_digest};
use crate::agent_home::{home_entry_kind, home_io_kind};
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

/// Caller holds the authoritative workspace name and operation guard.
pub(crate) async fn prepare_with<F: std::future::Future<Output = Result<Vec<CommandReceipt>>>>(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
    run_setup: impl FnOnce(PathBuf) -> F,
) -> Result<Stage> {
    let mut stage = prepare_checkpoint(config, payload).await?;
    stage.setup(config, &payload.setup, run_setup).await?;
    Ok(stage)
}

pub(super) async fn prepare_checkpoint(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
) -> Result<Stage> {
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
            clear_unrecorded(&config.home, &checkout, &payload.rt_op_id)?;
            let request = WorkspaceRequest::with_clone_depth(
                &payload.rt_op_id,
                &plan.workspace_id,
                &plan.name,
                plan.source.clone(),
                plan.clone_depth,
            )
            .with_repository_connection(plan.repository_connection_id.clone());
            let receipt = if matches!(
                plan.source,
                WorkspaceSource::RepositorySnapshot { .. }
                    | WorkspaceSource::PublicRepositorySnapshot { .. }
            ) {
                crate::repository_snapshot::prepare(config, &checkout_root, &request).await?
            } else {
                workspace_source::prepare(&checkout_root, config.allow_local_git, &request).await?
            };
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
    Ok(Stage {
        home: config.home.clone(),
        directory,
        plan: plan.clone(),
        checkpoint,
    })
}

fn setup_indeterminate() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_setup_indeterminate",
        "workspace setup completion is unproved",
    )
}

/// Staged checkouts that a detached blocking writer may still change after the
/// attempt that started it was dropped.
static WRITERS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

fn writers() -> MutexGuard<'static, BTreeSet<PathBuf>> {
    WRITERS.lock().unwrap_or_else(PoisonError::into_inner)
}

struct CheckoutWriter(PathBuf);

impl Drop for CheckoutWriter {
    fn drop(&mut self) {
        writers().remove(&self.0);
    }
}

/// Runs `write` on the blocking pool with `checkout` registered until `write`
/// returns, which can be after its caller stopped waiting.
pub(crate) fn spawn_checkout_writer<T: Send + 'static>(
    checkout: &Path,
    write: impl FnOnce(&Path) -> T + Send + 'static,
) -> Result<tokio::task::JoinHandle<T>> {
    if !writers().insert(checkout.to_path_buf()) {
        return Err(writer_active());
    }
    let writer = CheckoutWriter(checkout.to_path_buf());
    // The task owns the registration, so it ends only when `write` returns.
    Ok(tokio::task::spawn_blocking(move || write(&writer.0)))
}

/// Sets aside the checkout of an operation that recorded nothing about it. No
/// setup starts before the checkpoint is saved, so without a checkpoint, setup
/// evidence or discard record nothing was set up, published or reported.
// formal: core — Retain writer exclusion and apply native absence and kind decisions before removing an entry. | filesystem_rules::workspace_staging_clear
pub(crate) fn clear_unrecorded(home: &Path, checkout: &Path, operation: &str) -> Result<()> {
    let active = writers().contains(checkout);
    let observed = (!active).then(|| fs::symlink_metadata(checkout)
        .map(|metadata| home_entry_kind(&metadata))
        .map_err(|error| (home_io_kind(&error), error)));
    match workspace_staging_clear(observed) {
        Err(None) => Err(writer_active()),
        Err(Some(error)) => Err(io_error(error)),
        Ok(None) => Ok(()),
        // Only the entry itself goes: a link never leads the removal elsewhere.
        Ok(Some(false)) => fs_durability::remove_file(checkout).map_err(io_error),
        Ok(Some(true)) => {
            let owned = super::trash::OwnedPath::capture(home, checkout)?;
            super::trash::atomic_move_to_trash(home, &owned, operation)
        }
    }
}

fn writer_active() -> RuntimeError {
    discard_unconfirmed("a dropped preparation may still write the staged checkout")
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

    // formal: core — Bind the staged inode before observing the Home device and mount. | filesystem_rules::workspace_removal_identity
    fn owns(&self, path: &Path) -> Result<()> {
        let metadata =
            super::checked_staged_checkout(path, &self.plan, &self.checkpoint.source_commit)?;
        if !workspace_removal_identity(self.checkpoint.inode, metadata.ino())
            || !workspace_removal_identity(
                std::fs::symlink_metadata(&self.home).map_err(io_error)?.dev(), metadata.dev(),
            )
            || !workspace_removal_identity(
                fs_durability::mount_identity(path).map_err(io_error)?,
                fs_durability::mount_identity(&self.home).map_err(io_error)?,
            )
        {
            return Err(invalid("workspace directory identity changed"));
        }
        Ok(())
    }

    async fn setup<F: std::future::Future<Output = Result<Vec<CommandReceipt>>>>(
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
    // formal: core — Apply the checked phase to the exact checkout and publication effects. | filesystem_rules::workspace_staging_publication
    pub(crate) fn publish(mut self) -> Result<InitializeWorkspaceReceipt> {
        let checkout = self.checkout();
        let published = self.published();
        let phase = self.checkpoint.phase();
        match workspace_staging_publication(phase) {
            WorkspaceStagingPublication::Refuse => {
                return Err(invalid("workspace setup has not committed"));
            }
            WorkspaceStagingPublication::FinishSetup => {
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
            WorkspaceStagingPublication::VerifyPublished => {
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

    // formal: no decision — Project the three native operation variants without changing their names.
    fn phase(&self) -> WorkspaceStagingPhase {
        match self.operation.stage {
            InitializeWorkspaceStage::Cloned => WorkspaceStagingPhase::Cloned,
            InitializeWorkspaceStage::SetupDone => WorkspaceStagingPhase::SetupDone,
            InitializeWorkspaceStage::Published => WorkspaceStagingPhase::Published,
        }
    }

    // formal: core — Require the exact source, receipt positions, digest bytes and phase evidence. | filesystem_rules::workspace_staging_phase
    pub(crate) fn validate(&self, plan: &CommandPlan) -> Result<()> {
        let receipts = self.commands.iter().map(|command| WorkspaceStagingCommand {
            index: command.index,
            exit_code: command.exit_code,
            stdout: command.stdout_sha256.as_bytes(),
            stderr: command.stderr_sha256.as_bytes(),
        }).collect::<Vec<_>>();
        if !workspace_staging_commit(self.operation.resolved_commit.as_bytes())
            || !self.source_commit.as_deref().is_none_or(|id| workspace_staging_commit(id.as_bytes()))
            || !workspace_staging_phase(self.phase(), self.setup_running, plan.commands.len(), &receipts)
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

// formal: core — Require directory, device and mount agreement before syncing. | filesystem_rules::workspace_removal_directory
pub(crate) fn ensure_directory(home: &Path, path: &Path) -> Result<()> {
    let home_metadata = fs::symlink_metadata(home).map_err(io_error)?;
    if !workspace_removal_directory(home_entry_kind(&home_metadata)) {
        return Err(invalid("workspace home is unsafe"));
    }
    if !exists(path)? {
        fs_durability::create_dir_all(path).map_err(io_error)?;
    }
    let metadata = fs::symlink_metadata(path).map_err(io_error)?;
    if !workspace_removal_directory(home_entry_kind(&metadata))
        || !workspace_removal_identity(home_metadata.dev(), metadata.dev())
        || !workspace_removal_identity(
            fs_durability::mount_identity(path).map_err(io_error)?,
            fs_durability::mount_identity(home).map_err(io_error)?,
        )
    {
        return Err(invalid("workspace staging is not a real home directory"));
    }
    fs_durability::sync_parent(path).map_err(io_error)
}

// formal: core — Distinguish missing from an occupied name or a native error. | filesystem_rules::agent_home_presence
pub(crate) fn exists(path: &Path) -> Result<bool> {
    let observed = fs::symlink_metadata(path).map(|_| ()).map_err(|error| (home_io_kind(&error), error));
    agent_home_presence(observed).map_err(io_error)
}

// formal: core — Refuse an occupied name and carry a native failure. | filesystem_rules::agent_home_presence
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
