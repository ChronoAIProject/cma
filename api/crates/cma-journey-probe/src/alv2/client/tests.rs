use super::*;
use crate::alv2::evidence::tests::id;

#[test]
fn admission_and_terminal_are_distinct_observations() {
    let request = digest(b"synthetic request");
    let queued =
        br#"{"command_id":"operation","sandbox_id":"resource","state":{"status":"queued"}}"#;
    let applied =
        br#"{"command_id":"operation","sandbox_id":"resource","state":{"status":"applied"}}"#;
    let operation = id("operation");
    let resource = id("resource");
    let original = OriginalSubmission {
        locator: id("original"),
        operator_ref: id("operator"),
        candidate_commit: Commit::new("a".repeat(40)).unwrap(),
        lane: Lane::LocalCmaV2,
        run_id: id("run"),
        fixture_id: id("fixture"),
        kind: ReceiptKind::SandboxCommand,
        operation_ref: operation.clone(),
        resource_ref: Some(resource.clone()),
        request_sha256: request.clone(),
        admission_response_ref: Artifact {
            path: "admission.json".into(),
            sha256: digest(queued),
            locator: None,
        },
        admission_http_status: 202,
        replica_ref: id("replica"),
        process_ref: id("process"),
    };
    let admitted = Receipt::parse(
        ReceiptKind::SandboxCommand,
        &operation,
        Some(&resource),
        &request,
        &original,
        202,
        queued,
    )
    .unwrap();
    let committed = Receipt::parse(
        ReceiptKind::SandboxCommand,
        &operation,
        Some(&resource),
        &request,
        &original,
        200,
        applied,
    )
    .unwrap();
    assert_eq!(admitted.state, ReceiptState::Admitted);
    assert_eq!(committed.state, ReceiptState::Applied);
    assert_eq!(admitted.operation_ref, committed.operation_ref);
    assert_eq!(admitted.request_sha256, committed.request_sha256);
    assert_ne!(admitted.response_sha256, committed.response_sha256);
    assert!(Receipt::parse(
        ReceiptKind::SandboxCommand,
        &operation,
        Some(&id("another")),
        &request,
        &original,
        200,
        applied
    )
    .is_err());
    assert!(Receipt::parse(
        ReceiptKind::SandboxCommand,
        &operation,
        Some(&resource),
        &digest(b"another request"),
        &original,
        200,
        applied
    )
    .is_err());
    assert_eq!(committed.original_admission_sha256, digest(queued));
    assert!(matches!(
        Receipt::parse(
            ReceiptKind::SandboxCommand,
            &id("different-operation"),
            Some(&resource),
            &request,
            &original,
            203,
            b"not json"
        ),
        Err(Error::Invalid("original submission receipt identity"))
    ));
    assert!(matches!(
        Receipt::parse(
            ReceiptKind::SandboxCommand,
            &operation,
            Some(&resource),
            &request,
            &original,
            203,
            b"not json"
        ),
        Err(Error::Invalid("receipt HTTP status"))
    ));
}

