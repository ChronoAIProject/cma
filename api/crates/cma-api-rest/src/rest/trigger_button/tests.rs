use super::super::trigger_assets_test_support::{
    Fixture, ORIGIN, OWNER_SECRET, PLACEMENT_ID, PUBLIC_ID,
};
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use tower::ServiceExt;

fn frame(query: &str) -> Request<Body> {
    Request::get(format!(
        "/api/v1/triggers/public/{PUBLIC_ID}/button/{PLACEMENT_ID}{query}"
    ))
    .header(header::REFERER, "https://docs.example/")
    .header("sec-fetch-mode", "navigate")
    .header("sec-fetch-dest", "iframe")
    .body(Body::empty())
    .unwrap()
}

fn submit() -> Request<Body> {
    Request::post(format!(
        "/api/v1/triggers/public/{PUBLIC_ID}/open/{PLACEMENT_ID}"
    ))
    .header(header::ORIGIN, ORIGIN)
    .header(header::REFERER, format!("{ORIGIN}/"))
    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
    .header("sec-fetch-mode", "navigate")
    .header("sec-fetch-dest", "document")
    .header("sec-fetch-site", "same-origin")
    .body(Body::empty())
    .unwrap()
}

#[tokio::test]
async fn frame_keeps_code_static_and_does_not_record_intent() {
    let app = Fixture::no_review().router();
    for (query, label) in [
        ("", "Open in CMA"),
        ("?lang=zh", "在 CMA 中打开"),
        ("?label=try", "Try with CMA"),
        ("?label=try&lang=zh", "试用 CMA"),
    ] {
        let res = app.clone().oneshot(frame(query)).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(!res.headers().contains_key(header::SET_COOKIE));
        let policy = res.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(policy.contains("frame-ancestors https://docs.example;"));
        assert!(!policy.contains("unsafe-inline"));
        let bytes = to_bytes(res.into_body(), 8192).await.unwrap();
        let html = std::str::from_utf8(&bytes).unwrap();
        for tag in ["script", "style"] {
            let inline = html
                .split_once(&format!("<{tag}>"))
                .unwrap()
                .1
                .split_once(&format!("</{tag}>"))
                .unwrap()
                .0;
            let digest = STANDARD.encode(Sha256::digest(inline));
            assert!(policy.contains(&format!("{tag}-src 'sha256-{digest}'")));
        }
        assert!(!html.contains(OWNER_SECRET));
        assert!(html.contains(&format!("</svg>{label}</button>")));
        assert!(!html.contains("<script src="));
    }
}

#[tokio::test]
async fn deny_unregistered_or_direct_frame_navigation() {
    let app = Fixture::no_review().router();
    for (key, value) in [
        ("referer", ""),
        ("referer", "http://docs.example/"),
        ("referer", "https://docs.example.evil.example/"),
        ("referer", "https://docs.example:8443/"),
        ("origin", "https://elsewhere.example"),
        ("sec-fetch-dest", "document"),
        ("sec-fetch-mode", "cors"),
        ("purpose", "prefetch"),
        ("sec-purpose", "prerender"),
    ] {
        let mut request = frame("");
        request.headers_mut().insert(key, value.parse().unwrap());
        let res = app.clone().oneshot(request).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{key} {value}");
        assert!(!res.headers().contains_key(header::SET_COOKIE));
    }
    let mut duplicate = frame("");
    duplicate
        .headers_mut()
        .append(header::REFERER, "https://docs.example/".parse().unwrap());
    assert_eq!(
        app.clone().oneshot(duplicate).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    for query in ["?label=%3Cscript%3E", "?lang=zh&lang=en", "?origin=other"] {
        assert_eq!(
            app.clone().oneshot(frame(query)).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
}

#[test]
fn csp_allows_one_https_host_and_port() {
    assert_eq!(
        https_origin("https://docs.example:8443/readme").as_deref(),
        Some("https://docs.example:8443")
    );
    for source in [
        "https://*.example",
        "https://docs.example;script-src",
        "https://user@docs.example",
        "http://docs.example",
    ] {
        assert_eq!(https_origin(source), None);
    }
}

#[tokio::test]
async fn same_origin_form_records_only_a_deliberate_non_review_click() {
    for gesture in [false, true] {
        let app = Fixture::no_review().router();
        let mut request = submit();
        if gesture {
            request
                .headers_mut()
                .insert("sec-fetch-user", "?1".parse().unwrap());
        } else {
            let page = format!(
                "{ORIGIN}/api/v1/triggers/public/{PUBLIC_ID}/button/{PLACEMENT_ID}?lang=zh"
            );
            request
                .headers_mut()
                .insert(header::REFERER, page.parse().unwrap());
        }
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            response.headers()[header::LOCATION],
            format!("/t/{PUBLIC_ID}/{PLACEMENT_ID}")
        );
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.ends_with("; Path=/; Max-Age=600; HttpOnly; SameSite=Strict; Secure"));
        let consume = |cookie: &str| {
            Request::post(format!("/api/v1/triggers/public/{PUBLIC_ID}/entry-intent"))
                .header(header::ORIGIN, ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, cookie.split(';').next().unwrap())
                .body(Body::empty())
                .unwrap()
        };
        let consumed = app.clone().oneshot(consume(cookie)).await.unwrap();
        let cleared = consumed.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cleared.contains("Max-Age=0"));
        let next = app.clone().oneshot(consume(cleared)).await.unwrap();
        let message = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).unwrap();
        assert_eq!(
            message(&to_bytes(consumed.into_body(), 2048).await.unwrap())["placement_id"],
            PLACEMENT_ID
        );
        assert_eq!(
            message(&to_bytes(next.into_body(), 2048).await.unwrap())["accepted"],
            false
        );
    }
    for fixture in [
        Fixture::retired_trigger(),
        Fixture::retired_placement(),
        Fixture::draft(),
    ] {
        for request in [submit(), frame("")] {
            let response = fixture.router().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert!(!response.headers().contains_key(header::LOCATION));
        }
    }
    let response = Fixture::published()
        .router()
        .oneshot(submit())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(response.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
}

