//! Plan the effects for one discovered retiring Sandbox.

use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retire_sandbox_rules_spec.rs");

/// The original parent and the current writer for this retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetireSandboxTarget<'a, Sandbox, Owner> {
    pub sandbox: &'a Sandbox,
    pub owner: &'a Owner,
    pub operation_id: &'a str,
    pub write_fence: u64,
}

/// The next effects for a row admitted by the retirement discovery query.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetireSandboxPlan<'a, Sandbox, Owner> {
    SealThenPublish(RetireSandboxTarget<'a, Sandbox, Owner>),
    Publish(RetireSandboxTarget<'a, Sandbox, Owner>),
}

// Rule — Use the discovered parent and current lease for publication, first sealing an operator admission that still needs its seal.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retire_sandbox_plan_result(sandbox, owner, lease, needs_operator_seal, &plan)))]
pub fn retire_sandbox_plan<'a, Sandbox, Owner>(
    sandbox: &'a Sandbox,
    owner: &'a Owner,
    lease: &'a ActiveOpLease,
    needs_operator_seal: bool,
) -> RetireSandboxPlan<'a, Sandbox, Owner> {
    let custody = lease.observe();
    let target = RetireSandboxTarget {
        sandbox,
        owner,
        operation_id: custody.id,
        write_fence: custody.fence,
    };
    if needs_operator_seal {
        RetireSandboxPlan::SealThenPublish(target)
    } else {
        RetireSandboxPlan::Publish(target)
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
