//! Definitions that move to `cma-conversation-service`.

use super::*;

pub(in super::super) const CODE: &str = "response_review_required";

pub(in super::super) const MESSAGE: &str =
    "Needs review. Contact your CMA administrator about this response.";

pub(in super::super) fn conflict() -> Response {
    error::error(StatusCode::CONFLICT, CODE, MESSAGE, None)
}
