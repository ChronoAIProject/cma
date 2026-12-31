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
    use cma_api_rest::profile_page_limit;
    assert_eq!(profile_page_limit(None, false), Some(100));
    assert_eq!(profile_page_limit(Some(1), false), Some(1));
    assert_eq!(profile_page_limit(Some(200), false), Some(200));
    assert_eq!(profile_page_limit(Some(0), false), None);
    assert_eq!(profile_page_limit(Some(201), false), None);
    assert_eq!(profile_page_limit(None, true), None);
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
    assert!(cma_api_rest::validator_fields(
        &[etag.as_bytes()],
        weak.as_bytes()
    ));
    assert!(!cma_api_rest::validator_fields(
        &[b"*", etag.as_bytes()],
        weak.as_bytes()
    ));
    let matched_and_malformed = format!("{etag}, \"not closed");
    for (validators, status) in [
        (vec![], 200),
        (vec!["\t * "], 304),
        (vec!["*", etag], 200),
        (vec![" , ", &weak, " , "], 304),
        (vec![&matched_and_malformed], 200),
        (vec![etag, "malformed"], 200),
        (vec!["malformed", etag], 200),
        (vec![etag, "malformed", etag], 200),
        (vec![etag, "*"], 200),
        (vec!["", &weak, ""], 304),
        (vec!["", "", ""], 200),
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
    use cma_api_rest::preference::{is_whitespace, lower, matches_preference};
    use cma_api_rest::{request_preferences, tool_exit_codes};
    assert!(matches_preference(b"  RESPOND-ASYNC\t", b"respond-async"));
    assert!(!matches_preference(
        b"respond-async-extra",
        b"respond-async"
    ));
    assert!(is_whitespace(b'\t'));
    assert!(!is_whitespace(b'A'));
    assert_eq!(lower(b'Z'), b'z');
    assert_eq!(lower(b'-'), b'-');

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
    assert!(!request_preferences(
        &headers,
        "respond-async, CMA-TOOL-EXIT-CODES"
    ));
    assert!(!request_preferences(&headers, " respond-async"));
    headers.append("prefer", HeaderValue::from_static(", ,\tWAIT=2\t,"));
    assert!(request_preferences(&headers, "wait=2"));
    assert!(request_preferences(&headers, ""));
    let mut opaque = HeaderMap::new();
    opaque.insert(
        "prefer",
        HeaderValue::from_bytes(b"cma-tool-exit-codes,\xff").unwrap(),
    );
    assert!(!tool_exit_codes(&opaque));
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
    let methods = ["get", "post"];
    assert!(cma_api_rest::contains_method("get", &methods));
    assert!(!cma_api_rest::contains_method("get-extra", &methods));
    let selected = ["get"];
    assert!(cma_api_rest::keep_path_item(
        "parameters",
        &methods,
        &selected
    ));
    assert!(cma_api_rest::keep_path_item("x-extra", &methods, &selected));
    assert!(!cma_api_rest::keep_path_item("post", &methods, &selected));
    assert!(cma_api_rest::keep_path_item("get", &methods, &selected));
    assert!(!cma_api_rest::selected_path(
        "/agents/id",
        &[("/agents", 0)]
    ));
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
    assert!(!cma_api_rest::guild_subject_allowed(
        Some("owner"),
        false,
        Some("other"),
        None
    ));
    assert!(cma_api_rest::guild_subject_allowed(
        Some("owner"),
        false,
        None,
        Some("owner")
    ));
    assert!(!cma_api_rest::guild_subject_allowed(
        Some("owner"),
        true,
        Some("owner"),
        None
    ));
    assert!(!cma_api_rest::revision_reader_allowed(
        "owner", "other", true, true, true
    ));
    assert!(cma_api_rest::revision_reader_allowed(
        "owner", "owner", false, false, true
    ));
    assert!(!cma_api_rest::desktop_header_allowed(
        1, None, &origins, false
    ));
    assert!(cma_api_rest::desktop_header_allowed(
        1,
        Some("https://cma.example"),
        &origins,
        true
    ));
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

#[test]
fn activity_request_plan_preserves_refusal_order_and_public_fields() {
    use cma_api_rest::{
        request_activity_plan, OutcomeCodeEdit, RequestActivity, RequestActivityPlan,
    };

    let request = RequestActivity {
        actor: Some("owner"),
        expected_actor: Some("owner"),
        method: Some("PATCH"),
        route: Some(b"/api/v1/resources/{id}"),
        channel: Some("service"),
        status: Some(599),
        outcome_code: Some("internal_domain_refusal"),
        unconfirmed_code: "outcome_unconfirmed",
    };
    assert_eq!(
        request_activity_plan(RequestActivity {
            expected_actor: Some("different"),
            method: None,
            ..request
        }),
        RequestActivityPlan::RefuseActor
    );
    assert_eq!(
        request_activity_plan(RequestActivity {
            method: Some("OPTIONS"),
            ..request
        }),
        RequestActivityPlan::ScrubAndRefuseMethod
    );
    assert_eq!(
        request_activity_plan(RequestActivity { ..request }),
        RequestActivityPlan::ScrubAndPublish {
            keep_route: true,
            keep_channel: true,
            status: Some(599),
            outcome: OutcomeCodeEdit::Status(599),
        }
    );
    assert_eq!(
        request_activity_plan(RequestActivity {
            route: Some(b"/api/v1/resources?id=secret"),
            channel: Some("other"),
            status: Some(600),
            ..request
        }),
        RequestActivityPlan::ScrubAndPublish {
            keep_route: false,
            keep_channel: false,
            status: None,
            outcome: OutcomeCodeEdit::Unconfirmed,
        }
    );
    assert_eq!(
        request_activity_plan(RequestActivity {
            status: Some(100),
            outcome_code: Some("outcome_unconfirmed"),
            ..request
        }),
        RequestActivityPlan::ScrubAndPublish {
            keep_route: true,
            keep_channel: true,
            status: Some(100),
            outcome: OutcomeCodeEdit::Keep,
        }
    );
    let mut route = Some("private route");
    let mut channel = Some("unreviewed channel");
    let mut status = Some(600);
    cma_api_rest::publish_activity_fields(
        &mut route,
        &mut channel,
        &mut status,
        Some("unknown"),
        false,
        false,
        None,
    );
    assert_eq!((route, channel, status), (Some("unknown"), None, None));
    cma_api_rest::publish_activity_fields(
        &mut route,
        &mut channel,
        &mut status,
        None,
        true,
        true,
        Some(204),
    );
    assert_eq!((route, channel, status), (Some("unknown"), None, Some(204)));
    for (expected_actor, method, should_scrub) in [
        ("other", Some("GET"), false),
        ("owner", None, true),
        ("owner", Some("PATCH"), true),
    ] {
        let mut context = Some("target");
        let mut request_id = Some("request");
        let mut actor_scope = Some("scope");
        let mut credential_kind = Some("credential");
        let plan = cma_api_rest::scrub_request_activity(
            RequestActivity {
                expected_actor: Some(expected_actor),
                method,
                ..request
            },
            &mut context,
            &mut request_id,
            &mut actor_scope,
            &mut credential_kind,
        );
        assert_eq!(plan == RequestActivityPlan::RefuseActor, !should_scrub);
        assert_eq!(context, (!should_scrub).then_some("target"));
        assert_eq!(request_id, (!should_scrub).then_some("request"));
        assert_eq!(actor_scope, (!should_scrub).then_some("scope"));
        assert_eq!(credential_kind, (!should_scrub).then_some("credential"));
    }
}

#[tokio::test]
async fn attachment_ticket_is_consumed_on_resource_refusal() {
    use cma_api_rest::{ticket_redeemable, AttachmentClaim, AttachmentTickets};
    use layer2_core::{Authorization, Caller, SubjectId};

    let caller = Caller::new(SubjectId::new("owner"), Authorization::none());
    let tickets = AttachmentTickets::in_memory();
    let wrong_resource = tickets
        .issue(&caller, "sandbox-A", AttachmentClaim::Exclusive)
        .await
        .unwrap();
    assert!(tickets
        .redeem(&wrong_resource.value, "sandbox-a")
        .await
        .unwrap()
        .is_none());
    assert!(tickets
        .redeem(&wrong_resource.value, "sandbox-A")
        .await
        .unwrap()
        .is_none());

    let right_resource = tickets
        .issue(&caller, "sandbox-A", AttachmentClaim::Takeover)
        .await
        .unwrap();
    let redeemed = tickets
        .redeem(&right_resource.value, "sandbox-A")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(redeemed.caller.subject.as_str(), "owner");
    assert_eq!(redeemed.claim, AttachmentClaim::Takeover);
    assert!(tickets
        .redeem(&right_resource.value, "sandbox-A")
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        cma_api_rest::ticket_payload(true, "sandbox-A", "sandbox-A", "owner", 7, "claim"),
        Some(("owner", 7, "claim"))
    );
    assert_eq!(
        cma_api_rest::ticket_payload(false, "sandbox-A", "sandbox-A", "owner", 7, "claim"),
        None
    );
    assert_eq!(
        cma_api_rest::ticket_payload(true, "sandbox-A", "sandbox-B", "owner", 7, "claim"),
        None
    );
    assert!(!ticket_redeemable(false, "sandbox-A", "sandbox-A"));
}

#[tokio::test]
async fn attachment_ticket_store_outcomes_preserve_custody_and_expiry() {
    use cma_api_rest::{
        redeem_taken_attachment_ticket, AttachmentClaim, AttachmentTickets, StoredTicket,
        TakenAttachmentTicket, TicketId, TicketStore,
    };
    use layer2_core::{Authorization, StoreError, SubjectId};
    use std::{sync::Arc, time::SystemTime};
    use tokio::sync::Mutex;

    struct ScriptedTake(Mutex<Option<Result<Option<StoredTicket>, StoreError>>>);

    #[async_trait::async_trait]
    impl TicketStore for ScriptedTake {
        async fn put(&self, _: StoredTicket) -> Result<(), StoreError> {
            panic!("redemption must not write a ticket")
        }

        async fn take(&self, _: &TicketId) -> Result<Option<StoredTicket>, StoreError> {
            self.0.lock().await.take().unwrap_or(Ok(None))
        }
    }

    let error = StoreError::Unavailable("fixture".into());
    let refused =
        AttachmentTickets::new(Arc::new(ScriptedTake(Mutex::new(Some(Err(error.clone()))))));
    assert_eq!(
        refused.redeem("opaque", "sandbox-a").await.err(),
        Some(error)
    );
    assert!(refused
        .redeem("opaque", "sandbox-a")
        .await
        .unwrap()
        .is_none());

    let expired = StoredTicket {
        id: TicketId::from_bytes([0; 32]),
        resource: "sandbox-a".into(),
        subject: SubjectId::new("owner"),
        authorization: Authorization::none(),
        claim: AttachmentClaim::Takeover,
        expires_at: SystemTime::UNIX_EPOCH,
    };
    let store = Arc::new(ScriptedTake(Mutex::new(Some(Ok(Some(expired))))));
    let tickets = AttachmentTickets::new(store.clone());
    assert!(tickets
        .redeem("opaque", "sandbox-a")
        .await
        .unwrap()
        .is_none());
    assert!(store.0.lock().await.is_none());
    assert!(tickets
        .redeem("opaque", "sandbox-a")
        .await
        .unwrap()
        .is_none());

    for (remaining_ns, expected) in [(None, None), (Some(0), None), (Some(1), Some((2, 3, 4)))] {
        let taken = TakenAttachmentTicket {
            remaining_ns,
            resource: "sandbox-a".into(),
            payload: (2, 3, 4),
        };
        assert_eq!(
            redeem_taken_attachment_ticket::<_, _, _, ()>(Ok(Some(taken)), "sandbox-a"),
            Ok(expected)
        );
    }
}

#[test]
fn upload_charge_keeps_the_floor_exact_rounding_and_full_body_bound() {
    use cma_api_rest::transfer_charge::transfer_units;

    for (length, units) in [
        (None, 200),
        (Some(0), 4),
        (Some(20), 4),
        (Some(21), 5),
        (Some(500), 100),
        (Some(501), 101),
        (Some(1_001), 200),
    ] {
        assert_eq!(transfer_units(length, 1_000), units);
    }
}

#[test]
fn trigger_entry_intent_retains_consent_time_and_cookie_attributes() {
    use cma_api_rest::{entry_cookie_attributes, entry_intent_fresh, issue_entry_intent};

    use cma_api_rest::entry_ids;
    assert!(cma_api_rest::public_trigger_id(b"pub_"));
    assert!(!cma_api_rest::public_trigger_id(b"plc_"));
    assert!(!cma_api_rest::public_trigger_id(b"pub_../"));
    assert!(entry_ids(b"pub_a", b"plc_b"));
    assert!(entry_ids(b"pub_", b"plc_"));
    assert!(!entry_ids(b"plc_a", b"pub_b"));
    assert!(!entry_ids(b"pub_a", b"plc_bad/"));
    assert!(!entry_ids(b"pub_a", b"plc"));
    use cma_api_rest::{entry_navigation, entry_origin, single_header};
    assert!(single_header(Some(b"navigate"), false, b"navigate"));
    assert!(!single_header(Some(b"Navigate"), false, b"navigate"));
    assert!(!single_header(Some(b"navigate"), true, b"navigate"));
    assert!(!single_header(None, false, b"navigate"));
    assert!(entry_navigation(true, true, false, false));
    assert!(!entry_navigation(true, true, true, false));
    assert!(!entry_navigation(true, true, false, true));
    assert!(entry_origin(true, None));
    assert!(entry_origin(true, Some(b"same-origin")));
    assert!(!entry_origin(false, Some(b"same-origin")));
    assert!(!entry_origin(true, Some(b"same-site")));
    use cma_api_rest::entry_cookie_value;
    assert_eq!(
        entry_cookie_value(b"400.plc_a"),
        Some((b"400".as_slice(), b"plc_a".as_slice()))
    );
    assert_eq!(
        entry_cookie_value(b"400.plc_a.extra"),
        Some((b"400".as_slice(), b"plc_a.extra".as_slice()))
    );
    assert_eq!(
        entry_cookie_value(b"."),
        Some((b"".as_slice(), b"".as_slice()))
    );
    assert_eq!(entry_cookie_value(b"400"), None);
    use cma_api_rest::parse_entry_timestamp;
    for (text, expected) in [
        ("0", Some(0)),
        ("+00000000000000000000400", Some(400)),
        ("18446744073709551615", Some(u64::MAX)),
        ("18446744073709551616", None),
        ("", None),
        ("+", None),
        ("-0", None),
        (" 400", None),
        ("400 ", None),
        ("٤٠٠", None),
    ] {
        assert_eq!(parse_entry_timestamp(text.as_bytes()), expected, "{text:?}");
        assert_eq!(text.parse::<u64>().ok(), expected, "{text:?}");
    }
    assert_eq!(parse_entry_timestamp(b"\xff"), None);
    assert!(issue_entry_intent(true, false));
    assert!(!issue_entry_intent(true, true));
    assert!(!issue_entry_intent(false, false));
    assert!(entry_intent_fresh(1_000, 400));
    assert!(!entry_intent_fresh(1_000, 399));
    assert!(!entry_intent_fresh(1_000, 1_001));
    assert_eq!(
        entry_cookie_attributes(true, true),
        ("__Host-", "; Secure", 600)
    );
    assert_eq!(
        entry_cookie_attributes(true, false),
        ("__Host-", "; Secure", 0)
    );
    assert_eq!(entry_cookie_attributes(false, true), ("", "", 600));
}

#[test]
fn request_custody_keeps_refusal_precedence_and_store_results() {
    use cma_api_rest::{
        creation_binding_valid, transcript_continuation, verify_launch_subject,
        worker_digest_request, worker_lookup_answer, ExpectedSubjectError, WorkerRequestError,
    };

    use cma_api_rest::subject_header;
    assert_eq!(subject_header(b"v1.YQ", false), Some(b"YQ".as_slice()));
    assert_eq!(subject_header(b"v1.YQ", true), None);
    assert_eq!(subject_header(b"v2.YQ", false), None);
    assert_eq!(subject_header(b"v1", false), None);
    let mut field = b"v1.".to_vec();
    field.resize(4096, b'a');
    assert_eq!(subject_header(&field, false), Some(&field[3..]));
    field.push(b'a');
    assert_eq!(subject_header(&field, false), None);
    assert!(transcript_continuation(
        "a",
        None,
        (None, None, None),
        Some(20)
    ));
    assert!(transcript_continuation(
        "a",
        Some("a"),
        (Some(1), Some(0), Some(5)),
        Some(20)
    ));
    assert!(!transcript_continuation(
        "a",
        Some("b"),
        (Some(1), Some(0), Some(5)),
        Some(20)
    ));
    assert!(!transcript_continuation(
        "a",
        Some("a"),
        (Some(1), Some(0), Some(5)),
        None
    ));
    assert!(!transcript_continuation(
        "a",
        Some("a"),
        (Some(1), None, Some(5)),
        Some(20)
    ));
    assert_eq!(verify_launch_subject("a", "a", true), Ok(()));
    assert_eq!(
        verify_launch_subject("b", "a", true),
        Err(ExpectedSubjectError::Mismatch)
    );
    assert_eq!(
        verify_launch_subject("b", "a", false),
        Err(ExpectedSubjectError::Invalid)
    );
    assert_eq!(
        verify_launch_subject("", "a", true),
        Err(ExpectedSubjectError::Invalid)
    );
    assert!(creation_binding_valid(true, "expected", "expected"));
    assert!(!creation_binding_valid(true, "wrong", "expected"));
    assert!(!creation_binding_valid(false, "expected", "expected"));
    let digest = [b'f'; 64];
    assert_eq!(
        worker_digest_request(true, Some(&digest)),
        Ok(digest.as_slice())
    );
    assert_eq!(
        worker_digest_request(true, Some(b"invalid")),
        Err(WorkerRequestError::InvalidDigest)
    );
    assert_eq!(
        worker_digest_request(false, Some(b"invalid")),
        Err(WorkerRequestError::AuthenticationRequired)
    );
    assert_eq!(worker_lookup_answer::<(), ()>(Ok(Ok(true))), Some(true));
    assert_eq!(worker_lookup_answer::<(), ()>(Ok(Ok(false))), Some(false));
    assert_eq!(worker_lookup_answer::<(), ()>(Ok(Err(()))), None);
    assert_eq!(worker_lookup_answer::<(), ()>(Err(())), None);
    assert_eq!(
        cma_api_rest::launch_subject_problem(ExpectedSubjectError::Invalid),
        (
            400,
            "command-subject-condition-invalid",
            "A single canonical expected command account is required.",
            "command_subject_condition_invalid",
        )
    );
    assert_eq!(cma_api_rest::launch_subject_problem(ExpectedSubjectError::Mismatch), (
        409, "command-subject-mismatch", "Sign in with the same CMA account that made this request. The original request remains unresolved.", "command_subject_mismatch",
    ));
    use cma_api_rest::{worker_answer, worker_refusal, WorkerAnswer};
    assert_eq!(
        worker_answer::<(), ()>(Ok(Ok(true))),
        WorkerAnswer::KnownWorker
    );
    assert_eq!(
        worker_answer::<(), ()>(Ok(Ok(false))),
        WorkerAnswer::Unknown
    );
    for failed in [Ok(Err(())), Err(())] {
        assert_eq!(
            worker_answer(failed),
            WorkerAnswer::Refused {
                status: 503,
                code: "worker_classifier_unavailable",
                detail: "Worker credential classification is temporarily unavailable.",
            }
        );
    }
    assert_eq!(
        worker_refusal(WorkerRequestError::AuthenticationRequired),
        (
            401,
            "worker_classifier_auth_required",
            "Gateway machine service authentication is required.",
        )
    );
    assert_eq!(
        worker_refusal(WorkerRequestError::InvalidDigest),
        (
            400,
            "worker_classifier_invalid_digest",
            "Supply exactly one lowercase 64-character SHA-256 digest.",
        )
    );
}

#[test]
fn covered_creation_keys_require_exact_parts_and_canonical_days() {
    use cma_api_rest::{
        creation_key::{parse_creation_day, parse_creation_key},
        rest::creation_outcomes::is_covered_key,
    };

    let epoch = "a".repeat(32);
    let nonce = "b".repeat(32);
    let binding = "c".repeat(64);
    let key = |day: &str| format!("cma1.{epoch}.{day}.{nonce}.{binding}");
    for (day, expected) in [("0", 0), ("1", 1), ("4294967295", 4_294_967_295)] {
        let input = key(day);
        assert!(is_covered_key(&input));
        assert_eq!(parse_creation_day(day.as_bytes()), Some(expected));
        let fields = parse_creation_key(input.as_bytes()).unwrap();
        assert_eq!(fields.epoch, epoch.as_bytes());
        assert_eq!(fields.day, day.as_bytes());
        assert_eq!(fields.day_number, expected);
        assert_eq!(fields.nonce, nonce.as_bytes());
        assert_eq!(fields.binding, binding.as_bytes());
    }
    for invalid in ["", "00", "01", "+1", "1 ", "4294967296", "99999999999"] {
        assert!(!is_covered_key(&key(invalid)));
        assert_eq!(parse_creation_day(invalid.as_bytes()), None);
    }
    assert!(!is_covered_key(&format!("{}.", key("1"))));
    assert!(!is_covered_key(
        &key("1").replace(&nonce, &nonce.to_uppercase())
    ));
}

#[test]
fn creation_lookup_refuses_invalid_shape_before_wrong_deployment() {
    use cma_api_rest::rest::creation_outcomes::{
        Algorithm, IdentityError, LookupRequest, Operation, RequestFingerprint,
    };
    use layer2_core::SubjectId;

    let deployment = "a".repeat(64);
    let elsewhere = "b".repeat(64);
    let owner = SubjectId::new("owner");
    let mut lookup = LookupRequest {
        version: 1,
        deployment: deployment.clone(),
        method: "POST".into(),
        path: "/api/v1/sandboxes".into(),
        idempotency_key: "ordinary-operation".into(),
        fingerprint: RequestFingerprint {
            algorithm: Algorithm::NyxidWire,
            digest: "c".repeat(64),
        },
        claim_id: Some("d".repeat(32)),
        operation_id: None,
    };
    let identity = {
        let expected = deployment.clone();
        lookup.identity(&owner, &expected).unwrap()
    };
    assert_eq!(identity.operation, Operation::Sandbox);
    assert_eq!(identity.owner.as_str(), "owner");
    assert_eq!(identity.key, "ordinary-operation");
    assert_eq!(identity.deployment, deployment);
    assert_eq!(identity.algorithm, Algorithm::NyxidWire);
    assert_eq!(identity.wire_digest, "c".repeat(64));
    assert!(identity.period().unwrap().is_none());
    let key = format!(
        "cma1.{}.20000.{}.b1d6fe598fa05bc4c09ced190765f504195211e00ab53d2ee12d459c4bd44c18",
        "1".repeat(32),
        "2".repeat(32)
    );
    let binding_owner = SubjectId::new("owner-甲");
    let binding = cma_api_rest::rest::creation_outcomes::Identity {
        owner: &binding_owner,
        key: &key,
        wire_digest: "c0486b7300c06afb4a72e04fdfe88855df403d3bac3cdb6e8bc93fe17f7f4af5",
        ..identity
    };
    let period = binding.period().unwrap().unwrap();
    assert_eq!(period.epoch, "1".repeat(32));
    assert_eq!(period.day, 20000);
    let alternate = cma_api_rest::rest::creation_outcomes::Identity {
        algorithm: Algorithm::Sha256Wire,
        ..binding
    };
    assert!(matches!(alternate.period(), Err(IdentityError::Mismatch)));
    assert!(matches!(
        lookup.identity(&owner, &elsewhere),
        Err(IdentityError::Mismatch)
    ));
    lookup.operation_id = Some("e".repeat(32));
    assert!(matches!(
        lookup.identity(&owner, &elsewhere),
        Err(IdentityError::Invalid)
    ));
    lookup.path = "/api/v1/agents".into();
    lookup.claim_id = None;
    assert_eq!(
        lookup.identity(&owner, &deployment).unwrap().operation,
        Operation::AgentBootstrap
    );
    lookup.idempotency_key = "with whitespace".into();
    assert!(matches!(
        lookup.identity(&owner, &elsewhere),
        Err(IdentityError::Invalid)
    ));
    for key in ["!".into(), "~".repeat(255)] {
        lookup.idempotency_key = key;
        let identity = lookup.identity(&owner, &deployment).unwrap();
        assert_eq!(identity.key, lookup.idempotency_key);
        assert_eq!(identity.operation, Operation::AgentBootstrap);
        assert!(matches!(
            lookup.identity(&owner, &elsewhere),
            Err(IdentityError::Mismatch)
        ));
    }
    for key in [
        "".into(),
        " ".into(),
        "\x7f".into(),
        "é".into(),
        "~".repeat(256),
    ] {
        lookup.idempotency_key = key;
        for expected in [&deployment, &elsewhere] {
            assert!(
                matches!(
                    lookup.identity(&owner, expected),
                    Err(IdentityError::Invalid)
                ),
                "key={:?}",
                lookup.idempotency_key
            );
        }
    }
}

#[test]
fn canonical_request_id_preserves_exact_uuid_spelling() {
    use cma_api_rest::rest::normalize_request_id;

    assert_eq!(
        normalize_request_id("  01234567-89ab-cdef-0000-0123456789ab\t"),
        Some("01234567-89ab-cdef-0000-0123456789ab")
    );
    let id = "01234567-89ab-cdef-0000-0123456789ab";
    for whitespace in [" ", "\t", "\r", "\n", "\x0c"] {
        let padded = format!("{whitespace}{id}{whitespace}");
        assert_eq!(normalize_request_id(&padded), Some(id));
    }
    for whitespace in ["\x0b", "\u{a0}"] {
        let padded = format!("{whitespace}{id}");
        assert_eq!(normalize_request_id(&padded), None);
    }
    for invalid in [
        "01234567-89AB-cdef-0000-0123456789ab",
        "0123456789abcdef00000123456789ab",
        "01234567_89ab-cdef-0000-0123456789ab",
        "{01234567-89ab-cdef-0000-0123456789ab}",
        "01234567-89ab-cdef-0000-0123456789ag",
    ] {
        assert_eq!(normalize_request_id(invalid), None);
    }
}

#[test]
fn model_lineage_rejects_changed_owner_and_credentials() {
    use cma_api_rest::model_lineage::{same_model_lineage, ModelLineage};

    use cma_api_rest::model_lineage::{model_availability, ModelAvailability};
    assert_eq!(
        model_availability(true, false, true, true, false),
        ModelAvailability::Hidden
    );
    assert_eq!(
        model_availability(false, true, true, true, false),
        ModelAvailability::Hidden
    );
    assert_eq!(
        model_availability(false, false, true, true, true),
        ModelAvailability::ReadOnly
    );
    assert_eq!(
        model_availability(false, false, true, true, false),
        ModelAvailability::Probe
    );
    let before = ModelLineage {
        agent: "agt_old",
        agent_created: "agent-incarnation",
        worktree: "wt_active",
        creation_worktree: "wt_original",
        workspace: "ws_active",
        workspace_created: "workspace-incarnation",
        sandbox: "sbx_active",
        sandbox_created: "sandbox-incarnation",
        owner: "subject-a",
    };
    assert!(same_model_lineage(before, before, true));
    assert!(!same_model_lineage(before, before, false));
    assert!(!same_model_lineage(
        before,
        ModelLineage {
            owner: "subject-b",
            ..before
        },
        true
    ));
    assert!(!same_model_lineage(
        before,
        ModelLineage {
            creation_worktree: "wt_other",
            ..before
        },
        true,
    ));
}

#[test]
fn idempotency_replay_does_not_reexecute_fenced_operations() {
    use cma_api_rest::reservation::stored_reservation_action;
    use cma_api_rest::reservation::{reservation_action, Reservation, ReservationAction};
    use layer2_core::OperationReservation;

    assert!(matches!(
        stored_reservation_action(OperationReservation::Acquired),
        ReservationAction::Execute
    ));
    assert!(matches!(
        stored_reservation_action(OperationReservation::Pending),
        ReservationAction::Fenced(IdempotencyProblem::Pending)
    ));
    assert!(matches!(
        stored_reservation_action(OperationReservation::RecoveryRequired),
        ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired)
    ));
    assert!(matches!(
        stored_reservation_action(OperationReservation::FingerprintMismatch),
        ReservationAction::Refuse(IdempotencyProblem::Reused)
    ));
    assert!(
        matches!(stored_reservation_action(OperationReservation::Complete(vec![0, 1, 255])), ReservationAction::Replay(bytes) if bytes == [0, 1, 255])
    );

    assert!(matches!(
        reservation_action(Reservation::<Vec<u8>>::Acquired),
        ReservationAction::Execute
    ));
    assert!(matches!(
        reservation_action(Reservation::<Vec<u8>>::Pending),
        ReservationAction::Fenced(IdempotencyProblem::Pending)
    ));
    assert!(matches!(
        reservation_action(Reservation::<Vec<u8>>::RecoveryRequired),
        ReservationAction::Fenced(IdempotencyProblem::RecoveryRequired)
    ));
    assert!(matches!(
        reservation_action(Reservation::<Vec<u8>>::FingerprintMismatch),
        ReservationAction::Refuse(IdempotencyProblem::Reused)
    ));
    assert!(
        matches!(reservation_action(Reservation::Complete(vec![0, 1, 255])),
        ReservationAction::Replay(bytes) if bytes == [0, 1, 255])
    );
}

