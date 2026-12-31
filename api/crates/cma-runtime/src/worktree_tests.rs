use super::*;
use cma_runtime_wire::workspace::{WorkspaceRequest, WorkspaceSource};
use std::sync::atomic::{AtomicU64, Ordering};

fn root() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "cma-worktree-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[tokio::test]
async fn preexisting_worktree_branch_is_preserved() {
    let home = root();
    let workspace = crate::workspace_source::prepare(
        &home,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_project_one:prepare:v1",
            "wks_project_one",
            "project",
            WorkspaceSource::Init,
        ),
    )
    .await
    .unwrap();
    let repository = home.join("project");
    let git = GitRunner::new(true);
    git.checked(
        &repository,
        ["branch", "cma/agent-1", workspace.resolved_commit.as_str()],
        "create fixture branch",
    )
    .await
    .unwrap();

    let error = add(
        &home,
        true,
        &WorktreeRequest::new(
            "worktree:project:agent-1:add:v1",
            "project",
            "agent-1",
            workspace.resolved_commit,
        ),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "worktree_exists");
    assert!(branch_exists(&git, &repository, "cma/agent-1")
        .await
        .unwrap());
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn real_git_worktrees_use_the_contract_path_and_branch() {
    let home = root();
    let workspace = crate::workspace_source::prepare(
        &home,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_project_two:prepare:v1",
            "wks_project_two",
            "project",
            WorkspaceSource::Init,
        ),
    )
    .await
    .unwrap();
    let receipt = add(
        &home,
        true,
        &WorktreeRequest::new(
            "worktree:project:agent-1:add:v1",
            "project",
            "agent-1",
            workspace.resolved_commit,
        ),
    )
    .await
    .unwrap();
    assert_eq!(receipt.branch, "cma/agent-1");
    assert_eq!(
        PathBuf::from(&receipt.path),
        home.join("project/.worktrees/agent-1")
    );
    assert!(Path::new(&receipt.path).join(".gitkeep").is_file());
    assert_eq!(
        parse_path(&home, Path::new(&receipt.path)),
        Some(("project".into(), "agent-1".into()))
    );

    remove(
        &home,
        true,
        &WorktreeRef::new("worktree:project:agent-1:remove:v1", "project", "agent-1"),
    )
    .await
    .unwrap();
    assert!(!Path::new(&receipt.path).exists());
    let branches = std::process::Command::new("git")
        .args(["branch", "--list", "cma/agent-1"])
        .current_dir(home.join("project"))
        .output()
        .unwrap();
    assert!(branches.stdout.is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn inspect_add_recovers_the_exact_published_worktree() {
    let home = root();
    let workspace = crate::workspace_source::prepare(
        &home,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_project_recover:prepare:v1",
            "wks_project_recover",
            "project",
            WorkspaceSource::Init,
        ),
    )
    .await
    .unwrap();
    let request = WorktreeRequest::new(
        "worktree:project:agent-1:add:v1",
        "project",
        "agent-1",
        workspace.resolved_commit,
    );
    let receipt = add(&home, true, &request).await.unwrap();

    assert_eq!(
        inspect_add(&home, true, &request).await.unwrap(),
        Some(receipt)
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn remove_converges_when_only_the_branch_remains() {
    let home = root();
    let workspace = crate::workspace_source::prepare(
        &home,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_project_path_gone:prepare:v1",
            "wks_project_path_gone",
            "project",
            WorkspaceSource::Init,
        ),
    )
    .await
    .unwrap();
    let request = WorktreeRequest::new(
        "worktree:project:agent-1:add:v1",
        "project",
        "agent-1",
        workspace.resolved_commit,
    );
    let receipt = add(&home, true, &request).await.unwrap();
    let repository = home.join("project");
    let git = GitRunner::new(true);
    git.checked(
        &repository,
        ["worktree", "remove", "--force", receipt.path.as_str()],
        "remove fixture worktree path",
    )
    .await
    .unwrap();
    assert!(!Path::new(&receipt.path).exists());
    assert!(branch_exists(&git, &repository, "cma/agent-1")
        .await
        .unwrap());

    remove(
        &home,
        true,
        &WorktreeRef::new("worktree:project:agent-1:remove:v1", "project", "agent-1"),
    )
    .await
    .unwrap();
    assert!(!branch_exists(&git, &repository, "cma/agent-1")
        .await
        .unwrap());
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn remove_converges_when_only_the_worktree_path_remains() {
    let home = root();
    let workspace = crate::workspace_source::prepare(
        &home,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_project_branch_gone:prepare:v1",
            "wks_project_branch_gone",
            "project",
            WorkspaceSource::Init,
        ),
    )
    .await
    .unwrap();
    let request = WorktreeRequest::new(
        "worktree:project:agent-1:add:v1",
        "project",
        "agent-1",
        workspace.resolved_commit,
    );
    let receipt = add(&home, true, &request).await.unwrap();
    let repository = home.join("project");
    let path = Path::new(&receipt.path);
    let git = GitRunner::new(true);
    git.checked(path, ["switch", "--detach"], "detach fixture worktree")
        .await
        .unwrap();
    git.checked(
        &repository,
        ["branch", "-D", "cma/agent-1"],
        "remove fixture worktree branch",
    )
    .await
    .unwrap();
    assert!(path.is_dir());
    assert!(!branch_exists(&git, &repository, "cma/agent-1")
        .await
        .unwrap());

    remove(
        &home,
        true,
        &WorktreeRef::new("worktree:project:agent-1:remove:v1", "project", "agent-1"),
    )
    .await
    .unwrap();
    assert!(!path.exists());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn worktree_custody_observes_entry_types_without_following_links() {
    use std::os::unix::fs::symlink;

    let home = root();
    let repository = home.join("project");
    assert!(!repository_exists(&repository).unwrap());
    assert_eq!(
        require_repository(&repository).unwrap_err().code,
        "workspace_not_found"
    );

    std::fs::create_dir(&repository).unwrap();
    assert_eq!(
        repository_exists(&repository).unwrap_err().code,
        "workspace_not_found"
    );
    std::fs::create_dir(repository.join(".git")).unwrap();
    assert!(repository_exists(&repository).unwrap());

    let symbolic_repo = home.join("symbolic");
    symlink(&repository, &symbolic_repo).unwrap();
    assert_eq!(
        repository_exists(&symbolic_repo).unwrap_err().code,
        "workspace_not_found"
    );
    assert_eq!(
        real_directory_or_absent(&symbolic_repo).unwrap_err().code,
        "worktree_invalid"
    );

    let parent = repository.join(".worktrees");
    let file = home.join("link");
    assert!(!real_directory_or_absent(&parent).unwrap());
    ensure_worktree_parent(&parent).unwrap();
    assert!(real_directory_or_absent(&parent).unwrap());
    assert!(!real_file(&file).unwrap());
    std::fs::write(&file, "gitdir: /unused").unwrap();
    assert!(real_file(&file).unwrap());
    let symbolic_file = parent.join("symbolic");
    symlink(file, &symbolic_file).unwrap();
    assert!(entry_exists(&symbolic_file, "inspect fixture").unwrap());
    assert!(!real_file(&symbolic_file).unwrap());
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn staged_checkout_reuses_only_the_exact_branch_reservation() {
    let home = root();
    let workspace = crate::workspace_source::prepare(
        &home,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_project_stage:prepare:v1",
            "wks_project_stage",
            "project",
            WorkspaceSource::Init,
        ),
    )
    .await
    .unwrap();
    let repository = home.join("project");
    let git = GitRunner::new(true);
    let operation = "d".repeat(64);
    let commit = workspace.resolved_commit;
    for (name, owned) in [("agent-foreign", false), ("agent-owned", true)] {
        let target = WorktreeTarget {
            workspace: "project".into(),
            name: name.into(),
        };
        let branch = slot_branch(name, &operation);
        let reference = format!("refs/heads/{branch}");
        let marker = if owned {
            crate::supervisor::Supervisor::slot_branch_marker(&operation)
        } else {
            "fixture foreign marker".into()
        };
        git.checked(
            &repository,
            [
                "update-ref",
                "--create-reflog",
                "-m",
                &marker,
                &reference,
                &commit,
            ],
            "precreate fixture slot branch",
        )
        .await
        .unwrap();

        let stage = home.join("stage").join(name);
        let result = stage_resource(&home, true, &target, &commit, &operation, stage.clone()).await;
        if owned {
            let ready = result.unwrap();
            assert_eq!(ready.path, stage);
            assert_eq!(ready.branch, branch);
            assert_eq!(ready.base_commit, commit);
            assert!(stage.join(".git").is_file());
        } else {
            let error = result
                .err()
                .expect("foreign reservation must refuse checkout");
            assert_eq!(error.code, "worktree_add_indeterminate");
            assert!(!stage.exists());
            assert!(branch_exists(&git, &repository, &branch).await.unwrap());
        }
    }
    std::fs::remove_dir_all(home).unwrap();
}
