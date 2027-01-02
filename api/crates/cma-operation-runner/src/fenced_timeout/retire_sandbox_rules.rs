//! Plan the effects of a discovered, durable Sandbox retirement.

use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retire_sandbox_rules_spec.rs");

/// The persisted identity to send to the retirement store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetireSandboxTarget<'a, Sandbox, Owner> {
    pub sandbox: &'a Sandbox,
    pub owner: &'a Owner,
    pub operation_id: &'a str,
    pub write_fence: u64,
}

/// Facts obtained before the first store call or after legacy seal recovery.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementObservation<'a, Sandbox, Owner, Error> {
    Discovered {
        sandbox: &'a Sandbox,
        owner: &'a Owner,
        lease: &'a ActiveOpLease,
        needs_operator_seal: bool,
    },
    SealReturned {
        target: RetireSandboxTarget<'a, Sandbox, Owner>,
        result: Result<(), Error>,
    },
}

/// Exactly one next action for the sweep's store adapter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementAction<'a, Sandbox, Owner, Error> {
    Seal(RetireSandboxTarget<'a, Sandbox, Owner>),
    Publish(RetireSandboxTarget<'a, Sandbox, Owner>),
    Refused(Error),
}

// Rule — Publish using the discovered lease even when its execution budget has elapsed. A legacy operator seal must first succeed on that same target.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retirement_sweep_result(observed, &action)))]
pub fn retirement_action<'a, Sandbox, Owner, Error>(
    observed: RetirementObservation<'a, Sandbox, Owner, Error>,
) -> RetirementAction<'a, Sandbox, Owner, Error> {
    match observed {
        RetirementObservation::Discovered {
            sandbox,
            owner,
            lease,
            needs_operator_seal,
        } => {
            let custody = lease.observe();
            let target = RetireSandboxTarget {
                sandbox,
                owner,
                operation_id: custody.id,
                write_fence: custody.fence,
            };
            if needs_operator_seal {
                RetirementAction::Seal(target)
            } else {
                RetirementAction::Publish(target)
            }
        }
        RetirementObservation::SealReturned { target, result } => match result {
            Ok(()) => RetirementAction::Publish(target),
            Err(error) => RetirementAction::Refused(error),
        },
    }
}

// Rule — Count only a retired parent and retain the first failure in discovery order.
#[cfg_attr(verus_keep_ghost, verus_spec(progress => ensures retirement_progress_result(first_error, publication, progress)))]
pub fn retirement_progress<E>(
    first_error: Option<E>,
    publication: Result<Option<String>, E>,
) -> (usize, Option<E>) {
    match (publication, first_error) {
        (Ok(Some(_)), first) => (1, first),
        (Err(error), None) => (0, Some(error)),
        (_, first) => (0, first),
    }
}
