use crate::workspace_source::{
    staging,
    tests::{stage_request, RecoveryFixture},
};
use layer3_adapter::wire::v4::{InitializeWorkspaceResponse, INITIALIZE_WORKSPACE_PATH};
use std::os::unix::fs::MetadataExt;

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