#[test]
fn runtime_update_followup_takes_priority_over_pending_failure() {
    use cma_api_rest::runtime_update::{retry_guidance, update_notice, UpdateNotice};
    use cma_api_rest::runtime_update::{runtime_update_decision, RuntimeUpdateFacts, UpdateState};
    let notice = UpdateNotice {
        followup: true,
        user_selected: true,
        unknown_origin: false,
        machine: false,
        same_home: true,
        can_update: false,
        requires_grant: false,
        pending: true,
        failed: true,
        reviving: true,
        queued: true,
        confirmed: true,
        machine_blocked: false,
        qualified: true,
        status_reason: Some("blocked"),
    };
    assert_eq!(
        update_notice(notice),
        Some("Resuming the retained runtime on its original image before updating.")
    );
    assert_eq!(
        update_notice(UpdateNotice {
            followup: false,
            ..notice
        }),
        Some("Managed runtime updates require a managed Sandbox image.")
    );
    assert_eq!(
        update_notice(UpdateNotice {
            followup: false,
            user_selected: false,
            ..notice
        }),
        None
    );
    assert_eq!(
        retry_guidance(true, false, true),
        "Retry the runtime update after reviewing the target image."
    );
    assert_eq!(retry_guidance(false, true, true), "Retry is currently unavailable. Check the Sandbox status again after the current work finishes.");
    let facts = RuntimeUpdateFacts {
        followup: true,
        reviving: true,
        pending: true,
        started: true,
        failed: true,
        same_home: true,
        qualified: true,
        confirmed: true,
        current_version: Some("old"),
        latest_version: "new",
        service_allows_update: true,
    };
    let followup = runtime_update_decision(facts);
    assert_eq!(followup.state, UpdateState::Queued);
    assert!(!followup.can_update);
    assert!(followup.update_available);
    let failed = runtime_update_decision(RuntimeUpdateFacts {
        followup: false,
        ..facts
    });
    assert_eq!(failed.state, UpdateState::Failed);
    let updating = runtime_update_decision(RuntimeUpdateFacts {
        followup: false,
        failed: false,
        reviving: false,
        ..facts
    });
    assert_eq!(updating.state, UpdateState::Updating);
    let available = runtime_update_decision(RuntimeUpdateFacts {
        followup: false,
        pending: false,
        ..facts
    });
    assert_eq!(available.state, UpdateState::Available);
    let no_home = runtime_update_decision(RuntimeUpdateFacts {
        same_home: false,
        followup: false,
        pending: false,
        ..facts
    });
    assert_eq!(no_home.state, UpdateState::UpToDate);
    assert!(!no_home.update_available);
}

#[test]
fn capacity_split_preserves_admission_limits() {
    use cma_api_rest::{capacity_split, unpooled_reserve};

    assert_eq!(capacity_split(0, 0), Some((0, 0)));
    assert_eq!(capacity_split(50, 1), Some((49, 1)));
    assert_eq!(capacity_split(50, 8), Some((42, 8)));
    assert_eq!(capacity_split(16, 16), Some((0, 16)));
    assert_eq!(capacity_split(16, 17), None);
    assert_eq!(capacity_split(usize::MAX, 0), Some((usize::MAX, 0)));
    assert_eq!(unpooled_reserve(8, 7), None);
    assert_eq!(unpooled_reserve(8, 8), None);
    assert_eq!(unpooled_reserve(1, 8), Some(8));
}

