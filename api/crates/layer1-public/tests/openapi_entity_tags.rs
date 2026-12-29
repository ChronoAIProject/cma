use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderValue, Request, StatusCode},
};
use tower::ServiceExt;

#[tokio::test]
async fn openapi_entity_tags_preserve_decoding_and_refusal_precedence() {
    let router = layer1_public::rest::router();
    for path in ["/openapi.json", "/agent-manager/openapi.json"] {
        let response = router
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let etag = response.headers()[header::ETAG].clone();
        let document = to_bytes(response.into_body(), usize::MAX).await.unwrap();

        let cases: &[(&[u8], bool)] = &[
            (b"\"!\"", true),
            (b"\"#~\"", true),
            (b"\"\x80\xff\"", true),
            (b"\"\"", true),
            (b"W/\"a,b\"", true),
            (b"\"a\\b\"", true),
            (b"\" \"", false),
            (b"\"\t\"", false),
            (b"w/\"other\"", false),
            (b"W/ \"other\"", false),
            (b"WW/\"other\"", false),
            (b"\"unterminated", false),
            (b"\"a\\\"b\"", false),
            (b"\"other\"tail", false),
        ];
        for &(candidate, valid) in cases {
            for match_first in [false, true] {
                let mut validator = Vec::new();
                if match_first {
                    validator.extend_from_slice(etag.as_bytes());
                    validator.extend_from_slice(b", ");
                    validator.extend_from_slice(candidate);
                } else {
                    validator.extend_from_slice(candidate);
                    validator.extend_from_slice(b", W/");
                    validator.extend_from_slice(etag.as_bytes());
                }
                let request = Request::get(path)
                    .header(
                        header::IF_NONE_MATCH,
                        HeaderValue::from_bytes(&validator).unwrap(),
                    )
                    .body(Body::empty())
                    .unwrap();
                let response = router.clone().oneshot(request).await.unwrap();
                assert_eq!(response.headers()[header::ETAG], etag);
                assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
                if valid {
                    assert_eq!(response.status(), StatusCode::NOT_MODIFIED, "{candidate:?}");
                    assert!(!response.headers().contains_key(header::CONTENT_TYPE));
                    assert!(to_bytes(response.into_body(), usize::MAX)
                        .await
                        .unwrap()
                        .is_empty());
                } else {
                    assert_eq!(response.status(), StatusCode::OK, "{candidate:?}");
                    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
                    assert_eq!(
                        to_bytes(response.into_body(), usize::MAX).await.unwrap(),
                        document
                    );
                }
            }
        }
    }
}
