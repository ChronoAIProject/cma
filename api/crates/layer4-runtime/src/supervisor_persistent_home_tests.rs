use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::install::InstallIntent;
use layer3_adapter::runtime_bootstrap::{
    validate_bootstrap_receipt, validate_reopen_batch_receipt,
};
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeResponse, ControlRequest, ControlResponse,
    InitializeWorkspacePayload, InitializeWorkspaceResponse, RestoreAndReopenBatchPayload,
    RestoreAndReopenBatchResponse, RetainedDirectoryTombstone, RotateCredentialPayload,
    BOOTSTRAP_RUNTIME_PATH, INITIALIZE_WORKSPACE_PATH, RESTORE_AND_REOPEN_BATCH_PATH,
};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use layer3_adapter::{
    CredentialFrame, RuntimeCredential, RuntimeStatus, RuntimeStatusRequest, WorkspaceRequest,
    WorkspaceSource,
};

use super::indexed_tests::fixture::{
    commands, fenced_v4, receipt, retained_config, submit, test_credential, workspace_plan,
};
use super::{RuntimeConfig, Supervisor, SupervisorBoundary};

#[path = "supervisor_process_generation_tests.rs"]
mod process_generation;
#[path = "supervisor_workspace_preparation_tests.rs"]
mod workspace_preparation;
#[path = "supervisor_workspace_recovery_tests.rs"]
mod workspace_recovery;

