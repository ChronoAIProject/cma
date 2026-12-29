use std::path::{Path, PathBuf};

use cma_runtime_wire::workspace::{WorkspaceReceipt, WorkspaceRemoveReceipt};

use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::workspace_journal::{self, Pending, Ticket};

pub(crate) async fn recover_locked(
    config: &RuntimeConfig,
    supervisor: &crate::supervisor::Supervisor,
) -> Result<()> {
    for pending in workspace_journal::started(
        &config.state_root,
        &config.sandbox_id,
        &config.home,
        config.allow_local_git,
    )? {
        match pending.kind.as_str() {
            "prepare" => {
                let _writer = supervisor.removal_writer_guard()?;
                recover_prepare(config, pending).await?;
            }
            "setup" => {
                let request: cma_runtime_wire::workspace::WorkspaceSetupRequest =
                    pending.request()?;
                if !request.has_valid_sha256()
                    || crate::command::CommandLimits::install(
                        request.timeout_seconds,
                        request.total_timeout_seconds,
                        request.output_limit_bytes,
                    )
                    .is_err()
                {
                    return Err(invalid_digest());
                }
                pending.ticket.indeterminate(
                    "workspace setup may have executed before runtime restart; explicit recovery is required",
                )?;
            }
            "remove" => recover_remove(config, supervisor, pending).await?,
            _ => {
                return Err(RuntimeError::rejected(
                    "workspace_journal_corrupt",
                    "workspace journal contains an unknown operation kind",
                ))
            }
        }
    }
    Ok(())
}

async fn execute_prepare(
    config: &RuntimeConfig,
    request: cma_runtime_wire::workspace::WorkspaceRequest,
    ticket: Ticket,
) -> Result<WorkspaceReceipt> {
    match recover_prepared_receipt(config, &request).await {
        Ok(Some(receipt)) => finish_recoverable(ticket, Ok(receipt)),
        Ok(None) => {
            let result = prepare_in_staging(config, &request).await;
            finish_recoverable(ticket, result)
        }
        Err(error) if error.retryable => Err(error),
        Err(error) if error.code == "workspace_prepare_indeterminate" => {
            let indeterminate = ticket.indeterminate(
                "workspace preparation left ambiguous staged or published state; explicit Workspace recovery is required",
            )?;
            tracing::warn!(detail = %error, "workspace preparation recovery failed closed");
            Err(indeterminate)
        }
        Err(error) => finish_recoverable(ticket, Err(error)),
    }
}

async fn prepare_in_staging(
    config: &RuntimeConfig,
    request: &cma_runtime_wire::workspace::WorkspaceRequest,
) -> Result<WorkspaceReceipt> {
    let staging_root = staging_root(&config.home);
    crate::fs_durability::create_dir_all(&staging_root).map_err(|error| {
        RuntimeError::unavailable(
            "workspace_io_failed",
            format!("create workspace staging root: {error}"),
        )
    })?;
    let staged = staged_request(request);
    let receipt = if matches!(
        request.source,
        cma_runtime_wire::workspace::WorkspaceSource::RepositorySnapshot { .. }
            | cma_runtime_wire::workspace::WorkspaceSource::PublicRepositorySnapshot { .. }
    ) {
        crate::repository_snapshot::prepare(config, &staging_root, &staged).await?
    } else {
        crate::workspace_source::prepare(&staging_root, config.allow_local_git, &staged).await?
    };
    publish_staged(
        config,
        request,
        receipt.resolved_commit,
        receipt.source_commit,
    )
}

async fn recover_prepared_receipt(
    config: &RuntimeConfig,
    request: &cma_runtime_wire::workspace::WorkspaceRequest,
) -> Result<Option<WorkspaceReceipt>> {
    let published = config.home.join(&request.name);
    let staged_path = staging_root(&config.home).join(&request.workspace_id);
    if published.exists() && staged_path.exists() {
        return Err(RuntimeError::rejected(
            "workspace_prepare_indeterminate",
            "workspace has both staged and published directories",
        ));
    }
    if published.exists() {
        return crate::workspace_source::inspect_prepared(
            &config.home,
            config.allow_local_git,
            request,
        )
        .await;
    }
    if !staged_path.exists() {
        return Ok(None);
    }
    // Only the exact journal-owned staging path can be an unfinished clone.
    // The identity is written after Git succeeds; its absence cannot be healed
    // by replaying inspection. Preserve the files and settle the preparation.
    match std::fs::symlink_metadata(staged_path.join(".git/info/cma-workspace-id")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(RuntimeError::rejected(
                "workspace_prepare_indeterminate",
                "staged workspace preparation has no completed identity metadata",
            ));
        }
        Err(error) => {
            return Err(RuntimeError::unavailable(
                "workspace_io_failed",
                format!("inspect staged workspace identity: {error}"),
            ));
        }
        Ok(_) => {}
    }
    let staged = staged_request(request);
    let Some(receipt) = crate::workspace_source::inspect_prepared(
        &staging_root(&config.home),
        config.allow_local_git,
        &staged,
    )
    .await?
    else {
        return Ok(None);
    };
    publish_staged(
        config,
        request,
        receipt.resolved_commit,
        receipt.source_commit,
    )
    .map(Some)
}

