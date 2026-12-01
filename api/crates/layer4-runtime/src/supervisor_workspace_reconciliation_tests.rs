use axum::http::StatusCode;
use layer3_adapter::wire::v4::{
    RemoveWorkspaceResponse, RestoreAndReopenBatchResponse, INITIALIZE_WORKSPACE_PATH,
    REMOVE_WORKSPACE_PATH, RESTORE_AND_REOPEN_BATCH_PATH,
};
use layer3_adapter::{WorkspaceRemoveReceipt, WorkspaceRemoveRequest};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

use super::workspace_removal_tests::WorkspaceFixture;
use crate::config::RuntimeConfig;
use crate::supervisor::Supervisor;
use crate::workspace_journal::{self, Begin as WorkspaceBegin};
use crate::writer_fence::SupervisorBoundary;

async fn provision(name: &str) -> WorkspaceFixture {
    let fixture = WorkspaceFixture::new(name, SupervisorBoundary::default()).await;
    fixture.bootstrap().await;
    fixture.initialize(2, 'b', "target-id", "target").await;
    fixture
}

fn old_removal() -> WorkspaceRemoveRequest {
    WorkspaceRemoveRequest::new("workspace:target-id:remove:v1", "target-id", "target")
}

fn begin(config: &RuntimeConfig) -> WorkspaceBegin<WorkspaceRemoveReceipt> {
    let request = old_removal();
    workspace_journal::begin(
        &config.state_root,
        &config.home,
        config.allow_local_git,
        &config.sandbox_id,
        &request.workspace_id,
        "remove",
        &request.operation_id,
        &request.request_sha256,
        &request,
    )
    .unwrap()
}

fn tombstone(fixture: &WorkspaceFixture, incarnation: &str, path: &std::path::Path) -> Value {
    json!({"home_identity": fixture.config.home_identity, "incarnation_id":incarnation, "path":path})
}

fn restore_request(
    fixture: &WorkspaceFixture,
    fence: u64,
    key: char,
    tombstones: Vec<Value>,
) -> Value {
    fixture.request(
        fence,
        None,
        json!({
            "rt_op_id":key.to_string().repeat(64), "credential":{"value":"fixture-only","custody_generation":1},
            "pending_dir_tombstones":tombstones, "agents":[]
        }),
    )
}

async fn restore(fixture: &WorkspaceFixture, fence: u64, key: char, tombstones: Vec<Value>) {
    let response: RestoreAndReopenBatchResponse = fixture
        .receipt(
            RESTORE_AND_REOPEN_BATCH_PATH,
            restore_request(fixture, fence, key, tombstones),
        )
        .await;
    assert_eq!(response.authority_fence, fence);
    assert_eq!(response.receipt.rt_op_id, key.to_string().repeat(64));
    assert!(response.receipt.agents.is_empty());
}

