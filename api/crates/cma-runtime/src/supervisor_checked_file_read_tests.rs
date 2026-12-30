use super::*;

#[tokio::test]
async fn a_checked_file_read_proves_the_live_home_and_preserves_byte_bounds() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    bootstrap_home(&supervisor, Vec::new()).await;
    let rotated: cma_runtime_wire::wire::v4::ControlResponse =
        super::receipt(rotate(&supervisor, 2).await);
    assert!(matches!(
        rotated,
        cma_runtime_wire::wire::v4::ControlResponse::RotateCredential(reply)
            if reply.receipt.installed
    ));
    let initialized: cma_runtime_wire::wire::v4::InitializeWorkspaceResponse =
        super::receipt(initialize(&supervisor, 2).await);
    assert_eq!(initialized.receipt.workspace.workspace_id, "workspace");
    let ready = status(supervisor.dispatch(fixture.status()).await);
    let mut request = cma_runtime_wire::agent_filesystem::AgentFileReadRequest {
        owner_access: true,
        protected_paths: Vec::new(),
        sandbox_id: ready.sandbox_id,
        runtime_generation: ready.generation,
        boot_id: ready.boot_id,
        home_identity: Some(ready.home_identity),
        path: "preview.bin".into(),
        max_bytes: 4,
    };
    let bytes = [0, 127, 128, 255];
    std::fs::write(fixture.config.home.join(&request.path), bytes).unwrap();
    let ResponseFrame::ReadAgentFile(receipt) = supervisor
        .dispatch(RequestFrame::ReadAgentFile(request.clone()))
        .await
    else {
        panic!("ready bound Runtime must serve the checked read");
    };
    assert_eq!(receipt.content().unwrap(), bytes);
    assert_eq!(receipt.path, request.path);
    request.max_bytes = 3;
    assert_eq!(
        failure(
            supervisor
                .dispatch(RequestFrame::ReadAgentFile(request.clone()))
                .await
        ),
        "file_too_large"
    );
    request.max_bytes = 4;
    let mut escaped = request.clone();
    escaped.path = "../preview.bin".into();
    assert!(matches!(
        supervisor
            .dispatch(RequestFrame::ReadAgentFile(escaped))
            .await,
        ResponseFrame::Failure(_)
    ));
    let mut other_home = request.clone();
    other_home.home_identity = Some("b".repeat(43));
    assert_eq!(
        failure(
            supervisor
                .dispatch(RequestFrame::ReadAgentFile(other_home))
                .await
        ),
        "runtime_status_identity_invalid"
    );
    request.boot_id = "f".repeat(32);
    assert_eq!(
        failure(
            supervisor
                .dispatch(RequestFrame::ReadAgentFile(request))
                .await
        ),
        "filesystem_identity"
    );
}

#[tokio::test]
async fn published_files_obey_writer_custody_and_lifecycle_exclusion() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    let listing = || {
        RequestFrame::ListAgentFiles(cma_runtime_wire::agent_filesystem::AgentFileListRequest {
            owner_access: true,
            protected_paths: Vec::new(),
            sandbox_id: fixture.config.sandbox_id.clone(),
            runtime_generation: fixture.config.generation,
            boot_id: supervisor.boot_id().into(),
            path: String::new(),
        })
    };
    assert_eq!(
        failure(supervisor.dispatch(listing()).await),
        "credential_not_installed"
    );
    bootstrap_home(&supervisor, Vec::new()).await;
    let marker = "published.txt";
    std::fs::write(fixture.config.home.join(marker), b"published").unwrap();
    let read = || {
        RequestFrame::ReadAgentFile(cma_runtime_wire::agent_filesystem::AgentFileReadRequest {
            owner_access: true,
            protected_paths: Vec::new(),
            sandbox_id: fixture.config.sandbox_id.clone(),
            runtime_generation: fixture.config.generation,
            boot_id: supervisor.boot_id().into(),
            home_identity: fixture.config.home_identity.clone(),
            path: marker.into(),
            max_bytes: 9,
        })
    };
    let exclusive = supervisor.operation_gate.write().await;
    let both =
        || async { tokio::join!(supervisor.dispatch(listing()), supervisor.dispatch(read())) };
    {
        let waiting = both();
        tokio::pin!(waiting);
        assert!(futures_util::poll!(&mut waiting).is_pending());
    }
    drop(exclusive);
    let shared = supervisor.operation_gate.read().await;
    let (list, read_back) = tokio::time::timeout(Duration::from_secs(2), both())
        .await
        .expect("published Files reads can complete alongside a shared slot operation");
    assert!(
        matches!(list, ResponseFrame::ListAgentFiles(r) if r.entries.iter().any(|e| e.name == marker))
    );
    assert!(
        matches!(read_back, ResponseFrame::ReadAgentFile(r) if r.content().unwrap() == b"published")
    );
    let mut custody_read = read();
    if let RequestFrame::ReadAgentFile(r) = &mut custody_read {
        r.path = ".cma/private".into();
    }
    {
        let private_read = supervisor.dispatch(custody_read);
        tokio::pin!(private_read);
        assert!(futures_util::poll!(&mut private_read).is_pending());
    }
    drop(shared);
    let replacement =
        crate::workspace_removal_writer::claim(&fixture.config, "replacement").unwrap();
    assert_eq!(
        failure(supervisor.dispatch(listing()).await),
        "workspace_removal_writer_busy"
    );
    crate::workspace_removal_writer::publish_claim(&fixture.config, "replacement").unwrap();
    drop(replacement);
    assert_eq!(
        failure(supervisor.dispatch(read()).await),
        "workspace_removal_writer_stale"
    );
}
