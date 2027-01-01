//! Classify the original runtime canary admission results.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_canary_admission_rules_spec.rs");

// Rule — The existing canary write failure selects its original public disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_write_refusal_rule(failure, result)))]
pub fn runtime_canary_write_refusal(failure: RuntimeCanaryWriteFailure) -> RuntimeCanaryRefusal {
    use RuntimeCanaryRefusal as Refusal;
    use RuntimeCanaryWriteFailure as Failure;
    match failure {
        Failure::Closed => Refusal::Closed,
        Failure::Refused => Refusal::Conflict,
        Failure::OwnerUnavailable => Refusal::Forbidden,
        Failure::Store | Failure::Driver | Failure::Unresolved => Refusal::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryWriteFailure {
    Closed,
    Refused,
    OwnerUnavailable,
    Store,
    Driver,
    Unresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryRefusal {
    Closed,
    Conflict,
    Forbidden,
    Unavailable,
}