fn error_code(body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body).unwrap()["code"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn completed_removal_reconciles_same_id_from_real_archive_and_preserves_canonical_barrier() {
    let fixture = provision("reconcile-archive").await;
    let config = &fixture.config;
    let target = config.home.join("target");
    let sibling = config.home.join("retained-sibling");
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::write(sibling.join("conversation"), b"retained conversation").unwrap();
    let archive =
        crate::checkpoint_archive::seal(&config.home, &config.checkpoint_root, &[]).unwrap();

    let removal = fixture.removal(3, 'c', &[]);
    let first: RemoveWorkspaceResponse = fixture
        .receipt(REMOVE_WORKSPACE_PATH, removal.clone())
        .await;
    assert!(!target.exists());
    let unpacked = config.checkpoint_root.join("captured-home");
    crate::checkpoint_archive::extract(&archive.path, &archive.sha256, &config.home, &unpacked)
        .unwrap();
    std::fs::rename(unpacked.join("target"), &target).unwrap();
    assert!(target.join(".git/info/cma-workspace-id").is_file());

    // Startup and receipt replay must leave the physical reconciliation to the
    // recorded tombstone in an admitted retained-home operation.
    fixture.supervisor.recover_journals().await.unwrap();
    let replay: RemoveWorkspaceResponse = fixture.receipt(REMOVE_WORKSPACE_PATH, removal).await;
    assert_eq!(replay, first);
    assert!(target.exists());
    restore(
        &fixture,
        4,
        'd',
        vec![tombstone(&fixture, "target-id", &target)],
    )
    .await;
    assert!(!target.exists());
    let (status, _) = fixture.post(
        INITIALIZE_WORKSPACE_PATH,
        fixture.request(
            3,
            None,
            json!({"rt_op_id":"e".repeat(64),"workspace":{"workspace_id":"target-id","name":"target",
                "source":{"type":"init"},"clone_depth":1},"setup":{"commands":[],"timeout_s":5,
                "total_timeout_s":10,"output_limit":1024}}),
        ),
    ).await;
    assert!(!status.is_success());
    assert!(!target.exists());
    assert_eq!(
        std::fs::read(sibling.join("conversation")).unwrap(),
        b"retained conversation"
    );
}

#[tokio::test]
async fn completed_successor_is_no_effect_and_never_current_absence() {
    let fixture = provision("reconcile-successor").await;
    let removal = fixture.removal(3, 'c', &[]);
    let first: RemoveWorkspaceResponse = fixture
        .receipt(REMOVE_WORKSPACE_PATH, removal.clone())
        .await;
    fixture.initialize(3, 'd', "successor-id", "target").await;
    let target = fixture.config.home.join("target");
    std::fs::write(target.join("successor"), b"never delete").unwrap();

    let replay: RemoveWorkspaceResponse = fixture.receipt(REMOVE_WORKSPACE_PATH, removal).await;
    assert_eq!(replay, first);
    restore(
        &fixture,
        4,
        'e',
        vec![tombstone(&fixture, "target-id", &target)],
    )
    .await;
    assert_eq!(
        std::fs::read(target.join("successor")).unwrap(),
        b"never delete"
    );
    assert_eq!(
        std::fs::read_to_string(target.join(".git/info/cma-workspace-id")).unwrap(),
        "successor-id"
    );
}

#[tokio::test]
async fn stale_same_generation_boot_cannot_reclaim_by_probe_or_replay_and_handover_waits_for_io() {
    let mut fixture = provision("reconcile-stale-boot").await;
    let old = Arc::clone(&fixture.supervisor);
    let old_request = fixture.removal(3, 'c', &[]);
    let held = old.removal_writer_guard().unwrap().unwrap();
    let attempted = tokio::time::timeout(
        Duration::from_secs(3),
        Supervisor::start(fixture.config.clone(), SupervisorBoundary::default()),
    )
    .await
    .unwrap();
    assert!(matches!(attempted, Err(error) if error.code == "workspace_removal_writer_busy"));
    assert!(fixture.config.home.join("target").exists());
    drop(held);

    fixture.restart().await;
    assert_ne!(old.boot_id(), fixture.supervisor.boot_id());
    for _ in 0..2 {
        assert!(
            matches!(old.removal_writer_guard(), Err(error) if error.code == "workspace_removal_writer_stale")
        );
        let (status, body) = fixture
            .post(REMOVE_WORKSPACE_PATH, old_request.clone())
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error_code(&body), "runtime_mutation_identity");
    }
    assert!(fixture.config.home.join("target").exists());
    restore(&fixture, 3, 'd', Vec::new()).await;
    let _: RemoveWorkspaceResponse = fixture
        .receipt(REMOVE_WORKSPACE_PATH, fixture.removal(4, 'e', &[]))
        .await;
    assert!(!fixture.config.home.join("target").exists());
}

