//! Render the validated HTTP and operation-key refusals.

use crate::{HttpProblem, IdempotencyProblem};

impl axum::response::IntoResponse for HttpProblem {
    // formal: core — Render the metadata for the selected HTTP refusal. | http_problem::HttpProblem::metadata
    fn into_response(self) -> axum::response::Response {
        crate::rest::problems::http_problem_response(self, |_| {})
    }
}

impl axum::response::IntoResponse for IdempotencyProblem {
    // formal: core — Carry the exact refusal metadata into its problem document. | request_rules::IdempotencyProblem::metadata
    fn into_response(self) -> axum::response::Response {
        let (status, slug, code, detail) = self.metadata();
        let status = axum::http::StatusCode::from_u16(status).expect("reviewed problem status");
        let body = crate::rest::problem_document(status, slug, detail, code);
        crate::rest::problem_response(status, body)
    }
}
