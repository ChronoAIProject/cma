#[cfg(target_os = "linux")]
use std::fs;
use std::os::unix::fs::MetadataExt;

#[cfg(target_os = "linux")]
use layer3_adapter::wire::v4::{
    InitializeWorkspaceFailureResponse, InitializeWorkspaceReceipt,
    INITIALIZE_WORKSPACE_DISCARDED_STATUS,
};
use layer3_adapter::wire::v4::{InitializeWorkspaceResponse, INITIALIZE_WORKSPACE_PATH};

#[cfg(target_os = "linux")]
use crate::failure::RuntimeError;
#[cfg(target_os = "linux")]
use crate::mutation_ledger::{Descendants, Mutation, MutationLifetime, MutationScope};
#[cfg(target_os = "linux")]
use crate::supervisor::mutation_fingerprint;
#[cfg(target_os = "linux")]
use crate::supervisor::Supervisor;
#[cfg(target_os = "linux")]
use crate::workspace_source::trash;
use crate::workspace_source::{
    staging,
    tests::{stage_request, RecoveryFixture},
};

#[tokio::test]
async fn workspace_prepare_recovery_over_http_preserves_original_and_fences_stale_boots() {
    let mut fixture = RecoveryFixture::new().await;
    fixture.bootstrap().await;
    let request = stage_request();
    let stage = staging::prepare(&fixture.config, &request).await.unwrap();
    let directory = fixture
        .config
        .home
        .join(".cma/staging")
        .join(&request.rt_op_id);
    let checkout = directory.join("checkout").join(&request.workspace.name);
    let intent = std::fs::read(directory.join("intent.json")).unwrap();
    std::fs::write(checkout.join("retained-work"), b"original checkout bytes").unwrap();
    let original_inode = checkout.metadata().unwrap().ino();
    drop(stage);
    let old_request = fixture.envelope(1, 1, &request);
    let overlap = crate::supervisor::Supervisor::start(
        fixture.config.clone(),
        crate::writer_fence::SupervisorBoundary::default(),
    )
    .await;
    let overlap = overlap
        .err()
        .expect("overlapping supervisor acquired the retained home");
    assert_eq!(overlap.code, "mutation_ledger_writer_held");
    let held = fixture.supervisor().removal_writer_guard().unwrap();
    let original_listener = fixture.post(INITIALIZE_WORKSPACE_PATH, &old_request).await;
    assert_eq!(
        original_listener.status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        original_listener.json::<serde_json::Value>().await.unwrap()["code"],
        "workspace_removal_writer_busy"
    );
    assert_eq!(checkout.metadata().unwrap().ino(), original_inode);
    drop(held);
    fixture.restart().await;
    let stale = fixture.post(INITIALIZE_WORKSPACE_PATH, &old_request).await;
    assert_eq!(stale.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(
        stale.json::<serde_json::Value>().await.unwrap()["code"],
        "runtime_mutation_identity"
    );
    assert_eq!(checkout.metadata().unwrap().ino(), original_inode);
    assert_eq!(
        std::fs::read(directory.join("intent.json")).unwrap(),
        intent
    );
    fixture.restore_credentials().await;
    let current_request = fixture.envelope(3, 1, &request);
    assert_ne!(
        old_request["provenance"]["runtime"]["boot_id"],
        current_request["provenance"]["runtime"]["boot_id"]
    );
    let response: InitializeWorkspaceResponse = fixture
        .post(INITIALIZE_WORKSPACE_PATH, &current_request)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response.authority_fence, 3);
    assert_eq!(response.receipt.rt_op_id, request.rt_op_id);
    assert_eq!(
        response.receipt.workspace.workspace_id,
        request.workspace.workspace_id
    );
    assert_eq!(response.receipt.workspace.name, request.workspace.name);
    let published = fixture.config.home.join(&request.workspace.name);
    assert_eq!(published.metadata().unwrap().ino(), original_inode);
    assert_eq!(
        std::fs::read(published.join("retained-work")).unwrap(),
        b"original checkout bytes"
    );
    assert_eq!(
        std::fs::read(published.join("setup.log")).unwrap(),
        b"setup\n"
    );
    assert_eq!(
        std::fs::read_to_string(published.join(".git/info/cma-workspace-id")).unwrap(),
        request.workspace.workspace_id
    );
    assert!(!checkout.exists());
    assert_eq!(
        std::fs::read(directory.join("intent.json")).unwrap(),
        intent
    );
    let replay: InitializeWorkspaceResponse = fixture
        .post(INITIALIZE_WORKSPACE_PATH, &current_request)
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(replay, response);
    assert_eq!(published.metadata().unwrap().ino(), original_inode);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn workspace_discard_recovery_over_http_after_move_and_sweep() {
    for window in [
        "pending",
        "held",
        "wrong-held",
        "file-held",
        "moved",
        "swept",
    ] {
        let (mut fixture, _paused_sweeper) = recovery_with_paused_sweep().await;

        let mut request = stage_request();
        request.setup.commands = vec!["printf partial > partial.log; exit 7".into()];
        let mutation = Mutation {
            scope: MutationScope::Workspace {
                workspace: request.workspace.workspace_id.clone(),
            },
            action: "initialize_workspace",
            rt_op_id: request.rt_op_id.clone(),
            originating_fence: 1,
            fingerprint: mutation_fingerprint(&request).unwrap(),
            descendants: Descendants::ActivateOnSuccess,
            lifetime: MutationLifetime::Home,
            historical_workspace: Some(request.workspace.name.clone()),
            historical_worktree: None,
        };
        let home = &fixture.config.home;
        let directory = home.join(".cma/staging").join(&request.rt_op_id);
        let checkout = directory.join("checkout").join(&request.workspace.name);
        let marker = directory.join("discarded.json");
        let pending = directory.join("test-pending.json");
        let (saved_marker, pending_copy) = (marker.clone(), pending.clone());
        Supervisor::set_workspace_discard_hook(&checkout, move || {
            fs::copy(saved_marker, pending_copy).unwrap();
        });
        // Run the real fenced effect and leave its admission Started.
        let interrupted = fixture
            .supervisor()
            .dispatch_mutation::<_, InitializeWorkspaceReceipt>(
                1,
                mutation,
                request.clone(),
                None,
                |supervisor, permit, started, payload| {
                    Box::pin(async move {
                        assert!(!started);
                        let error = supervisor
                            .initialize_workspace_effect(permit, started, payload)
                            .await
                            .unwrap_err();
                        assert_eq!(error.code, "workspace_initialize_discarded");
                        Err(RuntimeError::unavailable(
                            "fixture_interrupted",
                            "restart before ledger settlement",
                        ))
                    })
                },
            )
            .await
            .unwrap_err();
        assert_eq!(interrupted.code, "fixture_interrupted");

        let discard = fs::read(&marker).unwrap();
        let pending = fs::read(&pending).unwrap();
        assert!(!checkout.exists());
        let trash = home.join(".trash");
        let isolated = fs::read_dir(&trash)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let saved = directory.join("saved-checkout");
        match window {
            "swept" => assert_eq!(trash::sweep_once(home.clone(), 1).await.unwrap(), 1),
            "pending" => {
                fs::rename(&isolated, &saved).unwrap();
                fs::remove_file(directory.join("stage.json")).unwrap();
                fs::write(&marker, &pending).unwrap();
            }
            "held" | "wrong-held" | "file-held" => {
                let name = isolated.file_name().unwrap().to_str().unwrap();
                let held = trash.join(format!(".{name}"));
                if window == "wrong-held" {
                    fs::rename(&isolated, &saved).unwrap();
                    fs::create_dir(&held).unwrap();
                    fs::write(held.join("partial.log"), b"foreign").unwrap();
                } else if window == "file-held" {
                    fs::rename(&isolated, &saved).unwrap();
                    fs::write(&held, b"foreign").unwrap();
                } else {
                    fs::rename(&isolated, held).unwrap();
                }
                fs::remove_file(directory.join("stage.json")).unwrap();
                fs::write(&marker, &pending).unwrap();
                assert_eq!(trash::sweep_once(home.clone(), 1).await.unwrap(), 0);
            }
            _ => {}
        }
        let mut successor = stage_request();
        successor.rt_op_id = "d".repeat(64);
        successor.workspace.workspace_id = "workspace-successor".into();
        staging::prepare(&fixture.config, &successor)
            .await
            .unwrap()
            .publish()
            .unwrap();
        let live = home.join(&request.workspace.name);
        let inode = live.metadata().unwrap().ino();
        fs::write(live.join("successor-content"), b"retained").unwrap();

        fixture.restart().await;
        fixture.restore_credentials().await;
        let current = fixture.envelope(3, 1, &request);

        if window == "pending" {
            assert_retryable_cleanup(&fixture, &current).await;
            assert_eq!(fs::read(&marker).unwrap(), pending);
            assert_eq!(fs::read(saved.join("partial.log")).unwrap(), b"partial");
            fs::create_dir_all(checkout.join(".git/info")).unwrap();
            fs::write(
                checkout.join(".git/info/cma-workspace-id"),
                &request.workspace.workspace_id,
            )
            .unwrap();
            fs::write(checkout.join("partial.log"), b"replacement").unwrap();
            assert_retryable_cleanup(&fixture, &current).await;
            assert_eq!(fs::read(&marker).unwrap(), pending);
            assert_eq!(
                fs::read(checkout.join("partial.log")).unwrap(),
                b"replacement"
            );
            fs::rename(&checkout, directory.join("retained-replacement")).unwrap();
            fs::rename(&saved, &checkout).unwrap();
        } else if matches!(window, "wrong-held" | "file-held") {
            assert_retryable_cleanup(&fixture, &current).await;
            assert_eq!(fs::read(&marker).unwrap(), pending);
            assert!(!checkout.exists());
            let held = fs::read_dir(&trash)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            let retained = if held.is_dir() {
                held.join("partial.log")
            } else {
                held.clone()
            };
            assert_eq!(fs::read(retained).unwrap(), b"foreign");
            fs::rename(held, directory.join("retained-foreign")).unwrap();
            fs::rename(&saved, &checkout).unwrap();
        } else if window == "swept" {
            for (path, bad_record) in [
                (directory.join("intent.json"), Some(b"malformed".as_slice())),
                (directory.join("intent.json"), None),
                (directory.join("stage.json"), Some(b"{}".as_slice())),
            ] {
                let original = fs::read(&path).unwrap();
                if let Some(bad_record) = bad_record {
                    fs::write(&path, bad_record).unwrap();
                } else {
                    fs::remove_file(&path).unwrap();
                }
                assert_retryable_cleanup(&fixture, &current).await;
                assert_eq!(fs::read(&marker).unwrap(), discard);
                fs::write(&path, original).unwrap();
            }
            fs::remove_file(&marker).unwrap();
            assert_retryable_cleanup(&fixture, &current).await;
            let legacy = fs::read(directory.join("intent.json")).unwrap();
            fs::write(&marker, &legacy).unwrap();
            assert_retryable_cleanup(&fixture, &current).await;
            assert_eq!(fs::read(&marker).unwrap(), legacy);
            fs::write(&marker, b"malformed").unwrap();
            assert_retryable_cleanup(&fixture, &current).await;
            fs::write(&marker, &discard).unwrap();
        } else if window == "moved" {
            fs::copy(directory.join("intent.json"), &marker).unwrap();
        }
        for _ in 0..2 {
            let response = fixture.post(INITIALIZE_WORKSPACE_PATH, &current).await;
            assert_eq!(response.status(), INITIALIZE_WORKSPACE_DISCARDED_STATUS);
            let InitializeWorkspaceFailureResponse::Discarded(evidence) = response
                .json::<InitializeWorkspaceFailureResponse>()
                .await
                .unwrap();
            assert_eq!(evidence.rt_op_id, request.rt_op_id);
            assert_eq!(evidence.workspace_id, request.workspace.workspace_id);
            assert_eq!(evidence.name, request.workspace.name);
            assert_eq!(evidence.authority_fence, 3);
            assert!(evidence.reason.contains("workspace_setup_indeterminate"));
        }
        assert!(!checkout.exists());
        assert_eq!(fs::read(&marker).unwrap(), discard);
        assert_eq!(
            fs::read_dir(trash).unwrap().count(),
            usize::from(window != "swept")
        );
        assert_eq!(live.metadata().unwrap().ino(), inode);
        assert_eq!(
            fs::read(live.join("successor-content")).unwrap(),
            b"retained"
        );
    }
}

#[cfg(target_os = "linux")]
async fn assert_retryable_cleanup(fixture: &RecoveryFixture, request: &serde_json::Value) {
    let response = fixture.post(INITIALIZE_WORKSPACE_PATH, request).await;
    assert_eq!(
        response.status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        response.text().await.unwrap()
    );
}

#[cfg(target_os = "linux")]
async fn recovery_with_paused_sweep() -> (RecoveryFixture, impl Drop) {
    let mut fixture = RecoveryFixture::unstarted();
    let paused = Supervisor::pause_workspace_sweep_for_test(&fixture.config.home);
    fixture.restart().await;
    fixture.bootstrap().await;
    (fixture, paused)
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn workspace_discard_over_http_requires_exact_staged_checkout() {
    #[derive(Clone, Copy, Debug)]
    enum Checkout {
        MissingIdentity,
        ForeignIdentity,
        MatchingIdentity,
        ReplacedAfterVerification,
    }
    use Checkout::*;

    for case in [
        MissingIdentity,
        ForeignIdentity,
        MatchingIdentity,
        ReplacedAfterVerification,
    ] {
        let (fixture, _paused_sweeper) = recovery_with_paused_sweep().await;
        let config = &fixture.config;
        let mut request = stage_request();
        request.setup.commands = vec!["printf retained > retained-file; exit 7".into()];
        let rejected = staging::prepare_with(config, &request, |cwd| {
            let request = &request;
            async move {
                crate::command::run_workspace_setup(config, &request.rt_op_id, &cwd, &request.setup)
                    .await
            }
        })
        .await
        .err()
        .expect("the fixture setup command failed");
        assert_eq!(rejected.code, "command_failed");

        let directory = config.home.join(".cma/staging").join(&request.rt_op_id);
        let checkpoint = directory.join("stage.json");
        let discard = directory.join("discarded.json");
        let intent = directory.join("intent.json");
        let intent_bytes = fs::read(&intent).unwrap();
        let checkout = directory.join("checkout").join(&request.workspace.name);
        let lineage = checkout.join(".git/info/cma-workspace-id");
        let inode = checkout.metadata().unwrap().ino();
        let saved = directory.join("original-checkout");
        if !matches!(case, ReplacedAfterVerification) {
            fs::remove_file(&checkpoint).unwrap();
        }
        match case {
            MissingIdentity => {
                fs::rename(checkout.join(".git"), checkout.join("saved-git")).unwrap()
            }
            ForeignIdentity => fs::write(&lineage, "workspace-foreign").unwrap(),
            MatchingIdentity => fs::remove_file(checkout.join(".git/refs/heads/main")).unwrap(),
            ReplacedAfterVerification => {
                let replacement = directory.join("replacement");
                fs::create_dir_all(replacement.join(".git/info")).unwrap();
                fs::write(
                    replacement.join(".git/info/cma-workspace-id"),
                    &request.workspace.workspace_id,
                )
                .unwrap();
                fs::write(replacement.join("retained-file"), b"replacement").unwrap();
                let moved_checkout = checkout.clone();
                let saved = saved.clone();
                Supervisor::set_workspace_discard_hook(&checkout, move || {
                    fs::rename(&moved_checkout, saved).unwrap();
                    fs::rename(replacement, moved_checkout).unwrap();
                });
            }
        }

        let response = fixture
            .post(INITIALIZE_WORKSPACE_PATH, &fixture.envelope(1, 1, &request))
            .await;
        assert_eq!(fs::read(&intent).unwrap(), intent_bytes, "{case:?}");
        assert!(
            !config.home.join(&request.workspace.name).exists(),
            "{case:?}"
        );
        let trash = config.home.join(".trash");
        if matches!(case, MatchingIdentity) {
            assert_eq!(response.status(), INITIALIZE_WORKSPACE_DISCARDED_STATUS);
            let proof: serde_json::Value =
                serde_json::from_slice(&fs::read(&discard).unwrap()).unwrap();
            assert_eq!(
                proof["intent"],
                serde_json::from_slice::<serde_json::Value>(&intent_bytes).unwrap()
            );
            assert_eq!(proof["checkout"]["state"], "Isolated");
            assert!(!checkout.exists());
            let mut entries = fs::read_dir(&trash).unwrap();
            let entry = entries.next().unwrap().unwrap().path();
            assert!(entries.next().is_none());
            assert_eq!(entry.metadata().unwrap().ino(), inode);
            assert_eq!(fs::read(entry.join("retained-file")).unwrap(), b"retained");
            continue;
        }

        assert_eq!(
            response.status(),
            reqwest::StatusCode::SERVICE_UNAVAILABLE,
            "{case:?}"
        );
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap()["code"],
            "workspace_cleanup_unconfirmed",
            "{case:?}"
        );
        if matches!(case, ReplacedAfterVerification) {
            let proof: serde_json::Value =
                serde_json::from_slice(&fs::read(&discard).unwrap()).unwrap();
            assert_eq!(proof["checkout"]["state"], "Pending");
            assert_eq!(proof["checkout"]["identity"][1], inode);
        } else {
            assert!(!discard.exists(), "{case:?}");
        }
        if matches!(case, ReplacedAfterVerification) {
            assert_eq!(saved.metadata().unwrap().ino(), inode);
            assert!(!checkout.exists());
            assert_eq!(fs::read(saved.join("retained-file")).unwrap(), b"retained");
            let held = fs::read_dir(&trash)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert_ne!(held.metadata().unwrap().ino(), inode);
            assert_eq!(
                fs::read(held.join("retained-file")).unwrap(),
                b"replacement"
            );
            assert!(checkpoint.is_file());
        } else {
            assert_eq!(checkout.metadata().unwrap().ino(), inode);
            assert_eq!(
                fs::read(checkout.join("retained-file")).unwrap(),
                b"retained"
            );
            assert!(!checkpoint.exists());
            assert!(!trash.exists() || fs::read_dir(trash).unwrap().next().is_none());
        }
    }
}
