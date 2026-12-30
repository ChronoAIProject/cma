use super::*;

#[tokio::test]
async fn prepared_bootstrap_replays_installation_without_activating_credentials() {
    use cma_runtime_wire::wire::{RequestFrame, ResponseFrame};

    let fixture = Fixture::new().await;
    let payload = json!({"rt_op_id": "b".repeat(64), "install": {
        "commands": ["printf 'once\\n' >> install-runs"], "timeout_s": 5,
        "total_timeout_s": 10, "output_limit": 1024
    }});
    let path = BOOTSTRAP_PREPARED_RUNTIME_PATH;
    let request = fixture.envelope(1, 1, false, payload.clone());
    let first: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &request, None).await;
    assert_eq!(
        first.receipt.rt_op_id,
        payload["rt_op_id"].as_str().unwrap()
    );
    assert_eq!(first.receipt.install_request_sha256.len(), 64);
    let takeover = fixture.envelope(2, 1, false, payload.clone());
    let replay: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &takeover, None).await;
    assert_eq!(replay.authority_fence, 2);
    assert_eq!(replay.receipt, first.receipt);
    let stale = fixture.post(path, &request, None).await;
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    assert_eq!(
        stale.json::<MutationRefusal>().await.unwrap(),
        MutationRefusal::StaleFence { current_fence: 2 }
    );
    let request =
        RequestFrame::RuntimeStatus(cma_runtime_wire::runtime_status::RuntimeStatusRequest {
            sandbox_id: fixture.runtime.sandbox_id.clone(),
            generation: fixture.runtime.generation,
            home_identity: fixture.runtime.home_identity.clone(),
        });
    let ResponseFrame::RuntimeStatus(status) =
        fixture.receipt("/runtime/control", &request, None).await
    else {
        panic!("expected the prepared runtime status");
    };
    assert!(status.installation_ready);
    assert!(!status.credential_ready);

    let rotation = json!({
        "t": "rotate_credential",
        "d": fixture.envelope(3, 3, false, json!({
            "rt_op_id": id(3),
            "credential": credential(),
        })),
    });
    let rotated: ControlResponse = fixture.receipt("/runtime/control", &rotation, None).await;
    assert!(matches!(rotated, ControlResponse::RotateCredential(_)));

    let adopted = fixture.envelope(3, 1, false, payload);
    let replay: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &adopted, None).await;
    assert_eq!(replay.receipt, first.receipt);
    failure(
        fixture
            .post(
                path,
                &fixture.envelope(
                    4,
                    4,
                    false,
                    json!({
                        "rt_op_id": id(4),
                        "install": commands(),
                    }),
                ),
                None,
            )
            .await,
        StatusCode::BAD_REQUEST,
        "prepared_bootstrap_already_owned",
    )
    .await;

    assert_eq!(
        std::fs::read(fixture.root.join("home/install-runs")).unwrap(),
        b"once\n"
    );
}

