use crate::{wire::ResponseFrame, AdapterError};
use cma_sandbox_adapter::hosted_provider_http as http_driver;
use cma_sandbox_adapter::hosted_provider_http_policy::MutationFailureRoute;
use cma_sandbox_adapter::hosted_reply_policy::HostedFailureClass;

pub(super) use http_driver::{CONTROL_RESPONSE_BYTES, MUTATION_REFUSAL_BYTES};

// formal: blocked — Decode the original bounded control response. | reqwest and Adapter response decoder | Preserve the exact lower Wire error mapping. | hosted::provider_http::tests::retryable_503_preserves_failure_code_without_leaking_detail
pub(super) async fn decode_control(response: reqwest::Response) -> crate::Result<ResponseFrame> {
    http_driver::decode_control(response)
        .await
        .map_err(Into::into)
}
// formal: blocked — Read only the original bounded body. | reqwest byte stream | Preserve the lower driver's size and transport refusals. | hosted::provider_http::tests::retryable_503_preserves_failure_code_without_leaking_detail
pub(super) async fn bounded_body(
    response: reqwest::Response,
    limit: usize,
) -> crate::Result<Vec<u8>> {
    http_driver::bounded_body(response, limit)
        .await
        .map_err(Into::into)
}
// formal: blocked — Convert the original bounded control result. | JSON response decoding | Preserve the lower driver's original result and error detail. | hosted::provider_http::tests::retryable_503_preserves_failure_code_without_leaking_detail
pub(super) fn decode_control_bytes(
    status: http::StatusCode,
    bytes: &[u8],
) -> crate::Result<ResponseFrame> {
    http_driver::decode_control_bytes(status, bytes).map_err(Into::into)
}
// formal: core — Project the actual Wire mutation into its exact checkout refusal rule. | hosted_provider_http_policy::checkout_refusal_code
pub(super) fn checkout_refusal_code(request: &super::HostedMutation) -> Option<&'static str> {
    cma_sandbox_adapter::hosted_provider_http_policy::checkout_refusal_code(request.route())
}
// formal: blocked — Map the complete lower guarded failure route to the exact public error. | Layer 3 typed AdapterError projection | Preserve every accepted code, detail and typed Skill refusal while ignoring unrelated responses. | hosted::provider_http::tests::retryable_503_preserves_failure_code_without_leaking_detail
pub(super) fn decode_mutation_failure(
    status: http::StatusCode,
    bytes: &[u8],
    install_skill: bool,
    checkout_refusal_code: Option<&str>,
) -> Option<AdapterError> {
    use HostedFailureClass as Class;
    let failure =
        http_driver::decode_mutation_failure(status, bytes, install_skill, checkout_refusal_code)?;
    let code = failure.code;
    let detail = failure.detail;
    match failure.route {
        MutationFailureRoute::None => None,
        MutationFailureRoute::Checkout => Some(AdapterError::Rejected(format!("{code}: {detail}"))),
        MutationFailureRoute::ExactConflict => {
            Some(AdapterError::OperationIdentityConflict(code.to_owned()))
        }
        MutationFailureRoute::Classified(Class::Capacity) => Some(AdapterError::AtCapacity(
            "runtime capacity exhausted".into(),
        )),
        MutationFailureRoute::Classified(Class::IdentityConflict) => Some(
            AdapterError::OperationIdentityConflict("runtime mutation identity conflicts".into()),
        ),
        MutationFailureRoute::Classified(Class::Unavailable) => Some(AdapterError::Unavailable(
            format!("guarded runtime request returned {status} ({code})"),
        )),
        MutationFailureRoute::Classified(Class::Rejected) => None,
        MutationFailureRoute::Classified(class) => {
            Some(super::reply::error_from_class(class, code, detail))
        }
    }
}

#[cfg(test)]
pub(super) fn runtime_failure(failure: crate::wire::WireFailure) -> AdapterError {
    super::reply::failure_error(failure)
}
// formal: blocked — Convert only checked original Workspace discard evidence. | Layer 3 AdapterError projection | Use the actual decoded evidence matched by the lower rule or preserve the original refusal. | hosted::provider_http::tests::workspace_discard_evidence_must_match_every_request_identity
pub(super) fn decode_workspace_discard(
    request: &crate::wire::v4::InitializeWorkspaceRequest,
    bytes: &[u8],
) -> AdapterError {
    match http_driver::decode_workspace_discard(request, bytes) {
        Some(evidence) => AdapterError::InitializeWorkspaceDiscarded(evidence),
        None => {
            AdapterError::Rejected("runtime returned invalid Workspace discard evidence".into())
        }
    }
}

