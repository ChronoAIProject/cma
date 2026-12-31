use super::*;
use axum::{
    body::{to_bytes, Body},
    extract::DefaultBodyLimit,
    http::{Method, Request},
};
use serde_json::json;
use tower::ServiceExt as _;

#[test]
fn filesystem_openapi_contains_the_editor_and_download_contracts() {
    let document = serde_json::to_value(super::super::openapi::document()).unwrap();
    for (path, method) in [
        ("/api/v1/agents/{id}/files", "post"),
        ("/api/v1/agents/{id}/files", "delete"),
        ("/api/v1/agents/{id}/files/tree", "get"),
        ("/api/v1/agents/{id}/files/content", "get"),
        ("/api/v1/agents/{id}/files/download", "get"),
        ("/api/v1/agents/{id}/files/rename", "post"),
    ] {
        assert!(
            document["paths"][path][method].is_object(),
            "{method} {path}"
        );
    }
    assert!(
        document["components"]["schemas"]["WriteFileRequest"]["properties"]["expected_sha256"]
            .is_object()
    );
    assert!(
        document["components"]["schemas"]["WriteFileRequest"]["properties"]["directory"]
            .is_object()
    );
    assert!(document["components"]["schemas"]["FileRenameView"].is_object());
}

#[tokio::test]
async fn filesystem_route_has_a_dedicated_body_limit_and_never_caches_denials() {
    let (_, access, _, _) =
        super::super::shared_agent_tests::fixture(super::super::shared_agent_tests::Reply::Member)
            .await;
    let (adapter, _) = layer3_adapter::codex::CodexAdapter::in_memory(Default::default());
    let router = agent_filesystem_router(AgentFileService::new(access, Arc::new(adapter)))
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024));
    let encoded = base64::engine::general_purpose::STANDARD.encode(vec![0; 3 * 1024 * 1024]);
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/agents/agt_shared_read/files")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::to_vec(&json!({"path":"photo.bin","content_base64":encoded})).unwrap(),
        ))
        .unwrap();
    let caller = super::super::resource_access_tests::context("owner-a");
    request
        .extensions_mut()
        .insert(crate::AuthenticatedSubject(caller.caller.subject.clone()));
    request
        .extensions_mut()
        .insert(caller.caller.authorization.clone());
    request.extensions_mut().insert(caller);
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    let value: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert!(
        matches!(
            value["code"].as_str(),
            Some("file_runtime_not_ready" | "file_runtime_unsupported")
        ),
        "{value}"
    );
}

#[tokio::test]
async fn filesystem_write_classifies_overlong_names_as_permanent_input_errors() {
    let (_, access, _, _) =
        super::super::shared_agent_tests::fixture(super::super::shared_agent_tests::Reply::Member)
            .await;
    let (adapter, _) = layer3_adapter::codex::CodexAdapter::in_memory(Default::default());
    let router = agent_filesystem_router(AgentFileService::new(access, Arc::new(adapter)));
    for path in [format!("{}.txt", "a".repeat(256)), "界".repeat(86)] {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/agents/agt_shared_read/files")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"path":path,"content_base64":""}).to_string(),
            ))
            .unwrap();
        let caller = super::super::resource_access_tests::context("owner-a");
        request
            .extensions_mut()
            .insert(crate::AuthenticatedSubject(caller.caller.subject.clone()));
        request
            .extensions_mut()
            .insert(caller.caller.authorization.clone());
        request.extensions_mut().insert(caller);
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(value["code"], "file_name_too_long");
        assert!(value["detail"]
            .as_str()
            .unwrap()
            .contains("255 UTF-8 bytes"));
    }
}

