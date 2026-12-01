use super::*;

fn root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("cma-workspace-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn git(cwd: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_COUNT", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn fixture(base: &Path) -> PathBuf {
    let repo = base.join("fixture");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-b", "trunk"]);
    git(&repo, &["config", "user.name", "Fixture"]);
    git(&repo, &["config", "user.email", "fixture@example.test"]);
    std::fs::write(repo.join("README.md"), "fixture\n").unwrap();
    git(&repo, &["add", "README.md"]);
    git(&repo, &["commit", "-m", "fixture"]);
    repo
}

#[tokio::test]
async fn init_creates_a_real_initial_commit_and_excludes_worktrees() {
    let home = root("init");
    let receipt = prepare(
        &home,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_notes:prepare:v1",
            "wks_notes",
            "notes",
            WorkspaceSource::Init,
        ),
    )
    .await
    .unwrap();
    assert_eq!(receipt.name, "notes");
    assert_eq!(receipt.resolved_commit.len(), 40);
    assert_eq!(std::fs::read(home.join("notes/.gitkeep")).unwrap(), b"");
    assert!(
        std::fs::read_to_string(home.join("notes/.git/info/exclude"))
            .unwrap()
            .lines()
            .any(|line| line == ".worktrees/")
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn clone_uses_a_real_local_repository_in_test_mode() {
    let home = root("clone");
    let source = fixture(&home);
    let receipt = prepare(
        &home,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_copy:prepare:v1",
            "wks_copy",
            "copy",
            WorkspaceSource::Clone {
                url: source.to_string_lossy().into_owned(),
                reference: Some("trunk".into()),
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join("copy/README.md")).unwrap(),
        "fixture\n"
    );
    assert_eq!(receipt.resolved_commit.len(), 40);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn production_clone_urls_are_public_github_repositories_only() {
    assert!(validate_clone_url("https://github.com/owner/repository", false).is_ok());
    for value in [
        "http://github.com/owner/repository",
        "https://user@github.com/owner/repository",
        "https://github.com:443/owner/repository",
        "https://example.com/owner/repository",
        "https://github.com/owner/repository/issues",
        "file:///tmp/repository",
    ] {
        assert!(
            validate_clone_url(value, false).is_err(),
            "accepted {value}"
        );
    }
}

#[tokio::test]
async fn clone_depth_limits_the_actual_git_history() {
    let home = root("custom-depth");
    let source = fixture(&home);
    for _ in 0..3 {
        git(&source, &["commit", "--allow-empty", "-m", "next"]);
    }
    let request = WorkspaceRequest::with_clone_depth(
        "clone-custom",
        "wks-custom",
        "copy",
        WorkspaceSource::Clone {
            url: format!("file://{}", source.display()),
            reference: None,
        },
        2,
    );
    prepare(&home, true, &request).await.unwrap();
    let output = std::process::Command::new("git")
        .args(["rev-list", "--count", "HEAD"])
        .current_dir(home.join("copy"))
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), "2");
    for depth in [0, 1_001] {
        assert!(validate_clone_depth(depth).is_err());
    }
    std::fs::remove_dir_all(home).unwrap();
}

fn stage_request() -> layer3_adapter::wire::v4::InitializeWorkspacePayload {
    use layer3_adapter::wire::v4::{CommandPlan, InitializeWorkspacePayload, WorkspacePlan};
    InitializeWorkspacePayload {
        rt_op_id: "a".repeat(64),
        workspace: WorkspacePlan {
            workspace_id: "workspace-original".into(),
            name: "notes".into(),
            source: WorkspaceSource::Init,
            clone_depth: 1,
            repository_connection_id: None,
        },
        setup: CommandPlan {
            commands: vec!["printf 'setup\\n' >> setup.log".into()],
            timeout_seconds: 5,
            total_timeout_seconds: 10,
            output_limit_bytes: 1024,
        },
    }
}

#[tokio::test]
async fn v4_workspace_clone_checkpoint_skips_second_clone() {
    let home = root("v4-clone-replay");
    let source = fixture(&home);
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let mut request = stage_request();
    request.workspace.source = WorkspaceSource::Clone {
        url: source.to_string_lossy().into_owned(),
        reference: Some("trunk".into()),
    };
    let prepared = staging::prepare_checkpoint(&config, &request)
        .await
        .unwrap();
    let checkout = home
        .join(".cma/staging")
        .join(&request.rt_op_id)
        .join("checkout")
        .join("notes");
    let original = resolve_commit(&checkout, &GitRunner::new(true), "HEAD")
        .await
        .unwrap();
    assert!(!checkout.join("setup.log").exists());
    drop(prepared);
    std::fs::remove_dir_all(source).unwrap();
    let receipt = staging::prepare(&config, &request)
        .await
        .unwrap()
        .publish()
        .unwrap();
    assert_eq!(receipt.rt_op_id, request.rt_op_id);
    assert_eq!(receipt.workspace.resolved_commit, original);
    assert_eq!(
        std::fs::read(home.join("notes/setup.log")).unwrap(),
        b"setup\n"
    );
    assert_eq!(
        std::fs::read(home.join("notes/README.md")).unwrap(),
        b"fixture\n"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_setup_reply_loss_never_reruns_script() {
    let home = root("v4-replay");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let request = stage_request();
    let initial = staging::prepare(&config, &request).await.unwrap();
    assert!(!home.join("notes").exists());
    // Reopen the persisted SetupDone state without executing setup again.
    drop(initial);
    let stage = staging::prepare(&config, &request).await.unwrap();
    let receipt = stage.publish().unwrap();
    let replay = staging::prepare(&config, &request)
        .await
        .unwrap()
        .publish()
        .unwrap();
    assert_eq!(receipt, replay);
    assert_eq!(receipt.rt_op_id, request.rt_op_id);
    assert_eq!(
        std::fs::read(home.join("notes/setup.log")).unwrap(),
        b"setup\n"
    );
    assert!(!home.join("notes/stage.json").exists());
    let mut changed = request;
    changed.setup.commands.push("false".into());
    assert!(staging::prepare(&config, &changed).await.is_err());
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_publish_crash_recovers_exact_receipt() {
    let home = root("v4-publish");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let request = stage_request();
    let prepared = staging::prepare(&config, &request).await.unwrap();
    let checkout = home
        .join(".cma/staging")
        .join(&request.rt_op_id)
        .join("checkout")
        .join("notes");
    let commit = resolve_commit(&checkout, &GitRunner::new(true), "HEAD")
        .await
        .unwrap();
    // Fault boundary after durable rename and before recording Published.
    crate::fs_durability::rename_noreplace(&checkout, &home.join("notes")).unwrap();
    drop(prepared);
    let receipt = staging::prepare(&config, &request)
        .await
        .unwrap()
        .publish()
        .unwrap();
    assert_eq!(receipt.workspace.resolved_commit, commit);
    assert_eq!(
        receipt.workspace.workspace_id,
        request.workspace.workspace_id
    );
    assert_eq!(receipt.setup_commands.len(), 1);
    assert_eq!(
        std::fs::read(home.join("notes/setup.log")).unwrap(),
        b"setup\n"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_setup_failure_leaves_no_final_path() {
    let home = root("v4-setup-failure");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let mut request = stage_request();
    request.setup.commands = vec!["printf partial > partial.log; exit 7".into()];
    assert_eq!(
        staging::prepare(&config, &request)
            .await
            .err()
            .unwrap()
            .code,
        "command_failed"
    );
    assert!(!home.join("notes").exists());
    assert_eq!(
        staging::prepare(&config, &request)
            .await
            .err()
            .unwrap()
            .code,
        "workspace_setup_indeterminate"
    );
    // The fixture has no surviving command process. Production passes this
    // boundary only after the owning supervisor joins its writers.
    staging::discard(&config, &request).unwrap();
    assert_eq!(trash::sweep_once(home.clone(), 1).await.unwrap(), 1);
    assert!(!home.join("notes").exists());
    assert_eq!(
        staging::prepare(&config, &request)
            .await
            .err()
            .unwrap()
            .code,
        "workspace_setup_indeterminate"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_failed_initialize_cannot_certify_published_original() {
    let home = root("v4-published-initialize");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let request = stage_request();
    staging::prepare(&config, &request)
        .await
        .unwrap()
        .publish()
        .unwrap();
    let error = staging::discard(&config, &request).unwrap_err();
    assert_eq!(error.code, "workspace_cleanup_unconfirmed");
    assert!(error.retryable);
    assert!(home.join("notes/.git").is_dir());
    assert_eq!(trash::sweep_once(home.clone(), 1).await.unwrap(), 0);
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_remove_kills_children_before_rename() {
    use layer3_adapter::wire::v4::{RemoveWorkspacePayload, StopAgentReceipt};
    use layer3_adapter::AgentSlot;
    use std::collections::BTreeSet;
    use std::process::Stdio;

    let home = root("v4-child-finality");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let initialize = stage_request();
    let published = staging::prepare(&config, &initialize)
        .await
        .unwrap()
        .publish()
        .unwrap();
    let live = AgentSlot::new("live-child");
    let stopped = AgentSlot::new("stopped-child");
    let request = RemoveWorkspacePayload {
        rt_op_id: "b".repeat(64),
        workspace_id: published.workspace.workspace_id,
        name: published.workspace.name,
        agent_slots: vec![live.clone(), stopped.clone()],
    };
    let owned = BTreeSet::from([live.clone(), stopped.clone()]);
    let mut child = tokio::process::Command::new("/bin/sleep")
        .arg("60")
        .current_dir(home.join("notes"))
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut already_stopped = tokio::process::Command::new("/usr/bin/true")
        .current_dir(home.join("notes"))
        .spawn()
        .unwrap();
    assert!(already_stopped.wait().await.unwrap().success());
    let receipt = |slot, live_processes| StopAgentReceipt {
        rt_op_id: request.rt_op_id.clone(),
        slot,
        live_processes,
    };
    let mut pending = trash::PendingRemoval::new(request.clone(), owned.clone()).unwrap();
    pending.confirm(receipt(stopped.clone(), 0)).unwrap();
    assert!(pending.confirm(receipt(live.clone(), 1)).is_err());
    assert!(pending
        .confirm(receipt(AgentSlot::new("other-lineage"), 0))
        .is_err());
    assert!(pending.publish(&home).is_err());
    assert!(child.try_wait().unwrap().is_none());
    assert!(home.join("notes/setup.log").is_file());
    let mut pending = trash::PendingRemoval::new(request.clone(), owned).unwrap();
    pending.confirm(receipt(stopped, 0)).unwrap();
    child.kill().await.unwrap();
    child.wait().await.unwrap();
    assert!(child.try_wait().unwrap().is_some());
    pending.confirm(receipt(live, 0)).unwrap();
    let removed = pending.publish(&home).unwrap();
    assert_eq!(removed.rt_op_id, request.rt_op_id);
    assert_eq!(removed.workspace_id, request.workspace_id);
    assert!(!home.join("notes").exists());
    assert_eq!(trash::sweep_once(home.clone(), 1).await.unwrap(), 1);
    std::fs::remove_dir_all(home).unwrap();
}
