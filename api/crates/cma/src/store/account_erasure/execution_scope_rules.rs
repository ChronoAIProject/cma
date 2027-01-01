//! Select the Account context for a stored execution row.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("execution_scope_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExecutionScopeCandidate<'a> {
    pub subject: &'a str,
    pub retained_sandbox: Option<&'a str>,
}

/// Prefer the first owner with the Sandbox, then the first exact actor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures erasure_execution_scope_rule(candidates@, owner, sandbox, actor, result),
))]
pub fn execution_scope_index(
    candidates: &[ExecutionScopeCandidate<'_>],
    owner: Option<&str>,
    sandbox: Option<&str>,
    actor: Option<&str>,
) -> Option<usize> {
    let mut first_actor = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= candidates.len(),
            forall |i: int| 0 <= i < index ==> !scope_owner_match(#[trigger] candidates@[i], owner, sandbox),
            scope_first_actor(candidates@, actor, index as int, first_actor),
        decreases candidates.len() - index,
    ))]
    while index < candidates.len() {
        let candidate = &candidates[index];
        let owner_with_sandbox = match (owner, sandbox, candidate.retained_sandbox) {
            (Some(owner), Some(sandbox), Some(retained)) => {
                owner == candidate.subject && sandbox == retained
            }
            _ => false,
        };
        if owner_with_sandbox {
            return Some(index);
        }
        if first_actor.is_none() {
            if let Some(actor) = actor {
                if actor == candidate.subject {
                    first_actor = Some(index);
                }
            }
        }
        index += 1;
    }
    first_actor
}