fn publish_staged(
    config: &RuntimeConfig,
    request: &cma_runtime_wire::workspace::WorkspaceRequest,
    resolved_commit: String,
    source_commit: Option<String>,
) -> Result<WorkspaceReceipt> {
    let staged = staging_root(&config.home).join(&request.workspace_id);
    let published = config.home.join(&request.name);
    if published.exists() {
        return Err(RuntimeError::rejected(
            "workspace_exists",
            "workspace path already belongs to a live workspace",
        ));
    }
    crate::fs_durability::rename(&staged, &published).map_err(|error| {
        RuntimeError::unavailable(
            "workspace_io_failed",
            format!("publish prepared workspace: {error}"),
        )
    })?;
    Ok(WorkspaceReceipt {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        workspace_id: request.workspace_id.clone(),
        name: request.name.clone(),
        path: published.to_string_lossy().into_owned(),
        resolved_commit,
        source_commit,
    })
}

fn execute_remove(
    config: &RuntimeConfig,
    request: cma_runtime_wire::workspace::WorkspaceRemoveRequest,
    ticket: Ticket,
) -> Result<()> {
    let result = crate::workspace_source::remove(&config.home, &request);
    let receipt = WorkspaceRemoveReceipt {
        operation_id: request.operation_id,
        request_sha256: request.request_sha256,
        workspace_id: request.workspace_id,
    };
    match result {
        Ok(()) => {
            ticket.complete(&receipt)?;
            Ok(())
        }
        Err(error) => {
            if !error.retryable {
                ticket.fail(&error)?;
            }
            Err(error)
        }
    }
}

async fn recover_prepare(config: &RuntimeConfig, pending: Pending) -> Result<()> {
    let request: cma_runtime_wire::workspace::WorkspaceRequest = pending.request()?;
    if !request.has_valid_sha256() {
        return Err(invalid_digest());
    }
    execute_prepare(config, request, pending.ticket)
        .await
        .map(|_| ())
        .or_else(|error| (!error.retryable).then_some(()).ok_or(error))
}

async fn recover_remove(
    config: &RuntimeConfig,
    supervisor: &crate::supervisor::Supervisor,
    pending: Pending,
) -> Result<()> {
    let request: cma_runtime_wire::workspace::WorkspaceRemoveRequest = pending.request()?;
    if !request.has_valid_sha256() {
        return Err(invalid_digest());
    }
    if crate::workspace_removal_intent::requires_current(config, &request)? {
        return Ok(());
    }
    let _removal_writer = supervisor.removal_writer_guard()?;
    match supervisor
        .ensure_historical_workspace_removal_idle(&request.workspace_id, &request.name)
        .await
    {
        // Keep the original intent pending so fenced Stop or repair can settle custody.
        Err(error)
            if matches!(
                error.code.as_str(),
                "workspace_agent_open" | "workspace_writer_unconfirmed"
            ) =>
        {
            return Ok(())
        }
        result => result?,
    }
    execute_remove(config, request, pending.ticket)
        .map(|_| ())
        .or_else(|error| (!error.retryable).then_some(()).ok_or(error))
}

fn staged_request(
    request: &cma_runtime_wire::workspace::WorkspaceRequest,
) -> cma_runtime_wire::workspace::WorkspaceRequest {
    let mut staged = request.clone();
    staged.name.clone_from(&request.workspace_id);
    staged
}

fn staging_root(home: &Path) -> PathBuf {
    home.join(".cma").join("preparing")
}

fn finish_recoverable<T: serde::Serialize>(ticket: Ticket, result: Result<T>) -> Result<T> {
    match result {
        Ok(receipt) => {
            ticket.complete(&receipt)?;
            Ok(receipt)
        }
        Err(error) => {
            if !error.retryable {
                ticket.fail(&error)?;
            }
            Err(error)
        }
    }
}

fn invalid_digest() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_request_digest_invalid",
        "workspace request digest does not match its execution fields",
    )
}
