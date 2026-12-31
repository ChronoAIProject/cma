use crate::failure::{Result, RuntimeError};
use crate::git::GitRunner;
#[cfg(test)]
use crate::paths::path_is_directory;
use crate::paths::{path_parts, safe_component, validate_selector};
use crate::workspace_source::resolve_commit;
use cma_runtime::filesystem_rules::{
    agent_home_presence, descriptor_file_version_matches, worktree_base, worktree_checkout,
    worktree_regular_file, worktree_relative_names, worktree_reservation, worktree_retry_reference,
    HomeParent, WorktreeBase, WorktreeReservation,
};
use cma_runtime_wire::wire::v4::WorktreeTarget;
#[cfg(test)]
use cma_runtime_wire::workspace::{WorktreeReceipt, WorktreeRef, WorktreeRequest};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[cfg(test)]
pub(crate) async fn add(
    home: &Path,
    allow_local_git: bool,
    request: &WorktreeRequest,
) -> Result<WorktreeReceipt> {
    validate_add_request(request)?;
    let target = WorktreeTarget {
        workspace: request.workspace.clone(),
        name: request.name.clone(),
    };
    let tree = add_at(home, allow_local_git, &target, &request.base, None).await?;
    Ok(WorktreeReceipt {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        workspace: target.workspace,
        name: target.name,
        path: tree.path.to_string_lossy().into_owned(),
        branch: tree.branch,
        base_commit: tree.base_commit,
    })
}

pub(crate) struct AddedWorktree {
    pub(crate) path: PathBuf,
    pub(crate) branch: String,
    pub(crate) base_commit: String,
}

// formal: core — Require safe Home parents before reserving checkout custody. | filesystem_rules::agent_home_parent
pub(crate) async fn stage_resource(
    home: &Path,
    allow_local_git: bool,
    target: &WorktreeTarget,
    base: &str,
    operation: &str,
    stage: PathBuf,
) -> Result<AddedWorktree> {
    crate::agent_home::ensure_parents(home, stage.parent().expect("stage has a parent"))?;
    add_at(
        home,
        allow_local_git,
        target,
        base,
        Some((stage, operation)),
    )
    .await
}

// formal: core — Preserve exclusive branch reservation and the original retry evidence before staged checkout. | filesystem_rules::worktree_reservation
async fn add_at(
    home: &Path,
    allow_local_git: bool,
    target: &WorktreeTarget,
    base: &str,
    stage: Option<(PathBuf, &str)>,
) -> Result<AddedWorktree> {
    let branch = stage.as_ref().map_or_else(
        || branch_name(&target.name),
        |(_, operation)| slot_branch(&target.name, operation),
    );
    let base_commit = preflight_resource(
        home,
        allow_local_git,
        target,
        base,
        &branch,
        stage.is_some(),
    )
    .await?;
    let repository = home.join(&target.workspace);
    let path = stage
        .as_ref()
        .map(|(path, _)| path.clone())
        .unwrap_or_else(|| expected_path(home, &target.workspace, &target.name));
    let git = GitRunner::new(allow_local_git);
    let mut args = vec![OsString::from("worktree"), OsString::from("add")];
    if let Some((_, operation)) = &stage {
        let reference = format!("refs/heads/{branch}");
        let empty = "0".repeat(base_commit.len());
        let marker = crate::supervisor::Supervisor::slot_branch_marker(operation);
        let update = [
            "update-ref",
            "--create-reflog",
            "--no-deref",
            "-m",
            &marker,
            &reference,
            &base_commit,
            &empty,
        ];
        let observation = git
            .checked(&repository, update, "reserve the slot branch")
            .await;
        if let WorktreeReservation::InspectExisting(error) = worktree_reservation(observation) {
            worktree_retry_reference(branch_exists(&git, &repository, &branch).await, error)?;
            let matched = crate::supervisor::Supervisor::matches_slot_branch(
                &git,
                &repository,
                &reference,
                operation,
                &base_commit,
            )
            .await?;
            if !matched {
                return Err(add_indeterminate(
                    "the staged branch has foreign or changed authority",
                ));
            }
        }
        args.extend(["--lock", "--reason", operation].map(OsString::from));
        args.extend([path.as_os_str().to_owned(), OsString::from(&branch)]);
    } else {
        args.extend([
            OsString::from("-b"),
            OsString::from(&branch),
            path.as_os_str().to_owned(),
            OsString::from(&base_commit),
        ]);
    }
    let checkout = git
        .checked_checkout(&repository, args, "add worktree")
        .await;
    if let Err((cleanup, error)) = worktree_checkout(stage.is_some(), checkout) {
        if cleanup {
            cleanup_failed_add(&git, &repository, &path, &branch).await;
        }
        return Err(error);
    }
    let (git_dir, sp, sb) = (repository.join(".git"), path.clone(), branch.clone());
    tokio::task::spawn_blocking(move || crate::git::sync_added_worktree(&git_dir, &sp, &sb))
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(e)))
        .map_err(worktree_io("sync added worktree"))?;
    Ok(AddedWorktree {
        path,
        branch,
        base_commit,
    })
}

