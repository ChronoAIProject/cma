use super::*;

#[path = "workspace_checkout_takeover_tests.rs"]
pub(super) mod checkout_takeover;
#[path = "workspace_prepare_recovery_snapshot_tests.rs"]
mod snapshot_recovery;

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

pub(crate) fn stage_request() -> cma_runtime_wire::wire::v4::InitializeWorkspacePayload {
    use cma_runtime_wire::wire::v4::{CommandPlan, InitializeWorkspacePayload, WorkspacePlan};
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
async fn retained_directory_identity_rejects_disagreeing_discard_names() {
    use crate::workspace_removal_paths::{trash_destination, trash_root};
    use serde_json::{json, Value};
    for held in [false, true] {
        let home = root("discard-name-witness");
        let config = crate::config::RuntimeConfig::for_test(home.clone());
        let request = stage_request();
        drop(
            staging::prepare_checkpoint(&config, &request)
                .await
                .unwrap(),
        );
        let stage = home.join(".cma/staging").join(&request.rt_op_id);
        let checkout = stage.join("checkout/notes");
        std::fs::write(checkout.join("original"), b"retained").unwrap();
        let stat = std::fs::metadata(&checkout).unwrap();
        let saved = (stat.dev() ^ 1, stat.ino());
        let checkpoint_path = stage.join("stage.json");
        let mut checkpoint: Value =
            serde_json::from_slice(&std::fs::read(&checkpoint_path).unwrap()).unwrap();
        checkpoint["device"] = saved.0.into();
        let checkpoint_bytes = serde_json::to_vec(&checkpoint).unwrap();
        std::fs::write(&checkpoint_path, &checkpoint_bytes).unwrap();
        let intent: Value =
            serde_json::from_slice(&std::fs::read(stage.join("intent.json")).unwrap()).unwrap();
        let discard_path = stage.join("discarded.json");
        let mut discard = json!({"intent":intent, "source_name":"notes", "checkout":{
            "state":"Pending","identity":[saved.0 ^ 2, saved.1]}});
        let discard_bytes = serde_json::to_vec(&discard).unwrap();
        std::fs::write(&discard_path, &discard_bytes).unwrap();
        let root = trash_root(&home).unwrap();
        let relative = checkout.strip_prefix(&home).unwrap();
        let isolated =
            trash_destination(&root, relative, saved, &request.rt_op_id, None, true).unwrap();
        if held {
            std::fs::rename(&checkout, &isolated).unwrap();
        }
        let before = if held { &isolated } else { &checkout };
        let error = staging::discard(&config, &request).unwrap_err();
        assert_eq!(error.code, "workspace_cleanup_unconfirmed");
        assert_eq!(
            error.detail,
            "discard does not match the checkpoint identity"
        );
        assert_eq!(std::fs::read(before.join("original")).unwrap(), b"retained");
        assert_eq!(std::fs::read(&checkpoint_path).unwrap(), checkpoint_bytes);
        assert_eq!(std::fs::read(&discard_path).unwrap(), discard_bytes);
        assert_eq!(checkout.exists(), !held);
        assert_eq!(isolated.exists(), held);
        discard["checkout"]["identity"] = json!(saved);
        std::fs::write(&discard_path, serde_json::to_vec(&discard).unwrap()).unwrap();
        staging::discard(&config, &request).unwrap();
        assert!(!checkout.exists() && !isolated.exists());
        let ready = trash_destination(
            &root,
            relative,
            saved,
            &request.rt_op_id,
            Some(&request.workspace.workspace_id),
            false,
        )
        .unwrap();
        assert_eq!(std::fs::read(ready.join("original")).unwrap(), b"retained");
        std::fs::remove_dir_all(home).unwrap();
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
    assert!(staging::can_discard_without_setup_join(&config, &request));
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
    assert!(!staging::can_discard_without_setup_join(&config, &request));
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

/// Runs the real first preparation, then removes its checkpoint and the
/// `unwritten` checkout entries, which an interruption before the checkpoint
/// write would not have produced.
async fn interrupt_before_checkpoint(
    config: &crate::config::RuntimeConfig,
    request: &cma_runtime_wire::wire::v4::InitializeWorkspacePayload,
    unwritten: &[&str],
) -> PathBuf {
    if let Err(error) = staging::prepare_checkpoint(config, request).await {
        panic!("preparation failed: {}: {}", error.code, error.detail);
    }
    let directory = config.home.join(".cma/staging").join(&request.rt_op_id);
    std::fs::remove_file(directory.join("stage.json")).unwrap();
    let checkout = directory.join("checkout").join(&request.workspace.name);
    for entry in unwritten {
        let path = checkout.join(entry);
        if path.is_dir() {
            std::fs::remove_dir_all(path).unwrap();
        } else {
            std::fs::remove_file(path).unwrap();
        }
    }
    assert!(directory.join("intent.json").is_file());
    assert!(!config.home.join(&request.workspace.name).exists());
    checkout
}

/// The retained operation prepares a fresh checkout, runs setup once and
/// publishes it. The partial checkout with inode `set_aside`, if any, is not
/// adopted: it waits in trash for the sweeper, holding all that was written.
async fn assert_prepared_again_and_published(
    config: &crate::config::RuntimeConfig,
    request: &cma_runtime_wire::wire::v4::InitializeWorkspacePayload,
    set_aside: Option<u64>,
) -> Option<PathBuf> {
    let directory = config.home.join(".cma/staging").join(&request.rt_op_id);
    let intent_path = directory.join("intent.json");
    let intent = std::fs::read(&intent_path).unwrap();
    let receipt = staging::prepare(config, request)
        .await
        .unwrap()
        .publish()
        .unwrap();
    let published = config.home.join(&request.workspace.name);
    assert_eq!(receipt.rt_op_id, request.rt_op_id);
    assert_eq!(receipt.workspace.path, published.to_string_lossy());
    assert!(published.symlink_metadata().unwrap().is_dir());
    assert_eq!(
        std::fs::read_to_string(published.join(".git/info/cma-workspace-id")).unwrap(),
        request.workspace.workspace_id
    );
    let head = resolve_commit(&published, &GitRunner::new(true), "HEAD")
        .await
        .unwrap();
    assert_eq!(head, receipt.workspace.resolved_commit);
    assert_eq!(
        std::fs::read(published.join("setup.log")).unwrap(),
        b"setup\n"
    );
    for unrecorded in ["unrecorded", "late-write"] {
        assert!(!published.join(unrecorded).exists());
    }
    let checkout = directory.join("checkout").join(&request.workspace.name);
    assert!(!checkout.exists());
    assert_eq!(std::fs::read(intent_path).unwrap(), intent);
    let trash: Vec<PathBuf> = match std::fs::read_dir(config.home.join(".trash")) {
        Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    };
    let Some(inode) = set_aside else {
        assert!(trash.is_empty(), "{trash:?}");
        return None;
    };
    assert_ne!(published.metadata().unwrap().ino(), inode);
    assert_eq!(trash.len(), 1, "{trash:?}");
    assert_eq!(trash[0].symlink_metadata().unwrap().ino(), inode);
    Some(trash[0].clone())
}

#[tokio::test]
async fn v4_workspace_interrupted_after_git_init_is_prepared_again() {
    let home = root("v4-unrecorded-init");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let request = stage_request();
    // The incident: `git init` ran; no commit, identity marker or checkpoint.
    let checkout = interrupt_before_checkpoint(&config, &request, &[".git", ".gitkeep"]).await;
    git(&checkout, &["init", "-b", "main", "."]);
    assert!(checkout.join(".git/HEAD").is_file());
    assert!(!checkout.join(".git/refs/heads/main").exists());
    assert!(!checkout.join(".git/info/cma-workspace-id").exists());
    std::fs::write(checkout.join("unrecorded"), b"unfinished preparation").unwrap();
    let inode = checkout.metadata().unwrap().ino();
    let set_aside = assert_prepared_again_and_published(&config, &request, Some(inode))
        .await
        .unwrap();
    assert!(set_aside.join(".git/HEAD").is_file());
    assert_eq!(
        std::fs::read(set_aside.join("unrecorded")).unwrap(),
        b"unfinished preparation"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_interrupted_before_git_init_is_prepared_again() {
    let home = root("v4-unrecorded-empty");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let request = stage_request();
    let checkout = interrupt_before_checkpoint(&config, &request, &[".git", ".gitkeep"]).await;
    assert_eq!(std::fs::read_dir(&checkout).unwrap().count(), 0);
    let inode = checkout.metadata().unwrap().ino();
    assert_prepared_again_and_published(&config, &request, Some(inode)).await;
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_clone_with_lost_checkpoint_is_prepared_again() {
    let home = root("v4-unrecorded-clone");
    let source = fixture(&home);
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let mut request = stage_request();
    request.workspace.source = WorkspaceSource::Clone {
        url: source.to_string_lossy().into_owned(),
        reference: Some("trunk".into()),
    };
    let checkout = interrupt_before_checkpoint(&config, &request, &[]).await;
    assert!(checkout.join(".git/info/cma-workspace-id").is_file());
    std::fs::write(checkout.join("unrecorded"), b"unrecorded clone content").unwrap();
    let inode = checkout.metadata().unwrap().ino();
    assert_prepared_again_and_published(&config, &request, Some(inode)).await;
    assert_eq!(
        std::fs::read(home.join("notes/README.md")).unwrap(),
        b"fixture\n"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_unrecorded_checkout_link_loses_only_the_link() {
    let home = root("v4-unrecorded-link");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let request = stage_request();
    let checkout = interrupt_before_checkpoint(&config, &request, &[]).await;
    let target = home.join("link-target");
    std::fs::rename(&checkout, &target).unwrap();
    std::fs::write(target.join("kept"), b"outside the checkout").unwrap();
    std::os::unix::fs::symlink(&target, checkout).unwrap();
    let inode = target.metadata().unwrap().ino();
    assert_prepared_again_and_published(&config, &request, None).await;
    assert_ne!(home.join("notes").metadata().unwrap().ino(), inode);
    assert_eq!(target.symlink_metadata().unwrap().ino(), inode);
    assert!(target.join(".git/info/cma-workspace-id").is_file());
    assert_eq!(
        std::fs::read(target.join("kept")).unwrap(),
        b"outside the checkout"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_unrecorded_checkout_stays_while_its_name_is_published() {
    let home = root("v4-unrecorded-published");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let request = stage_request();
    let checkout = interrupt_before_checkpoint(&config, &request, &[]).await;
    std::fs::write(checkout.join("unrecorded"), b"unfinished preparation").unwrap();
    let published = home.join(&request.workspace.name);
    std::fs::create_dir_all(published.join(".git/info")).unwrap();
    let marker = published.join(".git/info/cma-workspace-id");
    std::fs::write(marker, &request.workspace.workspace_id).unwrap();
    std::fs::write(published.join("live"), b"published work").unwrap();
    let inodes = (
        checkout.metadata().unwrap().ino(),
        published.metadata().unwrap().ino(),
    );
    let prepared = staging::prepare(&config, &request).await.err().unwrap();
    assert_eq!(prepared.code, "workspace_stage_invalid");
    let discarded = staging::discard(&config, &request).unwrap_err();
    assert_eq!(discarded.code, "workspace_cleanup_unconfirmed");
    assert!(discarded.retryable);
    let retained = (
        checkout.metadata().unwrap().ino(),
        published.metadata().unwrap().ino(),
    );
    assert_eq!(retained, inodes);
    assert_eq!(
        std::fs::read(checkout.join("unrecorded")).unwrap(),
        b"unfinished preparation"
    );
    assert_eq!(
        std::fs::read(published.join("live")).unwrap(),
        b"published work"
    );
    let directory = home.join(".cma/staging").join(&request.rt_op_id);
    assert!(!directory.join("discarded.json").exists());
    assert!(!home.join(".trash").exists());
    std::fs::remove_dir_all(home).unwrap();
}

/// Setup may have run and no checkpoint remains: recovery neither prepares
/// again nor clears the checkout. Without its identity marker the checkout
/// cannot be isolated as this operation's own either, so discard refuses.
async fn assert_setup_output_retained(
    config: &crate::config::RuntimeConfig,
    request: &cma_runtime_wire::wire::v4::InitializeWorkspacePayload,
) {
    let directory = config.home.join(".cma/staging").join(&request.rt_op_id);
    let checkout = directory.join("checkout").join(&request.workspace.name);
    std::fs::remove_file(checkout.join(".git/info/cma-workspace-id")).unwrap();
    let intent_path = directory.join("intent.json");
    let setup_path = directory.join("setup-started.json");
    let intent = std::fs::read(&intent_path).unwrap();
    let setup = std::fs::read(&setup_path).ok();
    let inode = checkout.metadata().unwrap().ino();
    let prepared = staging::prepare(config, request).await.err().unwrap();
    assert_eq!(prepared.code, "workspace_setup_indeterminate");
    assert!(!prepared.retryable);
    assert!(!staging::can_discard_without_setup_join(config, request));
    let Err(refused) = staging::discard(config, request) else {
        panic!("discard cleared a checkout whose setup may have run");
    };
    assert_eq!(refused.code, "workspace_cleanup_unconfirmed");
    assert!(refused.retryable);
    let retained = checkout.symlink_metadata().ok().map(|entry| entry.ino());
    assert_eq!(retained, Some(inode));
    assert_eq!(
        std::fs::read(checkout.join("partial.log")).unwrap(),
        b"partial"
    );
    assert!(!config.home.join(".trash").exists());
    assert!(!directory.join("discarded.json").exists());
    assert!(!directory.join("stage.json").exists());
    assert_eq!(std::fs::read(intent_path).unwrap(), intent);
    assert_eq!(std::fs::read(setup_path).ok(), setup);
    assert!(!config.home.join(&request.workspace.name).exists());
}

#[tokio::test]
async fn v4_workspace_started_setup_without_checkpoint_stays_indeterminate() {
    let home = root("v4-unrecorded-setup");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let mut request = stage_request();
    request.setup.commands = vec!["printf partial > partial.log; exit 7".into()];
    let failed = staging::prepare(&config, &request).await.err().unwrap();
    assert_eq!(failed.code, "command_failed");
    let directory = home.join(".cma/staging").join(&request.rt_op_id);
    assert!(directory.join("setup-started.json").is_file());
    std::fs::remove_file(directory.join("stage.json")).unwrap();
    assert_setup_output_retained(&config, &request).await;
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_untracked_setup_without_checkpoint_stays_indeterminate() {
    let home = root("v4-untracked-setup");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let mut request = stage_request();
    request.setup.commands = vec!["printf partial > partial.log; exit 7".into()];
    let failed = staging::prepare(&config, &request).await.err().unwrap();
    assert_eq!(failed.code, "command_failed");
    // A legacy intent never recorded whether its setup started.
    let directory = home.join(".cma/staging").join(&request.rt_op_id);
    let intent_path = directory.join("intent.json");
    let mut intent: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&intent_path).unwrap()).unwrap();
    intent["tracks_setup"] = false.into();
    std::fs::write(intent_path, serde_json::to_vec(&intent).unwrap()).unwrap();
    for record in ["stage.json", "setup-started.json"] {
        std::fs::remove_file(directory.join(record)).unwrap();
    }
    assert_setup_output_retained(&config, &request).await;
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_retry_waits_for_a_dropped_attempts_writer() {
    let home = root("v4-unrecorded-writer");
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let request = stage_request();
    let marker = ".git/info/cma-workspace-id";
    let checkout = interrupt_before_checkpoint(&config, &request, &[marker]).await;
    let inode = checkout.metadata().unwrap().ino();
    // A dropped attempt's blocking extraction still writes the checkout.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let writer = staging::spawn_checkout_writer(&checkout, move |path| {
        held.recv().unwrap();
        std::fs::write(path.join("late-write"), b"after the attempt").unwrap();
    })
    .unwrap();
    let prepared = staging::prepare(&config, &request).await.err().unwrap();
    let discarded = staging::discard(&config, &request).unwrap_err();
    for refusal in [prepared, discarded] {
        assert_eq!(refusal.code, "workspace_cleanup_unconfirmed");
        assert!(refusal.retryable);
    }
    let directory = home.join(".cma/staging").join(&request.rt_op_id);
    assert_eq!(checkout.metadata().unwrap().ino(), inode);
    assert!(!directory.join("stage.json").exists());
    assert!(!directory.join("discarded.json").exists());
    assert!(!home.join(".trash").exists());
    release.send(()).unwrap();
    writer.await.unwrap();
    let set_aside = assert_prepared_again_and_published(&config, &request, Some(inode))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(set_aside.join("late-write")).unwrap(),
        b"after the attempt"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_remove_kills_children_before_rename() {
    use cma_runtime_wire::agent::AgentSlot;
    use cma_runtime_wire::wire::v4::{RemoveWorkspacePayload, StopAgentReceipt};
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
    let mut already_stopped = tokio::process::Command::new("true")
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
    pending
        .confirm(&stopped, receipt(stopped.clone(), 0))
        .unwrap();
    assert!(pending.confirm(&live, receipt(live.clone(), 1)).is_err());
    assert!(pending
        .confirm(&live, receipt(AgentSlot::new("other-lineage"), 0))
        .is_err());
    assert!(pending.publish(&home).is_err());
    assert!(child.try_wait().unwrap().is_none());
    assert!(home.join("notes/setup.log").is_file());
    let mut pending = trash::PendingRemoval::new(request.clone(), owned).unwrap();
    pending
        .confirm(&stopped, receipt(stopped.clone(), 0))
        .unwrap();
    child.kill().await.unwrap();
    child.wait().await.unwrap();
    assert!(child.try_wait().unwrap().is_some());
    pending.confirm(&live, receipt(live.clone(), 0)).unwrap();
    let removed = pending.publish(&home).unwrap();
    assert_eq!(removed.rt_op_id, request.rt_op_id);
    assert_eq!(removed.workspace_id, request.workspace_id);
    assert!(!home.join("notes").exists());
    assert_eq!(trash::sweep_once(home.clone(), 1).await.unwrap(), 1);
    std::fs::remove_dir_all(home).unwrap();
}

/// Shared authenticated v4 recovery fixture with a clean retained-home restart.
pub(crate) struct RecoveryFixture {
    pub config: crate::config::RuntimeConfig,
    root: PathBuf,
    runtime: Option<std::sync::Arc<crate::supervisor::Supervisor>>,
    address: std::net::SocketAddr,
    server: Option<tokio::task::JoinHandle<()>>,
}

impl RecoveryFixture {
    pub async fn new() -> Self {
        let mut fixture = Self::unstarted();
        fixture.restart().await;
        fixture
    }

    pub fn unstarted() -> Self {
        let name = uuid::Uuid::new_v4();
        let root = root(&format!("recovery-{name}")).canonicalize().unwrap();
        let mut config = crate::config::RuntimeConfig::for_test(root.join("home"));
        config.home_identity = Some("a".repeat(43));
        let transfer = root.join("transfer");
        config.checkpoint_root = transfer.join("cma-checkpoints");
        config
            .process_env
            .insert("TMPDIR".into(), transfer.to_string_lossy().into_owned());
        for path in [&config.home, &config.state_root, &transfer] {
            std::fs::create_dir_all(path).unwrap();
        }
        Self {
            config,
            root,
            runtime: None,
            address: "127.0.0.1:0".parse().unwrap(),
            server: None,
        }
    }

    pub fn supervisor(&self) -> &crate::supervisor::Supervisor {
        self.runtime.as_deref().unwrap()
    }

    pub async fn restart(&mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            assert!(server.await.unwrap_err().is_cancelled());
        }
        let runtime = if let Some(previous) = self.runtime.take() {
            drop(previous);
            crate::supervisor::Supervisor::restart_after_writer_release(&self.config).await
        } else {
            crate::supervisor::Supervisor::start(
                self.config.clone(),
                crate::writer_fence::SupervisorBoundary::default(),
            )
            .await
            .unwrap()
        };
        let auth = crate::control_auth::ControlAuth::from_token("1".repeat(64)).unwrap();
        let router = crate::link::router(runtime.clone()).layer(
            axum::middleware::from_fn_with_state(auth, crate::control_auth::authenticate),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.address = listener.local_addr().unwrap();
        self.server = Some(tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap()
        }));
        self.runtime = Some(runtime);
    }

    pub fn envelope(
        &self,
        fence: u64,
        origin: u64,
        payload: impl serde::Serialize,
    ) -> serde_json::Value {
        serde_json::json!({"authority_fence":fence,"request":payload,"provenance":{
            "originating_fence":origin,"runtime":{"sandbox_id":self.config.sandbox_id,
            "generation":self.config.generation,"home_identity":self.config.home_identity,
            "boot_id":self.supervisor().boot_id()}}})
    }

    pub async fn post(&self, path: &str, request: &serde_json::Value) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("http://{}{path}", self.address))
            .header("x-cma-runtime-token", "1".repeat(64))
            .json(request)
            .send()
            .await
            .unwrap()
    }

    pub async fn bootstrap(&self) {
        use cma_runtime_wire::wire::v4::BOOTSTRAP_RUNTIME_PATH;
        let response = self.post(BOOTSTRAP_RUNTIME_PATH, &self.envelope(1, 1, serde_json::json!({
            "rt_op_id":"b".repeat(64), "credential":{"value":"fixture-only","custody_generation":1},
            "install":{"commands":[],"timeout_s":5,"total_timeout_s":10,"output_limit":1024},
            "default_workspace":{"workspace_id":"default-workspace","name":"default-project","source":{"type":"init"},"clone_depth":1}
        }))).await;
        assert!(
            response.status().is_success(),
            "{}",
            response.text().await.unwrap()
        );
    }

    pub async fn restore_credentials(&self) {
        use cma_runtime_wire::wire::v4::RESTORE_AND_REOPEN_BATCH_PATH;
        let response = self.post(RESTORE_AND_REOPEN_BATCH_PATH, &self.envelope(2, 2, serde_json::json!({
            "rt_op_id":"c".repeat(64),"credential":{"value":"fixture-only","custody_generation":2},
            "pending_dir_tombstones":[],"agents":[]
        }))).await;
        assert!(
            response.status().is_success(),
            "{}",
            response.text().await.unwrap()
        );
    }
}

impl Drop for RecoveryFixture {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
        }
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn isolated_discard_requires_both_intents_and_the_exact_inode() {
    use crate::workspace_removal_intent::legacy_discard_isolated;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    let home = root("isolated-discard-authority");
    let operation = "a".repeat(64);
    let directory = home.join(".cma/staging").join(&operation);
    std::fs::create_dir_all(&directory).unwrap();
    let intent = json!({"rt_op_id":operation,"request_sha256":"b".repeat(64)});
    let mut record = json!({"intent":intent,"checkout":{"state":"Isolated","identity":[7,9]}});
    let write = |name: &str, value: &serde_json::Value| {
        std::fs::write(directory.join(name), serde_json::to_vec(value).unwrap()).unwrap();
    };
    let matches = |id, fingerprint: &[u8], digest: &str| {
        legacy_discard_isolated(&home, &operation, id, fingerprint, digest).unwrap()
    };
    let admitted = &[0xbb; 32];
    write("intent.json", &intent);
    write("discarded.json", &record);
    assert!(matches((7, 9), admitted, "legacy"));
    assert!(!matches((7, 8), admitted, "legacy"));
    assert!(!matches((7, 9), &[0xbb; 31], "legacy"));
    record["intent"]["request_sha256"] = json!("c".repeat(64));
    write("discarded.json", &record);
    assert!(!matches((7, 9), admitted, "legacy"));
    record["intent"] = intent.clone();
    record["source_name"] = json!("notes");
    write("discarded.json", &record);
    let digest = format!(
        "{:x}",
        Sha256::digest(format!(".cma/staging/{operation}/checkout/notes").as_bytes())
    );
    assert!(matches((7, 9), admitted, &digest));
    assert!(!matches((7, 9), admitted, "legacy"));
    record["checkout"]["state"] = json!("Pending");
    write("discarded.json", &record);
    assert!(!matches((7, 9), admitted, &digest));
    std::fs::remove_dir_all(home).unwrap();
}
