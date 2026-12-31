//! Credit decisions for command retry, lifecycle, canary and Launch admission.

use cma_core_store::credit_standing::CreditAdmission;
use layer2_core::sandbox::AgentOperationKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credit_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LifecycleCreditPayer<P, O> {
    Parent(P),
    Owner(O),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum NewCreditRefusal {
    Restricted,
    Unavailable,
}

/// Rule — Interrupts and known command receipts skip parent credit preflight.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures command_credit_preflight_rule(kind, receipt, read)
))]
pub fn command_credit_preflight<D, E>(
    kind: AgentOperationKind,
    receipt: Option<Result<Option<D>, E>>,
) -> bool {
    match kind {
        AgentOperationKind::Interrupt => false,
        _ => match receipt {
            Some(Ok(Some(_))) => false,
            _ => true,
        },
    }
}

/// Rule — An actual parent selects its own credit check. Only parent absence uses the owner.
#[cfg_attr(verus_keep_ghost, verus_spec(payer =>
    ensures lifecycle_credit_payer_rule(parent, owner, payer)
))]
pub fn lifecycle_credit_payer<P, O>(parent: Option<P>, owner: O) -> LifecycleCreditPayer<P, O> {
    match parent {
        Some(parent) => LifecycleCreditPayer::Parent(parent),
        None => LifecycleCreditPayer::Owner(owner),
    }
}

/// Rule — A session with no credit port bypasses admission. An installed port keeps the exact payer route.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures lifecycle_credit_session_rule(port, parent, owner, read)
))]
pub fn lifecycle_credit_session<S, P, O>(
    port: Option<S>,
    parent: Option<P>,
    owner: O,
) -> Option<(S, LifecycleCreditPayer<P, O>)> {
    match port {
        Some(port) => Some((port, lifecycle_credit_payer(parent, owner))),
        None => None,
    }
}

/// Rule — An existing-parent session requires its exact row and propagates a driver failure.
#[cfg_attr(verus_keep_ghost, verus_spec(row =>
    ensures lifecycle_credit_parent_row_rule(read, row)
))]
pub fn lifecycle_credit_parent_row<D, E>(read: Result<Option<D>, E>) -> Result<Result<D, ()>, E> {
    match read {
        Ok(Some(row)) => Ok(Ok(row)),
        Ok(None) => Ok(Err(())),
        Err(error) => Err(error),
    }
}

/// Rule — A canary preflight needs fresh material and no known redemption.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures canary_credit_preflight_rule(fresh, redemption, read)
))]
pub fn canary_credit_preflight<F, D, E>(
    fresh: Option<F>,
    redemption: Option<Result<Option<D>, E>>,
) -> bool {
    match fresh {
        None => false,
        Some(_) => match redemption {
            Some(Ok(Some(_))) => false,
            _ => true,
        },
    }
}

/// Rule — Disabled or allowed credit permits admission. Restricted, unavailable and driver failure remain distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures new_credit_verdict_rule(observed, result)
))]
pub fn new_credit_verdict<E>(
    observed: Option<Result<CreditAdmission, E>>,
) -> Result<Result<(), NewCreditRefusal>, E> {
    match observed {
        None | Some(Ok(CreditAdmission::Allowed)) => Ok(Ok(())),
        Some(Ok(CreditAdmission::Restricted)) => Ok(Err(NewCreditRefusal::Restricted)),
        Some(Ok(CreditAdmission::Unavailable)) => Ok(Err(NewCreditRefusal::Unavailable)),
        Some(Err(error)) => Err(error),
    }
}
