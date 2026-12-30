use crate::test_markers::wait_for_marker;
use crate::workspace_source::{
    staging,
    tests::{stage_request, RecoveryFixture},
    trash,
};
use cma_runtime_wire::wire::v4::{InitializeWorkspaceResponse, INITIALIZE_WORKSPACE_PATH};
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(target_os = "linux")]
use crate::supervisor::Supervisor;

#[cfg(target_os = "linux")]
static PAUSED_SWEEPERS: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

#[cfg(target_os = "linux")]
struct PausedSweeper(PathBuf);

#[cfg(target_os = "linux")]
impl Drop for PausedSweeper {
    fn drop(&mut self) {
        PAUSED_SWEEPERS.lock().unwrap().remove(&self.0);
    }
}
#[cfg(target_os = "linux")]
type WorkspaceDiscardHook = Box<dyn FnOnce() + Send>;

#[cfg(target_os = "linux")]
static WORKSPACE_DISCARD_HOOKS: Mutex<BTreeMap<PathBuf, WorkspaceDiscardHook>> =
    Mutex::new(BTreeMap::new());

#[cfg(target_os = "linux")]
impl Supervisor {
    pub(crate) fn pause_workspace_sweep_for_test(path: &Path) -> impl Drop {
        let home = path.to_owned();
        assert!(PAUSED_SWEEPERS.lock().unwrap().insert(home.clone()));
        PausedSweeper(home)
    }

    pub(crate) fn workspace_sweep_paused_for_test(path: &Path) -> bool {
        PAUSED_SWEEPERS.lock().unwrap().contains(path)
    }

    pub(crate) fn set_workspace_discard_hook(path: &Path, hook: impl FnOnce() + Send + 'static) {
        let mut pending = WORKSPACE_DISCARD_HOOKS.lock().unwrap();
        assert!(pending.insert(path.to_owned(), Box::new(hook)).is_none());
    }

