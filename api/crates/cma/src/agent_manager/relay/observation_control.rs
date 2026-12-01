//! Control admission is independent of optional observer admission.
use super::*;
use layer2_core::sandbox::{
    agent_io::{AgentCommand, AgentCommandService, CommandAdmissionError},
    AgentApprovalDecision,
};

pub(super) fn approval_reply(request: &Request, body: &[u8]) -> Option<String> {
    if !capacity::mixed_run(request.uri().path(), request.method()) {
        return None;
    }
    let body: serde_json::Value = serde_json::from_slice(body).ok()?;
    let resume = body.get("resume")?.as_array()?.first()?;
    Some(
        resume
            .get("interruptId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    )
}

pub(super) async fn authorize_submission(
    commands: &AgentCommandService,
    context: &CallerContext,
    credential: Option<&str>,
    id: &AgentId,
    approval_id: Option<String>,
    responses_v2: bool,
) -> Result<(), Response> {
    let credential = credential.ok_or_else(|| {
        if responses_v2 {
            layer1_public::responses::v2::authentication_required()
        } else {
            public_access::refusal(StatusCode::FORBIDDEN.into())
        }
    })?;
    // Intent authorization uses the command kind. The public handler parses
    // and admits the actual input under its own fresh authority check.
    let command = match approval_id {
        Some(approval_id) => AgentCommand::AnswerApproval {
            approval_id,
            decision: AgentApprovalDecision::Deny,
        },
        None => AgentCommand::message(String::new()),
    };
    commands
        .authorize_intent(context, credential, id, &command)
        .await
        .map_err(|error| submission_refusal(error, responses_v2))
}

fn submission_refusal(error: CommandAdmissionError, responses_v2: bool) -> Response {
    use layer2_core::resource_access::{AccessError, MembershipError, ResourceAccessError};
    match error {
        CommandAdmissionError::Access(
            ResourceAccessError::Access(AccessError::NotFound)
            | ResourceAccessError::Membership(MembershipError::NotMember),
        ) if responses_v2 => layer1_public::responses::v2::resource_not_found(),
        CommandAdmissionError::Access(ResourceAccessError::Access(
            AccessError::Forbidden | AccessError::UnsafeInteractiveShare,
        )) if responses_v2 => (
            StatusCode::FORBIDDEN,
            [(axum::http::header::CACHE_CONTROL, "private, no-store")],
            axum::Json(serde_json::json!({"error": {
                "type": "invalid_request_error",
                "code": "response_forbidden",
                "message": "This resource does not permit the requested interaction.",
                "param": null
            }})),
        )
            .into_response(),
        CommandAdmissionError::Access(error) => {
            public_access::refusal(public_access::access_error(error))
        }
        _ => public_access::refusal(StatusCode::SERVICE_UNAVAILABLE.into()),
    }
}

pub(super) fn retain_body(
    relay: &Relay,
    request: &Request,
    approval: bool,
    size: usize,
    intake: Arc<tokio::sync::OwnedSemaphorePermit>,
) -> Result<Arc<tokio::sync::OwnedSemaphorePermit>, ()> {
    if !capacity::mixed_run(request.uri().path(), request.method()) {
        return Ok(intake);
    }
    let budget = if approval {
        &relay.control_body_budget
    } else {
        &relay.body_budget
    };
    budget
        .clone()
        .try_acquire_many_owned(size as u32)
        .map(Arc::new)
        .map_err(|_| ())
}

pub(super) async fn durable(next: Next, request: Request) -> Response {
    layer2_core::sandbox::agent_observation::durable_read_scope(next.run(request)).await
}

pub(super) async fn remote_fallback(
    response: Response,
    next: Next,
    request: Request,
    permit: capacity::Permit,
) -> Response {
    http::retain(select_response(response, next, request).await, permit)
}

async fn select_response(response: Response, next: Next, request: Request) -> Response {
    if response.status() != StatusCode::TOO_MANY_REQUESTS {
        return response;
    }
    let (parts, body) = response.into_parts();
    let bytes = match to_bytes(body, 4096).await {
        Ok(bytes) => bytes,
        Err(_) => return http::unavailable(),
    };
    // Only this typed refusal proves the read owner never reached control
    // admission. Other errors preserve the original response and receipt.
    if serde_json::from_slice::<serde_json::Value>(&bytes)
        .is_ok_and(|value| value["code"] == "relay_observer_capacity_exhausted")
    {
        return durable(next, request).await;
    }
    Response::from_parts(parts, Body::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test]
    async fn only_proven_remote_observer_refusal_reaches_local_control_admission() {
        for (status, code, fallback) in [
            (
                StatusCode::TOO_MANY_REQUESTS,
                "relay_observer_capacity_exhausted",
                true,
            ),
            (StatusCode::TOO_MANY_REQUESTS, "input_rate_limited", false),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "agent_owner_unavailable",
                false,
            ),
            (StatusCode::OK, "accepted", false),
        ] {
            let app = axum::Router::new()
                .route("/", axum::routing::post(|| async { "local control" }))
                .layer(axum::middleware::from_fn(
                    move |request: Request, next: Next| async move {
                        let mut response =
                            (status, axum::Json(serde_json::json!({"code":code}))).into_response();
                        response
                            .headers_mut()
                            .insert("x-cma-command-id", "original-receipt".parse().unwrap());
                        select_response(response, next, request).await
                    },
                ));
            let response = app
                .oneshot(Request::post("/").body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                if fallback { StatusCode::OK } else { status }
            );
            if !fallback {
                assert_eq!(response.headers()["x-cma-command-id"], "original-receipt");
            }
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            if fallback {
                assert_eq!(body, "local control");
            } else {
                let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["code"], code);
            }
        }
    }

    #[tokio::test]
    async fn approval_fallback_keeps_its_control_permit_until_body_disconnect() {
        use futures_util::StreamExt as _;

        let (_, replicas) = crate::agent_manager::relay::tests::cluster(1).await;
        let relay = replicas[0].relay.clone();
        let app = axum::Router::new()
            .route(
                "/api/v1/agui/run",
                axum::routing::post(|| async {
                    Body::from_stream(
                        futures_util::stream::once(async {
                            Ok::<_, std::io::Error>("approval entered")
                        })
                        .chain(futures_util::stream::pending()),
                    )
                }),
            )
            .layer(axum::middleware::from_fn({
                let relay = relay.clone();
                move |request: Request, next: Next| {
                    let relay = relay.clone();
                    async move {
                        let permit = relay.acquire(capacity::Class::Control).unwrap();
                        remote_fallback(capacity::refused(true), next, request, permit).await
                    }
                }
            }));
        let mut response = app
            .oneshot(
                Request::post("/api/v1/agui/run")
                    .body(Body::from(r#"{"resume":[{"interruptId":"fixture"}]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let frame = http_body_util::BodyExt::frame(response.body_mut())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(frame.into_data().unwrap(), "approval entered");
        assert_eq!(relay.available_slots(capacity::Class::Control), 83);
        assert_eq!(relay.available_test_slots(), 384);
        drop(response);
        assert_eq!(relay.available_slots(capacity::Class::Control), 84);
    }
}
