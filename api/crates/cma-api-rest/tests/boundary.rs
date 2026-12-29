use cma_api_rest::parse_entity_tag;

type ParseEntityTag = fn(&[u8]) -> Option<(&[u8], &[u8])>;

#[test]
fn entity_tag_returns_the_exact_quoted_tag_and_suffix() {
    let parse: ParseEntityTag = parse_entity_tag;
    let cases: &[(&[u8], &[u8], &[u8])] = &[
        (b"\"\"", b"\"\"", b""),
        (b"W/\"\"", b"\"\"", b""),
        (b"\"\"\"", b"\"\"", b"\""),
        (b"W/\"A#~\x80\xff\", \"Z\"", b"\"A#~\x80\xff\"", b", \"Z\""),
        (b"\"a,b\\c\"W/\"other\"", b"\"a,b\\c\"", b"W/\"other\""),
        (b"\"!\"\x00\x7f", b"\"!\"", b"\x00\x7f"),
        (b"\"x\\\"tail", b"\"x\\\"", b"tail"),
    ];
    for &(input, tag, rest) in cases {
        assert_eq!(parse(input), Some((tag, rest)), "{input:?}");
    }

    for byte in u8::MIN..=u8::MAX {
        let input = [b'"', byte, b'"'];
        let expected = match byte {
            34 => Some((&input[..2], &input[2..])),
            33 | 35..=126 | 128..=255 => Some((&input[..], &input[3..])),
            _ => None,
        };
        assert_eq!(parse(&input), expected, "byte {byte:#04x}");
    }

    let refused: &[&[u8]] = &[
        b"",
        b"W",
        b"W/",
        b"W/\"",
        b"W/W/\"x\"",
        b"w/\"x\"",
        b"W \"x\"",
        b"W/ \"x\"",
        b" \"x\"",
        b"\"x",
        b"\"ok then bad\x7f\"",
        b"\"ok then bad\x00\"",
    ];
    for &input in refused {
        assert_eq!(parse(input), None, "{input:?}");
    }
}

use axum::{
    body::to_bytes,
    extract::FromRequestParts,
    http::{header, HeaderMap, HeaderValue, Request, StatusCode},
    response::IntoResponse,
};
use cma_api_rest::{
    cached_document::CachedDocument,
    operator_key_valid,
    rest::{pagination::PageParams, IdempotencyKey, IdempotencyProblem},
};
use serde_json::json;

#[test]
fn resource_page_preserves_default_bounds_and_refusal_order() {
    let first = PageParams::default().into_request().unwrap();
    assert_eq!(first.limit, 50);
    assert_eq!(first.cursor, None);
    let provided = PageParams {
        limit: Some(200),
        cursor: Some("opaque/cursor".into()),
    }
    .into_request()
    .unwrap();
    assert_eq!(provided.limit, 200);
    assert_eq!(provided.cursor.as_deref(), Some("opaque/cursor"));

    for (limit, cursor, expected) in [
        (0, "", "page limit must be between 1 and 200"),
        (201, "opaque", "page limit must be between 1 and 200"),
        (1, "", "page cursor must not be empty"),
    ] {
        let error = PageParams {
            limit: Some(limit),
            cursor: Some(cursor.into()),
        }
        .into_request()
        .unwrap_err();
        assert!(matches!(error, layer2_core::CoreError::InvalidRequest(text) if text == expected));
    }
}

