use crate::replay_rules::{
    run_approval, run_cursor, run_input, run_props, run_receipt, run_receipt_key, run_user,
    run_watch, RunApproval, RunCommand, RunInput, RunWatch,
};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    sandbox::{
        agent_io::{AgentCommand, AgentResponseStatus, AnswerContext, CommandSubmission},
        AgentApprovalDecision,
    },
    AgentId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::{
    conversation::{commands, failure, read_failure, AnswerContextRequest},
    rest::BodyProblem,
    AgentConversationState, AuthenticatedCaller, AuthenticatedResourceCaller,
};

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct RunRequest {
    thread_id: String,
    run_id: Option<String>,
    #[serde(default)]
    messages: Vec<Message>,
    #[serde(default)]
    resume: Vec<Resume>,
    #[schema(value_type = Option<ForwardedProps>)]
    forwarded_props: Option<Value>,
}

#[derive(ToSchema)]
#[allow(dead_code)]
#[serde(rename_all = "camelCase")]
struct ForwardedProps {
    answer_context: Option<AnswerContextRequest>,
}

#[derive(Deserialize, ToSchema)]
struct Message {
    role: String,
    content: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
struct Resume {
    interrupt_id: String,
    status: Option<String>,
    payload: Option<ResumePayload>,
}

#[derive(Deserialize, ToSchema)]
struct ResumePayload {
    decision: Option<String>,
}

// formal: no decision — Project the original submitted command variant.
fn command_kind(command: &AgentCommand) -> RunCommand {
    match command {
        AgentCommand::Message { .. } => RunCommand::Message,
        AgentCommand::AnswerApproval { .. } => RunCommand::Approval,
        _ => RunCommand::Other,
    }
}

#[utoipa::path(post, path = "/api/v1/agui/run", tag = "ag-ui", request_body = RunRequest,
    params(("Idempotency-Key" = Option<String>, Header)),
    responses((status = 200, body = String, content_type = "text/event-stream"),
    (status = 403, description = "Resume only. approval_requires_external_caller. Ask the owner to sign in or an authorized agent outside this Sandbox to answer.", body = crate::rest::ProblemDocument),
    (status = 404, body = crate::rest::ProblemDocument), (status = 409, body = crate::rest::ProblemDocument),
    (status = 422, body = crate::rest::ProblemDocument)))]
// formal: core — Check the original approval origin before watching and derive the correct replay cursor. | replay_rules::run_watch
pub(super) async fn run(
    State(state): State<AgentConversationState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    headers: HeaderMap,
    body: Result<Json<RunRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(error) => return BodyProblem::from(error).into_response(),
    };
    let submission = match run_submission(body, &headers) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let id = submission.agent_id.clone();
    let command = command_kind(&submission.command);
    let watch = run_watch(command);
    if let Err(error) = state.reads.read(&caller, &id).await {
        return read_failure(error, "thread_not_found");
    }
    if watch == RunWatch::AuthorizedApproval {
        if let Err(error) = state
            .reads
            .check_approval_origin(
                &caller,
                resource
                    .as_ref()
                    .map(AuthenticatedResourceCaller::approval_context),
                &id,
            )
            .await
        {
            return commands::admission_failure(error);
        }
    }
    let watching = match if watch == RunWatch::Message {
        state.watch(&id).await
    } else {
        state.watch_control(&id).await
    } {
        Ok(watching) => watching,
        Err(response) => return response,
    };
    let bound = match commands::admit_and_wait(&state, resource, submission).await {
        Ok(value) => value,
        Err(response) => return *response,
    };
    let after = run_cursor(command, bound.turn, bound.operation_sequence);
    let response =
        super::replay::open_run(state, bound.resource, id, after, bound.turn, watching).await;
    commands::receipt_headers(response, &bound.receipt)
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub(super) struct InputReceipt {
    thread_id: String,
    run_id: Option<String>,
    #[schema(value_type = String)]
    status: AgentResponseStatus,
}