    pub(crate) fn run_workspace_discard_hook(path: &Path) {
        let hook = WORKSPACE_DISCARD_HOOKS.lock().unwrap().remove(path);
        if let Some(action) = hook {
            action();
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn workspace_remove_reconciles_interrupted_trash_rename_before_receipt() {
    use std::{fs, io::ErrorKind, os::unix::fs::MetadataExt};

    use cma_runtime_wire::wire::v4::{
        RemoveWorkspacePayload, RemoveWorkspaceResponse, REMOVE_WORKSPACE_PATH,
    };

    for failure in [ErrorKind::Interrupted, ErrorKind::Other] {
        for scenario in [
            "held",
            "successor",
            "wrong",
            "wrong-with-successor",
            "new-id",
            "new-inode",
            "missing",
        ] {
            let wrong_entry = scenario.starts_with("wrong");
            let namesake = scenario.ends_with("successor");
            let mut fixture = RecoveryFixture::new().await;
            fixture.bootstrap().await;
            let mut prepared = stage_request();
            prepared.setup.commands.clear();
            receipt(&fixture, &fixture.envelope(1, 1, &prepared)).await;
            let home = fixture.config.home.clone();
            let live = home.join(&prepared.workspace.name);
            let original = live.metadata().unwrap().ino();
            fs::write(live.join("retained"), b"original").unwrap();
            let stashed = home.join("stashed-original");
            if wrong_entry {
                let (current, saved) = (live.clone(), stashed.clone());
                Supervisor::set_workspace_discard_hook(&live, move || {
                    fs::rename(&current, saved).unwrap();
                    fs::create_dir_all(current.join(".git/info")).unwrap();
                    fs::write(current.join(".git/info/cma-workspace-id"), "foreign").unwrap();
                    fs::write(current.join("retained"), b"foreign").unwrap();
                });
            }
            crate::fs_durability::fail_rename_sync_for_test(&live, failure);
            let request = RemoveWorkspacePayload {
                rt_op_id: "e".repeat(64),
                workspace_id: prepared.workspace.workspace_id,
                name: prepared.workspace.name,
                agent_slots: vec![],
            };
            let marker = home
                .join(".cma/workspace-removals")
                .join(format!("{}.json", request.rt_op_id));
            let interrupted = fixture
                .post(REMOVE_WORKSPACE_PATH, &fixture.envelope(2, 2, &request))
                .await;
            assert_eq!(
                interrupted.status(),
                reqwest::StatusCode::SERVICE_UNAVAILABLE
            );
            assert!(marker.is_file());
            assert!(!live.exists());
            let held = fs::read_dir(home.join(".trash"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert!(held.file_name().unwrap().to_str().unwrap().starts_with('.'));
            if scenario == "new-id" {
                fs::rename(&held, &live).unwrap();
                fs::write(live.join(".git/info/cma-workspace-id"), "successor").unwrap();
                assert_eq!(live.metadata().unwrap().ino(), original);
            } else if matches!(scenario, "new-inode" | "missing") {
                fs::rename(&held, &stashed).unwrap();
            }
            if namesake || scenario == "new-inode" {
                fs::create_dir_all(live.join(".git/info")).unwrap();
                let identity = if namesake {
                    "successor"
                } else {
                    &request.workspace_id
                };
                fs::write(live.join(".git/info/cma-workspace-id"), identity).unwrap();
                fs::write(live.join("retained"), b"replacement").unwrap();
                assert_ne!(live.metadata().unwrap().ino(), original);
            }

            fixture.restart().await;
            fixture.restore_credentials().await;
            let replay = fixture.envelope(3, 2, &request);
            let result = fixture.post(REMOVE_WORKSPACE_PATH, &replay).await;
            if !matches!(scenario, "held" | "successor") {
                assert_eq!(
                    result.status(),
                    reqwest::StatusCode::SERVICE_UNAVAILABLE,
                    "{scenario}"
                );
                assert!(marker.is_file());
                let original_path = if scenario == "new-id" {
                    &live
                } else {
                    &stashed
                };
                assert_eq!(original_path.metadata().unwrap().ino(), original);
                assert_eq!(
                    fs::read(original_path.join("retained")).unwrap(),
                    b"original"
                );
                if wrong_entry {
                    assert_eq!(fs::read(held.join("retained")).unwrap(), b"foreign");
                }
                if matches!(scenario, "wrong" | "missing") {
                    assert!(!live.exists());
                }
            } else {
                let settled = result
                    .error_for_status()
                    .unwrap()
                    .json::<RemoveWorkspaceResponse>()
                    .await
                    .unwrap();
                assert_eq!(settled.receipt.workspace_id, request.workspace_id);
                assert_eq!(settled.authority_fence, 3);
                assert!(!marker.exists());
                assert!(!held.exists());
            }
            if namesake || scenario == "new-inode" {
                assert_eq!(fs::read(live.join("retained")).unwrap(), b"replacement");
            }
        }
    }
}

#[tokio::test]
async fn workspace_setup_checkpoint_loss_does_not_repeat_commands() {
    let mut fixture = RecoveryFixture::new().await;
    fixture.bootstrap().await;
    let mut request = stage_request();
    request.setup.commands = vec!["printf run >> executions; exit 7".into()];
    let directory = fixture
        .config
        .home
        .join(".cma/staging")
        .join(&request.rt_op_id);
    let checkout = directory.join("checkout").join(&request.workspace.name);
    let executions = checkout.join("executions");
    // Recovery must retain the stage while a process outside its custody is live.
    let mut bystander = tokio::process::Command::new("cat")
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    assert!(staging::prepare(&fixture.config, &request).await.is_err());
    assert_eq!(std::fs::read(&executions).unwrap(), b"run");
    std::fs::remove_file(directory.join("stage.json")).unwrap();
    let marker = directory.join("setup-started.json");
    let setup = std::fs::read(&marker).unwrap();

    fixture.restart().await;
    fixture.restore_credentials().await;
    let current = fixture.envelope(3, 1, &request);
    let cleanup = fixture.post(INITIALIZE_WORKSPACE_PATH, &current).await;
    assert_eq!(cleanup.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(std::fs::read(&executions).unwrap(), b"run");
    assert!(!directory.join("stage.json").exists());
    assert!(!directory.join("discarded.json").exists());
    assert_eq!(std::fs::read(marker).unwrap(), setup);
    drop(bystander.stdin.take());
    assert!(bystander.wait().await.unwrap().success());
}

#[cfg(not(target_os = "linux"))]
#[tokio::test]
async fn workspace_discard_requires_supported_setup_finality() {
    let fixture = RecoveryFixture::new().await;
    fixture.bootstrap().await;
    let mut request = stage_request();
    request.setup.commands = vec!["printf partial > partial.log; exit 7".into()];
    let envelope = fixture.envelope(1, 1, &request);
    failed(&fixture, &envelope, "command_writer_unconfirmed").await;
    let directory = fixture
        .config
        .home
        .join(".cma/staging")
        .join(&request.rt_op_id);
    let retained = directory.join("checkout").join(&request.workspace.name);
    assert_eq!(
        std::fs::read(retained.join("partial.log")).unwrap(),
        b"partial"
    );
    assert!(!directory.join("discarded.json").exists());
}

async fn receipt(
    fixture: &RecoveryFixture,
    envelope: &serde_json::Value,
) -> InitializeWorkspaceResponse {
    fixture
        .post(INITIALIZE_WORKSPACE_PATH, envelope)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn failed(fixture: &RecoveryFixture, envelope: &serde_json::Value, code: &str) {
    let response = fixture.post(INITIALIZE_WORKSPACE_PATH, envelope).await;
    assert!(!response.status().is_success(), "expected {code}");
    assert_eq!(
        response.json::<serde_json::Value>().await.unwrap()["code"],
        code
    );
}

#[tokio::test]
async fn preserving_recovery_fences_old_boot_delayed_prepare_and_exclusive_writer() {
    let mut fixture = RecoveryFixture::new().await;
    fixture.bootstrap().await;
    let request = stage_request();
    let old_envelope = fixture.envelope(1, 1, &request);
    fixture.restart().await;
    failed(&fixture, &old_envelope, "runtime_mutation_identity").await;
    fixture.restore_credentials().await;
    let envelope = fixture.envelope(3, 1, &request);
    let held = fixture.supervisor().removal_writer_guard().unwrap();
    failed(&fixture, &envelope, "workspace_removal_writer_busy").await;
    let mut delayed = request.clone();
    delayed.rt_op_id = "d".repeat(64);
    delayed.workspace.name = "delayed".into();
    delayed.workspace.workspace_id = "delayed-workspace".into();
    failed(
        &fixture,
        &fixture.envelope(3, 3, &delayed),
        "workspace_removal_writer_busy",
    )
    .await;
    assert!(!fixture.config.home.join("delayed").exists());
    assert!(!fixture.config.home.join(&request.workspace.name).exists());
    drop(held);
    let result = receipt(&fixture, &envelope).await;
    assert_eq!(result.receipt.rt_op_id, request.rt_op_id);
    assert_eq!(result.authority_fence, 3);
    let stale = fixture
        .post(INITIALIZE_WORKSPACE_PATH, &fixture.envelope(1, 1, &request))
        .await;
    assert_eq!(stale.status(), reqwest::StatusCode::CONFLICT);
    assert_eq!(
        stale.json::<serde_json::Value>().await.unwrap()["code"],
        "stale_fence"
    );
    assert_eq!(receipt(&fixture, &envelope).await, result);
}

#[tokio::test]
async fn preserving_recovery_requires_live_credentials_and_correct_home_generation() {
    let fixture = RecoveryFixture::new().await;
    let mut unauthorized = stage_request();
    unauthorized.rt_op_id = "d".repeat(64);
    unauthorized.workspace.workspace_id = "uncredentialed-workspace".into();
    unauthorized.workspace.name = "uncredentialed".into();
    failed(
        &fixture,
        &fixture.envelope(1, 1, &unauthorized),
        "credential_not_installed",
    )
    .await;
    assert!(!fixture.config.home.join("uncredentialed").exists());
    fixture.bootstrap().await;
    let request = stage_request();
    let stage = staging::prepare(&fixture.config, &request).await.unwrap();
    drop(stage);
    let checkout = fixture
        .config
        .home
        .join(".cma/staging")
        .join(&request.rt_op_id)
        .join("checkout")
        .join(&request.workspace.name);
    let envelope = fixture.envelope(2, 2, &request);
    for (name, value) in [
        (
            "generation",
            serde_json::json!(fixture.config.generation + 1),
        ),
        ("home_identity", serde_json::json!("d".repeat(43))),
        ("boot_id", serde_json::json!("f".repeat(32))),
    ] {
        let mut changed = envelope.clone();
        changed["provenance"]["runtime"][name] = value;
        failed(&fixture, &changed, "runtime_mutation_identity").await;
        assert_eq!(
            std::fs::read(checkout.join("setup.log")).unwrap(),
            b"setup\n"
        );
        assert!(!fixture.config.home.join(&request.workspace.name).exists());
    }
    assert_eq!(
        receipt(&fixture, &envelope).await.receipt.rt_op_id,
        request.rt_op_id
    );
}

#[tokio::test]
async fn preserving_recovery_survives_caller_disconnect_during_real_git_preparation() {
    let fixture = RecoveryFixture::new().await;
    fixture.bootstrap().await;
    let mut request = stage_request();
    request.setup.commands = vec!["printf 'once\\n' >> setup.log; sleep 1".into()];
    let envelope = fixture.envelope(2, 2, &request);
    let checkout = fixture
        .config
        .home
        .join(".cma/staging")
        .join(&request.rt_op_id)
        .join("checkout")
        .join(&request.workspace.name);
    {
        let marker = checkout.join("setup.log");
        let started = wait_for_marker(&marker, Duration::from_secs(5), |content| {
            content.starts_with("once\n").then_some(())
        });
        let response = fixture.post(INITIALIZE_WORKSPACE_PATH, &envelope);
        tokio::pin!(response);
        tokio::select! {
            () = started => {},
            response = &mut response => panic!("request completed before disconnect: {}", response.status()),
        }
    }
    let result = receipt(&fixture, &envelope).await;
    assert_eq!(result.receipt.rt_op_id, request.rt_op_id);
    let published = fixture.config.home.join(&request.workspace.name);
    assert_eq!(
        std::fs::read(published.join("setup.log")).unwrap(),
        b"once\n"
    );
    assert!(published.join(".git/info/cma-workspace-id").exists());
    assert!(!checkout.exists());
    assert_eq!(receipt(&fixture, &envelope).await, result);
}

#[tokio::test]
async fn v4_workspace_failed_initialize_cannot_certify_published_original() {
    let home = std::env::temp_dir().join(format!(
        "cma-v4-published-initialize-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir(&home).unwrap();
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
async fn v4_workspace_discard_replay_preserves_exact_successor() {
    use std::os::unix::fs::MetadataExt;
    let home = std::env::temp_dir().join(format!("cma-v4-discard-replay-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&home).unwrap();
    let config = crate::config::RuntimeConfig::for_test(home.clone());
    let mut original = stage_request();
    original.setup.commands = vec!["printf partial > partial.log; exit 7".into()];
    assert!(staging::prepare(&config, &original).await.is_err());
    staging::discard(&config, &original).unwrap();
    assert_eq!(trash::sweep_once(home.clone(), 1).await.unwrap(), 1);
    let discard = home
        .join(".cma/staging")
        .join(&original.rt_op_id)
        .join("discarded.json");
    let evidence = std::fs::read(&discard).unwrap();
    let mut successor = stage_request();
    successor.rt_op_id = "b".repeat(64);
    successor.workspace.workspace_id = "workspace-successor".into();
    staging::prepare(&config, &successor)
        .await
        .unwrap()
        .publish()
        .unwrap();
    let live = home.join(&successor.workspace.name);
    std::fs::write(live.join("successor-content"), b"retained successor").unwrap();
    let inode = live.metadata().unwrap().ino();
    staging::discard(&config, &original).unwrap();
    assert_eq!(std::fs::read(&discard).unwrap(), evidence);
    assert_eq!(live.metadata().unwrap().ino(), inode);
    assert_eq!(
        std::fs::read(live.join("successor-content")).unwrap(),
        b"retained successor"
    );
    assert_eq!(
        std::fs::read_to_string(live.join(".git/info/cma-workspace-id")).unwrap(),
        successor.workspace.workspace_id
    );
    std::fs::write(
        &discard,
        std::fs::read(
            home.join(".cma/staging")
                .join(&successor.rt_op_id)
                .join("intent.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(staging::discard(&config, &original).is_err());
    assert_eq!(live.metadata().unwrap().ino(), inode);
    assert_eq!(
        std::fs::read(live.join("successor-content")).unwrap(),
        b"retained successor"
    );
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn workspace_historical_removal_uses_the_inspected_location() {
    use std::fs;

    for relative in ["notes", ".cma/preparing/original", ".cma/removing/original"] {
        let home =
            std::env::temp_dir().join(format!("cma-workspace-history-{}", uuid::Uuid::new_v4()));
        let path = home.join(relative);
        fs::create_dir_all(path.join(".git/info")).unwrap();
        fs::write(path.join(".git/info/cma-workspace-id"), "foreign").unwrap();
        fs::write(path.join("retained"), b"exact checkout").unwrap();
        let request = cma_runtime_wire::workspace::WorkspaceRemoveRequest::new(
            "remove-operation",
            "original",
            "notes",
        );
        assert!(crate::workspace_source::remove(&home, &request).is_err());
        assert_eq!(fs::read(path.join("retained")).unwrap(), b"exact checkout");
        fs::write(path.join(".git/info/cma-workspace-id"), "original").unwrap();
        crate::workspace_source::remove(&home, &request).unwrap();
        assert!(!path.exists());
        let isolated = fs::read_dir(home.join(".trash"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::read(isolated.join("retained")).unwrap(),
            b"exact checkout"
        );
        fs::remove_dir_all(home).unwrap();
    }
}
