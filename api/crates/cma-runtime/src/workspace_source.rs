use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use cma_runtime_wire::workspace::{WorkspaceReceipt, WorkspaceRequest, WorkspaceSource};

use cma_runtime::filesystem_rules::{
    descriptor_file_version_matches, descriptor_identity_matches, workspace_checkpoint_inode,
    workspace_removal_directory, workspace_removal_marker, workspace_removal_parent, workspace_staged_source,
    workspace_staging_commit, workspace_unpublished,
};

use crate::agent_home::{home_entry_kind, observe_home_parent};
use crate::failure::{Result, RuntimeError};
use crate::git::GitRunner;
use crate::paths::{path_is_directory, safe_component, validate_selector};

#[path = "workspace_staging.rs"]
pub(crate) mod staging;
#[path = "workspace_trash.rs"]
pub(crate) mod trash;

// formal: core — Require affirmative absence of the original published Workspace. | filesystem_rules::workspace_unpublished
pub(crate) fn require_unpublished_workspace(
    config: &crate::config::RuntimeConfig,
    request: &cma_runtime_wire::wire::v4::InitializeWorkspacePayload,
) -> Result<()> {
    let observed = crate::workspace_removal_paths::inspect_live(
        &config.home,
        &request.workspace.workspace_id,
        &request.workspace.name,
    );
    if workspace_unpublished(observed) {
        Ok(())
    } else {
        Err(RuntimeError::unavailable(
            "workspace_cleanup_unconfirmed",
            "the runtime cannot confirm absence of the original published workspace",
        ))
    }
}

// formal: core — Require the original directory identity again after reading its checked marker. | filesystem_rules::descriptor_identity_matches
fn checked_checkout(path: &Path, workspace_id: &str) -> Result<std::fs::Metadata> {
    let invalid = |detail| RuntimeError::rejected("workspace_stage_invalid", detail);
    let original = std::fs::symlink_metadata(path)
        .map_err(|error| io_error("inspect workspace checkout", error))?;
    if !workspace_removal_directory(home_entry_kind(&original)) {
        return Err(invalid("workspace checkout is unsafe"));
    }
    for directory in [path.join(".git"), path.join(".git/info")] {
        if !workspace_removal_parent(observe_home_parent(&directory)) {
            return Err(invalid("workspace checkout is unsafe"));
        }
    }
    let marker = path.join(".git/info/cma-workspace-id");
    let metadata = std::fs::symlink_metadata(&marker)
        .map_err(|error| io_error("inspect workspace identity", error))?;
    if !workspace_removal_marker(home_entry_kind(&metadata), metadata.len()) {
        return Err(invalid("workspace identity marker is unsafe"));
    }
    require_workspace_identity(path, workspace_id)?;
    let current = std::fs::symlink_metadata(path)
        .map_err(|error| io_error("recheck workspace checkout", error))?;
    if !workspace_removal_directory(home_entry_kind(&current))
        || !descriptor_identity_matches(original.dev(), original.ino(), current.dev(), current.ino())
    {
        return Err(invalid(
            "workspace checkout changed during identity verification",
        ));
    }
    Ok(original)
}

// formal: core — Require the retained inode with the original device used for naming. | filesystem_rules::workspace_checkpoint_inode
pub(crate) fn verified_discard_checkout(
    home: &Path,
    checkout: &Path,
    workspace_id: &str,
    checkpoint: Option<(u64, u64)>,
) -> Result<trash::OwnedPath> {
    let verified = checked_checkout(checkout, workspace_id)
        .map_err(|error| discard_unconfirmed(error.detail))?;
    let name_device = workspace_checkpoint_inode(checkpoint, verified.ino())
        .map_err(|()| discard_unconfirmed("workspace checkout differs from its checkpoint"))?;
    let mut owned = trash::OwnedPath::capture(home, checkout)
        .map_err(|error| discard_unconfirmed(error.detail))?;
    if !owned.matches(&verified) {
        return Err(discard_unconfirmed(
            "workspace checkout changed before isolation",
        ));
    }
    // A resumed discard must address the name admitted by the original writer.
    if let Some(name_device) = name_device {
        owned.name_device = name_device;
    }
    Ok(owned)
}

