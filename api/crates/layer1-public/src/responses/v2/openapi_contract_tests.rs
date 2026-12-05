use super::{create, fixture, paged_fixture, request};
use crate::rest::{openapi, HttpProblem};
use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{json, Value};
use tower::ServiceExt;

const CREATE: &str = "/api/v2/responses";
const CREATE_ALIAS: &str = "/api/v2/agents/{agent_id}/responses";
const RETRIEVE: &str = "/api/v2/responses/{response_id}";
pub(super) const REPLAY: &str = "/api/v2/responses/{response_id}/events";
const ITEMS: &str = "/api/v2/conversations/{conversation_id}/items";

#[test]
fn funding_refusal_is_published_for_both_response_creation_routes() {
    let full = serde_json::to_value(openapi::document()).unwrap();
    let scoped = openapi::agent_manager_document();
    for (document, route) in [
        (&full, CREATE),
        (&full, CREATE_ALIAS),
        (&scoped, CREATE_ALIAS),
    ] {
        let responses = &document["paths"][route]["post"]["responses"];
        let schemas = &document["components"]["schemas"];
        let error = &schemas["ResponsesV2Error"];
        let evidence = &schemas["FundingRefusalEvidence"];
        assert!(responses["402"]["content"]["application/json"]["schema"].is_object());
        assert!(responses["503"]["headers"]["Retry-After"].is_object());
        assert!(error["properties"]["admission"].is_object());
        assert!(!error["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|field| field == "admission"));
        check_shape(
            document,
            evidence,
            &json!({
                "version": 1, "state": "refused", "attempt_revision": "1", "retry": "same_request"
            }),
        );
    }
}

#[tokio::test]
async fn missing_response_observation_has_a_published_error_schema() {
    let fixture = fixture().await;
    let full = serde_json::to_value(openapi::document()).unwrap();
    let scoped = openapi::agent_manager_document();
    for (route, path) in [
        (RETRIEVE, "/api/v2/responses/resp_missing"),
        (REPLAY, "/api/v2/responses/resp_missing/events"),
    ] {
        let result = fixture
            .router
            .clone()
            .oneshot(request(Method::GET, path, "owner-a", None, None))
            .await
            .unwrap();
        check_error(
            &[&full, &scoped],
            route,
            "get",
            result,
            StatusCode::NOT_FOUND,
            "response_not_found",
            None,
        )
        .await;
        for document in [&full, &scoped] {
            assert!(
                document["paths"][route]["get"]["responses"]["404"]["description"]
                    .as_str()
                    .unwrap()
                    .contains("response_not_found")
            );
        }
    }
}

#[tokio::test]
async fn paged_future_cursor_is_a_published_idless_error_for_both_transports() {
    let fixture = paged_fixture().await;
    let admitted = create(&fixture, false).await;
    assert_eq!(admitted.status(), StatusCode::OK);
    let path = format!(
        "/api/v2/responses/{}/events",
        admitted.headers()["x-cma-response-id"].to_str().unwrap()
    );
    drop(admitted);
    let mut by_header = request(Method::GET, &path, "owner-a", None, None);
    by_header
        .headers_mut()
        .insert("last-event-id", HeaderValue::from_static("99"));
    let by_query = request(
        Method::GET,
        &format!("{path}?starting_after=99"),
        "owner-a",
        None,
        None,
    );
    let full = serde_json::to_value(openapi::document()).unwrap();
    let scoped = openapi::agent_manager_document();
    for request in [by_query, by_header] {
        let result = fixture.router.clone().oneshot(request).await.unwrap();
        assert_eq!(result.status(), StatusCode::OK);
        assert_eq!(result.headers()[header::CONTENT_TYPE], "text/event-stream");
        let bytes = to_bytes(result.into_body(), 4096).await.unwrap();
        let mut lines = std::str::from_utf8(&bytes).unwrap().split_terminator('\n');
        assert_eq!(lines.next(), Some("event: error"));
        let data: Value =
            serde_json::from_str(lines.next().unwrap().strip_prefix("data: ").unwrap()).unwrap();
        assert_eq!(data["type"], "error");
        assert_eq!(data["code"], "invalid_replay_cursor");
        assert_eq!(data["sequence_number"], 100);
        assert_eq!(lines.collect::<Vec<_>>(), [""]);
        for document in [&full, &scoped] {
            let response = &document["paths"][REPLAY]["get"]["responses"]["200"];
            assert_eq!(
                response["content"]["text/event-stream"]["schema"]["type"],
                "string"
            );
            let description = response["description"].as_str().unwrap();
            for term in [
                "starting_after",
                "Last-Event-ID",
                "event: error",
                "invalid_replay_cursor",
                "no SSE id",
            ] {
                assert!(
                    description.contains(term),
                    "missing replay guidance for {term}"
                );
            }
        }
    }
}

#[tokio::test]
async fn published_response_errors_match_the_http_contract() {
    let fixture = fixture().await;
    let admitted = create(&fixture, false).await;
    assert_eq!(admitted.status(), StatusCode::OK);
    let response_id = admitted.headers()["x-cma-response-id"]
        .to_str()
        .unwrap()
        .to_owned();
    drop(admitted);

    let full = serde_json::to_value(openapi::document()).unwrap();
    let scoped = openapi::agent_manager_document();
    for (path, url) in [
        (CREATE, CREATE),
        (CREATE_ALIAS, "/api/v2/agents/agt_fixture/responses"),
    ] {
        let mut malformed = request(Method::POST, url, "owner-a", Some("same-key"), None);
        malformed.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        *malformed.body_mut() = Body::from("{");
        let invalid = fixture.router.clone().oneshot(malformed).await.unwrap();
        let conflict = fixture
            .router
            .clone()
            .oneshot(request(
                Method::POST,
                url,
                "owner-a",
                Some("same-key"),
                Some(json!({"conversation":"agt_fixture","stream":true,"input":"changed"})),
            ))
            .await
            .unwrap();
        let documents = if path == CREATE {
            &[&full][..]
        } else {
            &[&full, &scoped][..]
        };
        check_error(
            documents,
            path,
            "post",
            invalid,
            StatusCode::BAD_REQUEST,
            "invalid_json",
            Some("body"),
        )
        .await;
        check_error(
            documents,
            path,
            "post",
            conflict,
            StatusCode::CONFLICT,
            "agent_command_key_conflict",
            Some("Idempotency-Key"),
        )
        .await;
    }

    for (path, url, code, param) in [
        (
            REPLAY,
            format!("/api/v2/responses/{response_id}/events?starting_after=invalid"),
            "invalid_replay_cursor",
            "query",
        ),
        (
            ITEMS,
            "/api/v2/conversations/agt_fixture/items?order=invalid".to_owned(),
            "invalid_items_order",
            "order",
        ),
    ] {
        let response = fixture
            .router
            .clone()
            .oneshot(request(Method::GET, &url, "owner-a", None, None))
            .await
            .unwrap();
        check_error(
            &[&full, &scoped],
            path,
            "get",
            response,
            StatusCode::UNPROCESSABLE_ENTITY,
            code,
            Some(param),
        )
        .await;
    }

    // The AM stream-admission middleware uses this renderer before dispatching replay.
    let limited = HttpProblem::PublicStreamCapacityExhausted.into_response();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    let media = limited.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(media, "application/problem+json");
    let retry_after = limited.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    assert!(retry_after > 0);
    let problem = body(limited).await;
    assert_eq!(problem["status"], 429);
    assert_eq!(problem["code"], "public_stream_capacity_exhausted");
    for document in [&full, &scoped] {
        let response = &document["paths"][REPLAY]["get"]["responses"]["429"];
        assert_eq!(
            response["headers"]["Retry-After"]["schema"]["type"],
            "integer"
        );
        check_shape(document, &response["content"][&media]["schema"], &problem);
    }
}

pub(super) async fn check_error(
    documents: &[&Value],
    path: &str,
    method: &str,
    response: Response,
    status: StatusCode,
    code: &str,
    param: Option<&str>,
) {
    assert_eq!(response.status(), status);
    let media = response.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(media, "application/json");
    let error = body(response).await;
    assert_eq!(error["error"]["type"], "invalid_request_error");
    assert_eq!(error["error"]["code"], code);
    assert_eq!(error["error"]["param"], json!(param));
    for document in documents {
        let operation = &document["paths"][path][method];
        let response = &operation["responses"][status.as_str()];
        let schema = &response["content"][&media]["schema"];
        assert!(
            !schema.is_null(),
            "{method} {path} is missing the {status} {media} schema"
        );
        check_shape(document, schema, &error);
    }
}

async fn body(response: Response) -> Value {
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn check_shape(document: &Value, schema: &Value, body: &Value) {
    let schema = if let Some(reference) = schema["$ref"].as_str() {
        document
            .pointer(reference.strip_prefix('#').unwrap())
            .unwrap()
    } else {
        schema
    };
    if let Some(fields) = body.as_object() {
        assert_eq!(schema["type"], "object");
        let required = schema["required"].as_array().unwrap();
        for (field, value) in fields {
            assert!(
                required.iter().any(|name| name == field),
                "{field} must be required"
            );
            check_shape(document, &schema["properties"][field], value);
        }
    } else {
        let expected = if body.is_null() {
            "null"
        } else if body.is_string() {
            "string"
        } else {
            assert!(body.is_u64(), "{body}");
            "integer"
        };
        let types = &schema["type"];
        assert!(
            types == expected
                || types
                    .as_array()
                    .is_some_and(|types| types.iter().any(|one| one == expected)),
            "{body} is incompatible with {schema}"
        );
    }
}
