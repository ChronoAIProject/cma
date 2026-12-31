//! Keep credit dispatch attached to its stored owner and its actual runtime outcome.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — When the operation requires funding, the original funded message must be present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funded_input_available_rule(required, funding, result)))]
pub fn funded_input_available<M>(required: bool, funding: Option<M>) -> bool {
    !required || funding.is_some()
}

// Rule — A funding action reads only the parent that records the same owner as the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funded_parent_rule(agent_owner, parent_owner, result)))]
pub fn funded_parent(agent_owner: &str, parent_owner: &str) -> bool {
    agent_owner == parent_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum FundingEvidence<E> {
    Finished,
    NotStarted,
    ReadbackFailed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum FundingOutcome<'a, E> {
    Confirm,
    RefuseBeforeWrite(&'a str),
    Reconcile(E),
    Ambiguous,
}

// Rule — A finished effect confirms the write. A known non-entry preserves the supplied detail. A failed first attempt requests readback exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_outcome_rule(evidence, readback_detail, result)))]
pub fn funding_outcome<E>(evidence: FundingEvidence<E>, readback_detail: Option<&str>) -> FundingOutcome<'_, E> {
    match evidence {
        FundingEvidence::Finished => FundingOutcome::Confirm,
        FundingEvidence::NotStarted => FundingOutcome::RefuseBeforeWrite(
            readback_detail.unwrap_or("the model gateway did not admit the funded request"),
        ),
        FundingEvidence::ReadbackFailed(error) => match readback_detail {
            None => FundingOutcome::Reconcile(error),
            Some(_) => FundingOutcome::Ambiguous,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FundingCheck<'a, F, M> {
    Skip,
    Unsupported,
    Check { funding: &'a F, message: &'a M },
}

// Rule — A present admitted message must use the original configured funding port.
// Only an optional request with no admitted message may skip the check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_check_rule(required, funding, message, result)))]
pub fn funding_check<'a, F, M>(
    required: bool,
    funding: Option<&'a F>,
    message: Option<&'a M>,
) -> FundingCheck<'a, F, M> {
    match (funding, message) {
        (Some(funding), Some(message)) => FundingCheck::Check { funding, message },
        (_, None) if !required => FundingCheck::Skip,
        _ => FundingCheck::Unsupported,
    }
}
