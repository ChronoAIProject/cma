//! Bind existing-Sandbox authorization and wait on the exact resulting Workspace.

use std::{future::Future, time::Duration};

use cma_sandbox_domain::status::WorkspaceStatus;
use tokio::time::Instant;

use crate::{
    existing_sandbox_rules::{
        authorized_existing_sandbox, existing_sandbox_request, existing_workspace_route,
        AuthorizedExistingSandbox, ExistingSandboxRequest, ExistingWorkspaceRoute,
    },
    lifecycle_readiness_rules::lifecycle_readiness_delay,
};

#[derive(Debug, PartialEq, Eq)]
pub enum ExistingSandboxError<E> {
    Missing,
    Refused(E),
    MachineConflict,
}

// formal: blocked — Authorize only the actual requested Sandbox, retaining the original refusal ahead of image and scope eligibility. | authenticated Sandbox read | existing_sandbox_request, authorized_existing_sandbox | lifecycle_readiness::existing_sandbox_keeps_original_authority_and_workspace
pub async fn observe_existing_sandbox<S, E, Read>(
    requested: Option<&str>,
    machine_included: bool,
    authorize: impl FnOnce(String) -> Read,
) -> Result<S, ExistingSandboxError<E>>
where
    Read: Future<Output = Result<S, E>>,
{
    let id = match existing_sandbox_request(requested) {
        ExistingSandboxRequest::Missing => return Err(ExistingSandboxError::Missing),
        ExistingSandboxRequest::Authorize(id) => id,
    };
    match authorized_existing_sandbox(authorize(id.to_owned()).await, machine_included) {
        AuthorizedExistingSandbox::Refused(error) => Err(ExistingSandboxError::Refused(error)),
        AuthorizedExistingSandbox::MachineConflict => Err(ExistingSandboxError::MachineConflict),
        AuthorizedExistingSandbox::CheckScopes(sandbox) => Ok(sandbox),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExistingWorkspaceError<E> {
    Refused(E),
    Failed,
    TimedOut,
}

// formal: blocked — Observe the same authenticated Workspace within the original 180 seconds. Preserve the actual refusal and existing repoll schedule. | Tokio clock and Workspace observation | existing_workspace_route, lifecycle_readiness_delay | lifecycle_readiness::existing_sandbox_keeps_original_authority_and_workspace
pub async fn wait_for_existing_workspace<E, Read>(
    mut read: impl FnMut() -> Read,
) -> Result<(), ExistingWorkspaceError<E>>
where
    Read: Future<Output = Result<WorkspaceStatus, E>>,
{
    tokio::time::timeout(Duration::from_secs(180), async {
        let started = Instant::now();
        loop {
            let status = read().await.map_err(ExistingWorkspaceError::Refused)?;
            match existing_workspace_route(status) {
                ExistingWorkspaceRoute::Ready => return Ok(()),
                ExistingWorkspaceRoute::Poll => {
                    let delay = lifecycle_readiness_delay(started.elapsed().as_secs());
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                ExistingWorkspaceRoute::Failed => return Err(ExistingWorkspaceError::Failed),
            }
        }
    })
    .await
    .map_err(|_| ExistingWorkspaceError::TimedOut)?
}

/// The original public progress triplet recorded for a retained Sandbox.
pub type ExistingSandboxProgress = (&'static str, &'static str, &'static str);

/// The setup reports these events in this order before creating the profile.
const EXISTING_SANDBOX_PREPARATION: [ExistingSandboxProgress; 5] = [
    ("sandbox_ready", "running", "Checking the selected Sandbox"),
    ("sandbox_ready", "ready", "Selected Sandbox is ready"),
    (
        "key_scope_ready",
        "running",
        "Checking Agent key permissions",
    ),
    (
        "key_scope_ready",
        "ready",
        "Agent inherits the existing Sandbox key permissions",
    ),
    (
        "workspace_runtime",
        "running",
        "Preparing an empty workspace",
    ),
];

#[derive(Debug, PartialEq, Eq)]
pub enum PrepareExistingSandboxError<E> {
    OriginalSandboxChanged,
    Refused(E),
    WorkspaceFailed,
    WorkspaceTimedOut,
}

// formal: blocked — Bind the original Sandbox before effects, mark it, report the five original setup events, create its child and wait on that exact Workspace. Return the actual ID after the final report. | Store and authenticated Workspace callbacks | lifecycle_retained_parent, existing_workspace_route | lifecycle_readiness::existing_sandbox_preparation_keeps_mark_report_and_child_order
pub async fn prepare_existing_sandbox<E, Mark, Report, Create, Read>(
    recorded_sandbox: Option<&str>,
    observed_sandbox: &str,
    mark: impl FnOnce() -> Mark,
    mut report: impl FnMut(ExistingSandboxProgress) -> Report,
    create: impl FnOnce() -> Create,
    mut read: impl FnMut(layer2_core::WorkspaceId) -> Read,
) -> Result<layer2_core::WorkspaceId, PrepareExistingSandboxError<E>>
where
    Mark: Future<Output = Result<(), E>>,
    Report: Future<Output = Result<(), E>>,
    Create: Future<Output = Result<layer2_core::WorkspaceId, E>>,
    Read: Future<Output = Result<WorkspaceStatus, E>>,
{
    if !crate::lifecycle_authority_rules::lifecycle_retained_parent(
        recorded_sandbox,
        observed_sandbox,
    ) {
        return Err(PrepareExistingSandboxError::OriginalSandboxChanged);
    }
    mark().await.map_err(PrepareExistingSandboxError::Refused)?;
    for progress in EXISTING_SANDBOX_PREPARATION {
        report(progress)
            .await
            .map_err(PrepareExistingSandboxError::Refused)?;
    }
    let workspace = create()
        .await
        .map_err(PrepareExistingSandboxError::Refused)?;
    wait_for_existing_workspace(|| read(workspace.clone()))
        .await
        .map_err(|error| match error {
            ExistingWorkspaceError::Refused(error) => PrepareExistingSandboxError::Refused(error),
            ExistingWorkspaceError::Failed => PrepareExistingSandboxError::WorkspaceFailed,
            ExistingWorkspaceError::TimedOut => PrepareExistingSandboxError::WorkspaceTimedOut,
        })?;
    report(("workspace_runtime", "ready", "Workspace is ready"))
        .await
        .map_err(PrepareExistingSandboxError::Refused)?;
    Ok(workspace)
}