#[tokio::test]
async fn account_reads_apply_binding_veto_and_owner_evidence_precedence() {
    use std::sync::Arc;

    use axum::body::Body;
    use cma_api_rest::{
        rest::{
            account_deletion_router,
            account_quota::{
                self, AccountQuota, AccountQuotaReader, DailyModelBudget, RequestRates,
            },
        },
        AuthMethod, AuthenticatedSubject,
    };
    use cma_types::{Caller, SubjectId};
    use layer2_core::account_deletion::{
        AccountDeletionService, AccountReadAuthority, AvailableAccounts,
        MemoryAccountDeletionStore, OwnerSessionAuthority,
    };
    use tower::ServiceExt;

    struct Reader;
    #[async_trait::async_trait]
    impl AccountQuotaReader for Reader {
        async fn read(&self, caller: &Caller) -> AccountQuota {
            assert_eq!(caller.subject.as_str(), "account-owner");
            AccountQuota {
                sandboxes: None,
                daily_model_budget: DailyModelBudget::Inactive,
                request_rates: RequestRates {
                    default_per_minute: 41,
                    create_per_minute: 19,
                    input_per_minute: 23,
                    response_input_tier: false,
                },
            }
        }
    }

    let quota = account_quota::router(Arc::new(Reader));
    let deletion = account_deletion_router(Arc::new(AccountDeletionService::new(
        Arc::new(MemoryAccountDeletionStore::default()),
        Arc::new(AvailableAccounts),
        true,
    )));
    let owner = Some("account-owner");
    let other = Some("other-owner");
    for (session, read_key, binding, expected) in [
        (None, None, false, false),
        (None, owner, false, true),
        (None, other, false, false),
        (owner, other, false, true),
        (other, owner, false, false),
        (owner, owner, true, false),
        (None, owner, true, false),
    ] {
        for (router, path, success, accepted_code, refused_code) in [
            (
                &quota,
                "/api/v1/account/quota",
                StatusCode::OK,
                None,
                "account_quota_requires_owner_session",
            ),
            (
                &deletion,
                "/api/v1/account/deletion",
                StatusCode::NOT_FOUND,
                Some("account_deletion_not_found"),
                "account_deletion_requires_owner_session",
            ),
        ] {
            let mut request =
                Request::get(path).extension(AuthenticatedSubject(SubjectId::new("account-owner")));
            if let Some(session) = session {
                request = request.extension(OwnerSessionAuthority::verified_personal(
                    SubjectId::new(session),
                ));
            }
            if let Some(read_key) = read_key {
                request =
                    request.extension(AccountReadAuthority::verified(SubjectId::new(read_key)));
            }
            if binding {
                request = request.extension(AuthMethod::BindingKey {
                    binding_id: "fixture-binding".into(),
                });
            }
            let response = router
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "private, no-store"
            );
            assert_eq!(
                response.status(),
                if expected {
                    success
                } else {
                    StatusCode::FORBIDDEN
                }
            );
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            match (expected, accepted_code) {
                (true, None) => assert_eq!(body["request_rates"]["default_per_minute"], 41),
                (true, Some(code)) => assert_eq!(body["code"], code),
                (false, _) => assert_eq!(body["code"], refused_code),
            }
        }
    }

    let read_only = Request::post("/api/v1/account/deletion")
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", "read-only")
        .extension(AuthenticatedSubject(SubjectId::new("account-owner")))
        .extension(AccountReadAuthority::verified(SubjectId::new(
            "account-owner",
        )))
        .body(Body::from(r#"{"acknowledge":"irreversible"}"#))
        .unwrap();
    let response = deletion.oneshot(read_only).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(problem["code"], "account_deletion_requires_owner_session");
}

#[tokio::test]
async fn subscription_sign_in_checks_the_exact_nonempty_direct_key() {
    use std::sync::{Arc, Mutex};

    use cma_api_rest::rest::{SubscriptionKeyStore, SubscriptionSignIn};
    use cma_types::SubjectId;
    use layer2_core::sandbox::agent_io::ApprovalOrigin;

    #[derive(Default)]
    struct Keys(Mutex<Vec<(String, String, String)>>);

    #[async_trait::async_trait]
    impl SubscriptionKeyStore for Keys {
        async fn outside_sandboxes(&self, owner: &SubjectId, id: &str, digest: &str) -> bool {
            self.0.lock().unwrap().push((
                owner.as_str().to_owned(),
                id.to_owned(),
                digest.to_owned(),
            ));
            id == "owner-key" && digest == "owner-digest"
        }
    }

    let keys = Arc::new(Keys::default());
    let sign_in = SubscriptionSignIn::new("subscription", keys.clone());
    let owner = SubjectId::new("fixture-owner");
    let key = |id: Option<&str>, sha256: Option<&str>| ApprovalOrigin::AgentKey {
        id: id.map(str::to_owned),
        sha256: sha256.map(str::to_owned),
    };
    assert!(sign_in.permits(&owner, "ordinary").await);
    assert!(!sign_in.permits(&owner, "subscription").await);
    assert!(
        ApprovalOrigin::Person
            .scope(sign_in.permits(&owner, "subscription"))
            .await
    );
    assert!(
        key(None, None)
            .scope(sign_in.permits(&owner, "ordinary"))
            .await
    );
    for origin in [
        key(None, Some("owner-digest")),
        key(Some("owner-key"), None),
        key(Some(""), Some("owner-digest")),
        key(Some("owner-key"), Some("")),
    ] {
        assert!(!origin.scope(sign_in.permits(&owner, "subscription")).await);
    }
    assert!(keys.0.lock().unwrap().is_empty());
    assert!(
        key(Some("owner-key"), Some("owner-digest"))
            .scope(sign_in.permits(&owner, "subscription"))
            .await
    );
    assert!(
        !key(Some("sandbox-key"), Some("owner-digest"))
            .scope(sign_in.permits(&owner, "subscription"))
            .await
    );
    assert_eq!(
        *keys.0.lock().unwrap(),
        vec![
            (
                "fixture-owner".into(),
                "owner-key".into(),
                "owner-digest".into()
            ),
            (
                "fixture-owner".into(),
                "sandbox-key".into(),
                "owner-digest".into()
            ),
        ],
    );
}

#[test]
fn personal_key_route_rules_preserve_port_decisions() {
    use cma_api_rest::{
        guild_management_allowed, management_audit, subscription_attribution,
        subscription_caller_plan, SubscriptionCallerPlan::*,
    };

    let caller = Some("account-owner");
    assert!(guild_management_allowed(
        caller, false, None, None, true, true
    ));
    assert!(!guild_management_allowed(
        caller, true, caller, caller, true, true
    ));
    assert!(!guild_management_allowed(
        caller, false, None, None, true, false
    ));
    assert!(!guild_management_allowed(
        caller, false, None, None, false, true
    ));
    assert!(!guild_management_allowed(
        caller,
        false,
        Some("other"),
        Some("other"),
        false,
        false
    ));
    assert!(guild_management_allowed(
        caller, false, None, caller, false, false
    ));
    assert!(guild_management_allowed(
        None, true, None, None, false, false
    ));

    let plan = |required, person, id, digest| {
        let requested = if required { "subscription" } else { "ordinary" };
        subscription_caller_plan("subscription", requested, person, id, digest)
    };
    assert_eq!(plan(false, false, None, None), Allow);
    assert_eq!(plan(true, true, None, None), Allow);
    assert_eq!(
        plan(true, false, Some("key"), Some("digest")),
        CheckOutside("key", "digest")
    );
    assert_eq!(plan(true, false, Some("key"), Some("")), Refuse);
    assert_eq!(plan(true, false, Some(""), Some("digest")), Refuse);
    assert_eq!(plan(true, false, Some("key"), None), Refuse);

    assert_eq!(
        subscription_attribution(true, true, "launch"),
        Some("launch")
    );
    assert_eq!(subscription_attribution(false, true, "launch"), None);
    assert_eq!(subscription_attribution(true, false, "launch"), None);
    assert_eq!(
        management_audit(false, true, true, true, Some(3)),
        Some(("agent_key", Some(3)))
    );
    assert_eq!(
        management_audit(false, true, true, false, None::<u8>),
        Some(("agent_key", None))
    );
    assert_eq!(
        management_audit(false, true, false, true, Some(3)),
        Some(("signed_person", None))
    );
    assert_eq!(
        management_audit(false, true, false, false, Some(3)),
        Some(("owner", None))
    );
    assert_eq!(management_audit(true, true, true, true, Some(3)), None);
    assert_eq!(management_audit(false, false, true, true, Some(3)), None);
}

#[tokio::test]
async fn middleware_caller_admission_requires_the_exact_subject() {
    use axum::extract::OptionalFromRequestParts;
    use cma_api_rest::{AuthenticatedCaller, AuthenticatedSubject};
    use layer2_core::{Authorization, Capability, SubjectId};

    let (mut parts, _) = Request::new(()).into_parts();
    let supplied = Authorization::new([Capability::UseOwnSandboxes, Capability::ReadEventLog]);
    parts.extensions.insert(supplied.clone());
    let error = <AuthenticatedCaller as FromRequestParts<()>>::from_request_parts(&mut parts, &())
        .await
        .unwrap_err();
    assert_eq!(error.into_response().status(), StatusCode::UNAUTHORIZED);
    assert!(
        <AuthenticatedCaller as OptionalFromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap()
            .is_none()
    );

    let subject = SubjectId::new("subject-a");
    parts
        .extensions
        .insert(AuthenticatedSubject(subject.clone()));
    let caller =
        <AuthenticatedCaller as OptionalFromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .unwrap()
            .unwrap();
    assert_eq!(caller.0.subject, subject);
    assert_eq!(caller.0.authorization, supplied);

    parts.extensions.remove::<Authorization>();
    let caller = <AuthenticatedCaller as FromRequestParts<()>>::from_request_parts(&mut parts, &())
        .await
        .unwrap();
    assert_eq!(caller.0.subject, subject);
    assert_eq!(caller.0.authorization, Authorization::none());
}

#[tokio::test]
async fn resource_caller_distinguishes_absence_from_invalid_present_context() {
    use axum::extract::OptionalFromRequestParts;
    use cma_api_rest::{AuthenticatedResourceCaller, AuthenticatedSubject, DelegatedCredential};
    use layer2_core::{
        resource_access::{CallerContext, CredentialContext, CredentialSource, ResourceActor},
        Authorization, Caller, Capability, SubjectId,
    };

    let subject = SubjectId::new("subject-a");
    let authority = Authorization::new([Capability::UseOwnSandboxes, Capability::ReadEventLog]);
    let (mut parts, _) = Request::new(()).into_parts();
    parts
        .extensions
        .insert(AuthenticatedSubject(subject.clone()));
    parts.extensions.insert(authority.clone());
    parts
        .extensions
        .insert(DelegatedCredential::new("fixture-delegation".to_owned()));

    assert!(
        <AuthenticatedResourceCaller as OptionalFromRequestParts<()>>::from_request_parts(
            &mut parts,
            &()
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        <AuthenticatedResourceCaller as FromRequestParts<()>>::from_request_parts(&mut parts, &())
            .await
            .is_err()
    );

    let context = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(subject.clone(), authority),
        credential: CredentialContext {
            issuer: "fixture".to_owned(),
            subject: subject.clone(),
            credential_id: "fixture-id".to_owned(),
        },
        actor: ResourceActor::Human { subject },
        memberships: Vec::new(),
    };
    parts.extensions.insert(context.clone());
    let valid = <AuthenticatedResourceCaller as OptionalFromRequestParts<()>>::from_request_parts(
        &mut parts,
        &(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(valid.context, context);
    assert_eq!(valid.approval_context().1, Some("fixture-delegation"));

    let mut wrong_authority = context.clone();
    wrong_authority.caller.authorization = Authorization::new([
        Capability::UseOwnSandboxes,
        Capability::ReadRuntimeInventory,
    ]);
    let mut wrong_subject = context.clone();
    let other = SubjectId::new("subject-b");
    wrong_subject.caller.subject = other.clone();
    wrong_subject.credential.subject = other.clone();
    wrong_subject.actor = ResourceActor::Human { subject: other };
    let mut invalid_principal = context;
    invalid_principal.credential.issuer.clear();
    for invalid in [wrong_authority, wrong_subject, invalid_principal] {
        parts.extensions.insert(invalid);
        let error =
            <AuthenticatedResourceCaller as OptionalFromRequestParts<()>>::from_request_parts(
                &mut parts,
                &(),
            )
            .await
            .unwrap_err();
        assert_eq!(error.into_response().status(), StatusCode::UNAUTHORIZED);
    }
}

#[tokio::test]
async fn request_handoff_requires_a_permit_and_preserves_the_drain() {
    use cma_api_rest::request_custody::{drain, hold, retain, scope, scope_with_drain};
    use std::sync::Arc;
    use tokio::sync::{watch, Semaphore};

    let permits = Arc::new(Semaphore::new(1));
    let permit = Arc::new(permits.clone().acquire_owned().await.unwrap());
    let (drain_source, drain_observer) = watch::channel(false);
    let expected_permit = permit.clone();
    let both = scope_with_drain(permit.clone(), drain_observer, async move {
        hold(async move {
            assert!(Arc::ptr_eq(&retain().unwrap(), &expected_permit));
            *drain().unwrap().borrow()
        })
    })
    .await;
    drain_source.send(true).unwrap();
    assert!(tokio::spawn(both).await.unwrap());

    let only = scope(permit, async {
        hold(async { (retain().is_some(), drain().is_some()) })
    })
    .await;
    assert_eq!(tokio::spawn(only).await.unwrap(), (true, false));
    let neither = hold(async { (retain().is_some(), drain().is_some()) });
    assert_eq!(tokio::spawn(neither).await.unwrap(), (false, false));

    use cma_api_rest::identity_custody::{request_handoff, RequestHandoff};
    match request_handoff(None::<()>, Some(19u8)) {
        RequestHandoff::Unscoped(drain) => assert_eq!(drain, Some(19)),
        _ => panic!("a drain alone cannot create a request scope"),
    }
}

#[test]
fn legacy_key_headers_refuse_duplicates_and_preserve_the_one_decoded_value() {
    use cma_api_rest::conversation::commands::submission;
    use layer2_core::{sandbox::agent_io::AgentCommand, AgentId};

    let submit = |headers: &HeaderMap| {
        submission(
            AgentId("agt_fixture".to_owned()),
            AgentCommand::message("fixture"),
            headers,
        )
    };
    let mut headers = HeaderMap::new();
    assert!(submit(&headers)
        .unwrap()
        .idempotency_key
        .starts_with("cmd_"));
    headers.insert("idempotency-key", HeaderValue::from_static("exact-fixture"));
    assert_eq!(submit(&headers).unwrap().idempotency_key, "exact-fixture");

    headers.append("idempotency-key", HeaderValue::from_static("exact-fixture"));
    assert!(
        matches!(submit(&headers), Err(response) if response.status() == StatusCode::UNPROCESSABLE_ENTITY)
    );
    headers.remove("idempotency-key");
    headers.insert("idempotency-key", HeaderValue::from_bytes(b"\x80").unwrap());
    assert!(
        matches!(submit(&headers), Err(response) if response.status() == StatusCode::UNPROCESSABLE_ENTITY)
    );
    headers.insert("idempotency-key", HeaderValue::from_static("   "));
    assert!(
        matches!(submit(&headers), Err(response) if response.status() == StatusCode::UNPROCESSABLE_ENTITY)
    );
}

#[test]
fn legacy_command_source_accepts_only_direct_attribution() {
    use cma_api_rest::identity_custody::{legacy_command_source, LegacyCommandSource};
    use cma_types::{resource_access::ResourceActor, SubjectId};

    let subject = SubjectId::new("subject-a");
    let human = ResourceActor::Human {
        subject: subject.clone(),
    };
    let direct = ResourceActor::Api {
        subject: subject.clone(),
        delegation_id: None,
    };
    let delegated = ResourceActor::Api {
        subject,
        delegation_id: Some("fixture-grant".to_owned()),
    };
    assert!(matches!(
        legacy_command_source(&human),
        Some(LegacyCommandSource::UserInterface)
    ));
    assert!(matches!(
        legacy_command_source(&direct),
        Some(LegacyCommandSource::Api)
    ));
    assert!(legacy_command_source(&delegated).is_none());
}

#[test]
fn legacy_command_binding_checks_receipt_before_sequences() {
    use cma_api_rest::identity_custody::{
        legacy_command_binding, LegacyCommandBinding as Binding, LegacyCommandReceipt as Receipt,
    };

    let receipt = Receipt {
        command_id: "cmd_fixture",
        agent_id: "agt_fixture",
        response_id: Some("resp_fixture"),
        admitted_at: "2026-01-01T00:00:00Z",
        agent_order: 3,
        event_cursor: 5,
    };
    for changed in [
        Receipt {
            command_id: "cmd_other",
            ..receipt
        },
        Receipt {
            agent_id: "agt_other",
            ..receipt
        },
        Receipt {
            response_id: None,
            ..receipt
        },
        Receipt {
            admitted_at: "2026-01-01T00:00:01Z",
            ..receipt
        },
        Receipt {
            agent_order: 4,
            ..receipt
        },
        Receipt {
            event_cursor: 6,
            ..receipt
        },
    ] {
        assert_eq!(
            legacy_command_binding(receipt, changed, Some(8), Some(13)),
            Binding::WrongReceipt
        );
    }
    assert_eq!(
        legacy_command_binding(receipt, receipt, Some(8), Some(13)),
        Binding::Bound(8, 13)
    );
    assert_eq!(
        legacy_command_binding(receipt, receipt, Some(8), None),
        Binding::Unbound
    );
    assert_eq!(
        legacy_command_binding(receipt, receipt, None, Some(13)),
        Binding::Unbound
    );
}

#[test]
fn legacy_command_inputs_keep_refusal_priority() {
    use cma_api_rest::identity_custody::{command_inputs, CommandInputRefusal};
    assert_eq!(
        command_inputs::<u8, u16>(None, None),
        Err(CommandInputRefusal::MissingCredential)
    );
    assert_eq!(
        command_inputs(Some(5u8), None::<u16>),
        Err(CommandInputRefusal::MissingService)
    );
    assert_eq!(command_inputs(Some(5u8), Some(8u16)), Ok((5, 8)));
}

use cma_api_rest::rest::{trigger_assets_router, TriggerAssetsState};

#[path = "../src/rest/trigger_assets_test_support.rs"]
mod trigger_assets_test_support;
mod trigger_assets;

#[test]
fn public_preview_cache_preserves_exact_statuses() {
    use cma_api_rest::trigger_publish_rules::public_preview_cache;

    for status in 100..=999 {
        assert_eq!(public_preview_cache(status), status == 200 || status == 404);
    }
}

#[test]
fn trigger_write_authority_preserves_archive_replay() {
    use cma_api_rest::trigger_publish_rules::{
        trigger_write_authority, TriggerWrite, TriggerWriteAuthority,
    };

    let id = "trg_fixture";
    for operation in [TriggerWrite::Create, TriggerWrite::Delete(id)] {
        assert!(matches!(
            trigger_write_authority(operation),
            TriggerWriteAuthority::Publisher
        ));
    }
    for operation in [
        TriggerWrite::Update(id),
        TriggerWrite::Publish(id),
        TriggerWrite::Retire(id),
        TriggerWrite::CreatePlacement(id),
        TriggerWrite::RetirePlacement(id),
    ] {
        assert!(matches!(
            trigger_write_authority(operation),
            TriggerWriteAuthority::ExistingOwner(target) if target == id
        ));
    }
}

#[test]
fn trigger_stage_keeps_claim_for_decoding_refusal() {
    use cma_api_rest::trigger_publish_rules::{trigger_command_stage, TriggerCommandStage::*};

    assert!(matches!(
        trigger_command_stage::<u8, u16, _>(Err("original replay")),
        ReturnResponse("original replay")
    ));
    assert!(matches!(
        trigger_command_stage::<u8, u16, _>(Ok((17, Err("decoder refusal")))),
        RetainBodyRefusal(17, "decoder refusal")
    ));
    assert!(matches!(
        trigger_command_stage::<u8, u16, &str>(Ok((17, Ok(123)))),
        Execute(17, 123)
    ));
}

#[test]
fn trigger_publisher_requires_exact_capability() {
    use cma_api_rest::trigger_publish_rules::trigger_publisher_capability;
    use cma_types::{Authorization, Capability};

    let required = trigger_publisher_capability();
    assert_eq!(required, Capability::PublishTriggers);
    let publisher = Authorization::new([Capability::PublishTriggers]);
    let agent_owner = Authorization::new([Capability::UseOwnSandboxes]);
    assert!(publisher.require(required).is_ok());
    assert!(agent_owner.require(required).is_err());
}

#[test]
fn trigger_placement_filter_preserves_query_outcome() {
    use cma_api_rest::trigger_publish_rules::trigger_placement_filter;

    assert_eq!(trigger_placement_filter(Err("invalid query")), None);
    assert_eq!(trigger_placement_filter(Ok::<_, &str>(true)), Some(true));
    assert_eq!(trigger_placement_filter(Ok::<_, &str>(false)), Some(false));
}

#[test]
fn guild_share_route_recognizes_only_exact_path_boundaries() {
    use cma_api_rest::rest::guild_shares_matches_path;

    for path in [
        "/api/v1/guild-shares",
        "/api/v1/guild-shares/",
        "/api/v1/guild-shares/gsh_fixture/launch-grants",
    ] {
        assert!(guild_shares_matches_path(path), "{path}");
    }
    for path in [
        "/api/v1/guild-share",
        "/api/v1/guild-shares-other",
        "/api/v1/guild-shares%2Ffixture",
        "/api/v1/guild-sharesé/fixture",
    ] {
        assert!(!guild_shares_matches_path(path), "{path}");
    }
}

#[test]
fn guild_page_cursor_uses_the_exact_full_nonempty_page() {
    use cma_api_rest::guild_permission_rules::guild_next_cursor_index;

    for limit in 0..=100 {
        for count in 0..=101 {
            let old = (count == limit).then(|| (0..count).last()).flatten();
            assert_eq!(guild_next_cursor_index(count, limit), old);
        }
    }
}

#[test]
fn guild_launch_input_keeps_key_before_body() {
    use cma_api_rest::guild_permission_rules::{guild_launch_input, GuildLaunchInputRefusal};

    assert!(matches!(
        guild_launch_input::<&str, u8, _, _>(Err("key error"), Err("body error")),
        Err(GuildLaunchInputRefusal::Key("key error"))
    ));
    assert!(matches!(
        guild_launch_input::<&str, u8, &str, &str>(Ok("key"), Err("body error")),
        Err(GuildLaunchInputRefusal::Body("body error"))
    ));
    assert!(matches!(
        guild_launch_input(Ok::<_, &str>("key"), Ok::<_, &str>(42u8)),
        Ok(("key", 42))
    ));
}

#[test]
fn guild_mutation_preserves_created_and_retained_results() {
    use cma_api_rest::guild_permission_rules::{guild_mutation_reply, GuildMutationReply};

    let value = "original retained record";
    assert!(matches!(
        guild_mutation_reply(Ok::<_, u16>((value, true))),
        GuildMutationReply::Created(record) if record == value
    ));
    assert!(matches!(
        guild_mutation_reply(Ok::<_, u16>((value, false))),
        GuildMutationReply::Retained(record) if record == value
    ));
    assert!(matches!(
        guild_mutation_reply(Err::<(&str, bool), _>(403u16)),
        GuildMutationReply::Refused(403)
    ));
}

#[test]
fn guild_share_refusals_keep_their_public_status() {
    use cma_api_rest::guild_permission_rules::{guild_share_status, GuildShareRefusal::*};

    for (refusal, status) in [
        (Forbidden, 403),
        (AccountDeletionInProgress, 403),
        (NotFound, 404),
        (Invalid, 400),
        (VersionConflict, 409),
        (StateConflict, 409),
        (Closed, 409),
        (AgentSuperseded, 409),
        (AgentAlreadyShared, 409),
        (SuccessorInLineage, 409),
        (LineageFull, 409),
        (HandoverPending, 409),
        (Disabled, 503),
        (Unavailable, 503),
    ] {
        assert_eq!(guild_share_status(refusal), status);
    }
}

#[test]
fn guild_launch_refusals_keep_their_public_status() {
    use cma_api_rest::guild_permission_rules::{guild_launch_status, GuildLaunchRefusal::*};

    for (refusal, expected) in [
        (Share("the original share error"), Err("the original share error")),
        (Invalid, Ok(422)),
        (GrantNotFound, Ok(404)),
        (GrantActive, Ok(409)),
        (Disabled, Ok(503)),
        (LimitsUnconfigured, Ok(503)),
    ] {
        assert_eq!(guild_launch_status(refusal), expected);
    }
}

#[test]
fn rest_guard_claim_borrows_only_the_acquired_claim() {
    use cma_api_rest::idempotency_guard::{acquired_claim, IdempotencyGuard};

    let acquired: IdempotencyGuard<&str, &str, &str> = IdempotencyGuard::Acquired {
        store: "original store",
        claim: "original claim",
        replaced_expired: true,
    };
    assert_eq!(acquired_claim(&acquired), Some(&"original claim"));
    let replay = IdempotencyGuard::<&str, &str, _>::Replay("original replay");
    assert_eq!(acquired_claim(&replay), None);
}

#[test]
fn rest_completion_uses_the_original_store_and_claim() {
    use cma_api_rest::idempotency_guard::{completion_target, IdempotencyGuard};

    let acquired: IdempotencyGuard<&str, u64, &str> = IdempotencyGuard::Acquired {
        store: "original store",
        claim: 172,
        replaced_expired: false,
    };
    assert_eq!(completion_target(acquired), Some(("original store", 172)));
    let fenced = IdempotencyGuard::<&str, u64, &str>::Fenced(
        cma_api_rest::IdempotencyProblem::RecoveryRequired,
    );
    assert_eq!(completion_target(fenced), None);
}

#[test]
fn rest_legacy_reservation_preserves_the_exact_fence() {
    use cma_api_rest::{
        idempotency_guard::{legacy_guard, IdempotencyGuard},
        IdempotencyProblem,
    };

    let fenced = IdempotencyGuard::<u8, u64, &str>::Fenced(IdempotencyProblem::Pending);
    assert!(matches!(
        legacy_guard(fenced),
        Err(IdempotencyProblem::Pending)
    ));
    let replay = IdempotencyGuard::<u8, u64, _>::Replay("original replay");
    assert!(matches!(
        legacy_guard(replay),
        Ok(IdempotencyGuard::Replay("original replay"))
    ));
}

#[test]
fn rest_required_commands_stop_on_the_original_replay_or_refusal() {
    use cma_api_rest::idempotency_guard::{fresh_guard, IdempotencyGuard};

    let replay = IdempotencyGuard::<u8, u64, _>::Replay("original replay");
    assert!(matches!(fresh_guard(Ok(replay)), Err("original replay")));
    assert!(matches!(
        fresh_guard::<u8, u64, _>(Err("original refusal")),
        Err("original refusal")
    ));
    let acquired = IdempotencyGuard::<u8, u64, &str>::Acquired {
        store: 7,
        claim: 172,
        replaced_expired: true,
    };
    assert!(matches!(
        fresh_guard(Ok(acquired)),
        Ok(IdempotencyGuard::Acquired {
            store: 7,
            claim: 172,
            replaced_expired: true,
        })
    ));
}

#[test]
fn rest_request_body_keeps_the_exact_decoded_value() {
    use cma_api_rest::idempotency_guard::decoded_body;

    let original = b"decoded input".to_vec();
    assert_eq!(decoded_body(&Ok::<_, &str>(original.clone())), Some(&original));
    assert_eq!(decoded_body(&Err::<Vec<u8>, _>("invalid input")), None);
}

#[test]
fn rest_wire_digest_is_limited_to_backed_creations() {
    use cma_api_rest::idempotency_guard::capture_creation_digest;

    for collection in ["/api/v1/agents", "/api/v1/sandboxes"] {
        assert!(capture_creation_digest(collection, true));
        assert!(!capture_creation_digest(collection, false));
    }
    for other in ["/api/v1/agents/", "/api/v1/workspaces", "/api/v1/sandboxes/id"] {
        assert!(!capture_creation_digest(other, true));
    }
}

#[test]
fn rest_request_json_requires_application_and_a_json_type_or_suffix() {
    use cma_api_rest::idempotency_guard::json_media_type;

    assert!(json_media_type("application", "json", None));
    assert!(json_media_type("application", "problem", Some("json")));
    assert!(json_media_type("application", "json", Some("xml")));
    assert!(!json_media_type("application", "problem", Some("xml")));
    assert!(!json_media_type("text", "json", None));
}

#[test]
fn rest_covered_creation_key_requires_the_original_creation_request() {
    use cma_api_rest::idempotency_guard::covered_key_request;

    for collection in ["/api/v1/agents", "/api/v1/sandboxes"] {
        assert!(covered_key_request(true, "POST", collection, false, true));
        assert!(!covered_key_request(true, "POST", collection, true, true));
        assert!(!covered_key_request(true, "POST", collection, false, false));
        assert!(!covered_key_request(true, "GET", collection, false, true));
    }
    assert!(!covered_key_request(true, "POST", "/api/v1/agents/", false, true));
    assert!(covered_key_request(false, "GET", "/somewhere", true, false));
}

#[test]
fn legacy_agent_receipt_rechecks_the_original_submission() {
    use cma_api_rest::{
        agent_admission_rules::{agent_receipt_step, AgentReceiptStep},
        idempotency_guard::IdempotencyGuard,
    };

    let reply = IdempotencyGuard::<u8, u16, _>::Replay("receipt");
    assert!(matches!(
        agent_receipt_step(Ok(reply), Some("command"), Some("prior authority")),
        AgentReceiptStep::Refence("receipt", "command", "prior authority")
    ));
    assert!(matches!(
        agent_receipt_step::<u8, u16, _, _, &str>(Err("refusal"), Some("command"), None),
        AgentReceiptStep::Reauthorize("refusal", "command")
    ));
    assert!(matches!(
        agent_receipt_step::<u8, u16, _, &str, _>(Err("refusal"), None, Some("prior authority")),
        AgentReceiptStep::Return("refusal")
    ));
}

#[test]
fn legacy_agent_decoder_cannot_overwrite_a_fenced_operation() {
    use cma_api_rest::{
        agent_admission_rules::{agent_command_step, AgentCommandStep},
        idempotency_guard::IdempotencyGuard,
        IdempotencyProblem,
    };

    let fence = IdempotencyGuard::<u8, u16, u32>::Fenced(IdempotencyProblem::RecoveryRequired);
    assert!(matches!(
        agent_command_step::<_, _, _, &str, _>(fence, Err("decoder")),
        AgentCommandStep::ReturnFence(IdempotencyProblem::RecoveryRequired)
    ));
    assert!(matches!(
        agent_command_step::<_, _, _, &str, _>(
            IdempotencyGuard::<u8, u16, u32>::Unkeyed,
            Err("decoder")
        ),
        AgentCommandStep::FinishDecodeRefusal(IdempotencyGuard::Unkeyed, "decoder")
    ));
    assert!(matches!(
        agent_command_step(
            IdempotencyGuard::<u8, u16, u32>::Unkeyed,
            Ok::<_, &str>("command")
        ),
        AgentCommandStep::Execute(IdempotencyGuard::Unkeyed, "command")
    ));
}

#[test]
fn legacy_agent_admission_looks_up_only_expired_replacements() {
    use cma_api_rest::{
        agent_admission_rules::agent_lookup_before_admit, idempotency_guard::IdempotencyGuard,
        IdempotencyProblem,
    };

    for replaced_expired in [false, true] {
        let acquired = IdempotencyGuard::<u8, u16, u32>::Acquired {
            store: 1,
            claim: 2,
            replaced_expired,
        };
        assert_eq!(agent_lookup_before_admit(&acquired), replaced_expired);
    }
    assert!(!agent_lookup_before_admit(
        &IdempotencyGuard::<u8, u16, u32>::Fenced(IdempotencyProblem::Pending)
    ));
    assert!(!agent_lookup_before_admit(
        &IdempotencyGuard::<u8, u16, u32>::Unkeyed
    ));
}

#[test]
fn legacy_agent_decode_refusal_checks_standing_only_with_both_inputs() {
    use cma_api_rest::agent_admission_rules::{agent_body_intake, AgentBodyIntake};

    assert!(matches!(
        agent_body_intake::<u8, _, _, _>(Err("decode"), Some("original caller"), Some(17)),
        AgentBodyIntake::CheckStanding("decode", "original caller", 17)
    ));
    assert!(matches!(
        agent_body_intake::<u8, _, _, u8>(Err("decode"), Some("original caller"), None),
        AgentBodyIntake::RefuseDecode("decode")
    ));
    assert!(matches!(
        agent_body_intake::<_, &str, _, _>(Ok(31), Some("original caller"), Some(17)),
        AgentBodyIntake::DecodeSucceeded(31)
    ));
}

#[test]
fn legacy_agent_message_alone_has_the_original_queued_body() {
    use cma_api_rest::agent_admission_rules::agent_accepted_body;

    assert_eq!(agent_accepted_body(true), Some(true));
    assert_eq!(agent_accepted_body(false), None);
}

#[test]
fn legacy_agent_folded_admission_keeps_sealed_reply_fallback_and_refusal() {
    use cma_api_rest::agent_admission_rules::{agent_folded_reply, FoldedAdmission};

    assert_eq!(
        agent_folded_reply(
            "accepted",
            FoldedAdmission::<&str>::Succeeded { sealed: true }
        ),
        Ok(Some("accepted"))
    );
    assert_eq!(
        agent_folded_reply(
            "accepted",
            FoldedAdmission::<&str>::Succeeded { sealed: false }
        ),
        Ok(None)
    );
    for (fallback_reported, reservation_attempted, expected) in [
        (true, None, Ok(None)),
        (false, Some(false), Ok(None)),
        (false, Some(true), Err("original refusal")),
        (false, None, Err("original refusal")),
    ] {
        assert_eq!(
            agent_folded_reply(
                "accepted",
                FoldedAdmission::Failed {
                    error: "original refusal",
                    fallback_reported,
                    reservation_attempted,
                }
            ),
            expected
        );
    }
}

#[test]
fn legacy_agent_completion_keeps_admission_failure_recoverable() {
    use cma_api_rest::agent_admission_rules::{agent_completion, AgentCompletion};

    assert!(matches!(
        agent_completion(
            Err("admission refusal"),
            Some(("original response", "encoded", false))
        ),
        AgentCompletion::LeaveRecoverable("admission refusal")
    ));
    assert!(matches!(
        agent_completion(
            Ok::<(), &str>(()),
            Some(("original response", "encoded", true))
        ),
        AgentCompletion::AlreadySealed("original response")
    ));
    assert!(matches!(
        agent_completion(
            Ok::<(), &str>(()),
            Some(("original response", "encoded", false))
        ),
        AgentCompletion::RecordEncoded("original response", "encoded")
    ));
    assert!(matches!(
        agent_completion::<&str, &str, &str>(Ok(()), None),
        AgentCompletion::RecordAcknowledgement
    ));
}

#[test]
fn legacy_agent_direct_admission_preserves_distinct_outcomes() {
    use cma_api_rest::agent_admission_rules::{
        agent_direct_reply, DirectAdmissionOutcome, DirectAdmissionReply,
    };

    assert!(matches!(
        agent_direct_reply::<_, &str>("prepared", Ok(DirectAdmissionOutcome::Committed)),
        DirectAdmissionReply::Acknowledge("prepared")
    ));
    assert!(matches!(
        agent_direct_reply::<_, &str>(
            "prepared",
            Ok(DirectAdmissionOutcome::AccountDeletionInProgress)
        ),
        DirectAdmissionReply::AccountDeletionInProgress
    ));
    assert!(matches!(
        agent_direct_reply::<_, &str>("prepared", Ok(DirectAdmissionOutcome::Fallback)),
        DirectAdmissionReply::Fallback
    ));
    assert!(matches!(
        agent_direct_reply("prepared", Err("original admission refusal")),
        DirectAdmissionReply::CheckStanding("original admission refusal")
    ));
}

#[test]
fn legacy_agent_standing_refusal_takes_precedence_after_direct_failure() {
    use cma_api_rest::agent_admission_rules::agent_direct_refusal;

    assert_eq!(
        agent_direct_refusal("admission refused", Err("account deletion in progress")),
        "account deletion in progress"
    );
    assert_eq!(
        agent_direct_refusal("admission refused", Ok(())),
        "admission refused"
    );
}

#[test]
fn legacy_agent_fence_acknowledges_only_an_authorized_retained_receipt() {
    use cma_api_rest::{
        agent_admission_rules::{agent_fenced_reply, FencedAdmissionReply},
        IdempotencyProblem,
    };

    assert!(matches!(
        agent_fenced_reply::<_, &str>(IdempotencyProblem::Reused, Ok(Some("existing receipt"))),
        FencedAdmissionReply::Acknowledge
    ));
    assert!(matches!(
        agent_fenced_reply::<&str, &str>(IdempotencyProblem::Reused, Ok(None)),
        FencedAdmissionReply::ReturnFence(IdempotencyProblem::Reused)
    ));
    assert!(matches!(
        agent_fenced_reply::<&str, _>(IdempotencyProblem::Reused, Err("authorized lookup refused")),
        FencedAdmissionReply::RefuseLookup("authorized lookup refused")
    ));
}

#[test]
fn legacy_agent_folded_reservation_is_read_only_for_eligible_refusals() {
    use cma_api_rest::agent_admission_rules::{agent_folded_read_reservation, FoldedRefusalKind};

    for kind in [
        FoldedRefusalKind::Authority,
        FoldedRefusalKind::Input,
        FoldedRefusalKind::ModelMismatch,
    ] {
        assert!(agent_folded_read_reservation(kind, false));
    }
    for kind in [
        FoldedRefusalKind::Authority,
        FoldedRefusalKind::Input,
        FoldedRefusalKind::ModelMismatch,
        FoldedRefusalKind::Other,
    ] {
        assert!(!agent_folded_read_reservation(kind, true));
    }
    assert!(!agent_folded_read_reservation(
        FoldedRefusalKind::Other,
        false
    ));
}

#[test]
fn legacy_agent_outer_completion_uses_the_original_claim_and_outcome() {
    use cma_api_rest::agent_admission_rules::agent_outer_completion;

    let claim = [1u8, 2, 3];
    let outcome = [4u8, 5, 6];
    let (bound_claim, bound_outcome, key) =
        agent_outer_completion(&claim, &outcome, Ok::<_, &str>("original digest")).unwrap();
    assert!(std::ptr::eq(&claim, bound_claim));
    assert!(std::ptr::eq(&outcome, bound_outcome));
    assert_eq!(key, "original digest");
    assert!(agent_outer_completion::<_, _, &str, _>(&claim, &outcome, Err("bad key")).is_none());
}

#[test]
fn agent_attachment_chunks_preserve_limit_precedence() {
    use cma_api_rest::attachment_upload_rules::{attachment_chunk, AttachmentChunk};

    assert!(matches!(
        attachment_chunk(8, Some(3), 2, 7),
        AttachmentChunk::TooLarge
    ));
    assert!(matches!(
        attachment_chunk(8, Some(3), 2, 2),
        AttachmentChunk::WrongLength
    ));
    assert!(matches!(
        attachment_chunk(8, Some(8), 2, 6),
        AttachmentChunk::Accept
    ));
    assert!(matches!(
        attachment_chunk(8, Some(3), usize::MAX, 0),
        AttachmentChunk::Accept
    ));
    assert!(matches!(
        attachment_chunk(usize::MAX, None, usize::MAX, 1),
        AttachmentChunk::TooLarge
    ));
}

#[test]
fn agent_attachment_body_requires_the_exact_declared_length() {
    use cma_api_rest::attachment_upload_rules::attachment_body_complete;

    assert!(!attachment_body_complete(Some(4), 3));
    assert!(!attachment_body_complete(Some(4), 5));
    assert!(attachment_body_complete(Some(4), 4));
    assert!(attachment_body_complete(None, 23));
    assert!(attachment_body_complete(Some(0), 0));
    assert!(!attachment_body_complete(Some(0), 1));
}

#[test]
fn agent_attachment_header_preserves_presence_and_refuses_repetition() {
    use cma_api_rest::attachment_upload_rules::attachment_header;

    assert_eq!(attachment_header(Some("original"), true), Err(()));
    assert_eq!(
        attachment_header(Some("original"), false),
        Ok(Some("original"))
    );
    assert_eq!(attachment_header::<&str>(None, false), Ok(None));
}

#[test]
fn agent_attachment_declared_length_preserves_parse_and_limit_refusals() {
    use cma_api_rest::attachment_upload_rules::{
        attachment_declared_length, AttachmentLengthRefusal,
    };

    assert!(matches!(
        attachment_declared_length(8, Err("invalid number")),
        Err(AttachmentLengthRefusal::Invalid)
    ));
    assert!(matches!(
        attachment_declared_length::<&str>(8, Ok(0)),
        Ok(0)
    ));
    assert!(matches!(
        attachment_declared_length::<&str>(8, Ok(8)),
        Ok(8)
    ));
    assert!(matches!(
        attachment_declared_length::<&str>(8, Ok(9)),
        Err(AttachmentLengthRefusal::TooLarge)
    ));
}

#[test]
fn agent_attachment_upload_keeps_the_original_body_and_refusal() {
    use cma_api_rest::attachment_upload_rules::{attachment_upload_body, AttachmentBodyRefusal};

    assert!(matches!(
        attachment_upload_body::<_, &str, &str>(Ok(Ok(b"original attachment"))),
        Ok(b"original attachment")
    ));
    assert!(matches!(
        attachment_upload_body::<&[u8], _, &str>(Ok(Err("invalid framing"))),
        Err(AttachmentBodyRefusal::Framing("invalid framing"))
    ));
    assert!(matches!(
        attachment_upload_body::<&[u8], &str, _>(Err("clock elapsed")),
        Err(AttachmentBodyRefusal::TimedOut)
    ));
}

#[test]
fn agent_attachment_metadata_prioritizes_the_original_key_refusal() {
    use cma_api_rest::attachment_upload_rules::{
        attachment_request_metadata, AttachmentMetadataRefusal,
    };

    assert!(matches!(
        attachment_request_metadata::<&str, &str, _, _>(Err("missing key"), Err("malformed")),
        Err(AttachmentMetadataRefusal::Key("missing key"))
    ));
    assert!(matches!(
        attachment_request_metadata::<_, &str, &str, _>(Ok("original key"), Err("malformed")),
        Err(AttachmentMetadataRefusal::Query)
    ));
    assert!(matches!(
        attachment_request_metadata::<_, _, &str, &str>(Ok("original key"), Ok("original name")),
        Ok(("original key", "original name"))
    ));
}

#[test]
fn agent_attachment_media_type_rejects_encoded_bodies() {
    use cma_api_rest::attachment_upload_rules::attachment_media_type;

    assert_eq!(attachment_media_type(None, false), Some("application/octet-stream"));
    assert_eq!(attachment_media_type(Some("text/plain"), false), Some("text/plain"));
    assert_eq!(attachment_media_type(Some("text/plain"), true), None);
    assert_eq!(attachment_media_type(None, true), None);
}

#[test]
fn agent_attachment_problem_keeps_exact_public_refusals() {
    use cma_api_rest::attachment_upload_rules::{attachment_failure, AttachmentFailure, AttachmentReply};

    assert!(matches!(
        attachment_failure::<_, u16>(AttachmentFailure::Access("missing resource")),
        AttachmentReply::Access("missing resource")
    ));
    assert!(matches!(
        attachment_failure::<u8, _>(AttachmentFailure::Capacity("retry later")),
        AttachmentReply::Capacity("retry later")
    ));
    for (failure, status, code, detail) in [
        (
            AttachmentFailure::<u8,
            u16>::Invalid,
            400,
            "invalid_attachment", "Attachment metadata or body is invalid.",
        ),
        (
            AttachmentFailure::<u8,
            u16>::TooLarge,
            413,
            "attachment_too_large", "Each attachment may contain at most 20 MiB.",
        ),
        (
            AttachmentFailure::<u8,
            u16>::NotReady,
            409,
            "attachment_agent_not_ready", "The Agent environment must be active before uploading attachments.",
        ),
        (
            AttachmentFailure::<u8,
            u16>::Unsupported,
            409,
            "attachment_runtime_upgrade_required", "This retained runtime does not support persistent attachment uploads. Use an Agent created with a supported runtime.",
        ),
        (
            AttachmentFailure::<u8,
            u16>::Conflict,
            409,
            "attachment_conflict", "The upload key or Agent environment changed. Retry an uncertain upload using the original key and file.",
        ),
        (
            AttachmentFailure::<u8,
            u16>::Unavailable,
            503,
            "attachment_unavailable", "Upload is temporarily unavailable. Retry with the original key and file.",
        ),
    ] {
        let AttachmentReply::Problem(actual_status, actual_code, actual_detail) =
            attachment_failure(failure)
        else {
            panic!("expected an attachment problem");
        };
        assert_eq!((actual_status, actual_code, actual_detail), (status, code, detail));
    }
}

#[test]
fn agent_share_view_requires_the_original_agent_and_link() {
    use cma_api_rest::agent_share_link_rules::agent_share_link_parts;
    use cma_types::{resource_access::ResourceSelector, AgentId, SandboxId};

    assert_eq!(
        agent_share_link_parts(
            ResourceSelector::Agent { agent_id: AgentId("agent-one".into()) },
            Some("link-two"),
        ),
        Some((AgentId("agent-one".into()), "link-two"))
    );
    assert_eq!(
        agent_share_link_parts(
            ResourceSelector::Agent { agent_id: AgentId("agent-one".into()) },
            None::<&str>,
        ),
        None
    );
    assert_eq!(
        agent_share_link_parts(
            ResourceSelector::Sandbox { sandbox_id: SandboxId("sandbox-one".into()) },
            Some("link-two"),
        ),
        None
    );
}

#[test]
fn agent_share_revocation_preserves_the_command_and_backend() {
    use cma_api_rest::agent_share_link_rules::{agent_share_revocation, AgentShareRevocation};

    assert!(matches!(
        agent_share_revocation(Some("tracked workflow"), "original revocation"),
        AgentShareRevocation::Tracked("tracked workflow", "original revocation")
    ));
    assert!(matches!(
        agent_share_revocation(None::<&str>, "original revocation"),
        AgentShareRevocation::Direct("original revocation")
    ));
}

#[test]
fn agent_access_credential_preserves_nonempty_input() {
    use cma_api_rest::agent_access_approval::access_credential;

    assert_eq!(access_credential(None), None);
    assert_eq!(access_credential(Some("")), None);
    assert_eq!(access_credential(Some(" ")), Some(" "));
    assert_eq!(access_credential(Some("retained")), Some("retained"));
}

#[test]
fn agent_access_approval_preserves_credential_precedence() {
    use cma_api_rest::agent_access_approval::{access_approval, AccessApproval};
    use cma_types::SubjectId;

    let subject = SubjectId::new("owner");
    let signature = || Some((SubjectId::new("owner"), 51u16));
    assert!(matches!(
        access_approval(None::<u8>, signature(), None, &subject),
        AccessApproval::Signed(owner, 51) if owner == subject
    ));
    assert!(matches!(
        access_approval(Some(17u8), signature(), Some("direct"), &subject),
        AccessApproval::Refused
    ));
    assert!(matches!(
        access_approval(
            None::<u8>,
            Some((SubjectId::new("other-owner"), 51u16)),
            Some("direct"),
            &subject
        ),
        AccessApproval::Refused
    ));
    assert!(matches!(
        access_approval::<u16, _>(Some(17u8), None, Some(""), &subject),
        AccessApproval::Refused
    ));
    assert!(matches!(
        access_approval::<u16, _>(Some(17u8), None, Some("direct"), &subject),
        AccessApproval::GitHub(17, "direct")
    ));
    assert!(matches!(
        access_approval::<u16, u8>(None, None, Some("direct"), &subject),
        AccessApproval::Direct("direct")
    ));
}

#[test]
fn agent_access_scope_refuses_duplicate_services() {
    use cma_api_rest::agent_access_approval::access_services_distinct;

    assert!(access_services_distinct(&[]));
    assert!(access_services_distinct(&["api-github".into()]));
    assert!(access_services_distinct(&["api-github".into(), "API-github".into()]));
    assert!(!access_services_distinct(&[
        "api-github".into(),
        "ornn-api".into(),
        "api-github".into(),
    ]));
    assert!(!access_services_distinct(&["".into(), "".into()]));
}

#[test]
fn artifact_download_metadata_preserves_filename() {
    use cma_api_rest::agent_artifact_rules::artifact_disposition;

    assert_eq!(
        artifact_disposition(""),
        "attachment; filename=\"artifact-.bin\""
    );
    assert_eq!(
        artifact_disposition("abc"),
        "attachment; filename=\"artifact-abc.bin\""
    );
    assert_eq!(
        artifact_disposition("á雪"),
        "attachment; filename=\"artifact-á雪.bin\""
    );
}

#[test]
fn relocated_http_rules_preserve_boundary_values() {
    use cma_api_rest::{
        diagnostic_correlation, http_observation_method, retained_context_route,
    };

    use cma_api_rest::image_manager_retirement_rules::retired_image_edge_probe;

    assert!(retired_image_edge_probe(Some("edge")));
    for query in [None, Some(""), Some("EDGE"), Some("edge="), Some("edge&x=1")] {
        assert!(!retired_image_edge_probe(query));
    }
    for method in ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"] {
        assert_eq!(http_observation_method(method), method);
    }
    for method in ["CONNECT", "TRACE", "", "get"] {
        assert_eq!(http_observation_method(method), "OTHER");
    }

    let route = "/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}/events/{event_id}";
    assert!(retained_context_route("GET", route));
    assert!(!retained_context_route("HEAD", route));
    assert!(!retained_context_route("GET", "/other"));
    let value = b"0123456789abcdef0123456789abcdef";
    assert_eq!(diagnostic_correlation(Some(value), None), Some(value.as_slice()));
    assert_eq!(diagnostic_correlation(Some(value), Some(value)), None);
    assert_eq!(diagnostic_correlation(Some(&value[..31]), None), None);
    assert_eq!(diagnostic_correlation(Some(b"0123456789ABCDEF0123456789ABCDEF"), None), None);
    assert_eq!(diagnostic_correlation(None, None), None);
}

#[test]
fn retained_context_observation_preserves_phase_and_correlation() {
    use cma_api_rest::{context_diagnostics_enabled, context_phase_outcomes, diagnostic_attempt};

    let value = b"0123456789abcdef0123456789abcdef".as_slice();
    assert_eq!(diagnostic_attempt(Some(value), None), (Some(value), "propagated"));
    assert_eq!(diagnostic_attempt(Some(value), Some(value)), (None, "invalid"));
    assert_eq!(diagnostic_attempt(Some(&value[..31]), None), (None, "invalid"));
    assert_eq!(diagnostic_attempt(None, None), (None, "absent"));

    assert_eq!(context_phase_outcomes(Some(&10), &25, Some(200)), ("completed", "completed", &10));
    assert_eq!(context_phase_outcomes(Some(&10), &25, None), ("completed", "cancelled", &10));
    assert_eq!(context_phase_outcomes(None, &25, Some(403)), ("refused", "completed", &25));
    assert_eq!(context_phase_outcomes(None, &25, None), ("cancelled", "cancelled", &25));

    assert!(context_diagnostics_enabled(None, Some(true)));
    assert!(!context_diagnostics_enabled(None, None));
    assert!(!context_diagnostics_enabled(Some(None), Some(true)));
    assert!(!context_diagnostics_enabled(Some(Some(false)), Some(true)));
    assert!(context_diagnostics_enabled(Some(Some(true)), Some(false)));
}

#[test]
fn request_hash_label_requires_exact_ascii_hex() {
    use cma_api_rest::diagnostic_request_hash;

    let valid = "0123456789abcdefABCDEF0123456789abcdefABCDEF0123456789abcdefABCD";
    assert_eq!(valid.len(), 64);
    assert_eq!(diagnostic_request_hash(valid), valid);
    assert_eq!(diagnostic_request_hash(&valid[..63]), "none");
    assert_eq!(diagnostic_request_hash(&format!("{valid}0")), "none");
    assert_eq!(diagnostic_request_hash(&format!("{}g", &valid[..63])), "none");
    assert_eq!(diagnostic_request_hash(&format!("{}é", &valid[..62])), "none");
}

#[test]
fn http_event_stream_observation_preserves_media_type_and_success() {
    use cma_api_rest::{http_event_stream_content_type, http_event_stream_observation};
    let sse = b" \ttext/event-stream  ; charset=utf-8".as_slice();
    for status in [200, 204, 299] {
        assert_eq!(http_event_stream_observation(Some(sse), status), (true, true));
    }
    for status in [199, 300, 500] {
        assert_eq!(http_event_stream_observation(Some(sse), status), (true, false));
    }
    for field in ["text/event-streamx", "Text/event-stream", ";text/event-stream", "text/event -stream"] {
        assert!(!http_event_stream_content_type(field.as_bytes()));
        assert_eq!(http_event_stream_observation(Some(field.as_bytes()), 200), (false, false));
    }
    assert_eq!(http_event_stream_observation(None, 200), (false, false));
}

#[test]
fn http_body_finish_emits_exact_order_once() {
    use cma_api_rest::{http_body_finish_plan, BodyEnd, HttpBodyEffect};

    assert_eq!(
        http_body_finish_plan(false, BodyEnd::Eof, true, true),
        Some(("eof", [
            Some(HttpBodyEffect::ContractClosed),
            Some(HttpBodyEffect::BodyClosed),
            Some(HttpBodyEffect::BodyLifetime),
            Some(HttpBodyEffect::SseClosed),
        ]))
    );
    assert_eq!(
        http_body_finish_plan(false, BodyEnd::Error, false, true),
        Some(("error", [
            None,
            Some(HttpBodyEffect::BodyClosed),
            Some(HttpBodyEffect::BodyLifetime),
            Some(HttpBodyEffect::SseClosed),
        ]))
    );
    assert_eq!(
        http_body_finish_plan(false, BodyEnd::Dropped, false, false),
        Some(("dropped", [
            None,
            Some(HttpBodyEffect::BodyClosed),
            Some(HttpBodyEffect::BodyLifetime),
            None,
        ]))
    );
    assert_eq!(http_body_finish_plan(true, BodyEnd::Dropped, true, true), None);
}

#[test]
fn http_body_poll_keeps_byte_count_and_terminal_class() {
    use cma_api_rest::{http_body_poll, HttpBodyPoll, HttpBodyPollAction};

    for bytes in [None, Some(0), Some(8), Some(usize::MAX)] {
        assert_eq!(
            http_body_poll(HttpBodyPoll::Frame { bytes }),
            (bytes, HttpBodyPollAction::CheckEnd)
        );
    }
    assert_eq!(
        http_body_poll(HttpBodyPoll::Pending),
        (None, HttpBodyPollAction::Wait)
    );
    assert_eq!(
        http_body_poll(HttpBodyPoll::Error),
        (None, HttpBodyPollAction::FinishError)
    );
    assert_eq!(
        http_body_poll(HttpBodyPoll::Exhausted),
        (None, HttpBodyPollAction::FinishEof)
    );
}

#[test]
fn http_body_end_signal_finishes_only_on_eof() {
    use cma_api_rest::{http_body_end_signal, BodyEnd};

    assert!(http_body_end_signal(false).is_none());
    assert!(matches!(http_body_end_signal(true), Some(BodyEnd::Eof)));
}

#[test]
fn http_attempt_cancellation_effects_follow_classification() {
    use cma_api_rest::{http_attempt_finish, HttpAttemptEffect::*};

    assert_eq!(
        http_attempt_finish(true),
        [Some(Classify), Some(ReleaseInFlight), None, None]
    );
    assert_eq!(
        http_attempt_finish(false),
        [
            Some(Classify),
            Some(ReleaseInFlight),
            Some(CountCancellation),
            Some(ObserveCancellationTime),
        ]
    );
}

#[tokio::test]
async fn account_deletion_post_keeps_refusal_order_and_exact_acknowledgement() {
    use axum::body::Body;
    use cma_api_rest::{rest::account_deletion_router, AuthMethod, AuthenticatedSubject};
    use cma_types::SubjectId;
    use layer2_core::account_deletion::{
        AccountDeletionService, AvailableAccounts, MemoryAccountDeletionStore,
        OwnerSessionAuthority,
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    let router = account_deletion_router(Arc::new(AccountDeletionService::new(
        Arc::new(MemoryAccountDeletionStore::default()),
        Arc::new(AvailableAccounts),
        true,
    )));
    for (binding, key, payload, expected, code) in [
        (
            true,
            None,
            "{",
            403,
            "account_deletion_requires_owner_session",
        ),
        (false, None, "{", 400, "missing_idempotency_key"),
        (false, Some("command"), "{", 400, "invalid_json"),
        (
            false,
            Some("command"),
            "{}",
            422,
            "account_deletion_acknowledgement_required",
        ),
        (
            false,
            Some("command"),
            r#"{"acknowledge":"irreversible "}"#,
            422,
            "account_deletion_acknowledgement_required",
        ),
        (
            false,
            Some("command"),
            r#"{"acknowledge":"IRREVERSIBLE"}"#,
            422,
            "account_deletion_acknowledgement_required",
        ),
        (
            false,
            Some("command"),
            r#"{"acknowledge":"irreversible"}"#,
            202,
            "",
        ),
    ] {
        let mut request = Request::post("/api/v1/account/deletion")
            .header(header::CONTENT_TYPE, "application/json")
            .extension(AuthenticatedSubject(SubjectId::new("deletion-owner")))
            .extension(OwnerSessionAuthority::verified_personal(SubjectId::new(
                "deletion-owner",
            )));
        if binding {
            request = request.extension(AuthMethod::BindingKey {
                binding_id: "fixture-binding".into(),
            });
        }
        if let Some(key) = key {
            request = request.header("idempotency-key", key);
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::from(payload)).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        if expected == 202 {
            assert_eq!(
                response.headers()[header::LOCATION],
                "/api/v1/account/deletion"
            );
        }
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        if expected == 202 {
            assert_eq!(body["status"], "running");
            assert_eq!(body["step"], "inventory");
            assert!(body["id"].is_string());
            assert!(body["completed_at"].is_null());
            let query = Request::get("/api/v1/account/deletion")
                .extension(AuthenticatedSubject(SubjectId::new("deletion-owner")))
                .extension(OwnerSessionAuthority::verified_personal(SubjectId::new(
                    "deletion-owner",
                )))
                .body(Body::empty())
                .unwrap();
            let observed = router.clone().oneshot(query).await.unwrap();
            assert_eq!(observed.status().as_u16(), 200);
            let bytes = to_bytes(observed.into_body(), 4096).await.unwrap();
            let read: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(read, body);
        } else {
            assert_eq!(body["code"], code);
        }
    }
}

#[tokio::test]
async fn document_mutations_require_the_key_before_json() {
    use axum::body::Body;
    use cma_api_rest::{rest::documents_router, AuthenticatedSubject};
    use layer2_core::{
        document_artifacts::{
            memory::{MemoryDocumentBlobs, MemoryDocuments},
            DocumentService,
        },
        Authorization, Capability, SubjectId,
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    let router = documents_router(
        DocumentService::new(
            Arc::new(MemoryDocuments::default()),
            Arc::new(MemoryDocumentBlobs::default()),
        )
        .with_deletion_enabled(true),
    );
    let routes = [
        ("POST", "/api/v1/documents"),
        ("PATCH", "/api/v1/documents/fixture"),
        ("DELETE", "/api/v1/documents/fixture"),
        ("PUT", "/api/v1/documents/fixture/shares/guest"),
        ("DELETE", "/api/v1/documents/fixture/shares/guest"),
        ("POST", "/api/v1/documents/fixture/share-links"),
        ("DELETE", "/api/v1/documents/fixture/share-links/link"),
        ("POST", "/api/v1/documents/fixture/comments"),
        ("DELETE", "/api/v1/documents/fixture/comments/comment"),
    ];
    for (method, path) in routes {
        for (key, code) in [
            (None, "missing_idempotency_key"),
            (Some("fixture"), "invalid_json"),
        ] {
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header(header::CONTENT_TYPE, "application/json")
                .extension(AuthenticatedSubject(SubjectId::new("document-owner")))
                .extension(Authorization::new([Capability::UseOwnSandboxes]));
            if let Some(key) = key {
                request = request.header("idempotency-key", key);
            }
            let response = router
                .clone()
                .oneshot(request.body(Body::from("{")).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), 400, "{method} {path}");
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["code"], code, "{method} {path}");
        }
    }

    let request = Request::post("/api/v1/documents")
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", "create")
        .extension(AuthenticatedSubject(SubjectId::new("document-owner")))
        .extension(Authorization::new([Capability::UseOwnSandboxes]))
        .body(Body::from(
            r##"{"title":"Publication fixture","markdown":"# Body"}"##,
        ))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status().as_u16(), 201);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["revision"], 1);
    assert_eq!(body["title"], "Publication fixture");
    let path = format!("/api/v1/documents/{}", body["id"].as_str().unwrap());
    let valid = "a".repeat(64);
    let short = "a".repeat(63);
    let upper = "A".repeat(64);
    for (tokens, expected) in [
        (vec![], 200),
        (vec![valid.as_str()], 200),
        (vec![short.as_str()], 400),
        (vec![upper.as_str()], 400),
        (vec![valid.as_str(), valid.as_str()], 400),
    ] {
        let mut request = Request::get(&path)
            .extension(AuthenticatedSubject(SubjectId::new("document-owner")))
            .extension(Authorization::new([Capability::UseOwnSandboxes]));
        for token in tokens {
            request = request.header("x-cma-document-share-token", token);
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected);
    }
    let mut receipt = None;
    for (subject, key, revision, expected, code) in [
        ("another-owner", "delete", 1, 404, "document_not_found"),
        (
            "document-owner",
            "delete",
            2,
            409,
            "document_revision_conflict",
        ),
        ("document-owner", "delete", 1, 200, ""),
        ("document-owner", "delete", 1, 200, ""),
    ] {
        let request = Request::delete(&path)
            .header(header::CONTENT_TYPE, "application/json")
            .header("idempotency-key", key)
            .extension(AuthenticatedSubject(SubjectId::new(subject)))
            .extension(Authorization::new([Capability::UseOwnSandboxes]))
            .body(Body::from(format!("{{\"expected_revision\":{revision}}}")))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status().as_u16(), expected);
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        if expected == 200 {
            assert_eq!(body["revision"], 2);
            assert_eq!(
                body["id"].as_str().unwrap(),
                path.rsplit('/').next().unwrap()
            );
            assert!(body["deleted_at"].is_string());
            if let Some(previous) = &receipt {
                assert_eq!(&body, previous);
            }
            receipt = Some(body);
        } else {
            assert_eq!(body["code"], code);
        }
    }
}

