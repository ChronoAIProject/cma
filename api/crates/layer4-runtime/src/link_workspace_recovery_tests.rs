use std::fs::{self, OpenOptions};
use std::os::unix::fs::MetadataExt;

use layer3_adapter::wire::v4::{
    InitializeWorkspaceFailureResponse, InitializeWorkspaceReceipt, InitializeWorkspaceResponse,
    INITIALIZE_WORKSPACE_DISCARDED_STATUS, INITIALIZE_WORKSPACE_PATH,
};

use crate::failure::RuntimeError;
use crate::mutation_ledger::{Descendants, Mutation, MutationLifetime, MutationScope};
use crate::supervisor::mutation_fingerprint;
use crate::workspace_source::{
    staging,
    tests::{stage_request, RecoveryFixture},
    trash,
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
    assert_eq!(
        std::fs::read(directory.join("intent.json")).unwrap(),
        intent
    );
}

#[tokio::test]
async fn workspace_discard_recovery_over_http_after_move_and_sweep() {
    for sweep_before_restart in [false, true] {
        let mut fixture = RecoveryFixture::unstarted();
        let sweeper_lock = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(
                fixture
                    .config
                    .state_root
                    .join("workspace-trash-sweeper.lock"),
            )
            .unwrap();
        sweeper_lock.try_lock().unwrap();
        fixture.restart().await;
        fixture.bootstrap().await;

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

        let home = &fixture.config.home;
        let directory = home.join(".cma/staging").join(&request.rt_op_id);
        let checkout = directory.join("checkout").join(&request.workspace.name);
        let marker = directory.join("discarded.json");
        let discard = fs::read(&marker).unwrap();
        assert!(!checkout.exists());
        assert_eq!(fs::read_dir(home.join(".trash")).unwrap().count(), 1);
        if sweep_before_restart {
            assert_eq!(trash::sweep_once(home.clone(), 1).await.unwrap(), 1);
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
        let trash = home.join(".trash");

        fixture.restart().await;
        fixture.restore_credentials().await;
        let current = fixture.envelope(3, 1, &request);

        fs::remove_file(&marker).unwrap();
        assert!(
            staging::discard(&fixture.config, &request)
                .unwrap_err()
                .retryable
        );
        let missing = fixture.post(INITIALIZE_WORKSPACE_PATH, &current).await;
        assert_eq!(missing.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert!(!marker.exists());
        let foreign_intent = fixture
            .config
            .home
            .join(".cma/staging")
            .join(&successor.rt_op_id)
            .join("intent.json");
        let conflict = fs::read(foreign_intent).unwrap();
        fs::write(&marker, &conflict).unwrap();
        assert!(
            staging::discard(&fixture.config, &request)
                .unwrap_err()
                .retryable
        );
        let conflicting = fixture.post(INITIALIZE_WORKSPACE_PATH, &current).await;
        assert_eq!(
            conflicting.status(),
            reqwest::StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(fs::read(&marker).unwrap(), conflict);

        fs::write(&marker, &discard).unwrap();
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
            usize::from(!sweep_before_restart)
        );
        assert_eq!(live.metadata().unwrap().ino(), inode);
        assert_eq!(
            fs::read(live.join("successor-content")).unwrap(),
            b"retained"
        );
    }
}
