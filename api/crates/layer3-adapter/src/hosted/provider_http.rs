use futures_util::StreamExt as _;

use crate::wire::ResponseFrame;
use crate::AdapterError;

pub(super) const CONTROL_RESPONSE_BYTES: usize = 384 * 1024 * 1024;
pub(super) const MUTATION_REFUSAL_BYTES: usize = 4096;

pub(super) async fn decode_control(response: reqwest::Response) -> crate::Result<ResponseFrame> {
    let status = response.status();
    let bytes = bounded_body(response, CONTROL_RESPONSE_BYTES).await?;
    decode_control_bytes(status, &bytes)
}

pub(super) async fn bounded_body(
    response: reqwest::Response,
    limit: usize,
) -> crate::Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(AdapterError::Rejected(
            "runtime control response exceeds the size limit".into(),
        ));
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| {
            AdapterError::Unavailable("runtime control body was interrupted".into())
        })?;
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(AdapterError::Rejected(
                "runtime control response exceeds the size limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) fn decode_control_bytes(
    status: http::StatusCode,
    bytes: &[u8],
) -> crate::Result<ResponseFrame> {
    if !status.is_success() {
        let detail = String::from_utf8_lossy(bytes);
        let message = format!("runtime control returned {status}: {detail}");
        return if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            Err(AdapterError::Unavailable(message))
        } else {
            Err(AdapterError::Rejected(message))
        };
    }
    serde_json::from_slice(bytes)
        .map_err(|_| AdapterError::Rejected("runtime control response is malformed".into()))
}

pub(super) fn checkout_refusal_code(request: &super::HostedMutation) -> Option<&'static str> {
    match request {
        super::HostedMutation::OpenComplete(_) => Some("agent_worktree_checkout_retained"),
        super::HostedMutation::PurgeSlot(_) => Some("agent_purge_checkout_retained"),
        _ => None,
    }
}

pub(super) fn decode_mutation_failure(
    status: http::StatusCode,
    bytes: &[u8],
    install_skill: bool,
    checkout_refusal_code: Option<&str>,
) -> Option<AdapterError> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Failure<'a> {
        t: &'a str,
        code: &'a str,
        detail: &'a str,
        retryable: bool,
    }
    if !matches!(
        status,
        http::StatusCode::BAD_REQUEST | http::StatusCode::SERVICE_UNAVAILABLE
    ) {
        return None;
    }
    let failure: Failure<'_> = serde_json::from_slice(bytes).ok()?;
    if failure.t != "failure"
        || failure.retryable != (status == http::StatusCode::SERVICE_UNAVAILABLE)
    {
        return None;
    }
    if !failure.retryable && failure.code == "manager_ownership_stale" {
        super::sandbox_owner::record_sandbox_owner_refusal();
    }
    if !failure.retryable
        && checkout_refusal_code == Some(failure.code)
        && !failure.detail.is_empty()
    {
        return Some(AdapterError::Rejected(format!(
            "{}: {}",
            failure.code, failure.detail
        )));
    }
    if !failure.retryable
        && matches!(
            failure.code,
            "runtime_mutation_replay_mismatch" | "mutation_authority_conflict"
        )
    {
        return Some(AdapterError::OperationIdentityConflict(
            failure.code.to_owned(),
        ));
    }
    match super::reply::classify_failure(
        failure.code,
        failure.detail,
        failure.retryable,
        install_skill,
    ) {
        error @ (AdapterError::RuntimeLedgerHold(_) | AdapterError::SkillUpgradeRefused(_)) => {
            Some(error)
        }
        AdapterError::AtCapacity(_) => Some(AdapterError::AtCapacity(
            "runtime capacity exhausted".into(),
        )),
        AdapterError::OperationIdentityConflict(_) => Some(
            AdapterError::OperationIdentityConflict("runtime mutation identity conflicts".into()),
        ),
        AdapterError::Unavailable(_) if !failure.code.is_empty() => {
            Some(AdapterError::Unavailable(format!(
                "guarded runtime request returned {status} ({})",
                failure.code
            )))
        }
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn runtime_failure(failure: crate::wire::WireFailure) -> AdapterError {
    super::reply::failure_error(failure)
}

pub(super) fn decode_workspace_discard(
    request: &crate::wire::v4::InitializeWorkspaceRequest,
    bytes: &[u8],
) -> AdapterError {
    use crate::wire::v4::InitializeWorkspaceFailureResponse;

    match serde_json::from_slice(bytes) {
        Ok(InitializeWorkspaceFailureResponse::Discarded(evidence))
            if evidence.rt_op_id == request.request.rt_op_id
                && evidence.workspace_id == request.request.workspace.workspace_id
                && evidence.name == request.request.workspace.name
                && evidence.authority_fence == request.authority_fence =>
        {
            AdapterError::InitializeWorkspaceDiscarded(evidence)
        }
        _ => AdapterError::Rejected("runtime returned invalid Workspace discard evidence".into()),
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