#[path = "support/admin_money.rs"]
mod admin_money;

#[tokio::test]
async fn spend_refusals_precede_accounting_writes() {
    use cma_api_rest::money_rules::{
        cloud_observation, evaluated_time, spend_admission, ObservationError, SpendAdmissionError,
    };

    assert_eq!(
        spend_admission(Err("forbidden"), None::<u8>, Err::<u16, _>("invalid")),
        Err(SpendAdmissionError::Authority("forbidden"))
    );
    assert_eq!(
        spend_admission(Ok::<_, u8>(()), None::<u8>, Err::<u16, _>("invalid")),
        Err(SpendAdmissionError::Unavailable)
    );
    assert_eq!(
        spend_admission(Ok::<_, u8>(()), Some(7), Err::<u16, _>("invalid")),
        Err(SpendAdmissionError::InvalidBody)
    );
    assert_eq!(
        spend_admission(Ok::<_, u8>(()), Some(7), Ok::<_, u8>(17)),
        Ok((7, 17))
    );
    for (instant, clock, units, expected) in [
        (0, Some(0), 0, Ok((0, 0))),
        (
            4,
            Some(4),
            9_007_199_254_740_991,
            Ok((4, 9_007_199_254_740_991)),
        ),
        (
            4,
            Some(4),
            9_007_199_254_740_992,
            Err(ObservationError::Invalid),
        ),
        (5, Some(4), 0, Err(ObservationError::Invalid)),
        (u64::MAX, None, u64::MAX, Err(ObservationError::Unavailable)),
        (u64::MAX, Some(u64::MAX), 13, Ok((u64::MAX, 13))),
    ] {
        assert_eq!(cloud_observation(instant, clock, units), expected);
    }
    assert_eq!(evaluated_time(0), None);
    assert_eq!(evaluated_time(1), Some(1));
    assert_eq!(evaluated_time(u64::MAX), Some(u64::MAX));
    use axum::http::Method;
    let path = "/api/v1/admin/spend/observations";
    let (absent, _) = admin_money::fixture(false);
    assert_eq!(
        admin_money::request(&absent, Method::POST, path, false, Some(json!({})))
            .await
            .0,
        403
    );
    assert_eq!(
        admin_money::request(&absent, Method::POST, path, true, Some(json!({})))
            .await
            .0,
        503
    );
    let (router, ledger) = admin_money::fixture(true);
    for (units, through) in [
        (9_007_199_254_740_992u64, "2000-01-01T00:00:00Z"),
        (1, "2100-01-01T00:00:00Z"),
    ] {
        let body = json!({"source":"cloud","units":units,"observed_through":through});
        let (status, problem) =
            admin_money::request(&router, Method::POST, path, true, Some(body)).await;
        assert_eq!(status, 422);
        assert_eq!(problem["code"], "invalid_request");
    }
    assert!(ledger.observed().is_empty());
    let (status, body) = admin_money::request(&router, Method::POST, path, true, Some(json!({
        "source":"cloud", "observed_through":"2000-01-01T00:00:00Z", "units":9_007_199_254_740_991u64
    }))).await;
    assert_eq!(status, 200);
    assert_eq!(body["settings_revision"], 7);
    assert_eq!(
        ledger.observed(),
        vec![(946_684_800, 9_007_199_254_740_991)]
    );
}

