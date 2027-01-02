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

/// Rule — An installed credit service checks dispatch for every kind except Interrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures command_credit_dispatch_rule(kind, standing_installed, read)
))]
pub fn command_credit_dispatch(kind: AgentOperationKind, standing_installed: bool) -> bool {
    standing_installed && !matches!(kind, AgentOperationKind::Interrupt)
}

/// Rule — Check fresh reservations using the replacement kind when supplied and skip pending startup.
#[cfg_attr(verus_keep_ghost, verus_spec(read =>
    ensures command_credit_reservation_rule(requested, replacement, pending_startup, standing_installed, read)
))]
pub fn command_credit_reservation(
    requested: AgentOperationKind,
    replacement: Option<AgentOperationKind>,
    pending_startup: bool,
    standing_installed: bool,
) -> bool {
    let effective = match replacement {
        Some(kind) => kind,
        None => requested,
    };
    !pending_startup && command_credit_dispatch(effective, standing_installed)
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

/// What the first effect of a Restart still needs from its Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FirstEffectCredit<R> {
    /// No credit service is installed.
    Unasked,
    MissingParent,
    ForeignParent,
    /// Judge the owner of this Sandbox.
    Check(R),
}

/// Rule — With an installed credit service, a first effect needs the actual Sandbox, and the owner of the Agent has to own it.
#[cfg_attr(verus_keep_ghost, verus_spec(asked =>
    ensures first_effect_credit_rule(installed, parent, owner, asked)
))]
pub fn first_effect_credit<R>(
    installed: bool,
    parent: Option<(R, &str)>,
    owner: &str,
) -> FirstEffectCredit<R> {
    if !installed {
        return FirstEffectCredit::Unasked;
    }
    match parent {
        None => FirstEffectCredit::MissingParent,
        Some((parent, payer)) => {
            if payer == owner {
                FirstEffectCredit::Check(parent)
            } else {
                FirstEffectCredit::ForeignParent
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use AgentOperationKind::{AnswerApproval, Interrupt, SendMessage};

    #[test]
    fn command_credit_dispatch_only_exempts_interrupt_or_disabled_standing() {
        assert!(command_credit_dispatch(AnswerApproval, true));
        assert!(command_credit_dispatch(SendMessage, true));
        assert!(!command_credit_dispatch(Interrupt, true));
        assert!(!command_credit_dispatch(AnswerApproval, false));
    }

    #[test]
    fn command_credit_reservation_checks_the_replacement_before_exempting_interrupt() {
        assert!(command_credit_reservation(
            Interrupt,
            Some(SendMessage),
            false,
            true
        ));
        assert!(command_credit_reservation(AnswerApproval, None, false, true));
        assert!(!command_credit_reservation(Interrupt, None, false, true));
        assert!(!command_credit_reservation(SendMessage, None, true, true));
        assert!(!command_credit_reservation(SendMessage, None, false, false));
    }
}