// formal: no decision — Carry the detail under the fixed cleanup refusal.
pub(crate) fn discard_unconfirmed(detail: impl Into<String>) -> RuntimeError {
    RuntimeError::unavailable("workspace_cleanup_unconfirmed", detail)
}

// formal: core — Require the original optional source pin after the checkout identity check. | filesystem_rules::workspace_staged_source
fn checked_staged_checkout(
    path: &Path,
    plan: &cma_runtime_wire::wire::v4::WorkspacePlan,
    expected_source: &Option<String>,
) -> Result<std::fs::Metadata> {
    let metadata = checked_checkout(path, &plan.workspace_id)?;
    let checkout_source = crate::repository_snapshot::source_commit(path, &plan.source)?;
    if !workspace_staged_source(
        checkout_source.as_deref().map(str::as_bytes),
        expected_source.as_deref().map(str::as_bytes),
    ) {
        return Err(RuntimeError::rejected(
            "workspace_stage_invalid",
            "workspace checkout source differs from its saved checkpoint",
        ));
    }
    Ok(metadata)
}

pub(crate) fn validate_clone_depth(depth: u32) -> Result<()> {
    if !(1..=1_000).contains(&depth) {
        return Err(RuntimeError::rejected(
            "invalid_clone_depth",
            "clone depth must be between 1 and 1000",
        ));
    }
    Ok(())
}

pub(crate) fn validate_staging_request(
    payload: &cma_runtime_wire::wire::v4::InitializeWorkspacePayload,
) -> Result<()> {
    let id = &payload.rt_op_id;
    if id.len() != 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(RuntimeError::rejected(
            "workspace_stage_invalid",
            "workspace operation ID is invalid",
        ));
    }
    safe_component(&payload.workspace.workspace_id, "workspace ID")?;
    safe_component(&payload.workspace.name, "workspace name")?;
    validate_clone_depth(payload.workspace.clone_depth)?;
    crate::command::validate_commands(&payload.setup.commands)?;
    crate::command::CommandLimits::install(
        payload.setup.timeout_seconds,
        payload.setup.total_timeout_seconds,
        payload.setup.output_limit_bytes,
    )?;
    Ok(())
}

pub(crate) fn staging_digest(
    payload: &cma_runtime_wire::wire::v4::InitializeWorkspacePayload,
) -> Result<String> {
    use sha2::{Digest, Sha256};

    let bytes = serde_json::to_vec(payload).map_err(|_| {
        RuntimeError::rejected(
            "workspace_stage_invalid",
            "workspace request cannot be encoded",
        )
    })?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(crate) fn read_staging_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    let io_error = |error: std::io::Error| {
        RuntimeError::unavailable("workspace_stage_io_failed", error.to_string())
    };
    let invalid = |detail| RuntimeError::rejected("workspace_stage_invalid", detail);
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
    };
    if !file.metadata().map_err(io_error)?.is_file() {
        return Err(invalid("workspace checkpoint is unsafe"));
    }
    let mut bytes = Vec::new();
    file.take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() > 1024 * 1024 {
        return Err(invalid("workspace checkpoint is oversized"));
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| invalid("workspace checkpoint is invalid"))
}