#[tokio::test]
async fn settings_writes_preserve_omitted_fields_and_refusal_order() {
    use cma_api_rest::money_rules::{
        agent_open_patch, decoded_patch_field, patch_presence, patch_value, settings_patch,
        settings_replacement, ConcurrencyReplacement, PatchField, PatchPresence, PatchRefusal,
        ReplacementPlan, SettingsPatchPresence,
    };
    use ConcurrencyReplacement::{RetainAgentOpen, RetainAll, UseSubmitted};
    use PatchPresence::{Missing, Null, Value};

    for (limits, budget, expected) in [
        (
            None,
            false,
            ReplacementPlan::Edit {
                retain_budget: true,
                concurrency: RetainAll,
            },
        ),
        (
            None,
            true,
            ReplacementPlan::Edit {
                retain_budget: false,
                concurrency: RetainAll,
            },
        ),
        (
            Some(None),
            true,
            ReplacementPlan::Edit {
                retain_budget: false,
                concurrency: RetainAgentOpen,
            },
        ),
        (
            Some(None),
            false,
            ReplacementPlan::Edit {
                retain_budget: true,
                concurrency: RetainAgentOpen,
            },
        ),
        (
            Some(Some(None)),
            false,
            ReplacementPlan::Edit {
                retain_budget: true,
                concurrency: UseSubmitted,
            },
        ),
        (Some(Some(None)), true, ReplacementPlan::Configure),
        (Some(Some(Some(41))), true, ReplacementPlan::Configure),
    ] {
        assert_eq!(settings_replacement(limits, budget), expected);
    }
    assert_eq!(agent_open_patch(None, Some(23)), Some(23));
    assert_eq!(agent_open_patch(Some(None), Some(23)), None);
    assert_eq!(agent_open_patch(Some(Some(7)), Some(23)), Some(7));
    assert_eq!(agent_open_patch(Some(Some(0)), None), Some(0));

    let supplied = decoded_patch_field(Some(43u16));
    let null = decoded_patch_field(None::<u16>);
    let absent = PatchField::<u16>::default();
    assert_eq!(patch_presence(&supplied), Value);
    assert_eq!(patch_presence(&null), Null);
    assert_eq!(patch_presence(&absent), Missing);
    assert_eq!(patch_value(supplied), Some(43));
    assert_eq!(patch_value(null), None);
    assert_eq!(patch_value(absent), None);

    let empty = SettingsPatchPresence {
        concurrency: Missing,
        model_budget: Missing,
        usage_reporting: Missing,
        defaults: Missing,
        inactivity: Missing,
        retention: Missing,
        limits: Missing,
        triggers: Missing,
        marketplace: Missing,
    };
    assert_eq!(settings_patch(empty), Err(PatchRefusal::Empty));
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            model_budget: Value,
            ..empty
        }),
        Ok(())
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            concurrency: Null,
            model_budget: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("concurrency"))
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            concurrency: Value,
            model_budget: Null,
            defaults: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("model_budget"))
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            usage_reporting: Null,
            defaults: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("usage_reporting"))
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            defaults: Null,
            inactivity: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("defaults"))
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            inactivity: Null,
            retention: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("inactivity"))
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            retention: Null,
            limits: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("retention"))
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            limits: Null,
            triggers: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("limits"))
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            triggers: Null,
            marketplace: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("triggers"))
    );
    assert_eq!(
        settings_patch(SettingsPatchPresence {
            marketplace: Null,
            ..empty
        }),
        Err(PatchRefusal::Null("marketplace"))
    );
    use axum::http::Method;
    let (router, _) = admin_money::fixture(false);
    let path = "/api/v1/admin/settings";
    let settings_fields = [
        "concurrency",
        "model_budget",
        "usage_reporting",
        "defaults",
        "inactivity",
        "retention",
        "limits",
        "triggers",
        "marketplace",
    ];
    for (index, field) in settings_fields.into_iter().enumerate() {
        let mut invalid = json!({"expected_revision":0});
        invalid[field] = serde_json::Value::Null;
        if let Some(next) = settings_fields.get(index + 1) {
            invalid[*next] = serde_json::Value::Null;
        }
        let (status, problem) =
            admin_money::request(&router, Method::PATCH, path, true, Some(invalid)).await;
        assert_eq!(status, 422);
        assert_eq!(problem["field"], field);
        assert_eq!(problem["path"], field);
    }
    let (status, current) = admin_money::request(&router, Method::GET, path, true, None).await;
    assert_eq!(status, 200);
    assert_eq!(current["revision"], 0);
    let budget = json!({"enabled":true,"platform":{"period_cap":16_581_375,"period_start":"2026-11-01T00:00:00Z","period_end":"2026-12-01T00:00:00Z","warning_percent":80,"stop_percent":100,"protected_reserve":0,"lag_allowance":0},"owners":[{"owner":"budget-fixture","policy":{"owner_day_limit":65025,"turn_limit":255,"max_calls_per_turn":255,"day_timezone":"Asia/Singapore","input_token_units":1,"output_token_units":1,"max_unobserved_units":1,"usage_timeout_seconds":60}}]});
    let initial = json!({"expected_revision":0,"model_budget":budget,"concurrency":{"ordinary_relay_requests":7,"file_preview_concurrency":2,"agent_open_concurrency":5}});
    let (status, saved) =
        admin_money::request(&router, Method::PATCH, path, true, Some(initial)).await;
    assert_eq!(status, 200);
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["settings"]["model_budget"], budget);
    let (status, retained) = admin_money::request(&router, Method::PATCH, path, true, Some(json!({"expected_revision":1,"concurrency":{"ordinary_relay_requests":8,"file_preview_concurrency":2}}))).await;
    assert_eq!(status, 200);
    assert_eq!(retained["revision"], 2);
    assert_eq!(
        retained["settings"]["concurrency"]["agent_open_concurrency"],
        5
    );
    assert_eq!(retained["settings"]["model_budget"], budget);
    let mut replacement = retained["settings"].clone();
    replacement.as_object_mut().unwrap().remove("model_budget");
    replacement.as_object_mut().unwrap().remove("concurrency");
    let (status, saved) = admin_money::request(
        &router,
        Method::PUT,
        path,
        true,
        Some(json!({"expected_revision":2,"settings":replacement})),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        saved["settings"]["concurrency"],
        retained["settings"]["concurrency"]
    );
    assert_eq!(saved["settings"]["model_budget"], budget);
}

#[test]
fn revocation_keeps_share_identity_and_revision_bounds() {
    use cma_api_rest::release_rules::{
        revocation_admission, revocation_link_allowed, revocation_parts, share_action,
        share_identifier, RevocationAdmissionError, RevocationPartsError, ShareAction,
    };
    assert!(!share_identifier(""));
    assert!(!share_identifier("\t \u{2003}"));
    assert!(share_identifier(" \u{200b} "));
    assert!(share_identifier(&"a".repeat(128)));
    assert!(!share_identifier(&"a".repeat(129)));
    assert!(share_identifier(&"界".repeat(42)));
    assert!(!share_identifier(&"界".repeat(43)));
    assert_eq!(revocation_admission(Some("port"), "share", 1), Ok("port"));
    assert_eq!(
        revocation_admission(Some("port"), "share", 9_223_372_036_854_775_807),
        Ok("port")
    );
    assert_eq!(
        revocation_admission(None::<&str>, "share", 9_223_372_036_854_775_808),
        Err(RevocationAdmissionError::Invalid)
    );
    assert_eq!(
        revocation_admission(None::<&str>, "share", 0),
        Err(RevocationAdmissionError::Invalid)
    );
    assert_eq!(
        revocation_admission(None::<&str>, "share", 1),
        Err(RevocationAdmissionError::Unavailable)
    );
    assert!(revocation_link_allowed(&[b'A'; 64]));
    assert!(revocation_link_allowed(&[b'7'; 64]));
    assert!(!revocation_link_allowed(&[b'G'; 64]));
    assert!(!revocation_link_allowed(&[b'a'; 63]));
    assert!(!revocation_link_allowed(&[b'a'; 65]));
    assert_eq!(
        revocation_parts(Err::<u8, _>("bad body"), Err::<u16, _>("missing key")),
        Err(RevocationPartsError::Body("bad body"))
    );
    assert_eq!(
        revocation_parts(Ok::<_, &str>(7u8), Err::<u16, _>("missing key")),
        Err(RevocationPartsError::Key("missing key"))
    );
    assert_eq!(
        revocation_parts(Ok::<_, &str>(7u8), Ok::<_, &str>(999u16)),
        Ok((7, 999))
    );
    assert_eq!(
        share_action("share", None::<u8>),
        ShareAction::Revoke("share")
    );
    assert_eq!(
        share_action("other-share", Some(7u8)),
        ShareAction::SetMode("other-share", 7)
    );
}

#[test]
fn export_requires_owner_evidence_and_exact_page_window() {
    use cma_api_rest::release_rules::{
        export_append_allowed, export_cursor_allowed, export_query, export_transcript_request,
        export_window, ExportAdmissionError, ExportTranscriptWindow,
    };
    assert_eq!(
        export_query(None::<u8>, Err::<u16, _>("invalid")),
        Err(ExportAdmissionError::OwnerSessionRequired)
    );
    assert_eq!(
        export_query(Some(7u8), Err::<u16, _>("invalid")),
        Err(ExportAdmissionError::InvalidQuery)
    );
    assert_eq!(export_query(Some(7u8), Ok::<_, &str>(257u16)), Ok((7, 257)));
    assert!(export_cursor_allowed(None));
    assert!(export_cursor_allowed(Some(b"Ab_9-")));
    assert!(!export_cursor_allowed(Some(b"")));
    assert!(!export_cursor_allowed(Some(b"a/b")));
    assert!(export_cursor_allowed(Some(&[b'A'; 128])));
    assert!(!export_cursor_allowed(Some(&[b'A'; 129])));
    assert_eq!(
        export_transcript_request("agent-1", None, None, None, None, None),
        Some(ExportTranscriptWindow {
            turn: None,
            after: None,
            through: None,
            limit: 32
        })
    );
    assert_eq!(
        export_transcript_request("agent-1", None, None, None, None, Some(0)),
        Some(ExportTranscriptWindow {
            turn: None,
            after: None,
            through: None,
            limit: 0
        })
    );
    assert_eq!(
        export_transcript_request(
            "agent-1",
            Some("agent-1"),
            Some(5),
            Some(7),
            Some(11),
            Some(13)
        ),
        Some(ExportTranscriptWindow {
            turn: Some(5),
            after: Some(7),
            through: Some(11),
            limit: 13
        })
    );
    assert!(export_transcript_request(
        "agent-1",
        Some("agent-2"),
        Some(5),
        Some(7),
        Some(11),
        Some(13)
    )
    .is_none());
    assert!(export_transcript_request(
        "agent-1",
        Some("agent-1"),
        Some(5),
        Some(7),
        Some(11),
        None
    )
    .is_none());
    assert!(export_transcript_request("agent/1", None, None, None, None, None).is_none());
    assert!(export_transcript_request("agent-1", None, Some(5), None, None, None).is_none());
    assert_eq!(export_window(Some(5), Some(7), Some(11)), Some((5, 7, 11)));
    assert_eq!(export_window(Some(5), Some(7), None), None);
    assert!(export_append_allowed(1048575, 1));
    assert!(!export_append_allowed(1048575, 2));
    assert!(export_append_allowed(1048576, 0));
    assert!(!export_append_allowed(1048576, 1));
    assert!(!export_append_allowed(usize::MAX, usize::MAX));
}

