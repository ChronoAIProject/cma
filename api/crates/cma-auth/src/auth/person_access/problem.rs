//! Actionable refusals for the person or the program making the call.
use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use std::collections::BTreeSet;

use crate::person_access::{AfterFetch, Operation};

// formal: no decision — Project the proved disposition as a problem with ordered recovery instructions.
pub(super) fn consent(
    operation: Operation,
    action: AfterFetch,
    link: Option<String>,
    slugs: &BTreeSet<String>,
) -> Response {
    let (status, code, title, detail, steps) = match action {
        AfterFetch::NeedPerson => (
            StatusCode::FORBIDDEN,
            "person_required",
            "A personal NyxID sign-in is required",
            match (operation,link.is_some()) {
                (Operation::Create,true) => "This key cannot start the access by itself. Ask the person: 1. Open the link in `consent_url` and agree in NyxID. 2. Create the Agent themselves: make this call with their own NyxID sign-in, for example with `nyxid proxy request`, or press \"Create\" in a NyxID workspace. That creates the Agent, so do not repeat this call with the key. After that this key works for your next calls.",
                (Operation::Create,false) => "This key cannot start the access by itself. Ask the person to create the Agent themselves: make this call with their own NyxID sign-in, for example with `nyxid proxy request`, or press \"Create\" in a NyxID workspace. That creates the Agent, so do not repeat this call with the key. After that this key works for your next calls.",
                (_,true) => "This key cannot start the access by itself. Ask the person: 1. Open the link in `consent_url` and agree in NyxID. 2. Send this message themselves, once and to the same Agent, with their own NyxID sign-in, for example with `nyxid proxy request`. That sends the message, so do not repeat this call with the key. After that this key works for your next calls.",
                (_,false) => "This key cannot start the access by itself. Ask the person to send this message themselves, once and to the same Agent, with their own NyxID sign-in, for example with `nyxid proxy request`. That sends the message, so do not repeat this call with the key. After that this key works for your next calls.",
            },
            if link.is_some() { vec!["agree_in_nyxid", "person_makes_this_call"] } else { vec!["person_makes_this_call"] },
        ),
        _ => (
            StatusCode::CONFLICT,
            "consent_required",
            "NyxID consent is required",
            "Open the link, agree, and make this call again.",
            vec!["agree_in_nyxid", "repeat_this_call"],
        ),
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
    if link.is_none() && !slugs.is_empty() {
        body["services"] = json!(slugs);
        if action == AfterFetch::AskConsent {
            body["detail"] =
                json!("Review these services in NyxID, agree and make this call again.");
        }
    }
    render(status, body, link)
}

// formal: no decision — Project missing service names separately from initial app consent.
pub(super) fn services(slugs: &BTreeSet<String>, link: Option<String>) -> Response {
    let names = slugs.iter().cloned().collect::<Vec<_>>().join(", ");
    let instruction = if link.is_some() {
        "Open the link, tick them"
    } else {
        "Tick them in NyxID"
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