// formal: core — Validate the original names and incarnation before the retained owner lookup. | decisions::safe_component
pub(crate) fn matches_retained_incarnation(
    home: &Path,
    workspace: &str,
    name: &str,
    incarnation_id: &str,
) -> Result<bool> {
    safe_component(workspace, "workspace name")?;
    safe_component(name, "worktree name")?;
    crate::supervisor::Supervisor::validate_retained_worktree_incarnation(incarnation_id)?;
    crate::supervisor::Supervisor::matches_retained_worktree(home, workspace, name, incarnation_id)
}

// formal: core — Validate the inputs and destination before choosing the Worktree base route. | filesystem_rules::worktree_base
async fn preflight_resource(
    home: &Path,
    allow_local_git: bool,
    target: &WorktreeTarget,
    base: &str,
    branch: &str,
    staging: bool,
) -> Result<String> {
    safe_component(&target.workspace, "workspace name")?;
    safe_component(&target.name, "worktree name")?;
    validate_selector(base, "worktree base")?;
    let repository = home.join(&target.workspace);
    require_repository(&repository)?;
    let parent = repository.join(".worktrees");
    ensure_worktree_parent(&parent)?;
    if entry_exists(&parent.join(&target.name), "inspect existing worktree path")? {
        return Err(RuntimeError::rejected(
            "worktree_exists",
            "worktree path already exists",
        ));
    }
    let route = worktree_base(staging, base.as_bytes());
    if matches!(route, WorktreeBase::Resolved) {
        return Ok(base.to_owned());
    }
    let git = GitRunner::new(allow_local_git);
    let base_commit = resolve_commit(&repository, &git, base).await?;
    if matches!(route, WorktreeBase::ResolveAndCheckBranch)
        && branch_exists(&git, &repository, branch).await?
    {
        return Err(RuntimeError::rejected(
            "worktree_exists",
            "worktree branch already exists",
        ));
    }
    Ok(base_commit)
}

#[cfg(test)]
pub(crate) async fn inspect_add(
    home: &Path,
    allow_local_git: bool,
    request: &WorktreeRequest,
) -> Result<Option<WorktreeReceipt>> {
    validate_add_request(request)?;
    safe_component(&request.workspace, "workspace name")?;
    safe_component(&request.name, "worktree name")?;
    validate_selector(&request.base, "worktree base")?;
    let repository = home.join(&request.workspace);
    require_repository(&repository)?;
    let path = expected_path(home, &request.workspace, &request.name);
    let path_exists = real_directory_or_absent(&path)?;
    let git = GitRunner::new(allow_local_git);
    let branch = branch_name(&request.name);
    let branch_exists = branch_exists(&git, &repository, &branch).await?;
    match (path_exists, branch_exists) {
        (false, false) => return Ok(None),
        (true, true) => {}
        _ => {
            return Err(add_indeterminate(
                "worktree path and branch were only partly created",
            ))
        }
    }
    if !real_file(&path.join(".git"))? {
        return Err(add_indeterminate(
            "recovered worktree does not have a Git link file",
        ));
    }
    let expected_commit = resolve_commit(&repository, &git, &request.base).await?;
    let branch_commit = resolve_commit(&repository, &git, &branch).await?;
    let worktree_commit = resolve_commit(&path, &git, "HEAD").await?;
    let actual_branch = symbolic_branch(&git, &path).await?;
    if branch_commit != expected_commit
        || worktree_commit != expected_commit
        || actual_branch != branch
    {
        return Err(add_indeterminate(
            "recovered worktree branch or commit differs from the admitted addition",
        ));
    }
    Ok(Some(WorktreeReceipt {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        workspace: request.workspace.clone(),
        name: request.name.clone(),
        path: path.to_string_lossy().into_owned(),
        branch,
        base_commit: expected_commit,
    }))
}

