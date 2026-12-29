use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use cma_runtime_wire::runtime_bootstrap::{
    validate_bootstrap_receipt_for_home, validate_reopen_batch_receipt,
};
use cma_runtime_wire::wire::v4::*;
use cma_runtime_wire::wire::FencedRequest;
use cma_runtime_wire::workspace::WorkspaceSource;
use serde::Serialize;
use tower::ServiceExt as _;

// These are serialized supervisor_operation_key outputs for the synthetic
// sandbox's test-create and test-revive operations at their originating fences.
const BOOTSTRAP_ID: &str = "c1a95682040d6b1579ae75aab4ea99f22255d7c622b6884d69ce8c6eed7017ca";
const RESTORE_ID: &str = "a8a22af2b9b47dabb7121f3506f0c8bf1afb0a2a4538cf1f350f30d60250bb81";
const FIXTURE_TOKEN: &str = "1111111111111111111111111111111111111111111111111111111111111111";

struct RuntimeFixture {
    root: PathBuf,
    config: RuntimeConfig,
}

impl RuntimeFixture {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("a6-runtime-{}", uuid::Uuid::new_v4()));
        let sandbox_home = root.join("home");
        let transfer = root.join("transfer");
        std::fs::create_dir_all(&sandbox_home).unwrap();
        std::fs::create_dir(&transfer).unwrap();
        let config = RuntimeConfig::from_values(BTreeMap::from([
            ("CHRONO_SANDBOX_ID".into(), "sandbox-test".into()),
            ("CHRONO_RUNTIME_BIND".into(), "127.0.0.1:0".into()),
            (
                "CHRONO_RUNTIME_HOME".into(),
                sandbox_home.to_str().unwrap().into(),
            ),
            (
                "CHRONO_RUNTIME_STATE_ROOT".into(),
                root.join("state").to_str().unwrap().into(),
            ),
            ("CHRONO_RUNTIME_HOME_IDENTITY".into(), "a".repeat(43)),
            ("TMPDIR".into(), transfer.to_str().unwrap().into()),
        ]))
        .unwrap();
        Self { root, config }
    }

    async fn start(&self) -> (Router, RuntimeIdentity) {
        let supervisor =
            crate::supervisor::Supervisor::restart_after_writer_release(&self.config).await;
        let identity = RuntimeIdentity {
            sandbox_id: self.config.sandbox_id.clone(),
            generation: self.config.generation,
            home_identity: self.config.home_identity.clone().unwrap(),
            boot_id: supervisor.boot_id().into(),
        };
        let auth = crate::control_auth::ControlAuth::from_token(FIXTURE_TOKEN.into()).unwrap();
        (crate::runtime_router(supervisor, Some(auth)), identity)
    }

    fn effects(&self) -> String {
        std::fs::read_to_string(self.config.home.join("install-count")).unwrap()
    }
}

impl Drop for RuntimeFixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

fn credential() -> CredentialPlan {
    CredentialPlan {
        value: "fixture-only".into(),
        custody_generation: Some(1),
        github_route: None,
    }
}

fn provenance(runtime: RuntimeIdentity, originating_fence: u64) -> MutationProvenance {
    MutationProvenance {
        originating_fence,
        runtime,
        workspace_id: None,
    }
}