#[tokio::test(start_paused = true)]
async fn standalone_previews_and_writes_cannot_bypass_file_capacity() {
    let slots = TransferBudget::new();
    let preview = Request::builder()
        .uri("/api/v1/agents/a/files/content?path=notes&max_bytes=1024")
        .body(Body::empty())
        .unwrap();
    let prepared = prepared_preview(&preview);
    assert!(!prepared);
    let first = file_permit(&slots, prepared, None).await.unwrap().unwrap();
    let second = file_permit(&slots, prepared, None).await.unwrap().unwrap();
    let mut queued = Box::pin(file_permit(&slots, prepared, None));
    assert!(futures_util::poll!(&mut queued).is_pending());
    drop(first);
    let first = queued.await.unwrap().unwrap();
    assert!(file_permit(&slots, prepared, None).await.is_err());
    assert!(file_permit(&slots, true, None).await.unwrap().is_none());
    drop((first, second));
    assert!(file_permit(&slots, prepared, None).await.unwrap().is_some());
}

#[tokio::test(start_paused = true)]
async fn file_metadata_remains_available_during_large_transfers_and_small_saves_share_capacity() {
    let budget = Arc::new(FileBudget::new());
    let work = || async {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        "ok"
    };
    let save = || async {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        "ok"
    };
    let mut router = Router::new().route("/api/v1/agents/{id}/files", post(save));
    for path in ["files/tree", "browser/control", "environment"] {
        router = router.route(&format!("/api/v1/agents/{{id}}/{path}"), get(work));
    }
    let router = router.layer(axum::middleware::from_fn_with_state(
        budget.clone(),
        bounded_request,
    ));
    let first = file_permit(&budget.transfers, false, None).await.unwrap();
    let second = file_permit(&budget.transfers, false, None).await.unwrap();
    let exercise = |write| {
        futures_util::future::join_all((0..100).map({
            let router = &router;
            move |id| async move {
                let path = if write {
                    "files"
                } else {
                    ["files/tree", "browser/control", "environment"][id % 3]
                };
                let response = router
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method(if write { Method::POST } else { Method::GET })
                            .uri(format!("/api/v1/agents/a_{id}/{path}"))
                            .body(Body::from("{}"))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK, "{path}");
            }
        }))
    };
    exercise(false).await;
    drop((first, second));
    exercise(true).await;
}

#[tokio::test]
async fn only_admitted_content_previews_skip_a_second_permit() {
    let check = |request: axum::extract::Request| async move {
        if prepared_preview(&request) {
            StatusCode::OK
        } else {
            StatusCode::TOO_MANY_REQUESTS
        }
    };
    let router = Router::new()
        .route(FILE_CONTENT, get(check).post(check))
        .route("/api/v1/agents/{id}/files/download", get(check));
    for (method, route, cap, prepared, expected) in [
        (Method::GET, "content", 1024, true, StatusCode::OK),
        (Method::GET, "content", 1_048_576, true, StatusCode::OK),
        (Method::HEAD, "content", 1, true, StatusCode::OK),
        (
            Method::GET,
            "content",
            1,
            false,
            StatusCode::TOO_MANY_REQUESTS,
        ),
        (
            Method::GET,
            "content",
            1_048_577,
            true,
            StatusCode::TOO_MANY_REQUESTS,
        ),
        (
            Method::GET,
            "download",
            1,
            true,
            StatusCode::TOO_MANY_REQUESTS,
        ),
        (
            Method::POST,
            "content",
            1,
            true,
            StatusCode::TOO_MANY_REQUESTS,
        ),
    ] {
        let mut request = Request::builder()
            .method(method)
            .uri(format!(
                "/api/v1/agents/a/files/{route}?path=notes&max_bytes={cap}"
            ))
            .body(Body::empty())
            .unwrap();
        if prepared {
            let Query(query) = Query::<FileQuery>::try_from_uri(request.uri()).unwrap();
            request.extensions_mut().insert(query);
        }
        assert_eq!(
            router.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
}

#[test]
fn file_download_header_preserves_the_basename_and_original_digest() {
    let digest = "0123456789abcdef";
    assert_eq!(
        download_name("a/quote\" space%é.txt", digest),
        "attachment; filename=\"file-0123456789abcdef\"; filename*=UTF-8''quote%22%20space%25%C3%A9.txt",
    );
    assert_eq!(
        download_name("a/", digest),
        "attachment; filename=\"file-0123456789abcdef\"; filename*=UTF-8''",
    );
}