struct Fixture {
    root: PathBuf,
    config: RuntimeConfig,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "cma-persistent-home-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let config = retained_config(&root);
        Self { root, config }
    }

    fn supervisor(&self) -> std::sync::Arc<Supervisor> {
        Supervisor::new(self.config.clone(), SupervisorBoundary::default()).unwrap()
    }

    fn marker(&self) -> PathBuf {
        self.config.state_root.join("home-binding/binding.json")
    }

    fn status(&self) -> RequestFrame {
        RequestFrame::RuntimeStatus(RuntimeStatusRequest {
            sandbox_id: self.config.sandbox_id.clone(),
            generation: self.config.generation,
            home_identity: self.config.home_identity.clone().unwrap(),
        })
    }

    async fn start(&self) -> Arc<Supervisor> {
        Supervisor::start(self.config.clone(), SupervisorBoundary::default())
            .await
            .unwrap()
    }

    fn tombstone(&self, path: PathBuf, incarnation_id: &str) -> RetainedDirectoryTombstone {
        RetainedDirectoryTombstone {
            home_identity: self.config.home_identity.clone().unwrap(),
            incarnation_id: incarnation_id.into(),
            path: path.to_str().unwrap().into(),
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

// Child fixtures still use these builders until their lifecycle scenarios move to v4.
fn credential() -> RequestFrame {
    RequestFrame::Credential(CredentialFrame {
        operation_id: "persistent-credential".into(),
        value: RuntimeCredential::new("opaque-test-credential"),
        custody_generation: Some(1),
        github_route: None,
    })
}

fn workspace() -> RequestFrame {
    RequestFrame::PrepareWorkspace(WorkspaceRequest::new(
        "workspace:workspace:prepare:v1",
        "workspace",
        "project",
        WorkspaceSource::Init,
    ))
}

fn status(response: ResponseFrame) -> RuntimeStatus {
    match response {
        ResponseFrame::RuntimeStatus(status) => status,
        other => panic!("expected runtime status: {other:?}"),
    }
}

fn failure(response: ResponseFrame) -> String {
    match response {
        ResponseFrame::Failure(failure) => failure.code,
        other => panic!("expected refusal: {other:?}"),
    }
}

fn effect_id(sequence: u64) -> String {
    format!("{sequence:064x}")
}

async fn bootstrap_home(
    supervisor: &Arc<Supervisor>,
    install_commands: Vec<String>,
) -> BootstrapRuntimeResponse {
    let mut install = commands();
    install.commands = install_commands;
    let request = fenced_v4(
        supervisor,
        1,
        1,
        None,
        BootstrapRuntimePayload {
            rt_op_id: effect_id(1),
            credential: test_credential(),
            install,
            default_workspace: workspace_plan("default-workspace", "default-project"),
        },
    );
    let response = receipt(submit(supervisor, BOOTSTRAP_RUNTIME_PATH, &request).await);
    validate_bootstrap_receipt(&request, &response).unwrap();
    response
}

async fn rotate(
    supervisor: &Arc<Supervisor>,
    fence: u64,
) -> (axum::http::StatusCode, serde_json::Value) {
    let request = ControlRequest::RotateCredential(fenced_v4(
        supervisor,
        fence,
        fence,
        None,
        RotateCredentialPayload {
            rt_op_id: effect_id(fence),
            credential: test_credential(),
        },
    ));
    submit(supervisor, "/runtime/control", &request).await
}

async fn initialize(
    supervisor: &Arc<Supervisor>,
    fence: u64,
) -> (axum::http::StatusCode, serde_json::Value) {
    let request = fenced_v4(
        supervisor,
        fence,
        fence,
        None,
        InitializeWorkspacePayload {
            rt_op_id: effect_id(fence + 100),
            workspace: workspace_plan("workspace", "project"),
            setup: commands(),
        },
    );
    submit(supervisor, INITIALIZE_WORKSPACE_PATH, &request).await
}

fn reopen_payload(
    sequence: u64,
    tombstones: Vec<RetainedDirectoryTombstone>,
) -> RestoreAndReopenBatchPayload {
    RestoreAndReopenBatchPayload {
        rt_op_id: effect_id(sequence),
        credential: test_credential(),
        pending_dir_tombstones: tombstones,
        agents: Vec::new(),
    }
}

#[tokio::test]
async fn persistent_restart_preserves_installation_and_files_but_requires_new_credentials() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    let initial = status(supervisor.dispatch(fixture.status()).await);
    assert!(!initial.installation_ready && !initial.credential_ready);

    let install = vec!["printf 'installed\n' >> install-count".into()];
    let bootstrapped = bootstrap_home(&supervisor, install.clone()).await;
    assert_eq!(bootstrap_home(&supervisor, install).await, bootstrapped);
    assert!(status(supervisor.dispatch(fixture.status()).await).credential_ready);
    std::fs::write(
        fixture.config.home.join("latest-work"),
        "after installation",
    )
    .unwrap();
    drop(supervisor);

    let restarted = fixture.start().await;
    let observed = status(restarted.dispatch(fixture.status()).await);
    assert_ne!(observed.boot_id, initial.boot_id);
    assert!(observed.installation_ready && !observed.credential_ready && !observed.restore_pending);
    assert_eq!(observed.agent_processes, 0);
    let rejected = initialize(&restarted, 1).await;
    assert_ne!(rejected.0, axum::http::StatusCode::OK);
    assert_eq!(rejected.1["code"], "credential_not_installed");

    let ControlResponse::RotateCredential(rotated) = receipt(rotate(&restarted, 2).await) else {
        panic!("expected credential rotation receipt");
    };
    assert!(rotated.receipt.installed);
    let _: InitializeWorkspaceResponse = receipt(initialize(&restarted, 2).await);
    assert_eq!(
        std::fs::read_to_string(fixture.config.home.join("install-count")).unwrap(),
        "installed\n"
    );
    assert_eq!(
        std::fs::read_to_string(fixture.config.home.join("latest-work")).unwrap(),
        "after installation"
    );
}

#[tokio::test]
async fn retained_home_reopen_replays_without_replacing_subsequent_edits() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    bootstrap_home(&supervisor, Vec::new()).await;
    std::fs::write(fixture.config.home.join("changed"), "prior user work").unwrap();
    std::fs::write(fixture.config.home.join("deleted"), "prior user work").unwrap();
    drop(supervisor);

    let restarted = fixture.start().await;
    let observed = status(restarted.dispatch(fixture.status()).await);
    assert!(observed.installation_ready && !observed.restore_pending && !observed.credential_ready);

    let payload = reopen_payload(2, Vec::new());
    let request = fenced_v4(&restarted, 2, 2, None, payload.clone());
    let original: RestoreAndReopenBatchResponse =
        receipt(submit(&restarted, RESTORE_AND_REOPEN_BATCH_PATH, &request).await);
    validate_reopen_batch_receipt(&request, &original).unwrap();
    assert_eq!(original.receipt.rt_op_id, effect_id(2));
    assert!(original.receipt.agents.is_empty());
    assert!(status(restarted.dispatch(fixture.status()).await).credential_ready);

    std::fs::write(fixture.config.home.join("changed"), "newer user work").unwrap();
    std::fs::remove_file(fixture.config.home.join("deleted")).unwrap();
    std::fs::create_dir(fixture.config.home.join("new-workspace")).unwrap();
    std::fs::write(
        fixture.config.home.join("new-workspace/new-file"),
        "new file",
    )
    .unwrap();
    for _ in 0..2 {
        let replay: RestoreAndReopenBatchResponse =
            receipt(submit(&restarted, RESTORE_AND_REOPEN_BATCH_PATH, &request).await);
        assert_eq!(replay, original);
    }
    assert_eq!(
        std::fs::read_to_string(fixture.config.home.join("changed")).unwrap(),
        "newer user work"
    );
    assert!(!fixture.config.home.join("deleted").exists());
    assert_eq!(
        std::fs::read_to_string(fixture.config.home.join("new-workspace/new-file")).unwrap(),
        "new file"
    );
    let _: InitializeWorkspaceResponse = receipt(initialize(&restarted, 1).await);
    let mut changed = payload;
    changed.pending_dir_tombstones.push(fixture.tombstone(
        fixture.config.home.join("new-workspace"),
        "retired-workspace",
    ));
    let request = fenced_v4(&restarted, 2, 2, None, changed);
    let rejected = submit(&restarted, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
    assert_eq!(rejected.1["code"], "runtime_mutation_replay_mismatch");
    assert!(fixture.config.home.join("new-workspace/new-file").is_file());
}

#[tokio::test]
async fn invalid_reopen_request_cannot_publish_credential_or_touch_foreign_files() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    bootstrap_home(&supervisor, Vec::new()).await;
    let outside = fixture.root.join("foreign-home");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("file"), b"foreign data").unwrap();
    drop(supervisor);

    let restarted = fixture.start().await;
    let before = status(restarted.dispatch(fixture.status()).await);
    assert!(before.installation_ready);
    assert!(!before.credential_ready);
    let invalid = reopen_payload(
        2,
        vec![fixture.tombstone(outside.clone(), "foreign-workspace")],
    );
    let refused = submit(
        &restarted,
        RESTORE_AND_REOPEN_BATCH_PATH,
        &fenced_v4(&restarted, 2, 2, None, invalid),
    )
    .await;
    assert_ne!(refused.0, axum::http::StatusCode::OK);
    assert!(!status(restarted.dispatch(fixture.status()).await).credential_ready);
    assert_eq!(
        std::fs::read(outside.join("file")).unwrap(),
        b"foreign data"
    );

    let valid = reopen_payload(3, Vec::new());
    let request = fenced_v4(&restarted, 3, 3, None, valid);
    let result: RestoreAndReopenBatchResponse =
        receipt(submit(&restarted, RESTORE_AND_REOPEN_BATCH_PATH, &request).await);
    validate_reopen_batch_receipt(&request, &result).unwrap();
    assert_eq!(result.receipt.rt_op_id, effect_id(3));
    let after = status(restarted.dispatch(fixture.status()).await);
    assert!(after.installation_ready && after.credential_ready);
}