#[tokio::test]
async fn current_removal_started_before_lost_io_never_scrubs_from_startup_or_legacy_retry() {
    let mut fixture = provision("reconcile-pending-boot").await;
    crate::workspace_removal_intent::record(&fixture.config, &old_removal()).unwrap();
    assert!(matches!(begin(&fixture.config), WorkspaceBegin::New(_)));
    fixture.restart().await;
    assert!(fixture.config.home.join("target").exists());
    assert!(matches!(begin(&fixture.config), WorkspaceBegin::Started(_)));

    let (status, _) = fixture
        .post(
            "/runtime/control",
            json!({"t":"remove_workspace","d":old_removal()}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(fixture.config.home.join("target").exists());
    restore(&fixture, 3, 'c', Vec::new()).await;
    let _: RemoveWorkspaceResponse = fixture
        .receipt(REMOVE_WORKSPACE_PATH, fixture.removal(4, 'd', &[]))
        .await;
    assert!(!fixture.config.home.join("target").exists());
}

#[tokio::test]
async fn archive_scrub_requires_no_live_or_durable_target_agent() {
    for restart in [false, true] {
        let mut fixture =
            WorkspaceFixture::new("reconcile-active-agent", SupervisorBoundary::default()).await;
        fixture.bootstrap().await;
        let target = fixture.initialize(2, 'b', "target-id", "target").await;
        fixture.open(3, 'c', &target, "agent-target").await;
        let path = fixture.config.home.join("target");
        let markers = vec![tombstone(&fixture, "target-id", &path)];

        if restart {
            // An absent in-memory bridge does not settle the durable slot.
            fixture
                .supervisor
                .bridge("agent-target")
                .await
                .unwrap()
                .terminate()
                .await
                .unwrap();
            fixture.restart().await;
            assert!(fixture.supervisor.bridge("agent-target").await.is_none());
            let error = fixture
                .supervisor
                .ensure_workspace_idle("target")
                .await
                .unwrap_err();
            assert_eq!(error.code, "workspace_agent_open");
        }

        let (status, body) = fixture
            .post(
                RESTORE_AND_REOPEN_BATCH_PATH,
                restore_request(&fixture, 4, 'd', markers.clone()),
            )
            .await;
        assert!(!status.is_success(), "{}", String::from_utf8_lossy(&body));
        assert!(path.exists());
        if !restart {
            assert!(!fixture
                .supervisor
                .bridge("agent-target")
                .await
                .unwrap()
                .is_ended());
        }
        fixture.stop(5, 'e', &target, "agent-target").await;
        restore(&fixture, 6, 'f', markers).await;
        assert!(!path.exists());
    }
}

#[tokio::test]
async fn unsafe_identity_symlinks_and_ambiguous_staging_hold_without_effects() {
    for mode in [
        "missing",
        "marker-link",
        "git-link",
        "path-link",
        "staged",
        "quarantine-link",
    ] {
        let fixture = provision(mode).await;
        let config = &fixture.config;
        let marker = config.home.join("target/.git/info/cma-workspace-id");
        let outside = config.state_root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("sentinel"), b"outside").unwrap();
        match mode {
            "missing" => std::fs::remove_file(&marker).unwrap(),
            "marker-link" => {
                std::fs::rename(&marker, outside.join("marker")).unwrap();
                std::os::unix::fs::symlink(outside.join("marker"), &marker).unwrap();
            }
            "git-link" => {
                std::fs::rename(config.home.join("target/.git"), outside.join("git")).unwrap();
                std::os::unix::fs::symlink(outside.join("git"), config.home.join("target/.git"))
                    .unwrap();
            }
            "path-link" => {
                std::fs::rename(config.home.join("target"), outside.join("target")).unwrap();
                std::os::unix::fs::symlink(outside.join("target"), config.home.join("target"))
                    .unwrap();
            }
            "staged" => {
                std::fs::create_dir_all(config.home.join(".cma/preparing/target-id")).unwrap()
            }
            "quarantine-link" => {
                std::fs::create_dir_all(config.home.join(".cma")).unwrap();
                std::os::unix::fs::symlink(&outside, config.home.join(".cma/removing")).unwrap();
            }
            _ => unreachable!(),
        }
        if matches!(mode, "staged" | "quarantine-link") {
            // Historical paths are checked when replaying the on-disk journal.
            let error =
                crate::workspace_removal_paths::inspect(&config.home, "target-id", "target")
                    .unwrap_err();
            assert!(
                matches!(
                    error.code.as_str(),
                    "workspace_removal_path_unsafe" | "workspace_incarnation_ambiguous"
                ),
                "{mode}: {error:?}"
            );
        } else {
            let (status, body) = fixture
                .post(REMOVE_WORKSPACE_PATH, fixture.removal(3, 'c', &[]))
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(error_code(&body), "workspace_removal_path_unsafe");
        }
        assert_eq!(std::fs::read(outside.join("sentinel")).unwrap(), b"outside");
        assert!(
            !crate::workspace_removal_intent::requires_current(config, &old_removal()).unwrap()
        );
    }
}

#[tokio::test]
async fn replacement_runtime_without_old_journal_reconciles_restored_workspace_after_child_home() {
    let original = WorkspaceFixture::new("reconcile-source", SupervisorBoundary::default()).await;
    original.bootstrap().await;
    let target = original.initialize(2, 'b', "target-id", "target").await;
    original.open(3, 'c', &target, "agent-target").await;
    original.stop(4, 'd', &target, "agent-target").await;
    let source = &original.config;
    let retained = source.home.join("retained-sibling");
    std::fs::create_dir(&retained).unwrap();
    std::fs::write(retained.join("history"), b"retain me").unwrap();
    let archive =
        crate::checkpoint_archive::seal(&source.home, &source.checkpoint_root, &[]).unwrap();
    let _: RemoveWorkspaceResponse = original
        .receipt(
            REMOVE_WORKSPACE_PATH,
            original.removal(5, 'e', &["agent-target"]),
        )
        .await;

    let replacement =
        WorkspaceFixture::at_generation("reconcile-replacement", 2, SupervisorBoundary::default())
            .await;
    replacement.bootstrap().await;
    let config = &replacement.config;
    let unpacked = config.checkpoint_root.join("captured-home");
    crate::checkpoint_archive::extract(&archive.path, &archive.sha256, &source.home, &unpacked)
        .unwrap();
    for path in ["target", "retained-sibling", ".cma/agents/agent-target"] {
        let destination = config.home.join(path);
        std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
        std::fs::rename(unpacked.join(path), destination).unwrap();
    }
    let target = config.home.join("target");
    let agent_home = config.agent_home("agent-target");
    assert!(target.exists());
    assert!(agent_home.exists());
    assert_ne!(
        replacement.supervisor.boot_id(),
        original.supervisor.boot_id()
    );
    assert_eq!(config.generation, source.generation + 1);
    restore(
        &replacement,
        2,
        'b',
        vec![
            tombstone(&replacement, "target-id", &target),
            tombstone(&replacement, "agent-target", &agent_home),
        ],
    )
    .await;
    assert!(!target.exists());
    assert!(!agent_home.exists());
    assert_eq!(
        std::fs::read(config.home.join("retained-sibling/history")).unwrap(),
        b"retain me"
    );
}

#[tokio::test]
async fn removal_writer_probe_rejects_symlink_and_fifo_without_hanging_or_reclaiming() {
    for mode in ["symlink", "fifo"] {
        let fixture = provision(mode).await;
        let config = &fixture.config;
        let record = config.state_root.join("workspace-removal-writer-v1.json");
        let original = std::fs::read(&record).unwrap();
        std::fs::remove_file(&record).unwrap();
        let outside = config.state_root.join("outside-record");
        std::fs::write(&outside, &original).unwrap();
        if mode == "symlink" {
            std::os::unix::fs::symlink(&outside, &record).unwrap();
        } else {
            assert!(std::process::Command::new("mkfifo")
                .arg(&record)
                .status()
                .unwrap()
                .success());
        }
        let removal = fixture.removal(3, 'c', &[]);
        let (status, _) = tokio::time::timeout(
            Duration::from_secs(3),
            fixture.post(REMOVE_WORKSPACE_PATH, removal.clone()),
        )
        .await
        .unwrap();
        assert!(!status.is_success(), "{mode}");
        assert_eq!(std::fs::read(&outside).unwrap(), original);
        assert!(config.home.join("target").exists());
        std::fs::remove_file(&record).unwrap();
        std::fs::write(&record, original).unwrap();
        let _: RemoveWorkspaceResponse = fixture.receipt(REMOVE_WORKSPACE_PATH, removal).await;
        assert!(!config.home.join("target").exists());
    }
}
