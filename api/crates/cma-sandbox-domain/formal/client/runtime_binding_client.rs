use cma_sandbox_domain::runtime_binding::{same_runtime_binding, RuntimeBinding};
use vstd::prelude::*;

verus! {

pub fn check_runtime_environment(retained: &RuntimeBinding, current: &RuntimeBinding) {
    let matches = retained.same_environment(current);
    let ghost expected = retained.runtime_id@ == current.runtime_id@
        && retained.runtime_version@ == current.runtime_version@
        && retained.provision_generation == current.provision_generation;
    assert(matches == expected); // checks runtime_environment_rule with runtime_binding_client::check_runtime_environment in runtime_binding::runtime_environment_uses_exact_handle_version_and_generation
}

pub fn check_exact_runtime_binding(left: &RuntimeBinding, right: &RuntimeBinding) {
    let equal = same_runtime_binding(left, right);
    assert(equal ==> left.bound_at@ == right.bound_at@); // checks exact_runtime_binding_rule with runtime_binding_client::check_exact_runtime_binding in runtime_binding::retained_runtime_equality_includes_boot_and_binding_time
    assert(equal ==> (left.boot_id is None) == (right.boot_id is None));
    let original = RuntimeBinding {
        boot_id: None, runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(),
        provision_generation: Some(5), bound_at: "old".to_owned(),
    };
    let changed = RuntimeBinding {
        boot_id: None, runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(),
        provision_generation: Some(5), bound_at: "new".to_owned(),
    };
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let replay = same_runtime_binding(&original, &original);
    let follows = same_runtime_binding(&original, &changed);
    assert(replay && !follows);
}

} // verus!
