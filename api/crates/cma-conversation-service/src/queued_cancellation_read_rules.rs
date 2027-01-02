use cma_types::resource_access::ResourceActor;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("queued_cancellation_read_rules_spec.rs");

// Rule — The original caller must have current principal authority and an ordinary human or API subject.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures queued_cancellation_caller_rule(principal_valid, actor, allowed)))]
pub fn queued_cancellation_caller(principal_valid: bool, actor: &ResourceActor) -> bool {
    principal_valid && actor.ordinary_subject().is_some()
}
