#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_batch_rule(snapshot, batched, result)))]
pub fn snapshot_uses_batch(snapshot: bool, batched: bool) -> bool {
    snapshot && batched
}

// Rule — Read the approval only for a visible notice, using the same Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_notice_target_rule(visible, sandbox, result)))]
pub fn renewal_notice_target<S>(visible: bool, sandbox: S) -> Option<S> {
    if visible {
        Some(sandbox)
    } else {
        None
    }
}

// Rule — A hidden notice has no Agent. A visible notice keeps the approval read's exact Agent or refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_notice_result_rule(read, result)))]
pub fn renewal_notice_result<A, E>(
    read: Option<Result<Option<A>, E>>,
) -> Result<(bool, Option<A>), E> {
    match read {
        None => Ok((false, None)),
        Some(Ok(agent)) => Ok((true, agent)),
        Some(Err(error)) => Err(error),
    }
}
