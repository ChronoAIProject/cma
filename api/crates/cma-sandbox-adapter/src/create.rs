#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("create_spec.rs");

/// Pool reconciliation and journaled allocation recognize different HTTP refusals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreatePolicy {
    Pool,
    Allocation,
}

/// Evidence from one provider Create POST.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateEvidence<'a> {
    Applied,
    Status { code: u16, reason: &'a str },
    FailedConnect,
    FailedBeforeDispatch,
    OtherFailure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateDisposition {
    Applied,
    Refused,
    NotSent,
    Unanswered,
}

/// A failed connection or pre-dispatch failure proves no send. Once sending may
/// have begun, only an applied result or a definitive API refusal settles it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures create_disposition_rule(policy, evidence, result),
))]
pub fn create_disposition(policy: CreatePolicy, evidence: CreateEvidence<'_>) -> CreateDisposition {
    match evidence {
        CreateEvidence::Applied => CreateDisposition::Applied,
        CreateEvidence::FailedConnect | CreateEvidence::FailedBeforeDispatch => {
            CreateDisposition::NotSent
        }
        CreateEvidence::OtherFailure => CreateDisposition::Unanswered,
        CreateEvidence::Status { code, reason } => {
            let refusal = match policy {
                CreatePolicy::Pool => 400 <= code && code < 500 && code != 408,
                CreatePolicy::Allocation => match code {
                    400 => reason == "BadRequest",
                    401 => reason == "Unauthorized",
                    403 => reason == "Forbidden",
                    404 => reason == "NotFound",
                    405 => reason == "MethodNotAllowed",
                    409 => reason == "AlreadyExists",
                    422 => reason == "Invalid",
                    429 => reason == "TooManyRequests",
                    _ => false,
                },
            };
            if refusal {
                CreateDisposition::Refused
            } else {
                CreateDisposition::Unanswered
            }
        }
    }
}

/// The journal action under the current allocation send right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AllocationCreateAction {
    Repeat { next_attempt: u8 },
    Settle,
    Keep,
}

/// Only a proved no-send result with a remaining attempt can repeat the POST.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures allocation_create_action_rule(disposition, attempt, limit, result),
))]
pub fn allocation_create_action(
    disposition: CreateDisposition,
    attempt: u8,
    limit: u8,
) -> AllocationCreateAction {
    match disposition {
        CreateDisposition::NotSent if attempt > 0 && attempt < limit => {
            AllocationCreateAction::Repeat {
                next_attempt: attempt + 1,
            }
        }
        CreateDisposition::Unanswered => AllocationCreateAction::Keep,
        _ => AllocationCreateAction::Settle,
    }
}
