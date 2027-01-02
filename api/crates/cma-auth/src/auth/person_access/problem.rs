//! Actionable refusals for the person or the program making the call.
use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

use crate::person_access::{AfterFetch, Operation};

// formal: no decision — Project the proved disposition as a problem with ordered recovery instructions.
pub(super) fn consent(operation: Operation, action: AfterFetch, link: Option<String>) -> Response {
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