#[tokio::test]
async fn malformed_and_speculative_posts_are_inert() {
    let fixture = Fixture::no_review();
    let app = fixture.router();
    for (header, value) in [
        ("origin", "https://docs.example"),
        ("origin", "null"),
        ("referer", "https://docs.example/"),
        (
            "referer",
            "https://cma.example/api/v1/triggers/public/pub_example/button/plc_other",
        ),
        ("referer", "https://cma.example/unknown"),
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-user", "?0"),
        ("sec-fetch-mode", "cors"),
        ("sec-fetch-dest", "iframe"),
        ("sec-purpose", "prefetch"),
        ("purpose", "prerender"),
        ("content-type", "application/json"),
    ] {
        for operation in ["remove", "replace", "duplicate"] {
            let mut request = submit();
            let headers = request.headers_mut();
            match operation {
                "remove" => {
                    if headers.remove(header).is_none() {
                        continue;
                    }
                }
                "replace" => {
                    headers.insert(header, value.parse().unwrap());
                }
                _ => {
                    let Some(existing) = headers.get(header).cloned() else {
                        continue;
                    };
                    headers.append(header, existing);
                }
            }
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(
                response.status(),
                StatusCode::FORBIDDEN,
                "{operation} {header}"
            );
            assert!(!response.headers().contains_key(header::LOCATION));
            assert!(!response.headers().contains_key(header::SET_COOKIE));
        }
    }
    assert_eq!(fixture.store.public_lookups(), 0);
}

#[tokio::test]
async fn button_referrer_binds_exact_trigger_and_placement_before_decoding_options() {
    let app = Fixture::no_review().router();
    let page = format!("{ORIGIN}/api/v1/triggers/public/{PUBLIC_ID}/button/{PLACEMENT_ID}");
    let root = format!("{ORIGIN}/");
    for (referer, expected) in [
        (root, StatusCode::SEE_OTHER),
        (page.clone(), StatusCode::SEE_OTHER),
        (format!("{page}?lang=zh&label=try"), StatusCode::SEE_OTHER),
        (format!("{page}?lang=en&lang=zh"), StatusCode::FORBIDDEN),
        (format!("{page}?extra=1"), StatusCode::FORBIDDEN),
        (format!("{page}/"), StatusCode::FORBIDDEN),
        (page.replace(PUBLIC_ID, "pub_other"), StatusCode::FORBIDDEN),
        (
            page.replace(PLACEMENT_ID, "plc_other"),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let mut request = submit();
        request
            .headers_mut()
            .insert(header::REFERER, HeaderValue::from_str(&referer).unwrap());
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected, "{referer}");
        assert_eq!(
            response.headers().contains_key(header::SET_COOKIE),
            expected == StatusCode::SEE_OTHER
        );
    }
}

#[tokio::test]
async fn repeated_or_unreadable_button_referrer_never_issues_intent() {
    let app = Fixture::no_review().router();
    let matching = HeaderValue::from_str(&format!("{ORIGIN}/")).unwrap();
    let unreadable = HeaderValue::from_bytes(b"\x80").unwrap();
    for fields in [
        vec![unreadable.clone()],
        vec![matching.clone(), unreadable.clone()],
        vec![unreadable, matching.clone()],
        vec![matching.clone(), matching],
    ] {
        let mut request = submit();
        request.headers_mut().remove(header::REFERER);
        for value in fields {
            request.headers_mut().append(header::REFERER, value);
        }
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(!response.headers().contains_key(header::SET_COOKIE));
    }
}

#[tokio::test]
async fn button_origin_accepts_only_literal_https_hosts() {
    let app = Fixture::no_review().router();
    for (input, expected) in [
        ("https://docs.example/path", StatusCode::OK),
        ("http://docs.example/path", StatusCode::FORBIDDEN),
        ("https://actor@docs.example/path", StatusCode::FORBIDDEN),
        ("https://:password@docs.example/path", StatusCode::FORBIDDEN),
        ("https://[::1]/path", StatusCode::FORBIDDEN),
        ("https://*.example/path", StatusCode::FORBIDDEN),
        ("file:///path", StatusCode::FORBIDDEN),
    ] {
        let mut request = frame("");
        request
            .headers_mut()
            .insert(header::REFERER, HeaderValue::from_static(input));
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
}
