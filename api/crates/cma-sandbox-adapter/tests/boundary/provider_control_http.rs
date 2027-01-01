use cma_runtime_wire::{
    runtime_failure::WireValueError,
    wire::{v4, FencedRequest},
    WorkspaceSource,
};
use cma_sandbox_adapter::{
    hosted_provider_endpoint_policy::ProviderMutationRoute,
    hosted_provider_http::*,
    hosted_provider_http_policy::{checkout_refusal_code, MutationFailureRoute},
    hosted_reply_policy::HostedFailureClass,
};
use http::StatusCode;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn response(reply: &'static [u8]) -> reqwest::Response {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            headers.push(stream.read_u8().await.unwrap());
        }
        stream.write_all(reply).await.unwrap();
    });
    reqwest::Client::new()
        .get(format!("http://{address}/fixture"))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn control_response_preserves_status_and_boundaries() {
    let declared =
        response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nabcde").await;
    assert!(matches!(
        bounded_body(declared, 4).await,
        Err(WireValueError::Rejected(_))
    ));
    let chunked = response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").await;
    assert!(matches!(
        bounded_body(chunked, 4).await,
        Err(WireValueError::Rejected(_))
    ));
    let exact =
        response(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nabcd").await;
    assert_eq!(bounded_body(exact, 4).await.unwrap(), b"abcd");
    let control = response(
        b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy",
    )
    .await;
    assert_eq!(
        decode_control(control).await.unwrap_err(),
        WireValueError::Unavailable("runtime control returned 429 Too Many Requests: busy".into())
    );
    assert_eq!(
        decode_control_bytes(StatusCode::BAD_REQUEST, b"refused").unwrap_err(),
        WireValueError::Rejected("runtime control returned 400 Bad Request: refused".into())
    );
    assert_eq!(
        decode_control_bytes(StatusCode::OK, b"incomplete").unwrap_err(),
        WireValueError::Rejected("runtime control response is malformed".into())
    );
}

#[test]
fn mutation_failure_uses_the_original_status_tag_and_retry_flag() {
    assert_eq!(
        checkout_refusal_code(ProviderMutationRoute::OpenComplete),
        Some("agent_worktree_checkout_retained")
    );
    let message = |tag: &str, code: &str, retryable| {
        serde_json::to_vec(&serde_json::json!({"t": tag, "code": code, "detail": "reason", "retryable": retryable})).unwrap()
    };
    let valid = message("failure", "mutation_authority_conflict", false);
    let tagged = message("error", "mutation_authority_conflict", false);
    let wrong_flag = message("failure", "mutation_authority_conflict", true);
    let checkout = message("failure", "agent_worktree_checkout_retained", false);
    for (status, bytes, expected) in [
        (
            StatusCode::BAD_REQUEST,
            &valid,
            MutationFailureRoute::ExactConflict,
        ),
        (StatusCode::BAD_REQUEST, &tagged, MutationFailureRoute::None),
        (
            StatusCode::BAD_REQUEST,
            &wrong_flag,
            MutationFailureRoute::None,
        ),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            &wrong_flag,
            MutationFailureRoute::Classified(HostedFailureClass::Unavailable),
        ),
        (
            StatusCode::BAD_REQUEST,
            &checkout,
            MutationFailureRoute::Checkout,
        ),
    ] {
        let decoded = decode_mutation_failure(
            status,
            bytes,
            false,
            Some("agent_worktree_checkout_retained"),
        )
        .unwrap();
        assert_eq!(decoded.route, expected);
        assert_eq!(decoded.detail, "reason");
    }
    assert!(decode_mutation_failure(StatusCode::CONFLICT, &valid, false, None).is_none());
}

#[test]
fn workspace_discard_matches_every_original_field() {
    let request = FencedRequest::new(
        4,
        v4::InitializeWorkspacePayload {
            rt_op_id: "operation".into(),
            workspace: v4::WorkspacePlan {
                workspace_id: "workspace".into(),
                name: "name".into(),
                source: WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
            setup: v4::CommandPlan {
                commands: vec![],
                timeout_seconds: 1,
                total_timeout_seconds: 1,
                output_limit_bytes: 1,
            },
        },
    );
    let ready = v4::InitializeWorkspaceFailureEvidence {
        rt_op_id: "operation".into(),
        workspace_id: "workspace".into(),
        name: "name".into(),
        authority_fence: 4,
        reason: "original".into(),
    };
    let encoded = serde_json::to_value(v4::InitializeWorkspaceFailureResponse::Discarded(
        ready.clone(),
    ))
    .unwrap();
    let decode = |value: &serde_json::Value| {
        decode_workspace_discard(&request, &serde_json::to_vec(value).unwrap())
    };
    assert_eq!(decode(&encoded), Some(ready));
    for (field, value) in [
        ("rt_op_id", "other".into()),
        ("workspace_id", "other".into()),
        ("name", "other".into()),
        ("authority_fence", 5.into()),
    ] {
        let mut changed = encoded.clone();
        changed[field] = value;
        assert!(decode(&changed).is_none(), "accepted {field}");
    }
}