// formal: core — Match the complete ref line before treating the name as occupied. | filesystem_rules::descriptor_file_version_matches
async fn branch_exists(git: &GitRunner, repository: &Path, branch: &str) -> Result<bool> {
    let reference = format!("refs/heads/{branch}");
    let output = git
        .checked(
            repository,
            ["for-each-ref", "--format=%(refname)", reference.as_str()],
            "inspect worktree branch",
        )
        .await?;
    Ok(output
        .stdout
        .lines()
        .any(|line| descriptor_file_version_matches(line.as_bytes(), reference.as_bytes())))
}

// formal: no decision — Execute the four existing cleanup effects in order.
async fn cleanup_failed_add(git: &GitRunner, repository: &Path, path: &Path, branch: &str) {
    let _ = git
        .checked(
            repository,
            [
                OsString::from("worktree"),
                OsString::from("remove"),
                OsString::from("--force"),
                path.as_os_str().to_owned(),
            ],
            "clean failed worktree",
        )
        .await;
    let _ = crate::fs_durability::remove_dir_all(path);
    let _ = git
        .checked(
            repository,
            ["worktree", "prune", "--expire", "now"],
            "prune failed worktree",
        )
        .await;
    let _ = git
        .checked(
            repository,
            ["branch", "-D", branch],
            "clean failed worktree branch",
        )
        .await;
}

#[cfg(test)]
pub(crate) async fn remove(
    home: &Path,
    allow_local_git: bool,
    reference: &WorktreeRef,
) -> Result<()> {
    validate_remove_request(reference)?;
    safe_component(&reference.workspace, "workspace name")?;
    safe_component(&reference.name, "worktree name")?;
    let repository = home.join(&reference.workspace);
    if !repository_exists(&repository)? {
        return Ok(());
    }
    let path = repository.join(".worktrees").join(&reference.name);
    let git = GitRunner::new(allow_local_git);
    if real_directory_or_absent(&path)? {
        git.checked(
            &repository,
            [
                OsString::from("worktree"),
                OsString::from("remove"),
                OsString::from("--force"),
                path.as_os_str().to_owned(),
            ],
            "remove worktree",
        )
        .await?;
    } else {
        git.checked(
            &repository,
            ["worktree", "prune", "--expire", "now"],
            "prune removed worktree",
        )
        .await?;
    }
    let branch = branch_name(&reference.name);
    if branch_exists(&git, &repository, &branch).await? {
        git.checked(
            &repository,
            ["branch", "-D", branch.as_str()],
            "delete worktree branch",
        )
        .await?;
    }
    let parent = repository.join(".worktrees");
    if path_is_directory(&parent) {
        crate::fs_durability::sync_directory(&parent)
            .map_err(worktree_io("sync worktree removal"))?;
    }
    crate::fs_durability::sync_tree(&repository.join(".git")).map_err(worktree_io(
        "sync repository metadata after removing worktree",
    ))?;
    Ok(())
}

#[cfg(test)]
fn validate_add_request(request: &WorktreeRequest) -> Result<()> {
    let expected = format!("worktree:{}:{}:add:v1", request.workspace, request.name);
    validate_operation(request.has_valid_sha256(), &request.operation_id, &expected)
}

#[cfg(test)]
fn validate_remove_request(request: &WorktreeRef) -> Result<()> {
    let expected = format!("worktree:{}:{}:remove:v1", request.workspace, request.name);
    validate_operation(request.has_valid_sha256(), &request.operation_id, &expected)
}

#[cfg(test)]
fn validate_operation(digest_matches: bool, operation: &str, expected: &str) -> Result<()> {
    if !cma_runtime::admission::worktree_identity(
        digest_matches,
        operation.as_bytes(),
        expected.as_bytes(),
    ) {
        return Err(RuntimeError::rejected(
            "worktree_operation_invalid",
            "worktree operation identity is invalid",
        ));
    }
    Ok(())
}

// formal: core — Require the exact native worktree path layout and validate each returned name. | filesystem_rules::worktree_relative_names
pub(crate) fn parse_path(home: &Path, candidate: &Path) -> Option<(String, String)> {
    let (workspace, worktree) = worktree_relative_names(&path_parts(home), &path_parts(candidate))?;
    let workspace = std::str::from_utf8(workspace).ok()?;
    let worktree = std::str::from_utf8(worktree).ok()?;
    safe_component(workspace, "workspace").ok()?;
    safe_component(worktree, "worktree").ok()?;
    Some((workspace.to_owned(), worktree.to_owned()))
}

// formal: no decision — Join the original Home and names with the fixed Worktree directory.
pub(crate) fn expected_path(home: &Path, workspace: &str, name: &str) -> PathBuf {
    home.join(workspace).join(".worktrees").join(name)
}

