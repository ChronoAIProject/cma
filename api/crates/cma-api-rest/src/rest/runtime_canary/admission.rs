//! Admission for the operator runtime management routes.

use super::CanaryRefusal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

/// Authorize the operator before reporting a malformed body or releasing the parsed request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_operator_rule(may_configure, request, result)))]
pub fn plan_runtime_operator<T>(
    may_configure: bool,
    request: Option<T>,
) -> Result<T, CanaryRefusal> {
    match (may_configure, request) {
        (false, _) => Err(CanaryRefusal::Forbidden),
        (true, None) => Err(CanaryRefusal::Invalid),
        (true, Some(request)) => Ok(request),
    }
}
