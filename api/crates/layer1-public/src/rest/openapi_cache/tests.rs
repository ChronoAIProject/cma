use super::openapi;
use super::openapi_cache::warm;
use axum::{
    body::Bytes,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
};
use cma_api_rest::cached_document::{if_none_match, parse_entity_tag_list, CachedDocument};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[path = "gzip_proxy.rs"]
mod gzip_proxy;
use axum::{
    body::{to_bytes, Body},
    http::{Method, Request},
    Router,
};
use std::{
    sync::{atomic::AtomicUsize, atomic::Ordering, Arc},
    time::{Duration, Instant},
};
use tokio::sync::Barrier;
use tower::ServiceExt;

pub(super) static DOCUMENT_BUILDS: AtomicUsize = AtomicUsize::new(0);
pub(super) static AGENT_MANAGER_BUILDS: AtomicUsize = AtomicUsize::new(0);
const PATHS: [&str; 2] = ["/openapi.json", "/agent-manager/openapi.json"];

fn request(path: &str) -> Request<Body> {
    Request::get(path).body(Body::empty()).unwrap()
}

async fn bytes(response: Response) -> Bytes {
    to_bytes(response.into_body(), usize::MAX).await.unwrap()
}

fn fresh_bytes(index: usize) -> Vec<u8> {
    let mut document = if index == 0 {
        serde_json::to_value(openapi::document()).unwrap()
    } else {
        serde_json::to_value(openapi::agent_manager_document()).unwrap()
    };
    document.sort_all_objects();
    serde_json::to_vec(&document).unwrap()
}

#[test]
fn object_order_does_not_change_cached_bytes_or_etags() {
    #[derive(Serialize)]
    struct ReverseOrder {
        z: bool,
        a: bool,
    }
    let first = CachedDocument::new(&ReverseOrder { z: false, a: true });
    let second = CachedDocument::new(&serde_json::json!({"a":true,"z":false}));
    assert_eq!(first.bytes().as_ref(), br#"{"a":true,"z":false}"#);
    assert_eq!(first.bytes(), second.bytes());
    assert_eq!(first.etag(), second.etag());
}

#[tokio::test]
async fn cached_routes_preserve_bytes_and_independent_builds_are_deterministic() {
    let router = crate::rest::router();
    for (index, path) in PATHS.into_iter().enumerate() {
        let expected = fresh_bytes(index);
        for _ in 0..16 {
            assert_eq!(
                expected,
                fresh_bytes(index),
                "wire document is deterministic"
            );
        }
        let first = router.clone().oneshot(request(path)).await.unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(first.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(first.headers()[header::CACHE_CONTROL], "no-cache");
        let etag = first.headers()[header::ETAG].clone();
        assert_eq!(etag, format!("\"{:x}\"", Sha256::digest(&expected)));
        let first = bytes(first).await;
        assert_eq!(first.as_ref(), expected);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&first).unwrap(),
            serde_json::from_slice::<serde_json::Value>(&expected).unwrap()
        );
        let second = router.clone().oneshot(request(path)).await.unwrap();
        assert_eq!(second.headers()[header::ETAG], etag);
        assert_eq!(bytes(second).await, first);
    }
    assert_eq!(DOCUMENT_BUILDS.load(Ordering::SeqCst), 1);
    assert_eq!(AGENT_MANAGER_BUILDS.load(Ordering::SeqCst), 1);
}

#[test]
fn extension_iteration_order_does_not_change_cached_bytes_or_etag() {
    use serde::ser::SerializeMap;

    struct Extensions(bool);
    impl Serialize for Extensions {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut map = serializer.serialize_map(Some(2))?;
            let keys = if self.0 {
                ["x-b", "x-a"]
            } else {
                ["x-a", "x-b"]
            };
            for key in keys {
                map.serialize_entry(key, &[3, 1, 2])?;
            }
            map.end()
        }
    }

    #[derive(Serialize)]
    struct Document {
        nested: Extensions,
    }
    let first = CachedDocument::new(&Document {
        nested: Extensions(false),
    });
    let second = CachedDocument::new(&Document {
        nested: Extensions(true),
    });
    assert_eq!(first.bytes(), second.bytes());
    assert_eq!(first.etag(), second.etag());
    assert_eq!(
        first.bytes().as_ref(),
        br#"{"nested":{"x-a":[3,1,2],"x-b":[3,1,2]}}"#
    );
    assert_eq!(
        first.etag().to_str().unwrap(),
        format!("\"{:x}\"", Sha256::digest(first.bytes()))
    );
}