#[cfg(test)]
pub(in crate::hosted) fn fixture_ready_boundary(stream: uuid::Uuid) -> serde_json::Value {
    serde_json::json!({
        "boundary": {
            "stream_id": stream,
            "acknowledged_through": 0,
            "first_retained": 1,
            "observed_through": 0,
        }
    })
}

#[cfg(test)]
pub(in crate::hosted) fn fixture_attachment_query(operation: &str) -> String {
    format!(
        "bootId={}&rtOpId={operation}&conversationId=conversation-1&outputAck=1",
        "c".repeat(32)
    )
}

#[cfg(test)]
pub(in crate::hosted) async fn serve_retained_open(
    listener: &tokio::net::TcpListener,
    token: &str,
    receipt: &crate::wire::v4::OpenAgentCompleteReceipt,
) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    serve_retained_attachment(listener, token, receipt, uuid::Uuid::from_u128(1), false).await
}

#[cfg(test)]
pub(in crate::hosted) async fn serve_retained_attachment(
    listener: &tokio::net::TcpListener,
    token: &str,
    receipt: &crate::wire::v4::OpenAgentCompleteReceipt,
    stream_id: uuid::Uuid,
    pinned: bool,
) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    use futures_util::{SinkExt as _, StreamExt as _};
    use serde_json::json;
    use tokio_tungstenite::tungstenite::{
        handshake::server::{Request, Response},
        Message,
    };

    let (stream, _) = listener.accept().await.unwrap();
    #[allow(clippy::result_large_err)]
    let mut socket =
        tokio_tungstenite::accept_hdr_async(stream, |request: &Request, response: Response| {
            assert_eq!(
                request.uri().path(),
                format!(
                    "/runtime/agents/{}/conversation",
                    receipt.resources.agent_id.as_str()
                )
            );
            let mut query = fixture_attachment_query(&receipt.rt_op_id);
            if pinned {
                query.push_str(&format!("&streamId={stream_id}"));
            }
            let parameters = |query: &str| {
                let mut pairs: Vec<_> = url::form_urlencoded::parse(query.as_bytes())
                    .into_owned()
                    .collect();
                pairs.sort_unstable();
                pairs
            };
            assert_eq!(
                parameters(request.uri().query().unwrap()),
                parameters(&query)
            );
            assert_eq!(request.headers()["x-cma-runtime-token"], token);
            Ok(response)
        })
        .await
        .unwrap();
    socket
        .send(Message::Text(
            json!({
                "t": "ready", "wireVersion": 1, "lanes": ["ctl", "conv"], "agentId": receipt.resources.agent_id,
                "outputAcknowledgement": { "version": 1, "streamId": stream_id },
                "reattachedOutput": fixture_ready_boundary(stream_id),
            })
            .to_string(),
        ))
        .await
        .unwrap();
    let frame = |cursor: u64, value: serde_json::Value| {
        let mut bytes = vec![0x04];
        bytes.extend_from_slice(stream_id.as_bytes());
        bytes.extend_from_slice(&cursor.to_be_bytes());
        bytes.extend(serde_json::to_vec(&value).unwrap());
        Message::Binary(bytes)
    };
    for (cursor, method) in [(1, "initialize"), (2, "session/load")] {
        let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
            panic!("expected conversation RPC");
        };
        assert_eq!(bytes[0], crate::hosted::acp::LANE_CONVERSATION);
        let call: serde_json::Value = serde_json::from_slice(&bytes[1..]).unwrap();
        assert_eq!(call["method"], method);
        if method == "session/load" {
            assert_eq!(
                call["params"]["sessionId"].as_str(),
                Some(receipt.conversation_id.0.as_ref())
            );
            assert_eq!(call["params"]["cwd"], receipt.resources.worktree_path);
        }
        socket
            .send(frame(
                cursor,
                json!({"jsonrpc": "2.0", "id": call["id"], "result": {}}),
            ))
            .await
            .unwrap();
    }
    socket
        .send(frame(
            3,
            json!({
                "jsonrpc": "2.0", "method": "session/update", "params": {
                    "sessionId": receipt.conversation_id,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "retained" }
                    }
                }
            }),
        ))
        .await
        .unwrap();
    for cursor in 1u64..=3 {
        let Message::Binary(ack) = socket.next().await.unwrap().unwrap() else {
            panic!("expected output acknowledgement");
        };
        assert_eq!(ack.len(), 25);
        assert_eq!(ack[0], 0x05);
        assert_eq!(&ack[1..17], stream_id.as_bytes());
        assert_eq!(&ack[17..], &cursor.to_be_bytes());
    }
    socket
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_discard_evidence_must_match_every_request_identity() {
        use crate::wire::v4::{
            CommandPlan, InitializeWorkspaceFailureEvidence, InitializeWorkspaceFailureResponse,
            InitializeWorkspacePayload, WorkspacePlan,
        };
        use crate::wire::FencedRequest;

        let request = FencedRequest {
            authority_fence: 7,
            startup_access_tool: None,
            request: InitializeWorkspacePayload {
                rt_op_id: "a".repeat(64),
                workspace: WorkspacePlan {
                    workspace_id: "workspace-1".into(),
                    name: "workspace".into(),
                    source: crate::WorkspaceSource::Init,
                    clone_depth: 1,
                    repository_connection_id: None,
                },
                setup: CommandPlan {
                    commands: vec![],
                    timeout_seconds: 1,
                    total_timeout_seconds: 1,
                    output_limit_bytes: 1024,
                },
            },
            provenance: None,
        };
        let evidence = InitializeWorkspaceFailureEvidence {
            rt_op_id: request.request.rt_op_id.clone(),
            workspace_id: request.request.workspace.workspace_id.clone(),
            name: request.request.workspace.name.clone(),
            authority_fence: request.authority_fence,
            reason: "setup failed".into(),
        };
        let response = serde_json::to_value(InitializeWorkspaceFailureResponse::Discarded(
            evidence.clone(),
        ))
        .unwrap();
        assert_eq!(
            decode_workspace_discard(&request, &serde_json::to_vec(&response).unwrap()),
            AdapterError::InitializeWorkspaceDiscarded(evidence)
        );
        for (field, changed) in [
            ("rt_op_id", serde_json::json!("b".repeat(64))),
            ("workspace_id", serde_json::json!("workspace-2")),
            ("name", serde_json::json!("other")),
            ("authority_fence", serde_json::json!(8)),
            ("code", serde_json::json!("unrelated_failure")),
        ] {
            let mut response = response.clone();
            response[field] = changed;
            assert!(matches!(
                decode_workspace_discard(&request, &serde_json::to_vec(&response).unwrap()),
                AdapterError::Rejected(_)
            ));
        }
    }

    #[test]
    fn only_exact_nonretryable_identity_codes_report_an_identity_conflict() {
        for (code, retryable, conflict) in [
            ("mutation_authority_conflict", false, true),
            ("runtime_mutation_replay_mismatch", false, true),
            ("mutation_authority_conflict", true, false),
            ("mutation_authority_stale", false, false),
            ("mutation_authority_retired", false, false),
            ("runtime_mutation_replay_mismatch_suffix", false, false),
            ("agent_process_not_live", false, false),
        ] {
            let bytes = serde_json::to_vec(&serde_json::json!({
                "t": "failure",
                "code": code,
                "detail": "runtime_mutation_replay_mismatch",
                "retryable": retryable,
            }))
            .unwrap();
            let status = if retryable {
                http::StatusCode::SERVICE_UNAVAILABLE
            } else {
                http::StatusCode::BAD_REQUEST
            };
            let error = decode_mutation_failure(status, &bytes, false, None);
            assert_eq!(
                matches!(error, Some(AdapterError::OperationIdentityConflict(_))),
                conflict
            );
        }
    }

    #[test]
    fn retryable_503_preserves_failure_code_without_leaking_detail() {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "t": "failure",
            "code": "install_in_progress",
            "detail": "private-detail-must-not-leak",
            "retryable": true,
        }))
        .unwrap();
        assert_eq!(
            decode_mutation_failure(http::StatusCode::SERVICE_UNAVAILABLE, &bytes, false, None),
            Some(AdapterError::Unavailable(
                "guarded runtime request returned 503 Service Unavailable (install_in_progress)"
                    .into()
            ))
        );

        let ledger_hold = serde_json::to_vec(&serde_json::json!({
            "t": "failure",
            "code": "mutation_ledger_busy",
            "detail": "runtime mutation ledger worker capacity is exhausted",
            "retryable": true,
        }))
        .unwrap();
        assert!(matches!(
            decode_mutation_failure(
                http::StatusCode::SERVICE_UNAVAILABLE,
                &ledger_hold,
                false,
                None
            ),
            Some(AdapterError::RuntimeLedgerHold(_))
        ));

        let empty_code = serde_json::to_vec(&serde_json::json!({
            "t": "failure",
            "code": "",
            "detail": "busy",
            "retryable": true,
        }))
        .unwrap();
        assert_eq!(
            decode_mutation_failure(
                http::StatusCode::SERVICE_UNAVAILABLE,
                &empty_code,
                false,
                None
            ),
            None
        );
    }
}
