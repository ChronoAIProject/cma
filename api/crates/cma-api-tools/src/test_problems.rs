//! Synthetic renderer used by the independent tools route tests.
use super::ProblemRenderer;
use axum::{
    http::{header, HeaderValue, StatusCode},
    response::IntoResponse,
    Json,
};

pub const PROBLEMS: ProblemRenderer = ProblemRenderer {
    document: |status, slug, detail, code| {
        serde_json::json!({
            "type": format!("https://spec.chrono-ai.fun/cma/1.0/problems/{slug}"),
            "title": slug.replace('-', " "),
            "status": status.as_u16(),
            "detail": detail,
            "code": code,
        })
    },
    response: |status: StatusCode, body| {
        let mut response = (status, Json(body)).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        response
    },
};
