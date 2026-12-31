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