#[tokio::test]
async fn observation_does_not_wait_for_operation_gate_or_recover_journals() {
    let fixture = Fixture::new();
    let supervisor = fixture.supervisor();
    let install = InstallIntent::new("interrupted-install", vec![]);
    let record = crate::install_state::InstallRecord::started(&fixture.config, &install);
    assert!(crate::install_state::write_initial(&fixture.config, &record).unwrap());
    let workspace_journal = fixture.config.state_root.join("workspace-operations");
    std::fs::create_dir_all(&workspace_journal).unwrap();
    let corrupt = workspace_journal.join(format!("{}.json", "0".repeat(64)));
    std::fs::write(&corrupt, "{broken").unwrap();
    let marker_before = std::fs::read(fixture.marker()).unwrap();
    let guard = supervisor.operation_gate.lock().await;
    let observed = status(
        tokio::time::timeout(
            Duration::from_millis(500),
            supervisor.dispatch(fixture.status()),
        )
        .await
        .unwrap(),
    );
    assert!(!observed.installation_ready);
    assert_eq!(
        crate::install_state::inspect(&fixture.config).unwrap(),
        Some(record)
    );
    assert_eq!(std::fs::read_to_string(corrupt).unwrap(), "{broken");
    assert_eq!(std::fs::read(fixture.marker()).unwrap(), marker_before);
    drop(guard);
}