#[tokio::test]
async fn entity_tag_precondition_preserves_validator_precedence() {
    let document = CachedDocument::new(&json!({"ready": true}));
    let etag = document.etag().to_str().unwrap();
    let weak = format!("W/{etag}");
    let matched_and_malformed = format!("{etag}, \"not closed");
    for (validators, status) in [
        (vec![], 200),
        (vec!["\t * "], 304),
        (vec!["*", etag], 200),
        (vec![" , ", &weak, " , "], 304),
        (vec![&matched_and_malformed], 200),
        (vec![etag, "malformed"], 200),
        (vec!["malformed", etag], 200),
    ] {
        let mut headers = HeaderMap::new();
        for value in validators {
            headers.append(header::IF_NONE_MATCH, HeaderValue::from_str(value).unwrap());
        }
        let response = document.response(&headers);
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::ETAG], etag);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
        if status == 304 {
            assert!(!response.headers().contains_key(header::CONTENT_TYPE));
            assert!(to_bytes(response.into_body(), 100)
                .await
                .unwrap()
                .is_empty());
        } else {
            assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(
                to_bytes(response.into_body(), 100).await.unwrap(),
                br#"{"ready":true}"#.as_slice()
            );
        }
    }
}

#[tokio::test]
async fn operation_key_headers_preserve_wire_refusals() {
    async fn extract(values: &[&str]) -> Result<IdempotencyKey, IdempotencyProblem> {
        let mut request = Request::builder().method("POST").uri("/api/v1/agents");
        for value in values {
            request = request.header("idempotency-key", *value);
        }
        let (mut parts, ()) = request.body(()).unwrap().into_parts();
        IdempotencyKey::from_request_parts(&mut parts, &()).await
    }

    let max = "x".repeat(255);
    let over = "x".repeat(256);
    assert!(matches!(extract(&[]).await, Ok(key) if key.value().is_none()));
    assert!(matches!(extract(&["~"]).await, Ok(key) if key.value() == Some("~")));
    assert!(matches!(extract(&[&max]).await, Ok(key) if key.value() == Some(max.as_str())));
    for invalid in [
        vec![""],
        vec!["with space"],
        vec![over.as_str()],
        vec!["same", "same"],
    ] {
        assert!(matches!(
            extract(&invalid).await,
            Err(IdempotencyProblem::Invalid)
        ));
    }
    let Ok(absent) = extract(&[]).await else {
        panic!("optional key should be absent");
    };
    assert!(matches!(
        absent.into_required_value(),
        Err(IdempotencyProblem::Missing)
    ));
    assert!(cma_api_rest::key_allowed(false, false, false, true, false));
    assert!(cma_api_rest::key_allowed(true, true, true, false, true));
    assert!(!cma_api_rest::key_allowed(true, true, true, false, false));
    assert!(!cma_api_rest::key_allowed(true, true, true, true, true));
    assert!(!cma_api_rest::key_allowed(true, true, false, false, true));
    assert!(!cma_api_rest::key_allowed(true, false, true, false, true));
}

#[test]
fn operator_idempotency_key_retains_its_distinct_limit() {
    assert!(operator_key_valid(b"~"));
    assert!(operator_key_valid(&[b'A'; 128]));
    assert!(!operator_key_valid(&[b'A'; 129]));
    assert!(!operator_key_valid(b""));
    assert!(!operator_key_valid(b"only one key"));
    assert!(!operator_key_valid(b"\x80"));
}

#[tokio::test]
async fn operation_key_refusals_render_exact_status_and_problem_code() {
    for (refusal, status, slug, code, detail) in [
        (IdempotencyProblem::Missing, 400, "missing-idempotency-key", "missing_idempotency_key",
            "This operation requires an Idempotency-Key header."),
        (IdempotencyProblem::Invalid, 400, "invalid-idempotency-key", "invalid_idempotency_key",
            "Idempotency-Key must contain between 1 and 255 visible ASCII bytes."),
        (IdempotencyProblem::Pending, 409, "idempotency-in-flight", "idempotency_in_flight",
            "An operation with this Idempotency-Key is still in progress. Retry shortly."),
        (IdempotencyProblem::RecoveryRequired, 409, "idempotency-recovery-required", "idempotency_recovery_required",
            "The previous execution ended without a replay receipt. This Idempotency-Key remains fenced unless the original execution records its exact result; manual review of durable state is required."),
        (IdempotencyProblem::Reused, 422, "idempotency-key-reused", "idempotency_key_reused",
            "This Idempotency-Key already names a different request."),
    ] {
        let response = refusal.into_response();
        assert_eq!(response.status(), StatusCode::from_u16(status).unwrap());
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/problem+json");
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            json!({
                "type": format!("https://spec.chrono-ai.fun/cma/1.0/problems/{slug}"),
                "title": slug.replace('-', " "),
                "status": status,
                "detail": detail,
                "code": code
            })
        );
    }
}