async fn interrupt_prepared_bootstrap(
    supervisor: &Supervisor,
    origin: u64,
    request: &Value,
    install: bool,
) -> Option<crate::failure::Result<BootstrapPreparedRuntimeReceipt>> {
    use crate::failure::RuntimeError;
    use crate::mutation_ledger::{Descendants, Fenced, Mutation, MutationLifetime, MutationScope};
    use crate::supervisor::mutation_fingerprint;

    let payload: BootstrapPreparedRuntimePayload = serde_json::from_value(request.clone()).unwrap();
    let mutation = Mutation {
        scope: MutationScope::Sandbox,
        action: "bootstrap_prepared_runtime",
        rt_op_id: payload.rt_op_id.clone(),
        originating_fence: origin,
        fingerprint: mutation_fingerprint(&payload).unwrap(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: None,
        historical_worktree: None,
    };
    let (send, receive) = tokio::sync::oneshot::channel();
    let result: Fenced<BootstrapPreparedRuntimeReceipt> = supervisor
        .dispatch_mutation(
            origin,
            mutation,
            (payload, install, send),
            None,
            |supervisor, permit, started, (payload, install, send)| {
                Box::pin(async move {
                    assert!(!started);
                    if install {
                        let outcome = supervisor
                            .bootstrap_prepared_runtime_effect(permit, started, payload)
                            .await
                            .map(|receipt| receipt.expect("the original fence owns the effect"));
                        send.send(outcome).unwrap();
                    }
                    Err(RuntimeError::unavailable(
                        "fixture_settlement_interrupted",
                        "the mutation ledger has no terminal outcome yet",
                    ))
                })
            },
        )
        .await;
    assert_eq!(result.unwrap_err().code, "fixture_settlement_interrupted");
    receive.await.ok()
}

fn prepared_bootstrap_payload(operation: u64) -> Value {
    json!({"rt_op_id": id(operation), "install": {
        "commands": ["printf 'once\n' >> install-runs"], "timeout_s": 5,
        "total_timeout_s": 10, "output_limit": 1024
    }})
}

#[tokio::test]
async fn prepared_bootstrap_settles_started_install_after_restart_and_adoption() {
    let (mut fixture, supervisor) = Fixture::new_with_supervisor().await;
    let payload = prepared_bootstrap_payload(1);
    let expected = interrupt_prepared_bootstrap(&supervisor, 1, &payload, true)
        .await
        .unwrap()
        .unwrap();

    let mut mismatched = payload.clone();
    mismatched["rt_op_id"] = json!(id(2));
    mismatched["install"]["commands"] = json!(["touch unexpected-install"]);
    assert!(
        interrupt_prepared_bootstrap(&supervisor, 2, &mismatched, false)
            .await
            .is_none()
    );
    let old_boot = fixture.runtime.boot_id.clone();
    drop(supervisor);
    fixture.restart().await;
    assert_ne!(fixture.runtime.boot_id, old_boot);

    let rotation = json!({
        "t": "rotate_credential",
        "d": fixture.envelope(3, 3, false, json!({
            "rt_op_id": id(3),
            "credential": credential(),
        })),
    });
    let rotated: ControlResponse = fixture.receipt("/runtime/control", &rotation, None).await;
    assert!(matches!(rotated, ControlResponse::RotateCredential(_)));

    let path = BOOTSTRAP_PREPARED_RUNTIME_PATH;
    let request = fixture.envelope(4, 1, false, payload.clone());
    let recovered: BootstrapPreparedRuntimeResponse = fixture.receipt(path, &request, None).await;
    assert_eq!(recovered.authority_fence, 4);
    assert_eq!(recovered.receipt, expected);
    let settled: BootstrapPreparedRuntimeResponse = fixture
        .receipt(path, &fixture.envelope(5, 1, false, payload), None)
        .await;
    assert_eq!(settled.authority_fence, 5);
    assert_eq!(settled.receipt, expected);

    failure(
        fixture
            .post(path, &fixture.envelope(6, 2, false, mismatched), None)
            .await,
        StatusCode::BAD_REQUEST,
        "install_replay_mismatch",
    )
    .await;
    assert_eq!(
        std::fs::read(fixture.root.join("home/install-runs")).unwrap(),
        b"once\n"
    );
    assert!(!fixture.root.join("home/unexpected-install").exists());
}

#[tokio::test]
async fn prepared_bootstrap_started_without_completed_proof_cannot_run_commands() {
    let (fixture, supervisor) = Fixture::new_with_supervisor().await;
    let payload = prepared_bootstrap_payload(1);
    assert!(
        interrupt_prepared_bootstrap(&supervisor, 1, &payload, false)
            .await
            .is_none()
    );
    let path = BOOTSTRAP_PREPARED_RUNTIME_PATH;
    for fence in [2, 3] {
        failure(
            fixture
                .post(
                    path,
                    &fixture.envelope(fence, 1, false, payload.clone()),
                    None,
                )
                .await,
            StatusCode::SERVICE_UNAVAILABLE,
            "prepared_bootstrap_proof_unavailable",
        )
        .await;
    }
    assert!(!fixture.root.join("home/install-runs").exists());
}

async fn assert_prepared_bootstrap_terminal_failure(
    fixture: &Fixture,
    payload: &Value,
    fences: [u64; 2],
    code: &str,
    detail: &str,
) {
    for fence in fences {
        let response = fixture
            .post(
                BOOTSTRAP_PREPARED_RUNTIME_PATH,
                &fixture.envelope(fence, 1, false, payload.clone()),
                None,
            )
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["code"], code);
        assert_eq!(body["detail"], detail);
        assert_eq!(body["retryable"], false);
    }
}

#[tokio::test]
async fn prepared_bootstrap_replays_the_original_terminal_install_failure() {
    let (mut fixture, supervisor) = Fixture::new_with_supervisor().await;
    let mut payload = prepared_bootstrap_payload(1);
    payload["install"]["commands"] = json!(["printf 'once\\n' >> install-runs; exit 9"]);
    let original = interrupt_prepared_bootstrap(&supervisor, 1, &payload, true)
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(original.code, "command_failed");
    assert!(!original.retryable);
    drop(supervisor);
    fixture.restart().await;

    assert_prepared_bootstrap_terminal_failure(
        &fixture,
        &payload,
        [2, 3],
        &original.code,
        &original.detail,
    )
    .await;
    assert_eq!(
        std::fs::read(fixture.root.join("home/install-runs")).unwrap(),
        b"once\n"
    );
}

#[tokio::test]
async fn prepared_bootstrap_replays_the_indeterminate_install_after_restart() {
    use crate::install::InstallIntent;
    use crate::install_state::{self, InstallRecord};

    let (mut fixture, supervisor) = Fixture::new_with_supervisor().await;
    let payload = prepared_bootstrap_payload(1);
    assert!(
        interrupt_prepared_bootstrap(&supervisor, 1, &payload, false)
            .await
            .is_none()
    );
    let config = fixture.runtime_config();
    let typed: BootstrapPreparedRuntimePayload = serde_json::from_value(payload.clone()).unwrap();
    let intent = InstallIntent::from_plan(typed.rt_op_id, typed.install);
    assert!(
        install_state::write_initial(&config, &InstallRecord::started(&config, &intent)).unwrap()
    );

    failure(
        fixture
            .post(
                BOOTSTRAP_PREPARED_RUNTIME_PATH,
                &fixture.envelope(2, 1, false, payload.clone()),
                None,
            )
            .await,
        StatusCode::SERVICE_UNAVAILABLE,
        "install_in_progress",
    )
    .await;
    drop(supervisor);
    fixture.restart().await;
    assert!(matches!(
        install_state::inspect(&config).unwrap(),
        Some(InstallRecord::Indeterminate { .. })
    ));
    assert_prepared_bootstrap_terminal_failure(
        &fixture,
        &payload,
        [3, 4],
        "install_outcome_unknown",
        "a prior installation stopped without recording its outcome",
    )
    .await;
    assert!(!config.home.join("install-runs").exists());
}
