use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{
    body::to_bytes,
    http::{Method, Request},
};
use cma_effective_config::{Mode, Recorder, Registry, SanitizedSnapshot, Service, StartupMetadata};
use layer2_core::{Authorization, SubjectId};
use tower::ServiceExt;

use super::*;

#[derive(Default)]
struct Reader {
    calls: AtomicUsize,
    snapshot: Option<Arc<SanitizedSnapshot>>,
}

impl SnapshotReader for Reader {
    fn startup_snapshot(&self) -> Option<Arc<SanitizedSnapshot>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.snapshot.clone()
    }
}

fn request(method: Method, subject: Option<&str>, grant: Option<&str>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(PATH)
        .body(Body::empty())
        .unwrap();
    if let Some(subject) = subject {
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(SubjectId::new(subject)));
        request.extensions_mut().insert(Authorization::new([
            layer2_core::Capability::ConfigurePlatform,
        ]));
    }
    if let Some(grant) = grant {
        request
            .extensions_mut()
            .insert(EffectiveConfigRead::for_verified_subject(SubjectId::new(
                grant,
            )));
    }
    request
}

#[tokio::test]
async fn only_the_matching_proof_can_read_or_check_availability() {
    let reader = Arc::new(Reader::default());
    let app = router(reader.clone());
    for method in [Method::GET, Method::HEAD] {
        for (subject, grant, expected) in [
            (None, None, StatusCode::UNAUTHORIZED),
            (None, Some("a"), StatusCode::UNAUTHORIZED),
            (Some("a"), None, StatusCode::FORBIDDEN),
            (Some("a"), Some("b"), StatusCode::FORBIDDEN),
        ] {
            let result = app
                .clone()
                .oneshot(request(method.clone(), subject, grant))
                .await
                .unwrap();
            assert_eq!(result.status(), expected);
            assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
        }
    }
    let result = app
        .clone()
        .oneshot(request(Method::POST, Some("a"), Some("a")))
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(reader.calls.load(Ordering::Relaxed), 0);

    for method in [Method::GET, Method::HEAD] {
        let result = app
            .clone()
            .oneshot(request(method, Some("a"), Some("a")))
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
    assert_eq!(reader.calls.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn get_reuses_the_payload_and_head_returns_only_headers() {
    let snapshot = Recorder::new(Registry::new(Service::AgentManager, &[]), Mode::Execution)
        .freeze(StartupMetadata::current("development").unwrap())
        .unwrap();
    let reader = Arc::new(Reader {
        snapshot: Some(Arc::new(snapshot)),
        ..Reader::default()
    });
    let app = router(reader.clone());

    let result = app
        .clone()
        .oneshot(request(Method::GET, Some("a"), Some("a")))
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(result.headers()[header::CONTENT_TYPE], "application/json");
    let get_body = to_bytes(result.into_body(), 4096).await.unwrap();
    assert_eq!(&get_body[..], reader.snapshot.as_ref().unwrap().bytes());

    let result = app
        .oneshot(request(Method::HEAD, Some("a"), Some("a")))
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(
        result.headers()[header::CONTENT_LENGTH],
        get_body.len().to_string()
    );
    assert!(to_bytes(result.into_body(), 4096).await.unwrap().is_empty());
}

struct CountingPolicy {
    calls: AtomicUsize,
    cell: cma_runtime_policy::SnapshotCell,
}

impl RuntimePolicyReader for CountingPolicy {
    fn for_operation(&self, now: std::time::Instant) -> cma_runtime_policy::OperationPolicy {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.cell.for_operation(now)
    }
}

#[tokio::test]
async fn readback_uses_one_live_policy_capture_after_exact_authorization() {
    use cma_runtime_policy::{
        RegistryV1, Revision, SnapshotCell, SnapshotVersion, ValidatedSnapshot,
    };
    use std::time::{Duration, Instant};

    let snapshot = Arc::new(
        Recorder::new(Registry::new(Service::AgentManager, &[]), Mode::Execution)
            .freeze(StartupMetadata::current("development").unwrap())
            .unwrap(),
    );
    let startup: serde_json::Value = serde_json::from_slice(snapshot.bytes()).unwrap();
    let reader = Arc::new(Reader {
        snapshot: Some(snapshot),
        ..Reader::default()
    });
    let policy = Arc::new(CountingPolicy {
        calls: AtomicUsize::new(0),
        cell: SnapshotCell::platform(Scope::AgentManager),
    });
    let process = ReadbackProcess::new(Scope::AgentManager, Instant::now());
    let app = router_with_readback(
        reader.clone(),
        RuntimeReadback::new(process, Some(policy.clone())),
    );
    for method in [Method::GET, Method::HEAD] {
        for (subject, grant) in [(None, None), (Some("a"), None), (Some("a"), Some("b"))] {
            let result = app
                .clone()
                .oneshot(request(method.clone(), subject, grant))
                .await
                .unwrap();
            assert!(matches!(
                result.status(),
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ));
            assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
            if method == Method::HEAD {
                assert!(to_bytes(result.into_body(), 4096).await.unwrap().is_empty());
            }
        }
    }
    assert_eq!(reader.calls.load(Ordering::Relaxed), 0);
    assert_eq!(policy.calls.load(Ordering::Relaxed), 0);
    let mut previous = None;
    let epoch = uuid::Uuid::new_v4();
    for revision in [1, 2] {
        let mut values = RegistryV1::defaults(Scope::AgentManager);
        values.insert(
            cma_runtime_policy::RuntimeSwitchKey::SilentSignIn,
            revision == 2,
        );
        policy
            .cell
            .install(
                ValidatedSnapshot::from_effective(
                    SnapshotVersion::v1(epoch, Revision::new(revision).unwrap()),
                    Scope::AgentManager,
                    values,
                )
                .unwrap(),
                Instant::now(),
                Duration::ZERO,
            )
            .unwrap();
        let result = app
            .clone()
            .oneshot(request(Method::GET, Some("a"), Some("a")))
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::OK);
        let body = to_bytes(result.into_body(), 256 * 1024).await.unwrap();
        let mut decoded: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let extension = decoded
            .as_object_mut()
            .unwrap()
            .remove("readback_v1")
            .unwrap();
        assert_eq!(decoded, startup);
        assert_eq!(extension["startup"]["digest"], startup["effective_hash"]);
        assert_eq!(
            extension["deployment"]["generation"],
            serde_json::Value::Null
        );
        assert_eq!(extension["deployment"]["binding"], "unknown");
        assert_eq!(
            extension["runtime"]["version"]["revision"],
            revision.to_string()
        );
        let values = extension["runtime"]["values"].as_array().unwrap();
        assert_eq!(values.len(), 10);
        let entry = values
            .iter()
            .find(|value| {
                value["key"]
                    == cma_runtime_policy::RuntimeSwitchKey::SilentSignIn
                        .spec()
                        .name
            })
            .unwrap();
        assert_eq!(entry["value"], revision == 2);
        if let Some(previous) = previous.replace(extension["process_instance"].clone()) {
            assert_eq!(extension["process_instance"], previous);
        }
        assert_eq!(policy.calls.load(Ordering::Relaxed), revision as usize);
    }
    let result = app
        .oneshot(request(Method::HEAD, Some("a"), Some("a")))
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
    assert!(to_bytes(result.into_body(), 256 * 1024)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(policy.calls.load(Ordering::Relaxed), 3);
}

#[tokio::test]
async fn enabled_readback_with_no_consumer_is_unavailable_and_missing_startup_takes_precedence() {
    let snapshot = Arc::new(
        Recorder::new(Registry::new(Service::AgentManager, &[]), Mode::Execution)
            .freeze(StartupMetadata::current("development").unwrap())
            .unwrap(),
    );
    for (snapshot, expected) in [
        (None, "effective_config_unavailable"),
        (Some(snapshot), "effective_config_readback_unavailable"),
    ] {
        let reader = Arc::new(Reader {
            snapshot,
            ..Reader::default()
        });
        let app = router_with_readback(
            reader,
            RuntimeReadback::new(
                ReadbackProcess::new(Scope::AgentManager, std::time::Instant::now()),
                None,
            ),
        );
        let result = app
            .clone()
            .oneshot(request(Method::GET, Some("a"), Some("a")))
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(result.headers()[header::CACHE_CONTROL], "no-store");
        let body = to_bytes(result.into_body(), 4096).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["code"], expected);
        let result = app
            .oneshot(request(Method::HEAD, Some("a"), Some("a")))
            .await
            .unwrap();
        assert_eq!(result.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(to_bytes(result.into_body(), 4096).await.unwrap().is_empty());
    }
}
