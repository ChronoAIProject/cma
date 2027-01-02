//! Actionable refusals for the person or the program making the call.
use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::collections::BTreeSet;

use crate::{
    auth::middleware,
    consent_guidance::{consent_instructions, Guidance, Instruction},
    person_access::{AfterFetch, Operation},
};

// formal: core — Project who performs the work and which services to display. | consent_guidance::consent_instructions
pub(super) fn consent(
    operation: Operation,
    action: AfterFetch,
    link: Option<String>,
    slugs: &BTreeSet<String>,
) -> Response {
    use Instruction::*;
    let instructions = consent_instructions(
        Guidance::Initial { operation, action },
        link.is_some(),
        !slugs.is_empty(),
    );
    let (status, code, title, detail, steps) = match instructions.action {
        AgreeAndCreate | Create | AgreeAndSend | Send => (
            StatusCode::FORBIDDEN,
            "person_required",
            "A personal NyxID sign-in is required",
            match instructions.action {
                AgreeAndCreate => "This key cannot start the access by itself. Ask the person: 1. Open the link in `consent_url` and agree in NyxID. 2. Create the Agent themselves: make this call with their own NyxID sign-in, for example with `nyxid proxy request`, or press \"Create\" in a NyxID workspace. That creates the Agent, so do not repeat this call with the key. After that this key works for your next calls.",
                Create => "This key cannot start the access by itself. Ask the person to create the Agent themselves: make this call with their own NyxID sign-in, for example with `nyxid proxy request`, or press \"Create\" in a NyxID workspace. That creates the Agent, so do not repeat this call with the key. After that this key works for your next calls.",
                AgreeAndSend => "This key cannot start the access by itself. Ask the person: 1. Open the link in `consent_url` and agree in NyxID. 2. Send this message themselves, once and to the same Agent, with their own NyxID sign-in, for example with `nyxid proxy request`. That sends the message, so do not repeat this call with the key. After that this key works for your next calls.",
                Send => "This key cannot start the access by itself. Ask the person to send this message themselves, once and to the same Agent, with their own NyxID sign-in, for example with `nyxid proxy request`. That sends the message, so do not repeat this call with the key. After that this key works for your next calls.",
                _ => return middleware::identity_failure(),
            },
            match instructions.action {
                AgreeAndCreate | AgreeAndSend => vec!["agree_in_nyxid", "person_makes_this_call"],
                _ => vec!["person_makes_this_call"],
            },
        ),
        AgreeAndRepeat | ReviewAndRepeat => (
            StatusCode::CONFLICT,
            "consent_required",
            "NyxID consent is required",
            match instructions.action {
                ReviewAndRepeat => "Review these services in NyxID, agree and make this call again.",
                _ => "Open the link, agree, and make this call again.",
            },
            vec!["agree_in_nyxid", "repeat_this_call"],
        ),
        _ => return middleware::identity_failure(),
    };
    let mut body = json!({
        "type": format!("https://spec.chrono-ai.fun/cma/1.0/problems/{}", code.replace('_', "-")),
        "status": status.as_u16(),
        "code": code,
        "title": title,
        "detail": detail,
        "retryable": false,
        "next_steps": steps,
    });
    if instructions.list_names {
        body["services"] = json!(slugs);
    }
    render(status, body, link)
}

// formal: core — Project the manual or linked instructions for a restricted grant. | consent_guidance::consent_instructions
pub(super) fn services(slugs: &BTreeSet<String>, link: Option<String>) -> Response {
    let names = slugs.iter().cloned().collect::<Vec<_>>().join(", ");
    let instruction = match consent_instructions(
        Guidance::Restricted,
        link.is_some(),
        !slugs.is_empty(),
    )
    .action
    {
        Instruction::TickLink => "Open the link, tick them",
        Instruction::TickManually => "Tick them in NyxID",
        _ => return middleware::identity_failure(),
    };
    let body = json!({
        "type":"https://spec.chrono-ai.fun/cma/1.0/problems/service-not-allowed",
        "status":409,
        "title":"Service access required",
        "code":"service_not_allowed",
        "services":slugs,
        "detail":format!("You have not allowed CMA to use these services: {names}. {instruction} and make this call again, or make the call without them."),
        "next_steps":["allow_these_services","repeat_this_call"],
        "retryable":false
    });
    render(StatusCode::CONFLICT, body, link)
}

// formal: no decision — Format the private problem response with its optional validated link.
fn render(status: StatusCode, mut body: serde_json::Value, link: Option<String>) -> Response {
    if let Some(url) = link {
        body["consent_url"] = json!(url);
    }
    (
        status,
        [
            (header::CONTENT_TYPE, "application/problem+json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Json(body),
    )
        .into_response()
}