#[tokio::test]
async fn http_refusal_mapping_keeps_retry_bounds_and_wire_metadata() {
    use cma_api_rest::rest::HttpProblem;

    let cases = [
        (
            HttpProblem::RequestBudgetUnavailable,
            503,
            None,
            "request_budget_unavailable",
        ),
        (HttpProblem::RequestTooLarge, 413, None, "request_too_large"),
        (
            HttpProblem::RateLimited {
                retry_after_seconds: 0,
            },
            429,
            Some("1"),
            "rate_limited",
        ),
        (
            HttpProblem::RateLimited {
                retry_after_seconds: u64::MAX,
            },
            429,
            Some("18446744073709551615"),
            "rate_limited",
        ),
        (
            HttpProblem::PublicStreamCapacityExhausted,
            429,
            Some("1"),
            "public_stream_capacity_exhausted",
        ),
        (
            HttpProblem::RuntimeRequestCapacityExhausted,
            429,
            Some("1"),
            "runtime_request_capacity_exhausted",
        ),
        (
            HttpProblem::RuntimeStreamCapacityExhausted,
            429,
            Some("1"),
            "runtime_stream_capacity_exhausted",
        ),
        (
            HttpProblem::SandboxBackendUnavailable,
            503,
            None,
            "sandbox_backend_unavailable",
        ),
        (
            HttpProblem::RelayObserverCapacityExhausted,
            429,
            Some("1"),
            "relay_observer_capacity_exhausted",
        ),
        (
            HttpProblem::RelayCapacityExhausted,
            429,
            Some("1"),
            "relay_capacity_exhausted",
        ),
        (
            HttpProblem::BufferedReadCapacityExhausted,
            429,
            Some("1"),
            "buffered_read_capacity_exhausted",
        ),
        (HttpProblem::NotFound, 404, None, "not_found"),
        (
            HttpProblem::MethodNotAllowed,
            405,
            None,
            "method_not_allowed",
        ),
    ];
    for (problem, status, retry, code) in cases {
        let response = problem.into_response();
        assert_eq!(response.status(), status);
        assert_eq!(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .map(|value| value.to_str().unwrap()),
            retry
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/problem+json"
        );
        let bytes = to_bytes(response.into_body(), 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["status"], status);
        assert_eq!(json["code"], code);
    }
}

#[test]
fn request_preferences_match_exact_public_tokens() {
    use cma_api_rest::{request_preferences, tool_exit_codes};

    let mut headers = HeaderMap::new();
    assert!(!tool_exit_codes(&headers));

    headers.append(
        "prefer",
        HeaderValue::from_static("cma-tool-exit-codes-extra"),
    );
    assert!(!tool_exit_codes(&headers));

    headers.append(
        "prefer",
        HeaderValue::from_static("respond-async, CMA-TOOL-EXIT-CODES "),
    );
    assert!(tool_exit_codes(&headers));
    assert!(request_preferences(&headers, "respond-async"));
    assert!(!request_preferences(&headers, "cma-tool-output"));
}