#[tokio::test]
async fn account_deletion_refusals_preserve_public_problem_documents() {
    use cma_api_rest::rest::account_deletion_problem;
    use layer2_core::account_deletion::AccountDeletionError::*;
    for (input, status, slug, code, detail) in [
        (RecoveryRequired, 409, "idempotency-recovery-required", "idempotency_recovery_required", "Replay this request with the same Idempotency-Key to reconcile its durable acceptance."),
        (Unavailable, 503, "account-deletion-unavailable", "account_deletion_unavailable", "Account deletion is not enabled."),
        (AcknowledgementRequired, 422, "account-deletion-acknowledgement-required", "account_deletion_acknowledgement_required", "Acknowledge irreversible deletion before requesting it."),
        (RequiresOwnerSession, 403, "account-deletion-requires-owner-session", "account_deletion_requires_owner_session", "Account deletion requires a verified human owner session."),
        (NotFound, 404, "account-deletion-not-found", "account_deletion_not_found", "No account deletion request exists."),
        (InProgress, 403, "account-deletion-in-progress", "account_deletion_in_progress", "Account deletion is in progress."),
        (InvalidIdempotencyKey, 400, "invalid-idempotency-key", "invalid_idempotency_key", "Idempotency-Key must contain between 1 and 255 visible ASCII bytes."),
        (Invalid, 503, "store-failed", "store_failed", "Account deletion state is temporarily unavailable."),
        (Conflict, 503, "store-failed", "store_failed", "Account deletion state is temporarily unavailable."),
        (Store("private fixture".into()), 503, "store-failed", "store_failed", "Account deletion state is temporarily unavailable."),
        (StaleFence, 503, "store-failed", "store_failed", "Account deletion state is temporarily unavailable."),
    ] {
        let response = account_deletion_problem(input);
        assert_eq!(response.status().as_u16(), status);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/problem+json");
        let data = to_bytes(response.into_body(), 4096).await.unwrap();
        let problem: serde_json::Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(problem["status"], status);
        assert!(problem["type"].as_str().unwrap().ends_with(&format!("/{slug}")));
        assert_eq!(problem["code"], code);
        assert_eq!(problem["detail"], detail);
    }
}

#[test]
fn model_funding_refusals_keep_the_original_request_guidance() {
    use cma_api_rest::model_funding_problem::projection;
    use layer2_core::sandbox::model_credit::FundingError::*;
    for (input, status, slug, code, detail) in [
        (Unsupported, 503, "model-funding-unsupported", "model_funding_unsupported", "Guaranteed model funding is not supported for this route. Keep the original request key and check its status before submitting again."),
        (Insufficient, 402, "model-funding-insufficient", "model_funding_insufficient", "Model funding is insufficient for this turn. Contact the person who manages model funding. Keep the original request key and check its status before submitting again."),
        (Unavailable, 503, "model-funding-unavailable", "model_funding_unavailable", "Model funding could not be verified. Check the original request status with the same key; do not submit a replacement request."),
        (Expired, 409, "model-funding-expired", "model_funding_expired", "The model funding reservation has expired. Check the original request status before requesting funding again."),
        (BindingChanged, 409, "model-funding-binding-changed", "model_funding_binding_changed", "Model funding no longer matches the current selection. Check the original request status and review the selection before requesting funding again."),
        (CheckpointChanged, 409, "model-funding-checkpoint-conflict", "model_funding_checkpoint_conflict", "The model funding checkpoint changed. Read the original request status before taking further action."),
        (NoReservation, 503, "model-funding-reconciliation-required", "model_funding_reconciliation_required", "The original model request requires reconciliation. Check its status with the same key; do not submit a replacement request."),
        (ReconciliationRequired, 503, "model-funding-reconciliation-required", "model_funding_reconciliation_required", "The original model request requires reconciliation. Check its status with the same key; do not submit a replacement request."),
        (Forbidden, 403, "sandbox-use-forbidden", "forbidden", "This operation requires authority to use the caller's sandboxes."),
    ] {
        let projected = projection(input);
        assert_eq!((projected.0.as_u16(), projected.1, projected.2, projected.3), (status, slug, detail, code));
    }
}

#[test]
fn revocation_refusals_preserve_retry_guards() {
    use cma_api_rest::refusal_rules::{revocation_refusal, RevocationRefusal::*};
    for (input, status, code, detail) in [
        (
            AuthorityChanged,
            404,
            "resource_not_found",
            "Resource not found.",
        ),
        (
            IdempotencyConflict,
            409,
            "idempotency_key_reused",
            "The key was used for another share command.",
        ),
        (
            Closing,
            409,
            "resource_revocation_conflict",
            "Another share change is pending. Keep the original command key.",
        ),
        (
            Capacity,
            429,
            "resource_revocation_capacity",
            "Revocation capacity is temporarily unavailable. Retry the same command key.",
        ),
    ] {
        assert_eq!(revocation_refusal(input), (status, code, detail, code));
    }
    for input in [
        Disabled,
        EvidenceMismatch,
        Corrupt,
        Unknown,
        Unavailable,
        Protocol,
    ] {
        assert_eq!(revocation_refusal(input), (503, "resource_revocation_unavailable", "Revocation could not be confirmed. Keep the original command key and check its status or retry.", "resource_revocation_unavailable"));
    }
}

#[test]
fn operator_admission_precedes_key_body_and_service_observations() {
    use cma_api_rest::operator_rules::*;
    assert_eq!(operator_service(Err("denied"), None::<u8>), Err(OperatorServiceError::Authority("denied")));
    assert_eq!(operator_service(Ok::<_,&str>(()), None::<u8>), Err(OperatorServiceError::Unavailable));
    assert_eq!(operator_service(Ok::<_,&str>(()), Some(17u8)), Ok(17));
    assert_eq!(operator_body(Err("denied"), Err::<u8,_>("invalid")), Err(OperatorBodyError::Authority("denied")));
    assert_eq!(operator_body(Ok::<_,&str>(()), Err::<u8,_>("invalid")), Err(OperatorBodyError::Body("invalid")));
    assert_eq!(operator_body(Ok::<_,&str>(()), Ok::<_,&str>(23u8)), Ok(23));
    assert_eq!(operator_keyed(Err("denied"), Err::<u8,_>("key"), Err::<u16,_>("body"), None::<u32>), Err(OperatorKeyedError::Authority("denied")));
    assert_eq!(operator_keyed(Ok::<_,&str>(()), Err::<u8,_>("key"), Err::<u16,_>("body"), None::<u32>), Err(OperatorKeyedError::Key("key")));
    assert_eq!(operator_keyed(Ok::<_,&str>(()), Ok::<_,&str>(11u8), Err::<u16,_>("body"), None::<u32>), Err(OperatorKeyedError::Body("body")));
    assert_eq!(operator_keyed(Ok::<_,&str>(()), Ok::<_,&str>(11u8), Ok::<_,&str>(15u16), None::<u32>), Err(OperatorKeyedError::Unavailable));
    assert_eq!(operator_keyed(Ok::<_,&str>(()), Ok::<_,&str>(11u8), Ok::<_,&str>(15u16), Some(26u32)), Ok((11,15,26)));
    assert_eq!(operator_admission_command(true, 23, "stop fixture"), OperatorAdmissionCommand::Stop { revision:23, reason:"stop fixture" });
    assert_eq!(operator_admission_command(false, 24, "resume fixture"), OperatorAdmissionCommand::Resume { revision:24, reason:"resume fixture" });
    assert_eq!(sandbox_event_page(None,None), Some((0,200)));
    assert_eq!(sandbox_event_page(Some(56),Some(1)), Some((56,1)));
    assert_eq!(sandbox_event_page(Some(u64::MAX),Some(200)), Some((u64::MAX,200)));
    assert_eq!(sandbox_event_page(None,Some(0)), None);
    assert_eq!(sandbox_event_page(None,Some(201)), None);
    assert_eq!(profile_retirement("agent", "agp-x"), Some(ProfileRetirement::Agent("agp-x")));
    assert_eq!(profile_retirement("workspace", "wsp-x"), Some(ProfileRetirement::Workspace("wsp-x")));
    assert_eq!(profile_retirement("sandbox", "sbp-x"), Some(ProfileRetirement::Sandbox("sbp-x")));
    assert_eq!(profile_retirement("AGENT", "agp-x"), None);
    assert!(optional_operator_key(None));
    assert!(optional_operator_key(Some(b"!~")));
    assert!(optional_operator_key(Some(&[b'!';128])));
    assert!(!optional_operator_key(Some(&[b'!';129])));
    assert!(!optional_operator_key(Some(b"")));
    assert!(!optional_operator_key(Some(b" ")));
    assert_eq!(operator_write_status(true), 202);
    assert_eq!(operator_write_status(false), 200);

}

#[tokio::test]
async fn operator_route_refusals_preserve_authority_and_input_precedence() {
    use axum::http::Method;
    use layer2_core::Capability;
    let (router, _) = admin_money::fixture(false);
    for (method, path, body, capability, hidden, admitted) in [
        (
            Method::GET,
            "/api/v1/admin/admission",
            None,
            Capability::ConfigurePlatform,
            403,
            503,
        ),
        (
            Method::POST,
            "/api/v1/admin/admission/stop",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            503,
        ),
        (
            Method::POST,
            "/api/v1/admin/admission/resume",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            503,
        ),
        (
            Method::PUT,
            "/api/v1/admin/admission/ceilings",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            503,
        ),
        (
            Method::POST,
            "/api/v1/admin/admission/pending-homes/reconcile",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            503,
        ),
        (
            Method::GET,
            "/api/v1/admin/warm-pools",
            None,
            Capability::ConfigurePlatform,
            403,
            503,
        ),
        (
            Method::POST,
            "/api/v1/admin/warm-pools",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            400,
        ),
        (
            Method::PUT,
            "/api/v1/admin/warm-pools/pool",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            400,
        ),
        (
            Method::POST,
            "/api/v1/admin/warm-pools/pool/reconcile",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            400,
        ),
        (
            Method::POST,
            "/api/v1/admin/settings/sandbox-quotas/lookup",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            422,
        ),
        (
            Method::PUT,
            "/api/v1/admin/settings/sandbox-quotas",
            Some(json!({})),
            Capability::ConfigurePlatform,
            403,
            422,
        ),
        (
            Method::POST,
            "/api/v1/admin/sandboxes/sb_fixture/retire?expected_revision=bad",
            None,
            Capability::ControlAnySandbox,
            404,
            400,
        ),
        (
            Method::POST,
            "/api/v1/admin/sandboxes/sb_fixture/retire-reviewed",
            Some(json!({})),
            Capability::ControlAnySandbox,
            404,
            400,
        ),
        (
            Method::GET,
            "/api/v1/admin/sandboxes/sb_fixture/events?limit=201",
            None,
            Capability::ReadAllSandboxes,
            404,
            400,
        ),
        (
            Method::POST,
            "/api/v1/admin/profiles/unknown/prof_fixture/retire",
            None,
            Capability::ControlAnySandbox,
            404,
            404,
        ),
    ] {
        let (status, _) = admin_money::request_with_capabilities(&router, method.clone(), path, [], body.clone()).await;
        assert_eq!(
            status,
            hidden,
            "{method} {path} with no capability"
        );
        let (status, _) = admin_money::request_with_capabilities(&router, method.clone(), path, [capability], body).await;
        assert_eq!(
            status,
            admitted,
            "{method} {path} with capability"
        );
    }
}

#[test]
fn admin_access_keeps_operator_identity_and_audit_visibility() {
    use cma_api_rest::admin_access_rules::*;
    assert_eq!(
        command_admission(Ok::<_, &str>(()), Ok::<_, &str>(3u8), Some(5u8)),
        Ok((3, 5))
    );
    assert_eq!(
        command_admission(Err("denied"), Err::<u8, _>("body"), None::<u8>),
        Err(CommandAdmissionError::Authority("denied"))
    );
    assert_eq!(
        command_admission(Ok::<_, &str>(()), Err::<u8, _>("body"), None::<u8>),
        Err(CommandAdmissionError::Body("body"))
    );
    assert_eq!(
        command_admission(Ok::<_, &str>(()), Ok::<_, &str>(3u8), None::<u8>),
        Err(CommandAdmissionError::ServiceUnavailable)
    );
    assert_eq!(runtime_observer(Ok::<_, &str>(()), None::<u8>), Ok(None));
    assert_eq!(runtime_observer(Err("denied"), Some(4u8)), Err("denied"));

    let subject = "fixture-operator";
    let grants = &[1, 6];
    assert!(!runtime_switch_caller(subject, grants, None));
    assert!(!runtime_switch_caller(
        subject,
        grants,
        Some(("other-operator", grants, RuntimeSwitchSource::Retained))
    ));
    assert!(!runtime_switch_caller(
        subject,
        grants,
        Some((subject, &[1, 7], RuntimeSwitchSource::Retained))
    ));
    for source in [
        RuntimeSwitchSource::Delegated,
        RuntimeSwitchSource::Binding,
        RuntimeSwitchSource::IdentityProxy,
        RuntimeSwitchSource::RequestBoundRead,
    ] {
        assert!(!runtime_switch_caller(
            subject,
            grants,
            Some((subject, grants, source))
        ));
    }
    for source in [
        RuntimeSwitchSource::Retained,
        RuntimeSwitchSource::Independent,
    ] {
        assert!(runtime_switch_caller(
            subject,
            grants,
            Some((subject, grants, source))
        ));
    }
    assert!(runtime_switch_reader(Some(1)));
    assert!(!runtime_switch_reader::<u8>(None));
    assert!(switch_oversize(413));
    assert!(!switch_oversize(422));
    assert_eq!(
        switch_receipt_id(Ok::<_, ()>(11), Ok::<_, ()>(23)),
        Some((11, 23))
    );
    assert_eq!(switch_receipt_id(Err::<u8, _>(()), Ok::<_, ()>(23)), None);

    assert_eq!(audit_visible(true, "fixture-actor"), Some("fixture-actor"));
    assert_eq!(audit_visible(false, "fixture-actor"), None);
    assert!(audit_names(true, 1));
    assert!(!audit_names(false, 1));
    assert!(!audit_names(true, 0));
    assert_eq!(
        audit_actor_authority(Err("audit"), Err("directory")),
        Err("audit")
    );
    assert_eq!(
        audit_actor_authority(Ok(()), Err("directory")),
        Err("directory")
    );
    assert_eq!(audit_actor_authority(Ok::<_, &str>(()), Ok(())), Ok(()));
    assert!(actor_search("é"));
    assert!(actor_search(&"a".repeat(128)));
    assert!(!actor_search("a"));
    assert!(!actor_search("a\u{0085}b"));
    assert!(!actor_search(&"a".repeat(129)));
    assert_eq!(audit_list_plan(AuditListView::Full), (false, false));
    assert_eq!(audit_list_plan(AuditListView::Summary), (true, false));
    assert_eq!(audit_list_plan(AuditListView::Requests), (true, true));
    assert_eq!(
        audit_cursor_position(b"v2:aa:x:y", b"aa", true, false, false, false, false),
        Some(6)
    );
    assert_eq!(
        audit_cursor_position(b"v2:aa:", b"aa", true, false, false, false, false),
        Some(6)
    );
    assert_eq!(
        audit_cursor_position(b"v2:ab:x", b"aa", false, false, false, false, false),
        None
    );
    assert_eq!(
        audit_cursor_position(b"legacy", b"aa", false, false, false, false, false),
        Some(0)
    );
    assert_eq!(
        audit_cursor_position(b"legacy", b"aa", false, false, false, false, true),
        None
    );
    assert_eq!(
        pause_command(false, Some(11)),
        Err(PauseCommandError::Unconfirmed)
    );
    assert_eq!(
        pause_command(true, None::<u8>),
        Err(PauseCommandError::Unavailable)
    );
    assert_eq!(pause_command(true, Some(11)), Ok(11));
}