pub(crate) async fn prepare(
    home: &Path,
    allow_local_git: bool,
    request: &WorkspaceRequest,
) -> Result<WorkspaceReceipt> {
    validate_clone_depth(request.clone_depth)?;
    safe_component(&request.workspace_id, "workspace id")?;
    safe_component(&request.name, "workspace name")?;
    ensure_home(home)?;
    let path = home.join(&request.name);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => {
            return Err(RuntimeError::rejected(
                "workspace_exists",
                "workspace path already exists",
            ))
        }
        Err(error) => return Err(io_error("inspect workspace path", error)),
    }

    let git = GitRunner::new(allow_local_git);
    let resolved_commit = async {
        match &request.source {
            WorkspaceSource::RepositorySnapshot { .. }
            | WorkspaceSource::PublicRepositorySnapshot { .. } => {
                return Err(RuntimeError::rejected(
                    "repository_connection_required",
                    "source snapshots require the credentialed workspace preparation path",
                ))
            }
            WorkspaceSource::Clone { url, reference } => {
                clone_workspace(
                    home,
                    &path,
                    url,
                    reference.as_deref(),
                    request.clone_depth,
                    &git,
                    allow_local_git,
                )
                .await?;
            }
            WorkspaceSource::Init => init_workspace(&path, &git).await?,
        }
        install_worktree_metadata(&path, &request.workspace_id)?;
        resolve_commit(&path, &git, "HEAD").await
    }
    .await?;
    crate::fs_durability::sync_tree(&path)
        .map_err(|error| io_error("sync prepared workspace", error))?;
    Ok(WorkspaceReceipt {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        workspace_id: request.workspace_id.clone(),
        name: request.name.clone(),
        path: path.to_string_lossy().into_owned(),
        resolved_commit,
        source_commit: None,
    })
}

/// Recover a preparation that completed before its response was durably
/// recorded. Partial or non-Git directories deliberately fail closed.
pub(crate) async fn inspect_prepared(
    home: &Path,
    allow_local_git: bool,
    request: &WorkspaceRequest,
) -> Result<Option<WorkspaceReceipt>> {
    validate_clone_depth(request.clone_depth)?;
    safe_component(&request.workspace_id, "workspace id")?;
    safe_component(&request.name, "workspace name")?;
    let path = home.join(&request.name);
    if !path.exists() {
        return Ok(None);
    }
    if !path_is_directory(&path) || !path_is_directory(&path.join(".git")) {
        return Err(RuntimeError::rejected(
            "workspace_prepare_indeterminate",
            "workspace preparation stopped with a partial directory",
        ));
    }
    require_workspace_identity(&path, &request.workspace_id)?;
    let resolved_commit = resolve_commit(&path, &GitRunner::new(allow_local_git), "HEAD").await?;
    crate::fs_durability::sync_tree(&path)
        .map_err(|error| io_error("sync recovered workspace", error))?;
    Ok(Some(WorkspaceReceipt {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        workspace_id: request.workspace_id.clone(),
        name: request.name.clone(),
        path: path.to_string_lossy().into_owned(),
        resolved_commit,
        source_commit: crate::repository_snapshot::source_commit(&path, &request.source)?,
    }))
}

pub(crate) fn remove(
    home: &Path,
    request: &cma_runtime_wire::workspace::WorkspaceRemoveRequest,
) -> Result<()> {
    crate::workspace_removal_paths::isolate_historical_workspace(home, request)
}

// formal: core — Check the resolved source bytes using the original Git digest policy. | filesystem_rules::workspace_staging_commit
pub(crate) async fn resolve_commit(
    repository: &Path,
    git: &GitRunner,
    revision: &str,
) -> Result<String> {
    validate_selector(revision, "revision")?;
    let selector = format!("{revision}^{{commit}}");
    let output = git
        .checked(
            repository,
            ["rev-parse", "--verify", selector.as_str()],
            "resolve commit",
        )
        .await?;
    let commit = output.stdout.trim();
    if !workspace_staging_commit(commit.as_bytes()) {
        return Err(RuntimeError::rejected(
            "git_invalid_commit",
            "Git returned an invalid commit object ID",
        ));
    }
    Ok(commit.to_ascii_lowercase())
}

async fn clone_workspace(
    home: &Path,
    path: &Path,
    url: &str,
    reference: Option<&str>,
    clone_depth: u32,
    git: &GitRunner,
    allow_local_git: bool,
) -> Result<()> {
    validate_clone_url(url, allow_local_git)?;
    if let Some(reference) = reference {
        validate_selector(reference, "clone reference")?;
    }
    let mut args = vec![
        OsString::from("clone"),
        OsString::from("--depth"),
        OsString::from(clone_depth.to_string()),
    ];
    if let Some(reference) = reference {
        args.extend([
            OsString::from("--branch"),
            OsString::from(reference),
            OsString::from("--single-branch"),
        ]);
    }
    args.extend([
        OsString::from("--"),
        OsString::from(url),
        path.as_os_str().to_owned(),
    ]);
    #[cfg(test)]
    tests::checkout_takeover::configure_first_clone(path, &mut args);
    git.checked_clone(home, args).await?;
    Ok(())
}

