//! Decisions for a renewed ordinary-work lease.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_lease_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORK_LEASE_SECONDS: u64 = 15;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORK_RENEW_SECONDS: u64 = 3;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const NANOS_PER_SECOND: u128 = 1_000_000_000;

/// Resolve a timed parent or renewal read using the caller's exact refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(resolved =>
    ensures work_lease_read_rule(observed, timed_out, missing, resolved),
))]
pub fn resolve_work_lease_read<T, E>(
    observed: Option<Result<Option<T>, E>>,
    timed_out: E,
    missing: E,
) -> Result<T, E> {
    match observed {
        None => Err(timed_out),
        Some(Err(error)) => Err(error),
        Some(Ok(None)) => Err(missing),
        Some(Ok(Some(value))) => Ok(value),
    }
}

/// Keep an acquired guard and use the caller's authority refusal for a poisoned lock.
#[cfg_attr(verus_keep_ghost, verus_spec(resolved =>
    ensures work_lease_lock_rule(observed, conflict, resolved),
))]
pub fn resolve_work_lease_lock<T, Poison, E>(
    observed: Result<T, Poison>,
    conflict: E,
) -> Result<T, E> {
    match observed {
        Ok(guard) => Ok(guard),
        Err(_) => Err(conflict),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkParentIdentity<'a> {
    pub sandbox_id: &'a str,
    pub owner: &'a str,
}

/// Only a claimed Workspace can bind its existing Sandbox and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(bound =>
    ensures work_parent_binding_rule(workspace_parent, observed, bound),
))]
pub fn work_parent_matches(
    workspace_parent: Option<WorkParentIdentity<'_>>,
    observed: WorkParentIdentity<'_>,
) -> bool {
    match workspace_parent {
        Some(parent) => parent.sandbox_id == observed.sandbox_id && parent.owner == observed.owner,
        None => false,
    }
}

/// A scope with a remaining lease is live until it closes.
#[cfg_attr(verus_keep_ghost, verus_spec(live =>
    ensures work_deadline_live_rule(closed, remaining_ns, live),
))]
pub fn work_deadline_is_live(closed: bool, remaining_ns: u128) -> bool {
    !closed && remaining_ns > 0
}

/// Qualify the grant against its original request-start deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures work_lease_grant_rule(granted_ns, remaining_ns, accepted),
))]
pub fn work_lease_grant_accepted(granted_ns: u128, remaining_ns: u128) -> bool {
    granted_ns <= WORK_LEASE_SECONDS as u128 * NANOS_PER_SECOND && remaining_ns > 0
}

/// Pick the request window only when it expires earlier than the current grant.
#[cfg_attr(verus_keep_ghost, verus_spec(request_window =>
    ensures work_renewal_cutoff_rule(current_remaining_ns, request_window),
))]
pub fn work_renewal_uses_request_window(current_remaining_ns: u128) -> bool {
    current_remaining_ns > WORK_RENEW_SECONDS as u128 * NANOS_PER_SECOND
}

/// Return the original chain after checking each authority exactly in order.
/// An absent scope is empty, and a refusal stops at the first checked entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires work_chain_checks_available(&input, check),
    ensures work_chain_result_rule(&input, check, result),
))]
pub fn validate_work_chain<T, E, Check: Fn(&Vec<T>, usize) -> Result<(), E>>(
    input: Option<Vec<T>>,
    check: Check,
) -> Result<Vec<T>, (usize, E)> {
    let Some(chain) = &input else {
        return Ok(Vec::new());
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= chain.len(),
            input is Some,
            (&input matches Some(stored) && chain == stored),
            work_chain_checks_available(&input, check),
            work_chain_live_prefix(chain, check, index as int),
        decreases chain.len() - index,
    ))]
    while index < chain.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |i: usize| i < chain@.len() implies #[trigger] check.requires((chain, i)) by {
                reveal(work_chain_checks_available);
            }
            assert(check.requires((chain, index)));
        }
        let observed = check(chain, index);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(check.ensures((chain, index), observed)); }
        match observed {
            Ok(_unit) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(observed == Ok(_unit));
                    assert(_unit == ());
                    assert(check.ensures((chain, index), Ok(())));
                }
            }
            Err(error) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(observed == Err(error));
                    assert(check.ensures((chain, index), Err(error)));
                }
                return Err((index, error));
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(check.ensures((chain, index), Ok(())));
            assert forall |i: usize| i <= index implies #[trigger] check.ensures((chain, i), Ok(()))
                by { if i < index { reveal(work_chain_live_prefix); } }
        }
        index += 1;
    }
    Ok(input.unwrap())
}
