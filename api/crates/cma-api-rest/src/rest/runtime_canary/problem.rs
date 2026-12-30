//! HTTP problem metadata shared by runtime canary and retained-runtime routes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("problem_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum CanaryRefusal {
    Forbidden,
    Invalid,
    Closed,
    Conflict,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl CanaryRefusal {
    /// Exact status, problem slug, public detail and machine-readable code.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canary_problem_rule(self, result)))]
    pub fn metadata(self) -> (u16, &'static str, &'static str, &'static str) {
        match self {
            Self::Forbidden => (
                403,
                "runtime-canary-forbidden",
                "Runtime canary authority is unavailable to this caller.",
                "runtime_canary_forbidden",
            ),
            Self::Invalid => (
                422,
                "runtime-canary-invalid",
                "The runtime canary request is invalid.",
                "runtime_canary_invalid",
            ),
            Self::Closed => (
                409,
                "runtime-canary-closed",
                "Fresh runtime canary admission is closed.",
                "runtime_canary_closed",
            ),
            Self::Conflict => (
                409,
                "runtime-canary-conflict",
                "The request differs from the current runtime canary authority.",
                "runtime_canary_conflict",
            ),
            Self::Unavailable => (
                503,
                "runtime-canary-unavailable",
                "Runtime canary persistence is unresolved. Retry this request with its original key.",
                "runtime_canary_unavailable",
            ),
        }
    }
}
