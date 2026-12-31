#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("maintenance_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IssuerRefusal {
    ApprovalRequired,
    Unavailable,
    Security,
}

/// Only maintenance revocation treats an authorization refusal as a renewal approval request.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal =>
    ensures issuer_http_refusal_rule(status, maintenance_revoke, refusal)
))]
pub fn issuer_http_refusal(status: u16, maintenance_revoke: bool) -> IssuerRefusal {
    // See RFC 9110 §§15.5.2, 15.5.4 and 15.6 for 401, 403 and 5xx, and RFC 6585 §4 for 429.
    if maintenance_revoke && matches!(status, 401 | 403) {
        IssuerRefusal::ApprovalRequired
    } else if status == 429 || status >= 500 {
        IssuerRefusal::Unavailable
    } else {
        IssuerRefusal::Security
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PreparationOutcome<T, E> {
    Elapsed,
    DependencyUnavailable,
    Completed(Result<T, E>),
}

/// Collapse timeout and dependency unavailability while forwarding any other completed result.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures maintenance_preparation_result_rule(outcome, authority_unavailable, result)
))]
pub fn maintenance_preparation_result<T, E>(
    outcome: PreparationOutcome<T, E>,
    authority_unavailable: E,
) -> Result<T, E> {
    match outcome {
        PreparationOutcome::Elapsed | PreparationOutcome::DependencyUnavailable => {
            Err(authority_unavailable)
        }
        PreparationOutcome::Completed(result) => result,
    }
}