#[utoipa::path(post, path = "/api/v1/agui/run/receipt", tag = "ag-ui", request_body = RunRequest,
    params(("Idempotency-Key" = String, Header)),
    responses((status = 200, body = Option<InputReceipt>), (status = 400, body = crate::rest::ProblemDocument),
        (status = 401, body = crate::rest::ProblemDocument), (status = 403, body = crate::rest::ProblemDocument),
        (status = 404, body = crate::rest::ProblemDocument), (status = 409, body = crate::rest::ProblemDocument),
        (status = 422, body = crate::rest::ProblemDocument), (status = 503, body = crate::rest::ProblemDocument)))]
// formal: core — Require the original idempotency header and a message command before looking up the receipt. | replay_rules::run_receipt
pub(super) async fn receipt(
    State(state): State<AgentConversationState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    headers: HeaderMap,
    body: Result<Json<RunRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(body) = match body {
        Ok(body) => body,
        Err(error) => return BodyProblem::from(error).into_response(),
    };
    if !run_receipt_key(headers.get("idempotency-key")) {
        return failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_idempotency_key",
            "Supply the original idempotency key.",
        );
    }
    let submission = match run_submission(body, &headers) {
        Ok(value) => value,
        Err(response) => return *response,
    };
    if !run_receipt(command_kind(&submission.command)) {
        return failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_run_request",
            "Only the original message can be recovered here.",
        );
    }
    if let Err(error) = state.reads.read(&caller, &submission.agent_id).await {
        return read_failure(error, "thread_not_found");
    }
    match commands::lookup_admitted(&state, resource, submission).await {
        Ok(status) => Json(status.map(|view| InputReceipt {
            thread_id: view.receipt.agent_id.to_string(),
            run_id: view.turn_sequence.map(|turn| turn.to_string()),
            status: view.status,
        }))
        .into_response(),
        Err(response) => *response,
    }
}

// formal: core — Validate the original forwarded keys, run identity, final message and approval before binding the answer. | replay_rules::run_input
fn run_submission(
    body: RunRequest,
    headers: &HeaderMap,
) -> Result<CommandSubmission, Box<Response>> {
    let keys = match &body.forwarded_props {
        Some(Value::Object(props)) => props.keys().map(String::as_str).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let props = match &body.forwarded_props {
        None | Some(Value::Null) => Some(&[][..]),
        Some(Value::Object(_)) => Some(keys.as_slice()),
        _ => None,
    };
    let invalid = || {
        Box::new(failure(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_run_request",
            "This run must use an existing Agent and its frozen profile.",
        ))
    };
    if !run_props(props) {
        return Err(invalid());
    }
    let forwarded = match body.forwarded_props {
        Some(Value::Object(mut props)) => props.remove("answerContext"),
        _ => None,
    };
    let roles: Vec<_> = body
        .messages
        .iter()
        .map(|message| message.role.as_str())
        .collect();
    let prompt = run_user(&roles).and_then(|i| body.messages[i].content.as_deref());
    let input = run_input(body.run_id.as_deref(), body.resume.len(), prompt);
    let id = AgentId(body.thread_id);
    let mut command = match input {
        RunInput::Invalid => return Err(invalid()),
        RunInput::Missing => {
            return Err(Box::new(failure(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_run_request",
                "A run requires a user message or one approval answer.",
            )))
        }
        RunInput::Message(prompt) => AgentCommand::message(prompt.to_owned()),
        RunInput::Approval => {
            let resume = body.resume.into_iter().next().ok_or_else(invalid)?;
            let decision = run_approval(
                resume.status.as_deref(),
                resume
                    .payload
                    .as_ref()
                    .and_then(|payload| payload.decision.as_deref()),
            );
            AgentCommand::AnswerApproval {
                approval_id: resume.interrupt_id,
                decision: match decision {
                    RunApproval::Allow => AgentApprovalDecision::Allow,
                    RunApproval::Abort => AgentApprovalDecision::Abort,
                    RunApproval::Deny => AgentApprovalDecision::Deny,
                },
            }
        }
    };
    if let Some(context) = forwarded {
        if serde_json::from_value::<AnswerContext>(context)
            .map_err(|_| ())
            .and_then(|context| context.bind(&mut command).map_err(|_| ()))
            .is_err()
        {
            return Err(Box::new(failure(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_answer_context",
                "An answer context requires a message and an exact durable turn and answer.",
            )));
        }
    }
    commands::submission(id, command, headers)
}