fn bootstrap(runtime: RuntimeIdentity) -> BootstrapRuntimeRequest {
    FencedRequest::new_v4(
        1,
        BootstrapRuntimePayload {
            rt_op_id: BOOTSTRAP_ID.into(),
            credential: credential(),
            install: CommandPlan {
                commands: vec![r#"printf '%s\n' installed >> "$HOME/install-count""#.into()],
                timeout_seconds: 5,
                total_timeout_seconds: 10,
                output_limit_bytes: 1024,
            },
            default_workspace: WorkspacePlan {
                workspace_id: "workspace-test".into(),
                name: "default-project".into(),
                source: WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
        },
        provenance(runtime, 1),
    )
}

fn restore(runtime: RuntimeIdentity) -> RestoreAndReopenBatchRequest {
    FencedRequest::new_v4(
        2,
        RestoreAndReopenBatchPayload {
            rt_op_id: RESTORE_ID.into(),
            credential: credential(),
            pending_dir_tombstones: Vec::new(),
            agents: Vec::new(),
        },
        provenance(runtime, 2),
    )
}

async fn post(router: &Router, path: &str, payload: &impl Serialize) -> axum::response::Response {
    router
        .clone()
        .oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .header("x-cma-runtime-token", FIXTURE_TOKEN)
                .body(Body::from(serde_json::to_vec(payload).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn body(response: axum::response::Response) -> axum::body::Bytes {
    to_bytes(response.into_body(), 64 * 1024).await.unwrap()
}

#[test]
fn retired_startup_settings_refuse_every_explicit_value() {
    let base = BTreeMap::from([("CHRONO_SANDBOX_ID".into(), "sandbox-test".into())]);
    let config = RuntimeConfig::from_values(base.clone()).unwrap();
    for key in [
        "CHRONO_RUNTIME_CAPACITY_RECOVERY_ENABLED",
        "CHRONO_RUNTIME_AGENT_PROCESS_RESTART_ENABLED",
        "CHRONO_RUNTIME_LEGACY_JOURNAL_RECOVERY_ENABLED",
    ] {
        assert!(!config.install_env.contains_key(key));
        for value in ["0", "false", "1", "true", "", "TRUE", "yes", " true", "2"] {
            let mut env = base.clone();
            env.insert(key.into(), value.into());
            assert_eq!(
                RuntimeConfig::from_values(env).unwrap_err(),
                format!("{key} is unsupported by runtime contract 4")
            );
        }
    }
}

#[tokio::test]
async fn v4_a6_contract_consumes_exact_ws0_types() {
    crate::require_serving_contract(cma_runtime_wire::runtime_versions::RUNTIME_CONTRACT_VERSION)
        .unwrap();
    let fixture = RuntimeFixture::new();
    let (router, identity) = fixture.start().await;
    let request: BootstrapRuntimeRequest = bootstrap(identity.clone());
    let response = post(&router, BOOTSTRAP_RUNTIME_PATH, &request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let receipt: BootstrapRuntimeResponse = serde_json::from_slice(&body(response).await).unwrap();
    validate_bootstrap_receipt_for_home(&request, &receipt, &fixture.config.home).unwrap();
    assert_eq!(receipt.authority_fence, request.authority_fence);
    assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
    assert_eq!(
        receipt.receipt.default_workspace.workspace_id,
        "workspace-test"
    );
    assert!(fixture.config.home.join("default-project").is_dir());
    assert_eq!(fixture.effects(), "installed\n");

    let request: RestoreAndReopenBatchRequest = restore(identity);
    let response = post(&router, RESTORE_AND_REOPEN_BATCH_PATH, &request).await;
    assert_eq!(response.status(), StatusCode::OK);
    let receipt: RestoreAndReopenBatchResponse =
        serde_json::from_slice(&body(response).await).unwrap();
    validate_reopen_batch_receipt(&request, &receipt).unwrap();
    assert_eq!(receipt.authority_fence, request.authority_fence);
    assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
    assert!(receipt.receipt.agents.is_empty());
}

#[tokio::test]
async fn v4_a6_replay_checks_fence_before_effect() {
    let fixture = RuntimeFixture::new();
    let (router, initial_identity) = fixture.start().await;
    let request = bootstrap(initial_identity.clone());
    let initial = post(&router, BOOTSTRAP_RUNTIME_PATH, &request).await;
    assert_eq!(initial.status(), StatusCode::OK);
    let initial: BootstrapRuntimeResponse = serde_json::from_slice(&body(initial).await).unwrap();
    assert_eq!(fixture.effects(), "installed\n");

    let retry = post(&router, BOOTSTRAP_RUNTIME_PATH, &request).await;
    assert_eq!(retry.status(), StatusCode::OK);
    let retry: BootstrapRuntimeResponse = serde_json::from_slice(&body(retry).await).unwrap();
    assert_eq!(retry, initial);
    drop(router);

    let (router, new_identity) = fixture.start().await;
    assert_ne!(new_identity.boot_id, initial_identity.boot_id);
    assert_eq!(new_identity.home_identity, initial_identity.home_identity);
    let mut takeover = request;
    takeover.authority_fence = 2;
    let obsolete_boot = post(&router, BOOTSTRAP_RUNTIME_PATH, &takeover).await;
    assert_eq!(obsolete_boot.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body(obsolete_boot).await).unwrap()["code"],
        "runtime_mutation_identity"
    );

    // A verified receiver and a newer owner may replay the original effect.
    // Only the boot binding and current authority change.
    takeover.provenance.as_mut().unwrap().runtime = new_identity;
    let replay = post(&router, BOOTSTRAP_RUNTIME_PATH, &takeover).await;
    assert_eq!(replay.status(), StatusCode::OK);
    let replay: BootstrapRuntimeResponse = serde_json::from_slice(&body(replay).await).unwrap();
    validate_bootstrap_receipt_for_home(&takeover, &replay, &fixture.config.home).unwrap();
    assert_eq!(replay.authority_fence, 2);
    assert_eq!(replay.receipt, initial.receipt);

    takeover.authority_fence = 1;
    let stale = post(&router, BOOTSTRAP_RUNTIME_PATH, &takeover).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_slice::<MutationRefusal>(&body(stale).await).unwrap(),
        MutationRefusal::StaleFence { current_fence: 2 }
    );
    assert_eq!(fixture.effects(), "installed\n");
}

#[tokio::test]
async fn v4_a6_replays_bootstrap_after_http_cancellation() {
    let fixture = RuntimeFixture::new();
    let (router, identity) = fixture.start().await;
    let mut request = bootstrap(identity);
    request.request.install.commands[0]
        .push_str(r#"; while [ ! -f "$HOME/install-release" ]; do sleep 0.05; done"#);
    let first = tokio::spawn({
        let router = router.clone();
        let request = request.clone();
        async move { post(&router, BOOTSTRAP_RUNTIME_PATH, &request).await }
    });
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !fixture.config.home.join("install-count").is_file() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the runtime started the install before the caller disconnected");
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    std::fs::write(fixture.config.home.join("install-release"), []).unwrap();
    let replay = post(&router, BOOTSTRAP_RUNTIME_PATH, &request).await;
    assert_eq!(replay.status(), StatusCode::OK);
    let receipt: BootstrapRuntimeResponse = serde_json::from_slice(&body(replay).await).unwrap();
    validate_bootstrap_receipt_for_home(&request, &receipt, &fixture.config.home).unwrap();
    assert_eq!(receipt.authority_fence, request.authority_fence);
    assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
    assert!(fixture.config.home.join("default-project").is_dir());
    assert_eq!(fixture.effects(), "installed\n");
}

#[tokio::test]
async fn v4_a6_legacy_path_is_absent() {
    for version in ["", "3", "04", "5"] {
        let error = crate::require_serving_contract(version).unwrap_err();
        assert_eq!(error.code, "runtime_contract_unsupported");
        assert!(!error.retryable);
    }

    let fixture = RuntimeFixture::new();
    let (router, _) = fixture.start().await;
    let retired = post(
        &router,
        "/runtime/control",
        &serde_json::json!({"t": "bootstrap_restore"}),
    )
    .await;
    assert_eq!(retired.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body(retired).await).unwrap()["code"],
        "unknown_frame"
    );
    assert!(!fixture.config.home.join("default-project").exists());
    assert!(!fixture.config.home.join("install-count").exists());
}

#[tokio::test]
async fn v4_removed_checkpoint_routes_are_404_and_no_writer_hold_remains() {
    let fixture = RuntimeFixture::new();
    let (router, identity) = fixture.start().await;
    for method in [axum::http::Method::GET, axum::http::Method::PUT] {
        let retired = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri("/runtime/checkpoints/test")
                    .header("x-cma-runtime-token", FIXTURE_TOKEN)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(retired.status(), StatusCode::NOT_FOUND);
    }
    let removed_hold = post(
        &router,
        "/runtime/control",
        &serde_json::json!({"t": "checkpoint_for_teardown"}),
    )
    .await;
    assert_eq!(removed_hold.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body(removed_hold).await).unwrap()["code"],
        "unknown_frame"
    );
    let active = post(&router, BOOTSTRAP_RUNTIME_PATH, &bootstrap(identity)).await;
    assert_eq!(active.status(), StatusCode::OK);
    assert_eq!(fixture.effects(), "installed\n");
}
