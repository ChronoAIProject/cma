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