async fn init_workspace(path: &Path, git: &GitRunner) -> Result<()> {
    crate::fs_durability::create_dir_all(path)
        .map_err(|error| io_error("create workspace", error))?;
    git.checked(path, ["init", "-b", "main", "."], "init workspace")
        .await?;
    crate::fs_durability::write(&path.join(".gitkeep"), &[])
        .map_err(|error| io_error("write .gitkeep", error))?;
    git.checked(path, ["add", "--", ".gitkeep"], "stage initial workspace")
        .await?;
    git.checked(
        path,
        [
            "-c",
            "user.name=CMA",
            "-c",
            "user.email=noreply@chrono-ai.fun",
            "commit",
            "-m",
            "Initial workspace",
        ],
        "commit initial workspace",
    )
    .await?;
    Ok(())
}

pub(crate) fn validate_clone_url(value: &str, allow_local: bool) -> Result<()> {
    if allow_local && (Path::new(value).is_absolute() || value.starts_with("file://")) {
        return Ok(());
    }
    let url = url::Url::parse(value).map_err(|_| {
        RuntimeError::rejected(
            "invalid_clone_url",
            "clone URL is not a valid public GitHub URL",
        )
    })?;
    let segments = url
        .path_segments()
        .map(|parts| parts.filter(|part| !part.is_empty()).collect::<Vec<_>>())
        .unwrap_or_default();
    if url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || github_authority(value) != Some("github.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || segments.len() != 2
    {
        return Err(RuntimeError::rejected(
            "invalid_clone_url",
            "clone URL must name one public HTTPS GitHub repository",
        ));
    }
    Ok(())
}

fn github_authority(value: &str) -> Option<&str> {
    value
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()
}

pub(crate) fn install_worktree_metadata(repository: &Path, workspace_id: &str) -> Result<()> {
    let info = repository.join(".git/info");
    crate::fs_durability::create_dir_all(&info)
        .map_err(|error| io_error("create Git info directory", error))?;
    let exclude = info.join("exclude");
    let mut contents = match std::fs::read_to_string(&exclude) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(io_error("read Git excludes", error)),
    };
    if !contents.lines().any(|line| line.trim() == ".worktrees/") {
        if !contents.is_empty() && !contents.ends_with('\n') {
            contents.push('\n');
        }
        contents.push_str(".worktrees/\n");
        crate::fs_durability::write(&exclude, contents.as_bytes())
            .map_err(|error| io_error("write Git excludes", error))?;
    }
    crate::fs_durability::write(&info.join("cma-workspace-id"), workspace_id.as_bytes())
        .map_err(|error| io_error("write workspace identity", error))?;
    Ok(())
}

// formal: core — Bind the read marker bytes to the original ID. | filesystem_rules::descriptor_file_version_matches
pub(crate) fn require_workspace_identity(repository: &Path, workspace_id: &str) -> Result<()> {
    let stored = std::fs::read_to_string(repository.join(".git/info/cma-workspace-id"))
        .map_err(|error| io_error("read workspace identity", error))?;
    if !descriptor_file_version_matches(stored.as_bytes(), workspace_id.as_bytes()) {
        return Err(RuntimeError::rejected(
            "workspace_incarnation_mismatch",
            "workspace path belongs to another workspace incarnation",
        ));
    }
    Ok(())
}

fn ensure_home(home: &Path) -> Result<()> {
    crate::fs_durability::create_dir_all(home)
        .map_err(|error| io_error("create sandbox home", error))?;
    if !path_is_directory(home) {
        return Err(RuntimeError::rejected(
            "home_invalid",
            "sandbox home is not a directory",
        ));
    }
    Ok(())
}

fn io_error(operation: &'static str, error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_io_failed", format!("{operation}: {error}"))
}

#[cfg(test)]
#[path = "workspace_source_tests.rs"]
pub(crate) mod tests;