#[test]
fn focused_openapi_keeps_selected_methods_and_reachable_schemas() {
    use cma_api_rest::rest::openapi::project_agent_manager;

    let retained = json!({"tags":["agents"], "responses": {
        "200": {"content": {"application/json": {"schema": {"$ref": "#/components/schemas/Agent"}}}}
    }});
    let full = json!({
        "info": {"title": "Full"},
        "paths": {
            "/agents": {"get": retained, "post": {"tags": ["other"]}},
            "/other": {"get": {"tags": ["other"]}}
        },
        "components": {"schemas": {
            "Agent": {"properties": {"owner": {"$ref": "#/components/schemas/Owner"}}},
            "Owner": {"type": "string"},
            "Other": {"type": "boolean"}
        }},
        "tags": [{"name": "agents", "description": "Agent resources"}, {"name": "other"}]
    });

    let focused = project_agent_manager(full, &[("/agents", &["get"])]);
    assert_eq!(focused["info"]["title"], "CMA Agent Manager API");
    assert_eq!(focused["servers"][0]["url"], "/");
    assert_eq!(focused["paths"], json!({"/agents": {"get": retained}}));
    assert_eq!(
        focused["tags"],
        json!([{"name": "agents", "description": "Agent resources"}])
    );
    assert_eq!(
        focused["components"],
        json!({"schemas": {
            "Agent": {"properties": {"owner": {"$ref": "#/components/schemas/Owner"}}},
            "Owner": {"type": "string"}
        }})
    );
}

#[test]
fn authorization_helpers_preserve_projection_rules() {
    use cma_api_rest::{
        guild_share_person_allowed, live_event_allowed, owner_session_authority,
        profile_reader_allowed, profile_revision_visible, rest::desktop_origin_permitted,
    };

    assert!(live_event_allowed(false, false));
    assert!(live_event_allowed(true, true));
    assert!(!live_event_allowed(true, false));

    let origins = ["https://cma.example".to_owned()];
    let mut headers = HeaderMap::new();
    assert!(desktop_origin_permitted(&headers, &origins));
    headers.insert(header::COOKIE, HeaderValue::from_static("fixture=value"));
    assert!(!desktop_origin_permitted(&headers, &origins));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://other.example"),
    );
    assert!(!desktop_origin_permitted(&headers, &origins));
    headers.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://cma.example"),
    );
    assert!(desktop_origin_permitted(&headers, &origins));
    headers.append(
        header::ORIGIN,
        HeaderValue::from_static("https://cma.example"),
    );
    assert!(!desktop_origin_permitted(&headers, &origins));

    assert!(profile_reader_allowed(true, false));
    assert!(profile_reader_allowed(false, true));
    assert!(!profile_reader_allowed(false, false));
    assert!(profile_revision_visible(true, false, false, true));
    assert!(profile_revision_visible(false, true, true, false));
    assert!(!profile_revision_visible(false, true, true, true));
    assert!(!profile_revision_visible(false, true, false, false));

    assert_eq!(owner_session_authority(false, Some("owner")), Some("owner"));
    assert_eq!(owner_session_authority(true, Some("owner")), None);
    assert_eq!(owner_session_authority::<&str>(false, None), None);
    assert!(guild_share_person_allowed(true, false, true, false));
    assert!(guild_share_person_allowed(true, false, false, true));
    assert!(!guild_share_person_allowed(true, true, true, true));
    assert!(!guild_share_person_allowed(true, false, false, false));
    assert!(guild_share_person_allowed(false, false, false, false));
}

#[test]
fn rest_text_and_body_rules_preserve_parser_limits() {
    use cma_api_rest::{
        read_idempotent_body,
        rest::{creation_outcomes::lower_hex, is_embed_identifier},
    };

    assert!(lower_hex("ab09", 4));
    assert!(!lower_hex("Ab09", 4));
    assert!(!lower_hex("ab09", 5));
    assert!(!lower_hex("ab0g", 4));

    assert!(read_idempotent_body(true, false));
    assert!(read_idempotent_body(false, true));
    assert!(!read_idempotent_body(false, false));

    assert!(is_embed_identifier("A9-_"));
    assert!(is_embed_identifier(&"a".repeat(128)));
    assert!(!is_embed_identifier(""));
    assert!(!is_embed_identifier(&"a".repeat(129)));
    assert!(!is_embed_identifier("a/b"));
    assert!(!is_embed_identifier("référence"));
}