#[tokio::test]
async fn preflight_sends_only_the_selected_fixture_and_refuses_a_different_serving_process() {
    use crate::alv2::{
        config::{FixtureCredential, ReplicaEndpoint, ReplicaIdentity},
        evidence::tests::{manifest, populate_manifest_artifacts, uint, write_typed},
    };
    use axum::{extract::Request, response::IntoResponse, Router};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use tokio::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let mut manifest = manifest();
    populate_manifest_artifacts(root.path(), &mut manifest);
    let bearer_file = root.path().join("fixture-bearer");
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&bearer_file)
        .unwrap();
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .unwrap();
    file.write_all(b"synthetic-preflight-fixture\n").unwrap();
    let key = Arc::new(Ed25519KeyPair::from_seed_unchecked(&[73; 32]).unwrap());
    let public_key = Sha::new(
        key.public_key()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
    )
    .unwrap();
    let mut endpoints = Vec::new();
    let mut tasks = Vec::new();
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let replace_process = Arc::new(AtomicBool::new(false));
    for replica in &mut manifest.replicas {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let binding = ReplicaIdentity {
            locator: replica.build_ref.locator.clone().unwrap(),
            operator_ref: manifest.operator_ref.clone(),
            origin_sha256: digest(origin.as_str().as_bytes()),
            observation_public_key: public_key.clone(),
            run_id: manifest.run_id.clone(),
            candidate_commit: manifest.candidate_commit.clone(),
            lane: manifest.lane,
            replica_ref: replica.r#ref.clone(),
            process_ref: replica.process_ref.clone(),
            image_digest: replica.image_digest.clone(),
            ready: true,
        };
        write_typed(root.path(), &mut replica.build_ref, &binding);
        endpoints.push(ReplicaEndpoint {
            replica_ref: replica.r#ref.clone(),
            origin,
            process_ref: replica.process_ref.clone(),
            identity_ref: replica.build_ref.clone(),
        });
        let key = key.clone();
        let requests = requests.clone();
        let replace_process = replace_process.clone();
        let app = Router::new().fallback(move |request: Request| {
            let binding = binding.clone();
            let key = key.clone();
            let requests = requests.clone();
            let replace_process = replace_process.clone();
            async move {
                assert_eq!(
                    request.headers()["authorization"],
                    "Bearer synthetic-preflight-fixture"
                );
                let path = request.uri().path().to_owned();
                let body = match path.as_str() {
                    "/api/v1/build-info" => serde_json::json!({
                        "version": "fixture-build",
                        "source_sha": binding.candidate_commit,
                    }),
                    "/readyz" => serde_json::json!({"ready": true}),
                    _ => panic!("unexpected public API request {path}"),
                };
                requests.lock().unwrap().push(path.clone());
                let nonce = id(request.headers()[identity::NONCE_HEADER].to_str().unwrap());
                let body = serde_json::to_vec(&body).unwrap();
                let observed = identity::ServingObservation {
                    run_id: binding.run_id,
                    lane: binding.lane,
                    candidate_commit: binding.candidate_commit,
                    origin_sha256: binding.origin_sha256,
                    replica_ref: binding.replica_ref,
                    process_ref: if replace_process.load(Ordering::SeqCst) {
                        id("different-process")
                    } else {
                        binding.process_ref
                    },
                    nonce,
                    method: request.method().to_string(),
                    path,
                    http_status: 200,
                    response_sha256: digest(&body),
                };
                let bytes = serde_json::to_vec(&observed).unwrap();
                (
                    [
                        ("content-type", "application/json".to_owned()),
                        (identity::OBSERVATION_HEADER, URL_SAFE_NO_PAD.encode(&bytes)),
                        (
                            identity::SIGNATURE_HEADER,
                            URL_SAFE_NO_PAD.encode(key.sign(&bytes).as_ref()),
                        ),
                    ],
                    body,
                )
                    .into_response()
            }
        });
        tasks.push(tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap()
        }));
    }
    let client = LifecycleClient::new(Arc::new(FiniteConfig {
        manifest,
        evidence_directory: root.path().join("output"),
        preflight_artifact_directory: root.path().to_owned(),
        endpoints,
        credentials: vec![FixtureCredential {
            fixture_id: id("fixture"),
            owner_ref: id("owner"),
            bearer_file,
        }],
        request_timeout_ms: uint(2000),
        imported_bundle: None,
        original_submissions: vec![],
    }))
    .unwrap();

    assert!(matches!(
        client.preflight(&id("fixture-other")).await,
        Err(Error::Invalid("unknown fixture"))
    ));
    assert!(requests.lock().unwrap().is_empty());
    let builds = client.preflight(&id("fixture")).await.unwrap();
    assert_eq!(builds.len(), 3);
    for build in builds {
        assert_eq!(build.version.as_str(), "fixture-build");
        assert_eq!(
            build.source_sha.as_str(),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
    }
    assert_eq!(
        *requests.lock().unwrap(),
        [
            "/api/v1/build-info",
            "/readyz",
            "/api/v1/build-info",
            "/readyz",
            "/api/v1/build-info",
            "/readyz"
        ]
    );
    replace_process.store(true, Ordering::SeqCst);
    assert!(matches!(
        client.preflight(&id("fixture")).await,
        Err(Error::Invalid("serving observation identity"))
    ));
    assert_eq!(requests.lock().unwrap().len(), 7);
    for task in tasks {
        task.abort();
    }
}
