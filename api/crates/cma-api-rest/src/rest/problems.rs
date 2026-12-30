//! RFC 9457 projection of generic core and HTTP failures.

use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::CoreError;
use serde::Serialize;
use utoipa::ToSchema;

use super::PROBLEM_BASE;

pub(super) const SANDBOX_CREDENTIAL_SETUP_DETAIL: &str = "Sign in to CMA through /auth/login with this same account to authorize renewable Sandbox credentials. For keyed operations, retry this refused command with a new Idempotency-Key after sign-in succeeds.";

/// RFC 9457 problem details returned by REST refusals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ProblemDocument {
    #[serde(rename = "type")]
    pub problem_type: String,
    pub title: String,
    pub status: u16,
    pub detail: String,
    pub code: String,
}

pub fn problem_document(
    status: StatusCode,
    slug: &str,
    detail: &str,
    code: &str,
) -> serde_json::Value {
    serde_json::to_value(ProblemDocument {
        problem_type: format!("{PROBLEM_BASE}/{slug}"),
        title: slug.replace('-', " "),
        status: status.as_u16(),
        detail: detail.to_owned(),
        code: code.to_owned(),
    })
    .expect("a problem document contains only JSON values")
}

pub fn problem_response(status: StatusCode, body: serde_json::Value) -> Response {
    let mut response = (status, Json(body)).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/problem+json"),
    );
    response
}

pub use crate::HttpProblem;

pub(crate) fn http_problem_response(
    problem: HttpProblem,
    annotate: impl FnOnce(&mut serde_json::Value),
) -> Response {
    let (status, retry_after_seconds, slug, detail, code) = problem.metadata();
    let status = StatusCode::from_u16(status).expect("reviewed problem status");
    let mut body = problem_document(status, slug, detail, code);
    if let Some(retry_after_seconds) = retry_after_seconds {
        annotate(&mut body);
        let mut response = problem_response(status, body);
        response.headers_mut().insert(
            header::RETRY_AFTER,
            HeaderValue::from_str(&retry_after_seconds.to_string())
                .expect("a positive integer is a valid Retry-After value"),
        );
        response
    } else {
        problem_response(status, body)
    }
}

/// A generic core failure rendered as a problem document.
pub struct Problem(pub CoreError);

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let (status, slug) = match &self.0 {
            CoreError::AdmissionPaused => return super::admission_problem::paused(),
            CoreError::AdmissionCapacity(_) => {
                return problem_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    problem_document(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "runtime-unavailable",
                        "A required service is unavailable.",
                        "runtime_unavailable",
                    ),
                );
            }
            CoreError::AdmissionControlWritesUnavailable => {
                return super::admission_problem::writes_unavailable()
            }
            CoreError::AdmissionCeilingsWritesUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "admission-ceilings-writes-unavailable",
            ),
            CoreError::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            CoreError::InvalidRequest(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid-request"),
            CoreError::InvalidState(_) => (StatusCode::CONFLICT, "invalid-state"),
            CoreError::RuntimeUnavailable(_) => {
                (StatusCode::SERVICE_UNAVAILABLE, "runtime-unavailable")
            }
            CoreError::RuntimeRefused(_) => (StatusCode::SERVICE_UNAVAILABLE, "runtime-refused"),
            CoreError::ServiceNotGranted(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "service-not-granted")
            }
            CoreError::ServiceCatalogUnavailable(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "service-catalogue-unavailable",
            ),
            CoreError::SkillCatalogUnavailable(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "skill-catalogue-unavailable",
            ),
            CoreError::ModelBudgetWritesUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "model-budget-writes-unavailable",
            ),
            CoreError::InvalidPressurePolicy(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "invalid-pressure-policy")
            }
        };
        problem_response(
            status,
            problem_document(status, slug, &self.0.to_string(), self.0.code()),
        )
    }
}

/// Project transient capacity without exposing occupancy or deployment shape.
pub fn runtime_capacity(capacity: layer2_core::sandbox::RuntimeCapacityError) -> Response {
    runtime_capacity_annotated(capacity, |_| {})
}

pub fn runtime_capacity_annotated(
    capacity: layer2_core::sandbox::RuntimeCapacityError,
    annotate: impl FnOnce(&mut serde_json::Value),
) -> Response {
    let problem = match capacity {
        layer2_core::sandbox::RuntimeCapacityError::Stream => {
            HttpProblem::RuntimeStreamCapacityExhausted
        }
        layer2_core::sandbox::RuntimeCapacityError::Request => {
            HttpProblem::RuntimeRequestCapacityExhausted
        }
    };
    http_problem_response(problem, annotate)
}

#[cfg(test)]
#[path = "credential_prerequisite_problem_tests.rs"]
mod credential_prerequisite_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_http_problem_is_machine_readable() {
        for problem in [
            HttpProblem::RequestTooLarge,
            HttpProblem::RateLimited {
                retry_after_seconds: 3,
            },
            HttpProblem::BufferedReadCapacityExhausted,
            HttpProblem::NotFound,
            HttpProblem::MethodNotAllowed,
        ] {
            let response = problem.into_response();
            assert_eq!(
                response.headers().get(header::CONTENT_TYPE).unwrap(),
                "application/problem+json"
            );
        }
    }
}