// formal: core — Propagate native refusal and require affirmative checkout presence. | filesystem_rules::agent_home_parent
fn require_repository(repository: &Path) -> Result<()> {
    if !repository_exists(repository)? {
        return Err(not_main_checkout());
    }
    Ok(())
}

// formal: no decision — Construct the fixed main-checkout refusal.
fn not_main_checkout() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_not_found",
        "workspace is not a main Git checkout",
    )
}

// formal: core — Require a true root and Git directory. Keep root absence distinct from failure. | filesystem_rules::agent_home_parent
pub(crate) fn repository_exists(repository: &Path) -> Result<bool> {
    use crate::agent_home::observe_home_parent as observe;
    match observe(repository) {
        HomeParent::Missing => Ok(false),
        HomeParent::Unavailable(error) => Err(worktree_io("inspect workspace repository")(error)),
        HomeParent::Directory => match observe(&repository.join(".git")) {
            HomeParent::Directory => Ok(true),
            _ => Err(not_main_checkout()),
        },
        HomeParent::WrongType => Err(not_main_checkout()),
    }
}

// formal: core — Use the native directory observation and create only on affirmative absence. | filesystem_rules::agent_home_parent
fn ensure_worktree_parent(parent: &Path) -> Result<()> {
    match crate::agent_home::observe_home_parent(parent) {
        HomeParent::Directory => Ok(()),
        HomeParent::WrongType => Err(RuntimeError::rejected(
            "worktree_parent_invalid",
            "workspace .worktrees path is not a directory",
        )),
        HomeParent::Missing => crate::fs_durability::create_dir(parent)
            .map_err(worktree_io("create .worktrees directory")),
        HomeParent::Unavailable(error) => Err(worktree_io("inspect .worktrees directory")(error)),
    }
}

// formal: core — Distinguish real directory, missing, wrong type and unavailable evidence. | filesystem_rules::agent_home_parent
pub(crate) fn real_directory_or_absent(path: &Path) -> Result<bool> {
    match crate::agent_home::observe_home_parent(path) {
        HomeParent::Directory => Ok(true),
        HomeParent::WrongType => Err(RuntimeError::rejected(
            "worktree_invalid",
            "worktree path is not a real directory",
        )),
        HomeParent::Missing => Ok(false),
        HomeParent::Unavailable(error) => Err(worktree_io("inspect worktree path")(error)),
    }
}

#[cfg(test)]
async fn symbolic_branch(git: &GitRunner, path: &Path) -> Result<String> {
    git.checked(
        path,
        ["symbolic-ref", "--quiet", "--short", "HEAD"],
        "inspect worktree branch",
    )
    .await
    .map(|output| output.stdout.trim().to_string())
    .map_err(|error| {
        if error.retryable {
            error
        } else {
            add_indeterminate(&error.detail)
        }
    })
}

// formal: no decision — Format the direct checkout's original branch name.
fn branch_name(name: &str) -> String {
    format!("cma/{name}")
}

// formal: no decision — Format the slot branch with the supplied name and operation.
pub(crate) fn slot_branch(name: &str, operation: &str) -> String {
    format!("cma/{name}-{operation}")
}

// formal: no decision — Send the original detail through the fixed authority refusal.
fn add_indeterminate(detail: &str) -> RuntimeError {
    RuntimeError::rejected("worktree_add_indeterminate", detail)
}

// formal: core — Regard each observed entry as occupied and distinguish missing from read failure. | filesystem_rules::agent_home_presence
fn entry_exists(path: &Path, operation: &'static str) -> Result<bool> {
    let observed = std::fs::symlink_metadata(path)
        .map(|_| ())
        .map_err(|error| (crate::agent_home::home_io_kind(&error), error));
    agent_home_presence(observed).map_err(worktree_io(operation))
}

// formal: core — Check no-follow regular type, native missing and other failures. | filesystem_rules::worktree_regular_file
pub(crate) fn real_file(path: &Path) -> Result<bool> {
    let observed = std::fs::symlink_metadata(path)
        .map(|metadata| crate::agent_home::home_entry_kind(&metadata))
        .map_err(|error| (crate::agent_home::home_io_kind(&error), error));
    worktree_regular_file(observed).map_err(worktree_io("inspect worktree Git link"))
}

// formal: no decision — Format the operation and original native error with the fixed code.
fn worktree_io(operation: &'static str) -> impl FnOnce(std::io::Error) -> RuntimeError + Copy {
    move |error| RuntimeError::unavailable("worktree_io_failed", format!("{operation}: {error}"))
}

#[cfg(test)]
#[path = "worktree_tests.rs"]
mod tests;