#[tokio::test]
async fn admin_runtime_and_actor_routes_preserve_permission_refusals() {
    use axum::http::Method;
    use layer2_core::Capability;
    let (router, _) = admin_money::fixture(false);
    for (method, path, capability, body, when_admitted) in [
        (
            Method::POST,
            "/api/v1/admin/sandboxes/sb_fixture/runtime-update",
            Capability::ControlAnySandbox,
            Some(json!({})),
            422,
        ),
        (
            Method::POST,
            "/api/v1/admin/sandboxes/sb_fixture/runtime-migration",
            Capability::ControlAnySandbox,
            Some(json!({})),
            422,
        ),
        (
            Method::GET,
            "/api/v1/admin/sandboxes/sb_fixture/runtime-update/activity",
            Capability::ReadAllSandboxes,
            None,
            200,
        ),
        (
            Method::GET,
            "/api/v1/admin/runtime-inventory",
            Capability::ReadRuntimeInventory,
            None,
            503,
        ),
    ] {
        let (status, _) =
            admin_money::request_with_capabilities(&router, method.clone(), path, [], body.clone())
                .await;
        assert_eq!(status, 403, "{method} {path}");
        let (status, _) = admin_money::request_with_capabilities(
            &router,
            method.clone(),
            path,
            [capability],
            body,
        )
        .await;
        assert_eq!(status, when_admitted, "{method} {path}");
    }
    let path = "/api/v1/admin/activity/actors?q=x";
    let (status, _) = admin_money::request_with_capabilities(
        &router,
        Method::GET,
        path,
        [Capability::ReadActivityLog],
        None,
    )
    .await;
    assert_eq!(status, 403);
    let (status, _) = admin_money::request_with_capabilities(
        &router,
        Method::GET,
        path,
        [Capability::ReadActivityLog, Capability::ReadUserDirectory],
        None,
    )
    .await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn runtime_switch_routes_require_context_identity_and_the_same_capabilities() {
    use axum::{body::Body, http::Method};
    use cma_api_rest::{rest::admin::runtime_switches, AuthenticatedSubject};
    use cma_runtime_policy::{RegistryV1, Scope, SnapshotCell};
    use layer2_core::{
        resource_access::{CallerContext, CredentialContext, CredentialSource, ResourceActor},
        runtime_switches::{memory::MemorySwitchStore, RuntimeSwitchService},
        Authorization, Caller, Capability, SubjectId,
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    let reader = SnapshotCell::environment(
        Scope::AgentManager,
        RegistryV1::defaults(Scope::AgentManager),
    )
    .unwrap();
    let service = Arc::new(RuntimeSwitchService::new(
        Arc::new(MemorySwitchStore::default()),
        Arc::new(reader),
    ));
    let router = runtime_switches::router(service);
    let subject = SubjectId::new("switch-operator");
    let authority = Authorization::new([Capability::ConfigurePlatform]);
    for (context_subject, context_authority, source, expected) in [
        (
            "switch-operator",
            authority.clone(),
            CredentialSource::Retained,
            200,
        ),
        (
            "switch-operator",
            authority.clone(),
            CredentialSource::Independent { expires_at: None },
            200,
        ),
        (
            "other-operator",
            authority.clone(),
            CredentialSource::Retained,
            403,
        ),
        (
            "switch-operator",
            Authorization::new([Capability::ConfigurePlatform, Capability::ReadActivityLog]),
            CredentialSource::Retained,
            403,
        ),
        (
            "switch-operator",
            Authorization::none(),
            CredentialSource::Retained,
            403,
        ),
        (
            "switch-operator",
            authority.clone(),
            CredentialSource::delegated("switch-grant"),
            403,
        ),
        (
            "switch-operator",
            authority.clone(),
            CredentialSource::Binding,
            403,
        ),
    ] {
        let context_subject = SubjectId::new(context_subject);
        let context = CallerContext {
            caller: Caller::new(context_subject.clone(), context_authority),
            credential_source: source,
            credential: CredentialContext {
                issuer: "fixture".into(),
                subject: context_subject.clone(),
                credential_id: "fixture-credential".into(),
            },
            actor: ResourceActor::Api {
                subject: context_subject,
                delegation_id: None,
            },
            memberships: Vec::new(),
        };
        for (method, status) in [
            (Method::GET, expected),
            (Method::PATCH, if expected == 200 { 422 } else { 403 }),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(runtime_switches::SETTINGS_PATH)
                .extension(AuthenticatedSubject(subject.clone()))
                .extension(authority.clone())
                .extension(context.clone())
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status().as_u16(), status);
        }
    }
    let request = Request::builder()
        .uri(runtime_switches::SETTINGS_PATH)
        .extension(AuthenticatedSubject(subject))
        .extension(authority)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router.clone().oneshot(request).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let request = Request::builder()
        .uri(runtime_switches::PROJECTION_PATH)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router.oneshot(request).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn settings_actor_changes_are_hidden_without_audit_authority() {
    use axum::http::Method;
    use layer2_core::Capability;
    let (router, _) = admin_money::fixture(false);
    let path = "/api/v1/admin/settings";
    let (status, saved) = admin_money::request(
        &router, Method::PATCH, path, true,
        Some(json!({"expected_revision":0,"concurrency":{"ordinary_relay_requests":7,"file_preview_concurrency":2}})),
    ).await;
    assert_eq!(status, 200);
    assert!(saved.get("setting_changes").is_none());
    let (status, audited) = admin_money::request_with_capabilities(
        &router,
        Method::GET,
        path,
        [Capability::ConfigurePlatform, Capability::ReadActivityLog],
        None,
    )
    .await;
    assert_eq!(status, 200);
    let changes = audited["setting_changes"].as_object().unwrap();
    assert!(!changes.is_empty());
    assert!(changes.values().all(|value| value["revision"] == 1
        && value["actor_reference"]
            .as_str()
            .unwrap()
            .starts_with("actor-")));
}

#[test]
fn document_read_and_quota_rules_preserve_public_refusals() {
    use cma_api_rest::document_read_rules::*;
    for (reason, status, code) in [
        (
            DocumentRefusal::AccountDeletionInProgress,
            403,
            "account_deletion_in_progress",
        ),
        (
            DocumentRefusal::ShareRecipientUnavailable,
            409,
            "share_recipient_unavailable",
        ),
        (
            DocumentRefusal::InvalidShareRecipient,
            400,
            "invalid_share_recipient",
        ),
        (
            DocumentRefusal::RecipientDirectoryUnavailable,
            503,
            "recipient_directory_unavailable",
        ),
        (DocumentRefusal::Invalid, 400, "invalid_document_request"),
        (
            DocumentRefusal::SourceTooLarge,
            400,
            "invalid_document_request",
        ),
        (DocumentRefusal::NotFound, 404, "document_not_found"),
        (DocumentRefusal::Conflict, 409, "document_revision_conflict"),
        (
            DocumentRefusal::IdempotencyConflict,
            409,
            "idempotency_key_reused",
        ),
        (DocumentRefusal::Capacity, 429, "document_capacity"),
        (
            DocumentRefusal::QuotaExceeded {
                document_count: true,
                retained_bytes: false,
                retained_objects: true,
            },
            429,
            "document_capacity",
        ),
        (DocumentRefusal::Unavailable, 503, "document_unavailable"),
        (DocumentRefusal::Corrupt, 503, "document_unavailable"),
    ] {
        assert_eq!(document_refusal(reason), (status, code));
    }
    assert_eq!(
        document_limit_reasons(DocumentRefusal::QuotaExceeded {
            document_count: true,
            retained_bytes: false,
            retained_objects: true,
        }),
        [
            Some(DocumentLimit::DocumentCount),
            None,
            Some(DocumentLimit::RetainedObjects)
        ]
    );
    assert_eq!(
        document_limit_reasons(DocumentRefusal::Capacity),
        [Some(DocumentLimit::Other), None, None]
    );
    assert_eq!(
        document_limit_reasons(DocumentRefusal::SourceTooLarge),
        [Some(DocumentLimit::DocumentSourceBytes), None, None]
    );
    assert_eq!(
        document_limit_reasons(DocumentRefusal::NotFound),
        [None, None, None]
    );
    let ready = quota_projection(
        QuotaObservation::Ready {
            usage: [2, 7, 3],
            limits: [4, 8, 9],
            reclaim: Some(ReclaimState::Released),
        },
        true,
    );
    assert_eq!(
        ready,
        QuotaProjection {
            state: QuotaState::Ready,
            deletion_available: true,
            measures: Some([(2, 4), (7, 8), (3, 9)]),
            reclaim: Some(ReclaimState::Released)
        }
    );
    assert_eq!(
        quota_projection(QuotaObservation::Disabled, false),
        QuotaProjection {
            state: QuotaState::Disabled,
            deletion_available: false,
            measures: None,
            reclaim: None
        }
    );
    assert_eq!(
        quota_projection(QuotaObservation::NotReady, true),
        QuotaProjection {
            state: QuotaState::NotReady,
            deletion_available: true,
            measures: None,
            reclaim: None
        }
    );
    assert_eq!(document_observation(Ok::<_, &str>(11)), Some(11));
    assert_eq!(document_observation(Err::<u8, _>("invalid")), None);
    assert_eq!(
        document_read_inputs(Err::<u8, _>("query"), Err::<u8, _>("token")),
        Err(DocumentReadInputError::Query("query"))
    );
    assert_eq!(
        document_read_inputs(Ok::<_, &str>(3), Err::<u8, _>("token")),
        Err(DocumentReadInputError::Token("token"))
    );
    assert_eq!(
        document_read_inputs(Ok::<_, &str>(3), Ok::<_, &str>(5)),
        Ok((3, 5))
    );
    assert_eq!(document_revision_cursor::<u8>(None), Some(0));
    assert_eq!(
        document_revision_cursor(Some(Ok::<_, u8>(u64::MAX))),
        Some(u64::MAX)
    );
    assert_eq!(document_revision_cursor(Some(Err::<u64, _>("bad"))), None);
}

#[tokio::test]
async fn document_reads_keep_exact_visibility_and_numeric_cursor() {
    use axum::body::Body;
    use cma_api_rest::{rest::documents_router, AuthenticatedSubject};
    use layer2_core::{
        document_artifacts::{
            memory::{MemoryDocumentBlobs, MemoryDocuments},
            DocumentService,
        },
        Authorization, Capability, SubjectId,
    };
    use std::sync::Arc;
    use tower::ServiceExt;

    let router = documents_router(DocumentService::new(
        Arc::new(MemoryDocuments::default()),
        Arc::new(MemoryDocumentBlobs::default()),
    ));
    let created = router
        .clone()
        .oneshot(
            Request::post("/api/v1/documents")
                .extension(AuthenticatedSubject(SubjectId::new("reader-owner")))
                .extension(Authorization::new([Capability::UseOwnSandboxes]))
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", "read-fixture")
                .body(Body::from(r#"{"title":"Read fixture","markdown":"Body"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let created: serde_json::Value =
        serde_json::from_slice(&to_bytes(created.into_body(), 4096).await.unwrap()).unwrap();
    let id = created["id"].as_str().unwrap();
    for (suffix, subject, token, expected) in [
        ("source?revision=1", "reader-owner", None, 200),
        ("source?revision=1", "another-reader", None, 404),
        ("source?revision=bad", "reader-owner", Some("BAD"), 400),
        ("revisions?cursor=0", "reader-owner", None, 200),
        ("revisions?cursor=%2B0", "reader-owner", None, 200),
        (
            "revisions?cursor=18446744073709551616",
            "reader-owner",
            None,
            400,
        ),
        ("revisions?cursor=0", "another-reader", None, 404),
        ("comments?limit=25", "reader-owner", None, 200),
        ("comments?limit=25", "another-reader", None, 404),
        ("comments?limit=bad", "reader-owner", Some("BAD"), 400),
        ("shares", "another-reader", None, 404),
        ("share-links", "another-reader", None, 404),
        ("share-recipients", "reader-owner", None, 400),
    ] {
        let path = format!("/api/v1/documents/{id}/{suffix}");
        let mut request = Request::get(path)
            .extension(AuthenticatedSubject(SubjectId::new(subject)))
            .extension(Authorization::new([Capability::UseOwnSandboxes]));
        if let Some(token) = token {
            request = request.header("x-cma-document-share-token", token);
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected, "{suffix} {subject}");
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        if suffix == "source?revision=1" && expected == 200 {
            assert_eq!(value["id"], id);
            assert_eq!(value["revision"], 1);
            assert_eq!(value["markdown"], "Body");
        }
        if suffix.starts_with("revisions?") && expected == 200 {
            assert_eq!(value["items"][0]["revision"], 1);
        }
        if expected == 404 {
            assert_eq!(value["code"], "document_not_found");
        }
        if expected == 400 {
            assert_eq!(value["code"], "invalid_document_request");
        }
    }
}

#[tokio::test]
async fn document_quota_router_preserves_ready_counts_and_refusal_details() {
    use axum::body::Body;
    use cma_api_rest::{rest::documents_router, AuthenticatedSubject};
    use layer2_core::{
        document_artifacts::{
            memory::{MemoryDocumentBlobs, MemoryDocuments},
            DocumentError, DocumentQuotaRefusal, DocumentQuotaSnapshot, DocumentQuotaStore,
            DocumentService, DocumentSourceReservation, DocumentTombstone,
        },
        Authorization, Capability, SubjectId,
    };
    use std::sync::Arc;
    use tower::ServiceExt;
    struct Quota;
    #[async_trait::async_trait]
    impl DocumentQuotaStore for Quota {
        async fn snapshot(
            &self,
            owner: &SubjectId,
            _: Option<&DocumentTombstone>,
        ) -> Result<DocumentQuotaSnapshot, DocumentError> {
            Ok(if owner.as_str() == "reader-owner" {
                DocumentQuotaSnapshot::Ready {
                    usage: [2, 7, 3],
                    limits: [4, 8, 9],
                    reclaim_state: None,
                }
            } else {
                DocumentQuotaSnapshot::NotReady
            })
        }
        async fn reserve(&self, _: &DocumentSourceReservation) -> Result<(), DocumentError> {
            Err(DocumentError::QuotaExceeded(DocumentQuotaRefusal {
                document_count: true,
                retained_bytes: false,
                retained_objects: true,
            }))
        }
    }
    let router = documents_router(
        DocumentService::with_storage_quota(
            Arc::new(MemoryDocuments::default()),
            Arc::new(MemoryDocumentBlobs::default()),
            false,
            Some(Arc::new(Quota)),
        )
        .with_deletion_enabled(true),
    );
    for (subject, expected) in [
        (
            "reader-owner",
            json!({"state":"ready","max_document_bytes":1048576,"deletion_available":true,
            "document_count":{"used":2,"limit":4},"retained_bytes":{"used":7,"limit":8},"retained_objects":{"used":3,"limit":9}}),
        ),
        (
            "another-reader",
            json!({"state":"not_ready","max_document_bytes":1048576,"deletion_available":false}),
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::get("/api/v1/documents/quota")
                    .extension(AuthenticatedSubject(SubjectId::new(subject)))
                    .extension(Authorization::new([Capability::UseOwnSandboxes]))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(value, expected);
    }
    let response = router
        .oneshot(
            Request::post("/api/v1/documents")
                .extension(AuthenticatedSubject(SubjectId::new("reader-owner")))
                .extension(Authorization::new([Capability::UseOwnSandboxes]))
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", "quota-fixture")
                .body(Body::from(r#"{"title":"Refused","markdown":"Text"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let value: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(value["code"], "document_capacity");
    assert_eq!(
        value["limit_reasons"],
        json!(["document_count", "retained_objects"])
    );
}

#[test]
fn export_package_keeps_turn_and_refusal_projections() {
    use cma_api_rest::export_package_rules::*;
    for (turn, retained, outcome, finished, additional, gap) in [
        (ExportTurn::Active, None, "active", None, false, false),
        (
            ExportTurn::Completed("completed-at"),
            Some(true),
            "completed",
            Some("completed-at"),
            true,
            false,
        ),
        (
            ExportTurn::Interrupted("interrupted-at"),
            Some(false),
            "interrupted",
            Some("interrupted-at"),
            false,
            false,
        ),
        (
            ExportTurn::Failed {
                at: "failed-at",
                class: "conversation_output_gap",
            },
            Some(true),
            "failed",
            Some("failed-at"),
            true,
            true,
        ),
        (
            ExportTurn::Failed {
                at: "failed-at",
                class: "conversation_output_gap_extra",
            },
            None,
            "failed",
            Some("failed-at"),
            false,
            false,
        ),
    ] {
        assert_eq!(
            export_turn(turn, retained),
            ExportTurnMetadata {
                outcome,
                finished_at: finished,
                additional_output_retained: additional,
                known_output_gap: gap
            }
        );
    }
    assert_eq!(export_role(ExportRole::Owner), "user");
    assert_eq!(export_role(ExportRole::Agent), "assistant");
    assert_eq!(export_record_failure(true), RecordWriteError::DeliveryLimit);
    assert_eq!(export_record_failure(false), RecordWriteError::Unavailable);
    assert_eq!(export_record_count(0), 1);
    assert_eq!(export_record_count(1048575), 1048576);
    assert_eq!(
        export_deadline(Ok::<_, u8>(Ok::<_, &str>(7)), "timeout"),
        Ok(7)
    );
    assert_eq!(
        export_deadline(Ok::<_, u8>(Err::<u8, _>("domain")), "timeout"),
        Err("domain")
    );
    assert_eq!(
        export_deadline(Err::<Result<u8, &str>, u8>(2), "timeout"),
        Err("timeout")
    );
    for (reason, status, code, detail) in [
        (
            ExportRefusal::Invalid,
            400,
            "privacy_export_invalid_page",
            "The export page is invalid.",
        ),
        (
            ExportRefusal::TooLarge,
            413,
            "privacy_export_page_too_large",
            "The export page exceeds its delivery limit. Try a smaller page.",
        ),
        (
            ExportRefusal::OwnerSessionRequired,
            403,
            "privacy_export_owner_session_required",
            "Sign in as the personal owner to export account data.",
        ),
        (
            ExportRefusal::Erasing,
            403,
            "account_deletion_in_progress",
            "Account deletion is in progress.",
        ),
        (
            ExportRefusal::SourceChanged,
            409,
            "privacy_export_source_changed",
            "The export source changed. Start a fresh export.",
        ),
        (
            ExportRefusal::SourceUnavailable,
            503,
            "privacy_export_source_unavailable",
            "This history cannot currently be exported within the source limits.",
        ),
        (
            ExportRefusal::Unavailable,
            503,
            "privacy_export_unavailable",
            "The export could not be prepared.",
        ),
    ] {
        assert_eq!(export_refusal::<u8>(reason), Ok((status, code, detail)));
    }
    assert_eq!(export_refusal(ExportRefusal::Read(17)), Err(17));
}

#[test]
fn revocation_status_reads_keep_original_identity() {
    use cma_api_rest::revocation_read_rules::*;
    let agent = revocation_reference(RevocationResource::Agent("agent-id"), "op-id", "share-id", 73);
    assert_eq!(agent, RevocationReference {
        operation: "op-id",
        kind: "agent",
        identity: "agent-id",
        share: "share-id",
        revision: 73,
    });
    let sandbox = revocation_reference(RevocationResource::Sandbox("sandbox-id"), "another-op", "another-share", 74);
    assert_eq!(sandbox, RevocationReference {
        operation: "another-op",
        kind: "sandbox",
        identity: "sandbox-id",
        share: "another-share",
        revision: 74,
    });
    assert_eq!(revocation_read_query(Ok::<_, &str>("query")), Some("query"));
    assert_eq!(revocation_read_query(Err::<u8, _>("invalid")), None);
    assert_eq!(revocation_read_service(Err::<u8, _>("invalid"), None::<u8>), Err(RevocationReadError::Selector("invalid")));
    assert_eq!(revocation_read_service(Ok::<_, &str>(17), None::<u8>), Err(RevocationReadError::Disabled));
    assert_eq!(revocation_read_service(Ok::<_, &str>(17), Some(23)), Ok((17, 23)));
}

#[test]
fn transfer_wait_preserves_immediate_and_queued_custody() {
    use cma_api_rest::transfer_charge::*;
    assert_eq!(transfer_attempt(71, Ok::<_, &str>(19)), TransferAttempt::Immediate(19));
    assert_eq!(transfer_attempt(71, Err::<u8, _>("full")), TransferAttempt::Queue(71));
    assert_eq!(transfer_waiter(Ok::<_, &str>(7)), Some(7));
    assert_eq!(transfer_waiter(Err::<u8, _>("waiters full")), None);
    assert_eq!(transfer_wait_result(Ok::<_, &str>(Ok::<_, &str>(15))), Some(15));
    assert_eq!(transfer_wait_result(Ok::<_, &str>(Err::<u8, _>("closed"))), None);
    assert_eq!(transfer_wait_result(Err::<Result<u8, &str>, _>("deadline")), None);
    assert_eq!(transfer_operation_units(), 25);
}

#[test]
fn admin_money_refusals_preserve_public_metadata() {
    use cma_api_rest::admin_money_failure_rules::*;
    assert_eq!(
        settings_body_failure::<u8>(SettingsBodyKind::Syntax, 400),
        SettingsFailure::Body(
            400,
            "malformed-json",
            "The request body is not valid JSON.",
            "malformed_json"
        )
    );
    assert_eq!(
        settings_body_failure::<u8>(SettingsBodyKind::MissingMediaType, 415),
        SettingsFailure::Body(
            415,
            "unsupported-media-type",
            "The request must use the application/json media type.",
            "unsupported_media_type"
        )
    );
    assert_eq!(
        settings_body_failure::<u8>(SettingsBodyKind::Other, 413),
        SettingsFailure::Body(
            413,
            "request-too-large",
            "The request body exceeds what this service accepts.",
            "request_too_large"
        )
    );
    assert_eq!(
        settings_body_failure::<u8>(SettingsBodyKind::Other, 422),
        SettingsFailure::Invalid(None)
    );
    assert_eq!(
        settings_core_failure::<u8, u8>(AdminCoreFailure::Forbidden),
        SettingsFailure::NotAnOperator
    );
    assert_eq!(
        settings_core_failure::<u8, u8>(AdminCoreFailure::InvalidPressurePolicy),
        SettingsFailure::Invalid(None)
    );
    assert_eq!(
        settings_core_failure::<u8, u8>(AdminCoreFailure::InvalidState),
        SettingsFailure::Conflict
    );
    assert_eq!(
        settings_core_failure::<u8, u8>(AdminCoreFailure::ModelBudgetWritesUnavailable),
        SettingsFailure::BudgetWritesUnavailable
    );
    assert_eq!(
        settings_response(SettingsFailure::Invalid(Some(("field", "settings.field")))),
        Some((
            (
                422,
                "invalid-request",
                "The JSON body does not match the platform settings contract.",
                "invalid_request"
            ),
            Some(("field", "settings.field"))
        ))
    );
    assert_eq!(
        settings_response::<u8>(SettingsFailure::NotAnOperator),
        None
    );
    assert_eq!(
        settings_field_index("concurrency", &["settings", "concurrency", "concurrency"]),
        Some(1)
    );
    assert_eq!(settings_field_index("Concurrency", &["concurrency"]), None);
    assert_eq!(
        settings_unknown_guard(Some(("field", "settings.field"))),
        Err(("field", "settings.field"))
    );
    assert_eq!(settings_unknown_guard::<u8>(None), Ok(()));
    assert_eq!(spend_read_service::<u16, u8>(Some(17)), Ok(17));
    assert_eq!(
        spend_read_service::<u16, u8>(None),
        Err(SpendFailure::Unavailable)
    );
    assert_eq!(
        spend_core_failure(AdminCoreFailure::InvalidRequest("exact detail")),
        SpendFailure::Invalid(Some("exact detail"))
    );
    assert_eq!(
        spend_core_failure::<u8>(AdminCoreFailure::InvalidPressurePolicy),
        SpendFailure::Unavailable
    );
    assert_eq!(
        spend_core_failure::<u8>(AdminCoreFailure::ModelBudgetWritesUnavailable),
        SpendFailure::WritesUnavailable
    );
    assert_eq!(
        spend_response(SpendFailure::Invalid(Some("exact detail"))),
        Some((
            (
                422,
                "invalid-request",
                "The observation does not match the platform spend contract.",
                "invalid_request"
            ),
            Some("exact detail")
        ))
    );
    assert_eq!(spend_response::<u8>(SpendFailure::NotAnOperator), None);
    assert_eq!(
        admission_failure(
            AdmissionSurface::Control,
            AdminCoreFailure::<u8>::AdmissionControlWritesUnavailable
        ),
        AdmissionReply::ControlWritesUnavailable
    );
    assert_eq!(admission_failure(AdmissionSurface::PendingHomes,AdminCoreFailure::<u8>::Other),
        AdmissionReply::Problem((503,"pending-homes-unavailable","Pending homes could not be reconciled. Read the current state before retrying an uncertain command.","pending_homes_unavailable"),Some(60)));
    assert_eq!(admission_failure(AdmissionSurface::Ceilings,AdminCoreFailure::<u8>::Other),
        AdmissionReply::Problem((503,"admission-ceilings-unavailable","Admission ceilings could not be read or changed. Read the current state before retrying an uncertain command.","admission_ceilings_unavailable"),None));
}

#[tokio::test]
async fn money_and_admission_routes_keep_body_precedence_and_retry_headers() {
    use axum::{body::Body, http::Method};
    use cma_api_rest::AuthenticatedSubject;
    use layer2_core::{Authorization, Capability, SubjectId};
    use tower::ServiceExt;
    let (router, _) = admin_money::fixture(false);
    let path = "/api/v1/admin/settings";
    let (status, body) = admin_money::request(
        &router,
        Method::PATCH,
        path,
        true,
        Some(json!({
            "expected_revision":0,"concurrency":{"z_unknown":7}
        })),
    )
    .await;
    assert_eq!(status, 422);
    assert_eq!(body["field"], "z_unknown");
    assert_eq!(body["path"], "concurrency.z_unknown");
    for (media, body, status, code) in [
        (None, "{}", 415, "unsupported_media_type"),
        (Some("application/json"), "{", 400, "malformed_json"),
    ] {
        let mut request = Request::patch(path)
            .extension(AuthenticatedSubject(SubjectId::new("money-fixture")))
            .extension(Authorization::new([Capability::ConfigurePlatform]));
        if let Some(media) = media {
            request = request.header(header::CONTENT_TYPE, media);
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), status);
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(value["code"], code);
    }
    for allowed in [false, true] {
        let (status, body) =
            admin_money::request(&router, Method::GET, "/api/v1/admin/spend", allowed, None).await;
        assert_eq!(status, 503);
        assert_eq!(body["code"], "platform_spend_unavailable");
    }
    let (available, _) = admin_money::fixture(true);
    assert_eq!(
        admin_money::request(&available, Method::GET, "/api/v1/admin/spend", false, None)
            .await
            .0,
        403
    );
    for (method, path, code, retry) in [
        (
            Method::POST,
            "/api/v1/admin/admission/pending-homes/reconcile",
            "pending_homes_unavailable",
            Some("60"),
        ),
        (
            Method::PUT,
            "/api/v1/admin/admission/ceilings",
            "admission_ceilings_unavailable",
            None,
        ),
    ] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .extension(AuthenticatedSubject(SubjectId::new("money-fixture")))
                    .extension(Authorization::new([Capability::ConfigurePlatform]))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .map(|v| v.to_str().unwrap()),
            retry
        );
        let value: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(value["code"], code);
    }
}

#[test]
fn admin_permission_failures_keep_hidden_resources_and_route_boundaries() {
    use cma_api_rest::admin_money_failure_rules::AdminCoreFailure;
    use cma_api_rest::admin_permission_rules::*;
    assert_eq!(
        collection_core(AdminCoreFailure::<u8>::Forbidden),
        CollectionFailure::NotAnOperator
    );
    assert_eq!(
        collection_core(AdminCoreFailure::InvalidRequest("invalid")),
        CollectionFailure::InvalidRequest
    );
    assert_eq!(
        collection_operator(OperatorFailure::ProtectedProfile),
        CollectionFailure::Conflict
    );
    assert_eq!(
        collection_operator(OperatorFailure::NotFound),
        CollectionFailure::NotFound
    );
    assert_eq!(
        collection_response(CollectionFailure::NotAnOperator),
        CollectionReply::NotAnOperator
    );
    assert_eq!(
        collection_response(CollectionFailure::Gone),
        CollectionReply::Problem((
            410,
            "warm-pool-gone",
            "This warm pool was retired and accepts no further changes.",
            "warm_pool_gone"
        ))
    );
    for (kind, slug, detail, code) in [
        (
            ProtectedResourceKind::Sandbox,
            "sandbox-not-found",
            "No sandbox matches this request.",
            "sandbox_not_found",
        ),
        (
            ProtectedResourceKind::Profile,
            "profile-not-found",
            "No profile matches this request.",
            "profile_not_found",
        ),
    ] {
        for reason in [OperatorFailure::Forbidden, OperatorFailure::NotFound] {
            let hidden = protected_operator(reason, kind);
            assert_eq!(hidden, ProtectedFailure::Hidden(kind));
            assert_eq!(protected_response(hidden), (404, slug, detail, code));
        }
    }
    assert_eq!(
        warm_pool_failure(WarmPoolFailure::Ambiguous),
        CollectionFailure::WarmPoolAmbiguous
    );
    assert_eq!(
        warm_pool_failure(WarmPoolFailure::ProviderConfigurationDrift),
        CollectionFailure::Unavailable
    );
    assert_eq!(
        warm_pool_write(WarmPoolWriteFailure::IdempotencyKeyReused),
        CollectionFailure::IdempotencyKeyReused
    );
    assert_eq!(
        warm_pool_write(WarmPoolWriteFailure::Gone),
        CollectionFailure::Gone
    );
    assert_eq!(
        migration_problem(MigrationFailure::NotAdmitted),
        MigrationReply::Conflict("runtime_migration_not_admitted")
    );
    assert_eq!(
        migration_problem(MigrationFailure::Forbidden),
        MigrationReply::Forbidden
    );
    assert_eq!(
        switch_failure(SwitchFailure::Unknown(17)),
        (503, "runtime_switch_outcome_unknown", None, Some(17))
    );
    assert_eq!(
        switch_failure(SwitchFailure::<u8>::Forbidden),
        (403, "runtime_switch_forbidden", None, None)
    );
    assert_eq!(
        binding_observation(Ok::<_, u8>(Ok::<_, BindingFailure>("bytes"))),
        BindingObservation::Completed("bytes")
    );
    assert_eq!(
        binding_observation(Ok::<_, u8>(Err::<u8, _>(BindingFailure::Forbidden))),
        BindingObservation::Forbidden
    );
    assert_eq!(
        binding_observation(Err::<Result<u8, BindingFailure>, _>("deadline")),
        BindingObservation::Unavailable
    );
    assert!(binding_size_allowed(524288));
    assert!(!binding_size_allowed(524289));
    assert!(binding_name_allowed(&"é".repeat(100)));
    assert!(!binding_name_allowed(&"é".repeat(101)));
    assert!(!binding_name_allowed("name\u{0085}"));
    assert_eq!(
        operator_observation_source(Some(7)),
        OperatorObservationSource::Available(7)
    );
    assert_eq!(
        operator_observation_source::<u8>(None),
        OperatorObservationSource::Unavailable
    );
    assert!(switch_route_path(
        b"/projection",
        b"/settings",
        b"/projection"
    ));
    assert!(!switch_route_path(
        b"/settings-more",
        b"/settings",
        b"/projection"
    ));

    use cma_api_rest::rest::admin::runtime_switches::matches_path;
    for (path, expected) in [
        ("/api/v1/admin/settings/runtime-switches", true),
        ("/api/v1/admin/settings/runtime-switches/changes", true),
        ("/api/v1/admin/settings/runtime-switches-extra", false),
        ("/api/v1/cmaeg/platform-runtime-switches", true),
        ("/api/v1/cmaeg/platform-runtime-switches/extra", false),
    ] {
        assert_eq!(matches_path(path), expected, "{path}");
    }
}

#[tokio::test]
async fn protected_operator_routes_keep_the_confidential_not_found_response() {
    use axum::http::Method;
    use layer2_core::Capability;
    let (router, _) = admin_money::fixture(false);
    for (method, path, capability, expected) in [
        (
            Method::GET,
            "/api/v1/admin/sandboxes/sb_fixture",
            Capability::ReadAllSandboxes,
            "sandbox_not_found",
        ),
        (
            Method::GET,
            "/api/v1/admin/sandboxes/sb_fixture/retire-reviewed/batch/member",
            Capability::ControlAnySandbox,
            "sandbox_not_found",
        ),
        (
            Method::POST,
            "/api/v1/admin/profiles/unknown/profile/retire",
            Capability::ControlAnySandbox,
            "profile_not_found",
        ),
    ] {
        let (status, body) =
            admin_money::request_with_capabilities(&router, method.clone(), path, [], None).await;
        assert_eq!(status, 404);
        assert_eq!(body["code"], expected);
        let (status, body) =
            admin_money::request_with_capabilities(&router, method, path, [capability], None).await;
        assert_eq!(status, 404);
        assert_eq!(body["code"], expected);
    }
}

#[test]
fn audit_filter_keeps_exact_identity_and_scope() {
    use cma_api_rest::audit_filter_rules::audit_filter_query;
    use layer2_core::{ActivityAction, ActivityChannel, ActivityQuery, ActivityResult, SubjectId};
    let original = ActivityQuery {
        actor: Some(SubjectId::new("subject")),
        action: Some(ActivityAction::Read),
        result: Some(ActivityResult::Refused),
        channel: Some(ActivityChannel::Cli),
        recorded_from: Some("2026-12-01T00:00:00Z".into()),
        recorded_before: Some("2026-12-02T00:00:00Z".into()),
        exclude_successful_reads: true,
        requests_only: true,
        limit: 7,
        cursor: Some("original-position".into()),
    };
    let key = audit_filter_query(original);
    assert_eq!(key.actor, Some(SubjectId::new("subject")));
    assert_eq!(key.action, Some(ActivityAction::Read));
    assert_eq!(key.result, Some(ActivityResult::Refused));
    assert_eq!(key.channel, Some(ActivityChannel::Cli));
    assert_eq!(key.recorded_from.as_deref(), Some("2026-12-01T00:00:00Z"));
    assert_eq!(key.recorded_before.as_deref(), Some("2026-12-02T00:00:00Z"));
    assert!(key.exclude_successful_reads);
    assert!(key.requests_only);
    assert_eq!(key.limit, 50);
    assert_eq!(key.cursor, None);
    assert_eq!(audit_filter_query(ActivityQuery::default()), ActivityQuery::default());
}

#[path = "support/agent_file.rs"]
mod agent_file;

#[path = "support/agent_profile.rs"]
mod agent_profile;

#[path = "support/sandbox_profile.rs"]
mod sandbox_profile;

#[path = "support/marketplace_profile.rs"]
mod marketplace_profile;

#[path = "support/profile_routes.rs"]
mod profile_routes;

#[path = "support/binding_routes.rs"]
mod binding_routes;

#[test]
fn native_endpoint_requires_canonical_authority_and_local_plain_http() {
    use cma_api_rest::{native_endpoint_allowed, NativeEndpointFacts, NativeEndpointIp};

    let endpoint = b"https://gateway.example/mcp";
    let https = NativeEndpointFacts {
        normalized: endpoint,
        host: Some("gateway.example"),
        host_ip: None,
        scheme: "https",
        username: "",
        password: None,
        query: None,
        fragment: None,
        port: None,
    };
    assert!(native_endpoint_allowed(endpoint, https));
    let max = [b'a'; 2_048];
    let oversized = [b'a'; 2_049];
    for (text, accepted) in [(&max[..], true), (&oversized[..], false)] {
        let facts = NativeEndpointFacts {
            normalized: text,
            ..https
        };
        assert_eq!(native_endpoint_allowed(text, facts), accepted);
    }

    let mut localhost_v6 = [0; 16];
    localhost_v6[15] = 1;
    let mut remote_v6 = localhost_v6;
    remote_v6[15] = 2;
    let mut mapped = localhost_v6;
    mapped[10] = 255;
    mapped[11] = 255;
    mapped[12] = 127;

    use NativeEndpointIp::{V4, V6};
    for (host, host_ip, accepted) in [
        ("127.0.0.1", Some(V4([127, 0, 0, 1])), true),
        ("127.255.255.254", Some(V4([127, 255, 255, 254])), true),
        ("126.255.255.255", Some(V4([126, 255, 255, 255])), false),
        ("128.0.0.1", Some(V4([128, 0, 0, 1])), false),
        ("[::1]", Some(V6(localhost_v6)), true),
        ("[::2]", Some(V6(remote_v6)), false),
        ("[::ffff:7f00:1]", Some(V6(mapped)), false),
        ("localhost", None, false),
    ] {
        let text = format!("http://{host}/mcp");
        let facts = NativeEndpointFacts {
            normalized: text.as_bytes(),
            host: Some(host),
            scheme: "http",
            host_ip,
            ..https
        };
        assert_eq!(
            native_endpoint_allowed(text.as_bytes(), facts),
            accepted,
            "{host}"
        );
    }
    for invalid in [
        NativeEndpointFacts {
            normalized: b"https://other.example/mcp",
            ..https
        },
        NativeEndpointFacts {
            host: None,
            ..https
        },
        NativeEndpointFacts {
            scheme: "ftp",
            ..https
        },
        NativeEndpointFacts {
            username: "user",
            ..https
        },
        NativeEndpointFacts {
            password: Some(""),
            ..https
        },
        NativeEndpointFacts {
            query: Some(""),
            ..https
        },
        NativeEndpointFacts {
            fragment: Some(""),
            ..https
        },
        NativeEndpointFacts {
            port: Some(0),
            ..https
        },
    ] {
        assert!(!native_endpoint_allowed(endpoint, invalid));
    }
    let nonzero = NativeEndpointFacts {
        port: Some(1),
        ..https
    };
    assert!(native_endpoint_allowed(endpoint, nonzero));
}

#[test]
fn bootstrap_creation_proof_keeps_admitted_mismatch_distinct() {
    use cma_api_rest::creation_key::{
        bootstrap_proof_action, bootstrap_proof_status, BootstrapProofAction, IdentityError, KeyPeriod,
    };

    assert_eq!(bootstrap_proof_action(Ok(None)), BootstrapProofAction::Continue);
    assert_eq!(
        bootstrap_proof_action(Ok(Some(KeyPeriod { epoch: "current", day: 12 }))),
        BootstrapProofAction::Continue,
    );
    assert_eq!(
        bootstrap_proof_action(Err(IdentityError::Mismatch)),
        BootstrapProofAction::CheckAdmittedPayload,
    );
    assert_eq!(
        bootstrap_proof_action(Err(IdentityError::Invalid)),
        BootstrapProofAction::RejectInvalid,
    );
    assert_eq!(bootstrap_proof_status(true), 422);
    assert_eq!(bootstrap_proof_status(false), 409);
}

#[test]
fn creation_refusal_preserves_wire_status_and_problem() {
    use cma_api_rest::creation_key::{
        creation_identity_http_status, creation_problem_metadata, IdentityError,
    };

    assert_eq!(creation_identity_http_status(IdentityError::Invalid), 400);
    assert_eq!(creation_identity_http_status(IdentityError::Mismatch), 409);
    for (status, code, detail) in [
        (400, "invalid_creation_identity", "The creation identity is invalid."),
        (401, "not_authenticated", "A verified owner identity is required."),
        (403, "permission_denied", "This caller cannot inspect creation evidence."),
        (409, "creation_identity_conflict", "This creation identity cannot be used."),
        (422, "idempotency_key_reused", "The idempotency key was already used for a different creation request."),
        (503, "creation_outcome_unavailable", "Creation evidence is temporarily unavailable."),
        (404, "creation_outcome_unavailable", "Creation evidence is temporarily unavailable."),
    ] {
        assert_eq!(creation_problem_metadata(status), (code, detail));
    }
}

#[test]
fn creation_lookup_preserves_authority_before_decoder_and_reply_bounds() {
    use cma_api_rest::creation_key::{
        creation_lookup_body_fits, creation_lookup_deadline, creation_lookup_intake,
        CreationLookupRefusal, MAX_LOOKUP_BYTES,
    };

    assert_eq!(
        creation_lookup_intake(None::<&str>, Err::<&str, _>("malformed")),
        Err(CreationLookupRefusal::Unauthenticated),
    );
    assert_eq!(
        creation_lookup_intake(Some("owner"), Err::<&str, _>("malformed")),
        Err(CreationLookupRefusal::Malformed),
    );
    assert_eq!(
        creation_lookup_intake(Some("owner"), Ok::<_, ()>("original query")),
        Ok(("owner", "original query")),
    );
    assert!(creation_lookup_body_fits(&[]));
    assert!(creation_lookup_body_fits(&[0; 2_048]));
    assert!(!creation_lookup_body_fits(&[0; 2_049]));
    assert_eq!(MAX_LOOKUP_BYTES, 2_048);
    assert_eq!(creation_lookup_deadline(Ok::<_, ()>(Ok("reply")), 503), Ok("reply"));
    assert_eq!(creation_lookup_deadline(Ok::<_, ()>(Err::<(), _>(409)), 503), Err(409));
    assert_eq!(creation_lookup_deadline(Err::<Result<(), _>, ()>(()), 503), Err(503));
}

#[test]
fn creation_submission_reuses_only_receipts_for_its_operation() {
    use cma_api_rest::creation_key::{
        creation_submission_inputs, creation_submission_receipt, CreationBegin,
        CreationSubmissionReceipt,
    };

    assert_eq!(creation_submission_inputs(None::<u8>, Some("key"), None::<&str>), Ok(None));
    assert_eq!(creation_submission_inputs(Some(7u8), None::<&str>, None::<&str>), Ok(None));
    assert_eq!(creation_submission_inputs(Some(7u8), Some("key"), None::<&str>), Err(()));
    assert_eq!(
        creation_submission_inputs(Some(7u8), Some("key"), Some("digest")),
        Ok(Some((7, "key", "digest"))),
    );

    for operation in ["/api/v1/agents", "/api/v1/sandboxes"] {
        let acquired = CreationBegin::Acquired(17u8);
        assert!(matches!(
            creation_submission_receipt(operation, acquired), CreationSubmissionReceipt::Acquired(17),
        ));
        assert!(matches!(
            creation_submission_receipt(operation, CreationBegin::<u8>::Closed),
            CreationSubmissionReceipt::Conflict,
        ));
    }
    let receipt = |id: Option<&str>, bytes: Option<&[u8]>| CreationBegin::<u8>::Existing {
        operation_id: id.map(str::to_owned),
        cached_response: bytes.map(<[u8]>::to_vec),
    };
    let both = || receipt(Some("linked"), Some(b"body"));
    assert!(matches!(
        creation_submission_receipt("/api/v1/agents", both()),
        CreationSubmissionReceipt::LinkedAgent(id) if id == "linked",
    ));
    assert!(matches!(
        creation_submission_receipt("/api/v1/sandboxes", both()),
        CreationSubmissionReceipt::CachedSandbox(bytes) if bytes == b"body",
    ));
    assert!(matches!(
        creation_submission_receipt("/api/v1/agents", receipt(None, Some(b"body"))),
        CreationSubmissionReceipt::Conflict,
    ));
    assert!(matches!(
        creation_submission_receipt("/api/v1/sandboxes", receipt(Some("linked"), None)),
        CreationSubmissionReceipt::Conflict,
    ));
}

#[test]
fn creation_lower_hex_uses_the_original_byte_length() {
    use cma_api_rest::creation_key::lower_hex;

    assert!(lower_hex("09af", 4));
    assert!(!lower_hex("09af", 3));
    assert!(!lower_hex("09aF", 4));
    assert!(!lower_hex("0é", 3));
    assert!(lower_hex("", 0));
    assert!(!lower_hex("", 1));
}

#[test]
fn creation_identity_fields_keep_wire_order() {
    use cma_api_rest::creation_key::creation_identity_fields;

    assert_eq!(
        creation_identity_fields(
            "owner-甲",
            "deploy",
            "/api/v1/sandboxes",
            "creation-23",
            "sha256-wire-v1",
            "validated-wire-digest",
        ),
        [
            "cma-creation-identity-v1",
            "owner-甲",
            "deploy",
            "POST",
            "/api/v1/sandboxes",
            "creation-23",
            "sha256-wire-v1",
            "validated-wire-digest",
        ],
    );
}

#[test]
fn answer_event_ids_use_canonical_positive_u64() {
    use cma_api_rest::answer_deliverable_rules::answer_event_sequence;

    assert_eq!(answer_event_sequence(b"event:1"), Some(1));
    assert_eq!(answer_event_sequence(b"event:18446744073709551615"), Some(u64::MAX));
    for invalid in [
        "",
        "event:",
        "event:0",
        "event:01",
        "event:+1",
        "event:-1",
        "event: 1",
        "event:1 ",
        "event:１",
        "Event:1",
        "answer:1",
        "event:18446744073709551616",
    ] {
        assert_eq!(answer_event_sequence(invalid.as_bytes()), None, "{invalid}");
    }
}

#[test]
fn delivery_task_id_limits_the_original_utf8_bytes() {
    use cma_api_rest::answer_deliverable_rules::delivery_task_id_allowed;

    assert!(!delivery_task_id_allowed(b""));
    assert!(delivery_task_id_allowed(b"x"));
    assert!(delivery_task_id_allowed("é".repeat(40).as_bytes()));
    assert!(!delivery_task_id_allowed(format!("{}x", "é".repeat(40)).as_bytes()));
}

#[test]
fn creation_submission_keeps_original_fields() {
    use cma_api_rest::creation_key::creation_submission_fields;

    let replay = creation_submission_fields("deployment".into(), "wire".into(), None::<u8>, Some("operation".into()));
    assert_eq!(replay.deployment, "deployment");
    assert_eq!(replay.wire_digest, "wire");
    assert_eq!(replay.fence, None);
    assert_eq!(replay.replay_operation_id.as_deref(), Some("operation"));
    let acquired = creation_submission_fields("deployment".into(), "wire".into(), Some(17u8), None);
    assert_eq!(acquired.fence, Some(17));
    assert_eq!(acquired.replay_operation_id, None);
}

#[test]
fn native_media_preference_matches_whole_case_sensitive_members() {
    use cma_api_rest::{exact_prefer_field_matches, exact_prefer_member_matches};

    let native = b"cma-native-attachment-media";
    assert!(exact_prefer_field_matches(native, native));
    assert!(exact_prefer_field_matches(b"unknown,\t cma-native-attachment-media ,", native));
    assert!(exact_prefer_member_matches(b"\t cma-native-attachment-media \t", native));
    for wrong in [
        &b"CMA-native-attachment-media"[..],
        b"x-cma-native-attachment-media",
        b"cma-native-attachment-media;param=1",
        b"\"cma-native-attachment-media\"",
        b",,",
    ] {
        assert!(!exact_prefer_field_matches(wrong, native));
    }
}

#[test]
fn deliverable_access_binds_exact_credentials_and_refusal() {
    use cma_api_rest::answer_deliverable_rules::deliverable_access_fields;
    let fields = deliverable_access_fields(
        "owner",
        Some(("scoped-context", Some("direct"))),
        Ok::<_, u16>(Some("document")),
    ).unwrap();
    assert_eq!(fields.caller, "owner");
    assert_eq!(fields.context, Some("scoped-context"));
    assert_eq!(fields.credential, Some("direct"));
    assert_eq!(fields.document_token, Some("document"));
    let omitted = deliverable_access_fields("other", Some(("context", None::<&str>)), Ok::<_, u16>(None::<&str>)).unwrap();
    assert_eq!(omitted.context, Some("context"));
    assert_eq!(omitted.credential, None);
    assert_eq!(deliverable_access_fields("owner", None::<(&str, Option<&str>)>, Err::<(), _>(41)).err(), Some(41));
}

#[test]
fn deliverable_privacy_applies_to_completed_and_elapsed_responses() {
    use cma_api_rest::answer_deliverable_rules::{deliverable_privacy_headers, deliverable_response};
    assert_eq!(deliverable_privacy_headers(), [
        ("cache-control", "private, no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ]);
    assert_eq!(deliverable_response(Ok::<_, ()>(404)), Some(404));
    assert_eq!(deliverable_response(Ok::<_, ()>(200)), Some(200));
    assert_eq!(deliverable_response(Err::<u16, _>(())), None);
}

#[test]
fn delivery_task_identifier_preserves_the_original_text() {
    use cma_api_rest::answer_deliverable_rules::delivery_task_identifier;

    let text = "task-é".to_owned();
    assert_eq!(delivery_task_identifier(text.clone()), Some(text));
    let max = "é".repeat(40);
    assert_eq!(delivery_task_identifier(max.clone()), Some(max));
    assert_eq!(delivery_task_identifier(String::new()), None);
    assert_eq!(delivery_task_identifier("x".repeat(81)), None);
}

#[test]
fn sandbox_usage_snapshot_preserves_observed_time_and_cursor() {
    use cma_api_rest::sandbox_usage_rules::{sandbox_usage_observation_time, sandbox_usage_page};
    assert_eq!(sandbox_usage_observation_time(0, 0), 0);
    assert_eq!(sandbox_usage_observation_time(1, u64::MAX), u64::MAX);
    assert_eq!(sandbox_usage_observation_time(u64::MAX, 1), u64::MAX);

    let position = Some("original-cursor");
    assert_eq!(sandbox_usage_page(None, &position), (50, &position));
    assert_eq!(sandbox_usage_page(Some(200), &position), (200, &position));
    assert_eq!(sandbox_usage_page(Some(0), &None::<&str>), (0, &None));
}

#[test]
fn sandbox_usage_keeps_each_authoritative_counter_and_unit() {
    use cma_api_rest::sandbox_usage_rules::sandbox_usage_display;
    let plan = sandbox_usage_display(7, 3_600_000, 7_372_800, u64::MAX);
    assert_eq!(plan.uptime_seconds, 7);
    assert_eq!((plan.cpu.count, plan.cpu.units_per_hour), (3_600_000, 3_600_000));
    assert_eq!((plan.memory.count, plan.memory.units_per_hour), (7_372_800, 3_686_400));
    assert_eq!((plan.disk.count, plan.disk.units_per_hour), (u64::MAX, 3_600));
}

#[test]
fn sandbox_usage_clock_preserves_epoch_observation() {
    use cma_api_rest::sandbox_usage_rules::sandbox_usage_clock_seconds;
    assert_eq!(sandbox_usage_clock_seconds::<()>(Ok(0)), 0);
    assert_eq!(sandbox_usage_clock_seconds::<()>(Ok(u64::MAX)), u64::MAX);
    assert_eq!(sandbox_usage_clock_seconds(Err(())), 0);
}

#[test]
fn sandbox_usage_query_keeps_snapshot_time_and_invalid_page() {
    use cma_api_rest::sandbox_usage_rules::{usage_query, usage_snapshot_time, UsageSnapshotTime};
    assert!(matches!(usage_snapshot_time(None), UsageSnapshotTime::ReadClock));
    assert!(matches!(usage_snapshot_time(Some(0)), UsageSnapshotTime::Retained(0)));
    assert!(matches!(usage_snapshot_time(Some(u64::MAX)), UsageSnapshotTime::Retained(u64::MAX)));
    assert_eq!(usage_query(Ok::<_, ()>("original query"), 400), Ok("original query"));
    assert_eq!(usage_query(Err::<&str, _>(()), 400), Err(400));
}
