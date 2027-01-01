use cma::store::account_erasure::execution_scope_rules::{
    execution_scope_index, scope_actor_match, scope_owner_match,
    ExecutionScopeCandidate,
};
use vstd::prelude::*;

verus! {

fn later_owner_with_sandbox_precedes_earlier_actor() {
    let mut candidates = Vec::new();
    candidates.push(ExecutionScopeCandidate { subject: "actor", retained_sandbox: None });
    candidates.push(ExecutionScopeCandidate { subject: "owner", retained_sandbox: Some("target") });
    let ghost observed = candidates@;
    assert(observed.len() == 2);
    assert(exists |i: int| 0 <= i < observed.len()
        && scope_owner_match(#[trigger] observed[i], Some("owner"), Some("target"))) by {
        assert(scope_owner_match(observed[1], Some("owner"), Some("target")));
    }
    assert(!scope_owner_match(observed[0], Some("owner"), Some("target")));
    assert forall |i: int| 0 <= i < observed.len()
        implies !scope_owner_match(#[trigger] observed[i], Some("owner"), None) by {};
    assert forall |i: int| 0 <= i < observed.len()
        implies !scope_owner_match(#[trigger] observed[i], Some("owner"), Some("different")) by {};
    assert(scope_actor_match(observed[0], Some("actor")));
    assert forall |i: int| 0 <= i < observed.len()
        implies !scope_actor_match(#[trigger] observed[i], None) by {};
    let own = execution_scope_index(candidates.as_slice(), Some("owner"), Some("target"), Some("actor"));
    let fallback = execution_scope_index(candidates.as_slice(), Some("owner"), None, Some("actor"));
    let different = execution_scope_index(candidates.as_slice(), Some("owner"), Some("different"), Some("actor"));
    let absent = execution_scope_index(candidates.as_slice(), Some("owner"), None, None);
    assert(own == Some(1) && fallback == Some(0) && different == Some(0) && absent is None); // checks erasure_execution_scope_rule with later_owner_with_sandbox_precedes_earlier_actor in store::account_erasure::resource_execution::execution_prefers_owner_with_sandbox_and_falls_back_to_scalar_actor
}

}
