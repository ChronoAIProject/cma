//! Contract-4 workspace preparation. The bound operation owns the staging
//! checkpoint and only its admitted publisher can expose the finished checkout.
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspaceCheckpoint, InitializeWorkspacePayload,
    InitializeWorkspaceReceipt, InitializeWorkspaceStage, PublishedWorkspace, WorkspacePlan,
};
use layer3_adapter::{CommandReceipt, WorkspaceRequest, WorkspaceSource};
use serde::{Deserialize, Serialize};

use super::{
    checked_checkout, read_staging_json as read_json, staging_digest, validate_staging_request,
};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::{fs_durability, paths::path_is_directory, workspace_source};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    request_sha256: String,
    operation: InitializeWorkspaceCheckpoint,
    source_commit: Option<String>,
    device: u64,
    inode: u64,
    setup_running: bool,
    commands: Vec<CommandReceipt>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Intent {
    rt_op_id: String,
    request_sha256: String,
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
    stage.setup(config, run_setup).await?;
    Ok(stage)
}

pub(super) async fn prepare_checkpoint(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
) -> Result<Stage> {
    validate_staging_request(payload)?;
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
    let intent = Intent {
        rt_op_id: payload.rt_op_id.clone(),
        request_sha256: request_sha256.clone(),
    };
    let prior_intent = read_json::<Intent>(&intent_path)?;
    if prior_intent.as_ref().is_some_and(|prior| prior != &intent) {
        return Err(invalid("staging intent belongs to a different request"));
    }
    let checkout = checkout_root.join(&plan.name);
    let published = config.home.join(&plan.name);
    let record = directory.join("stage.json");
    if prior_intent.is_none() {
        require_absent(&checkout)?;
        require_absent(&published)?;
        require_absent(&record)?;
        require_absent(&directory.join("discarded.json"))?;
        persist(&intent_path, &intent)?;
    }
    if let Some(discarded) = read_json::<Intent>(&directory.join("discarded.json"))? {
        if discarded != intent {
            return Err(invalid(
                "workspace discard evidence belongs to another request",
            ));
        }
        return Err(RuntimeError::rejected(
            "workspace_setup_indeterminate",
            "workspace staging was discarded after an uncertain or failed effect",
        ));
    }
    let checkpoint = match read_json::<Checkpoint>(&record)? {
        Some(checkpoint) => {
            if checkpoint.request_sha256 != request_sha256
                || checkpoint.operation.rt_op_id != payload.rt_op_id
            {
                return Err(invalid(
                    "staging belongs to a different operation or request",
                ));
            }
            checkpoint.validate(&payload.setup)?;
            checkpoint
        }
        None => {
            require_absent(&published)?;
            let request = WorkspaceRequest::with_clone_depth(
                &payload.rt_op_id,
                &plan.workspace_id,
                &plan.name,
                plan.source.clone(),
                plan.clone_depth,
            )
            .with_repository_connection(plan.repository_connection_id.clone());
            let receipt = if exists(&checkout)? {
                if prior_intent.is_none() {
                    return Err(invalid("workspace checkout lacks its original intent"));
                }
                workspace_source::inspect_prepared(&checkout_root, config.allow_local_git, &request)
                    .await?
                    .ok_or_else(|| invalid("workspace clone completion is unproved"))?
            } else if matches!(
                plan.source,
                WorkspaceSource::RepositorySnapshot { .. }
                    | WorkspaceSource::PublicRepositorySnapshot { .. }
            ) {
                crate::repository_snapshot::prepare(config, &checkout_root, &request).await?
            } else {
                workspace_source::prepare(&checkout_root, config.allow_local_git, &request).await?
            };
            let metadata = checked_checkout(&checkout, &plan.workspace_id)?;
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

/// Call with the matching admitted request while holding the workspace guard.
pub(crate) fn can_discard_without_setup_join(
    config: &RuntimeConfig,
    payload: &InitializeWorkspacePayload,
) -> bool {
    let cma = config.home.join(".cma");
    let staging = cma.join("staging");
    let directory = staging.join(&payload.rt_op_id);
    let checkout_root = directory.join("checkout");
    if ![&config.home, &cma, &staging, &directory, &checkout_root]
        .into_iter()
        .all(|path| path_is_directory(path))
    {
        return false;
    }
    let Ok(Some(intent)) = read_json::<Intent>(&directory.join("intent.json")) else {
        return false;
    };
    if intent.rt_op_id != payload.rt_op_id
        || !staging_digest(payload).is_ok_and(|digest| digest == intent.request_sha256)
    {
        return false;
    }
    let Ok(discarded) = read_json::<Intent>(&directory.join("discarded.json")) else {
        return false;
    };
    if discarded.as_ref().is_some_and(|record| record != &intent) {
        return false;
    }
    let checkout = checkout_root.join(&payload.workspace.name);
    if matches!(exists(&checkout), Ok(false)) {
        return discarded.is_some()
            && super::require_unpublished_workspace(config, payload).is_ok();
    }
    let Ok(Some(checkpoint)) = read_json::<Checkpoint>(&directory.join("stage.json")) else {
        return false;
    };
    checkpoint.operation.rt_op_id == intent.rt_op_id
        && checkpoint.request_sha256 == intent.request_sha256
        && checkpoint.operation.stage == InitializeWorkspaceStage::Cloned
        && !checkpoint.setup_running
        && checkpoint.validate(&payload.setup).is_ok()
        && checked_checkout(&checkout, &payload.workspace.workspace_id).is_ok_and(|metadata| {
            (metadata.dev(), metadata.ino()) == (checkpoint.device, checkpoint.inode)
        })
}

/// Call with proven setup writer absence while holding the workspace guard.
/// The durable intent remains available to refuse ambiguous setup replays.
pub(crate) fn discard(config: &RuntimeConfig, payload: &InitializeWorkspacePayload) -> Result<()> {
    validate_staging_request(payload)?;
    super::require_unpublished_workspace(config, payload)?;
    let directory = config.home.join(".cma/staging").join(&payload.rt_op_id);
    if !exists(&directory)? {
        return Ok(());
    }
    for path in [
        config.home.join(".cma"),
        config.home.join(".cma/staging"),
        directory.clone(),
    ] {
        ensure_directory(&config.home, &path)?;
    }
    let intent = read_json::<Intent>(&directory.join("intent.json"))?
        .ok_or_else(|| invalid("staging intent is missing"))?;
    if intent.rt_op_id != payload.rt_op_id || intent.request_sha256 != staging_digest(payload)? {
        return Err(invalid("staging intent belongs to a different request"));
    }
    let discarded = read_json::<Intent>(&directory.join("discarded.json"))?;
    if discarded.as_ref().is_some_and(|record| record != &intent) {
        return Err(RuntimeError::unavailable(
            "workspace_cleanup_unconfirmed",
            "workspace discard evidence belongs to another request",
        ));
    }
    let checkout_root = directory.join("checkout");
    ensure_directory(&config.home, &checkout_root)?;
    let checkout = checkout_root.join(&payload.workspace.name);
    let checkout_exists = exists(&checkout)?;
    if let Some(checkpoint) = read_json::<Checkpoint>(&directory.join("stage.json"))? {
        checkpoint.validate(&payload.setup)?;
        if checkpoint.request_sha256 != intent.request_sha256
            || checkpoint.operation.rt_op_id != intent.rt_op_id
            || checkpoint.operation.stage == InitializeWorkspaceStage::Published
        {
            return Err(invalid(
                "cannot discard a foreign or published workspace checkpoint",
            ));
        }
        if !checkout_exists && discarded.is_none() {
            return Err(RuntimeError::unavailable(
                "workspace_cleanup_unconfirmed",
                "staged checkout is absent without matching discard evidence",
            ));
        }
        if checkout_exists {
            let current = checked_checkout(&checkout, &payload.workspace.workspace_id)?;
            if current.dev() != checkpoint.device || current.ino() != checkpoint.inode {
                return Err(invalid(
                    "workspace directory identity changed before discard",
                ));
            }
        }
    }
    // The refusal survives a crash after the move.
    persist(&directory.join("discarded.json"), &intent)?;
    if !checkout_exists {
        return super::trash::sync_move_parents(&config.home, &checkout_root);
    }
    let owned = super::trash::OwnedPath::capture(&config.home, &checkout)?;
    super::trash::atomic_move_to_trash(&config.home, &owned, &payload.rt_op_id)?;
    super::require_unpublished_workspace(config, payload)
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
        if (metadata.dev(), metadata.ino()) != (self.checkpoint.device, self.checkpoint.inode)
            || fs_durability::mount_identity(path).map_err(io_error)?
                != fs_durability::mount_identity(&self.home).map_err(io_error)?
        {
            return Err(invalid("workspace directory identity changed"));
        }
        Ok(())
    }

    async fn setup<F: std::future::Future<Output = Result<Vec<CommandReceipt>>>>(
        &mut self,
        config: &RuntimeConfig,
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
    fn validate(&self, plan: &CommandPlan) -> Result<()> {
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

fn ensure_directory(home: &Path, path: &Path) -> Result<()> {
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

fn exists(path: &Path) -> Result<bool> {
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