#[tokio::test]
async fn missing_or_foreign_persistent_identity_refuses_credentials_and_never_rebinds() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    bootstrap_home(&supervisor, Vec::new()).await;
    let original = std::fs::read(fixture.marker()).unwrap();
    let mut foreign = fixture.config.clone();
    foreign.home_identity = Some("b".repeat(43));
    assert!(Supervisor::new(foreign, SupervisorBoundary::default()).is_err());
    assert_eq!(std::fs::read(fixture.marker()).unwrap(), original);
    let mut request = fixture.status();
    let RequestFrame::RuntimeStatus(ref mut identity) = request else {
        unreachable!()
    };
    identity.generation += 1;
    assert_eq!(
        failure(supervisor.dispatch(request).await),
        "runtime_status_identity_invalid"
    );
    std::fs::remove_file(fixture.marker()).unwrap();
    let refused = rotate(&supervisor, 2).await;
    assert_ne!(refused.0, axum::http::StatusCode::OK);
    assert_eq!(refused.1["code"], "persistent_home_invalid");
    assert!(Supervisor::new(fixture.config.clone(), SupervisorBoundary::default()).is_err());
    assert!(!fixture.marker().exists());
}

#[test]
fn missing_mounted_home_is_never_recreated_as_an_empty_directory() {
    let fixture = Fixture::new();
    std::fs::remove_dir(&fixture.config.home).unwrap();
    assert!(Supervisor::new(fixture.config.clone(), SupervisorBoundary::default()).is_err());
    assert!(!fixture.config.home.exists());
}

#[tokio::test]
async fn durable_installation_recovers_while_credential_authority_remains_boot_local() {
    let fixture = Fixture::new();
    let supervisor = fixture.supervisor();
    let install = InstallIntent::new(
        "published-install",
        vec!["printf 'installed\n' >> install-count".into()],
    );
    crate::install::run(&fixture.config, &install)
        .await
        .unwrap();
    drop(supervisor);

    let restarted = fixture.start().await;
    let before = status(restarted.dispatch(fixture.status()).await);
    assert!(before.installation_ready);
    assert!(!before.credential_ready);
    let ControlResponse::RotateCredential(result) = receipt(rotate(&restarted, 2).await) else {
        panic!("expected credential rotation receipt");
    };
    assert!(result.receipt.installed);
    let _: InitializeWorkspaceResponse = receipt(initialize(&restarted, 1).await);
    assert_eq!(
        std::fs::read_to_string(fixture.config.home.join("install-count")).unwrap(),
        "installed\n"
    );
}

#[test]
fn unpublished_partial_binding_writes_are_discarded_without_becoming_authority() {
    let fixture = Fixture::new();
    let directory = fixture.config.state_root.join("home-binding");
    std::fs::create_dir_all(&directory).unwrap();
    let stale = directory.join(format!(".home-{}.tmp", "0".repeat(32)));
    std::fs::write(&stale, "{partially written").unwrap();
    let supervisor = fixture.supervisor();
    assert!(!stale.exists());
    let binding = std::fs::read(fixture.marker()).unwrap();
    std::fs::write(&stale, "{another partial write").unwrap();
    drop(supervisor);
    let _restarted = fixture.supervisor();
    assert!(!stale.exists());
    assert_eq!(std::fs::read(fixture.marker()).unwrap(), binding);
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_or_corrupt_binding_cannot_authorize_home_use() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    let original = std::fs::read(fixture.marker()).unwrap();
    let outside = fixture.root.join("outside-binding");
    std::fs::rename(fixture.marker(), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, fixture.marker()).unwrap();
    assert!(matches!(
        supervisor.dispatch(fixture.status()).await,
        ResponseFrame::Failure(_)
    ));
    assert!(Supervisor::new(fixture.config.clone(), SupervisorBoundary::default()).is_err());
    assert_eq!(std::fs::read(outside).unwrap(), original);
    std::fs::remove_file(fixture.marker()).unwrap();
    for bytes in [b"{broken".to_vec(), vec![b' '; 4097]] {
        std::fs::write(fixture.marker(), bytes).unwrap();
        let refused = rotate(&supervisor, 2).await;
        assert_ne!(refused.0, axum::http::StatusCode::OK);
        assert_eq!(refused.1["code"], "persistent_home_invalid");
        assert!(Supervisor::new(fixture.config.clone(), SupervisorBoundary::default()).is_err());
    }
}

#[path = "supervisor_checked_file_read_tests.rs"]
mod checked_file_read;