async fn send(
    router: &Router,
    method: Method,
    path: &str,
    accept_encoding: Option<&str>,
    validators: &[&str],
) -> Response {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    if let Some(encoding) = accept_encoding {
        req.headers_mut()
            .insert(header::ACCEPT_ENCODING, encoding.parse().unwrap());
    }
    for value in validators {
        req.headers_mut()
            .append(header::IF_NONE_MATCH, value.parse().unwrap());
    }
    router.clone().oneshot(req).await.unwrap()
}

async fn assert_not_modified(response: Response, expected_etag: &str) {
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(response.headers()[header::ETAG], expected_etag);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    assert!(!response.headers().contains_key(header::CONTENT_TYPE));
    assert!(!response.headers().contains_key(header::CONTENT_ENCODING));
    assert!(bytes(response).await.is_empty());
}

#[tokio::test]
async fn conditional_requests_use_weak_comparison_and_head_has_no_body() {
    let router = crate::rest::router();
    for path in PATHS {
        let response = router.clone().oneshot(request(path)).await.unwrap();
        let etag = response.headers()[header::ETAG]
            .to_str()
            .unwrap()
            .to_owned();
        let expected = bytes(response).await;
        let weak = format!("W/{etag}");
        let unquoted = etag.trim_matches('"');

        let matching_single = [
            etag.clone(),
            "*".into(),
            " \t*\t ".into(),
            weak.clone(),
            format!("\"other\", {weak}"),
            format!("{weak}, \"other\""),
            format!("\"a,b\", {weak}"),
            format!("\"\", {weak}"),
            format!(" , {weak} , "),
            format!("\t\"other\"\t,\t{weak}\t"),
        ];
        for value in &matching_single {
            let res = send(&router, Method::GET, path, None, &[value]).await;
            assert_not_modified(res, &etag).await;
        }
        for pair in [["\"other\"", weak.as_str()], [etag.as_str(), etag.as_str()]] {
            let res = send(&router, Method::GET, path, None, &pair).await;
            assert_not_modified(res, &etag).await;
        }

        let non_matching_single = [
            "\"other\"".into(),
            "W/\"other\"".into(),
            format!("w/{etag}"),
            format!("W/ {etag}"),
            format!("W/W/{etag}"),
            "\"*\"".into(),
            "W/\"*\"".into(),
            format!("*, {etag}"),
            "W/*".into(),
            String::new(),
            "   ".into(),
            ",".into(),
            "malformed".into(),
            unquoted.into(),
            format!("\"a\"b\", {weak}"),
            format!("\"unclosed, {weak}"),
            format!("\"a b\", {weak}"),
            format!("{etag} \"other\""),
            format!("{etag}, malformed"),
            format!("malformed, {weak}"),
        ];
        let lowercase_weak = format!("w/{etag}");
        let non_matching_multi = [
            ["*", "\"other\""],
            [etag.as_str(), "malformed"],
            ["\"other\"", lowercase_weak.as_str()],
            ["\"other\"", "W/\"other\""],
        ];
        for validators in non_matching_single
            .iter()
            .map(|value| vec![value.as_str()])
            .chain(non_matching_multi.iter().map(|pair| pair.to_vec()))
        {
            let res = send(&router, Method::GET, path, None, &validators).await;
            assert_eq!(res.status(), StatusCode::OK);
            assert_eq!(res.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(res.headers()[header::ETAG], etag.as_str());
            assert_eq!(res.headers()[header::CACHE_CONTROL], "no-cache");
            assert_eq!(bytes(res).await, expected);
        }

        for (validators, should_match) in [
            (vec![], false),
            (vec!["W/\"other\""], false),
            (vec![etag.as_str()], true),
            (vec![weak.as_str()], true),
        ] {
            let res = send(&router, Method::HEAD, path, None, &validators).await;
            if should_match {
                assert_not_modified(res, &etag).await;
            } else {
                assert_eq!(res.status(), StatusCode::OK);
                assert_eq!(res.headers()[header::CONTENT_TYPE], "application/json");
                assert_eq!(res.headers()[header::ETAG], etag.as_str());
                assert_eq!(res.headers()[header::CACHE_CONTROL], "no-cache");
                assert!(bytes(res).await.is_empty());
            }
        }
    }
}

#[tokio::test]
async fn compressed_and_identity_representations_revalidate_with_emitted_validators() {
    let router = gzip_proxy::router();
    let mut emitted_weak_etags = Vec::new();
    for path in PATHS {
        let identity = send(&router, Method::GET, path, Some("identity"), &[]).await;
        assert_eq!(identity.status(), StatusCode::OK);
        assert_eq!(identity.headers()[header::CONTENT_TYPE], "application/json");
        assert!(!identity.headers().contains_key(header::CONTENT_ENCODING));
        let strong = identity.headers()[header::ETAG]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(strong.starts_with('"'));
        let expected = bytes(identity).await;

        let res = send(&router, Method::GET, path, Some("identity"), &[&strong]).await;
        assert_not_modified(res, &strong).await;

        for different in ["\"other\"", "W/\"other\""] {
            let res = send(&router, Method::GET, path, Some("identity"), &[different]).await;
            assert_eq!(res.status(), StatusCode::OK);
            assert!(!res.headers().contains_key(header::CONTENT_ENCODING));
            assert_eq!(res.headers()[header::ETAG], strong.as_str());
            assert_eq!(bytes(res).await, expected);
        }

        let compressed = send(&router, Method::GET, path, Some("gzip"), &[]).await;
        assert_eq!(compressed.status(), StatusCode::OK);
        assert_eq!(compressed.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(compressed.headers()[header::VARY], "accept-encoding");
        assert_eq!(
            compressed.headers()[header::CONTENT_TYPE],
            "application/json"
        );
        let weak = compressed.headers()[header::ETAG]
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(weak, format!("W/{strong}"));
        let compressed_body = bytes(compressed).await;
        assert_ne!(compressed_body, expected);
        assert_eq!(
            gzip_proxy::decode_stored(&compressed_body),
            expected.as_ref()
        );
        emitted_weak_etags.push((path, weak.clone(), expected.clone()));

        let list = format!("\"other\", {weak}");
        for (encoding, validator) in [
            ("gzip", weak.as_str()),
            ("gzip", list.as_str()),
            ("gzip", "*"),
            ("identity", weak.as_str()),
            ("gzip", strong.as_str()),
        ] {
            let res = send(&router, Method::GET, path, Some(encoding), &[validator]).await;
            assert_not_modified(res, &strong).await;
        }

        for different in ["W/\"other\"", "\"other\""] {
            let res = send(&router, Method::GET, path, Some("gzip"), &[different]).await;
            assert_eq!(res.status(), StatusCode::OK);
            assert_eq!(res.headers()[header::CONTENT_ENCODING], "gzip");
            assert_eq!(res.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(res.headers()[header::ETAG], weak.as_str());
            assert_eq!(
                gzip_proxy::decode_stored(&bytes(res).await),
                expected.as_ref()
            );
        }

        let head_ok = send(&router, Method::HEAD, path, Some("gzip"), &["W/\"other\""]).await;
        assert_eq!(head_ok.status(), StatusCode::OK);
        assert_eq!(head_ok.headers()[header::ETAG], weak.as_str());
        assert!(bytes(head_ok).await.is_empty());

        let head_304 = send(&router, Method::HEAD, path, Some("gzip"), &[&weak]).await;
        assert_not_modified(head_304, &strong).await;
    }

    // Weak ETag from one document must not validate the other document.
    for (index, (path, weak, expected)) in emitted_weak_etags.iter().enumerate() {
        let other_weak = &emitted_weak_etags[1 - index].1;
        assert_ne!(weak, other_weak);
        let res = send(&router, Method::GET, path, Some("gzip"), &[other_weak]).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()[header::ETAG], weak.as_str());
        assert_eq!(
            gzip_proxy::decode_stored(&bytes(res).await),
            expected.as_ref()
        );
    }
}

#[test]
fn if_none_match_handles_obs_text_and_rejects_control_bytes_in_entity_tags() {
    let target = HeaderValue::from_static("\"abc\"");
    let mut valid = HeaderMap::new();
    valid.insert(
        header::IF_NONE_MATCH,
        HeaderValue::from_bytes(b"\"caf\xe9\", W/\"abc\"").unwrap(),
    );
    assert!(if_none_match(&valid, &target));
    assert_eq!(
        parse_entity_tag_list(b"\"bad\x7f\", W/\"abc\"", b"\"abc\""),
        None
    );
    assert_eq!(
        parse_entity_tag_list(b"\"bad\x00\", W/\"abc\"", b"\"abc\""),
        None
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_first_requests_and_second_requests_build_each_document_once() {
    // Nextest runs this test in its own process, exercising both cold statics.
    // The assertion also remains valid when cargo test shares process caches.
    let barrier = Arc::new(Barrier::new(65));
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..64 {
        let barrier = barrier.clone();
        tasks.spawn(async move {
            barrier.wait().await;
            let router = crate::rest::router();
            let path = PATHS[index % 2];
            let first = router.clone().oneshot(request(path)).await.unwrap();
            let second = router.oneshot(request(path)).await.unwrap();
            assert_eq!(first.status(), StatusCode::OK);
            assert_eq!(
                first.headers()[header::ETAG],
                second.headers()[header::ETAG]
            );
            assert_eq!(bytes(first).await, bytes(second).await);
        });
    }
    barrier.wait().await;
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
    assert_eq!(DOCUMENT_BUILDS.load(Ordering::SeqCst), 1);
    assert_eq!(AGENT_MANAGER_BUILDS.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warmed_document_burst_keeps_no_io_route_responsive() {
    tokio::task::spawn_blocking(warm).await.unwrap();
    let router: Router = crate::rest::router();
    let barrier = Arc::new(Barrier::new(66));
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..64 {
        let barrier = barrier.clone();
        let router = router.clone();
        tasks.spawn(async move {
            barrier.wait().await;
            assert_eq!(
                router
                    .oneshot(request(PATHS[index % 2]))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
        });
    }
    let probe_barrier = barrier.clone();
    let probe = tokio::spawn(async move {
        probe_barrier.wait().await;
        router
            .oneshot(request("/api/v1/conformance"))
            .await
            .unwrap()
    });
    let start = Instant::now();
    barrier.wait().await;
    assert_eq!(probe.await.unwrap().status(), StatusCode::OK);
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(50),
        "probe took {elapsed:?}"
    );
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
}

#[tokio::test]
async fn report_uncached_build_cost_and_warmed_request_timing() {
    for (index, path) in PATHS.into_iter().enumerate() {
        let start = Instant::now();
        let bytes = fresh_bytes(index);
        eprintln!(
            "{path} uncached_build_and_serialize={:?} bytes={}",
            start.elapsed(),
            bytes.len()
        );
    }
    let start = Instant::now();
    tokio::task::spawn_blocking(warm).await.unwrap();
    eprintln!("startup_warm={:?}", start.elapsed());
    let router = crate::rest::router();
    for path in PATHS {
        let mut elapsed = Vec::new();
        for _ in 0..256 {
            let start = Instant::now();
            let response = router.clone().oneshot(request(path)).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let _body = bytes(response).await;
            elapsed.push(start.elapsed());
        }
        elapsed.sort_unstable();
        eprintln!("{path} warmed_request_p99={:?}", elapsed[253]);
        assert!(elapsed[253] < Duration::from_millis(5));
    }
}

#[test]
fn serialization_failure_cannot_produce_a_cache() {
    struct Broken;
    impl Serialize for Broken {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("broken document fixture"))
        }
    }
    assert!(std::panic::catch_unwind(|| CachedDocument::new(&Broken)).is_err());
}
