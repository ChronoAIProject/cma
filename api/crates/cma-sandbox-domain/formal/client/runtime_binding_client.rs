use cma_sandbox_domain::runtime_binding::runtime_generation_successor_allowed;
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

pub fn check_runtime_generation_successor(current: &RuntimeBinding, candidate: &RuntimeBinding) {
    let checked = runtime_generation_successor_allowed(Some(current), Some(candidate), 2, 3);
    assert(checked && current.runtime_id@ == candidate.runtime_id@ && current.boot_id is Some ==> candidate.boot_id is Some && current.boot_id->0@ == candidate.boot_id->0@); // checks runtime_generation_successor_rule with runtime_binding_client::check_runtime_generation_successor in runtime_generation_policy::generation_successor_retains_only_the_same_runtime_custody
    assert(checked && current.runtime_id@ != candidate.runtime_id@
        ==> candidate.provision_generation is Some && candidate.provision_generation->0 >= 2);
    let stored = RuntimeBinding {
        boot_id: Some("boot".to_owned()), runtime_id: "provider".to_owned(),
        runtime_version: "image".to_owned(), provision_generation: Some(3),
        bound_at: "at".to_owned(),
    };
    let missing_boot = RuntimeBinding {
        boot_id: None, runtime_id: "provider".to_owned(),
        runtime_version: "image".to_owned(), provision_generation: Some(3),
        bound_at: "at".to_owned(),
    };
    let replay = runtime_generation_successor_allowed(Some(&stored), Some(&stored), 3, 3);
    let missing = runtime_generation_successor_allowed(Some(&stored), Some(&missing_boot), 3, 3);
    let regressed = runtime_generation_successor_allowed(Some(&stored), None, 3, 2);
    assert(replay && !missing && !regressed);
}

pub fn check_runtime_boot_id(binding: &RuntimeBinding) {
    let valid = binding.valid_boot_id();
    assert(valid && binding.boot_id is Some ==> binding.provision_generation is Some); // checks runtime_boot_id_shape_rule with runtime_binding_client::check_runtime_boot_id in runtime_binding::retained_boot_id_requires_exact_lower_hex_and_a_generation
    let absent = RuntimeBinding {
        boot_id: None, runtime_id: "runtime".to_owned(), runtime_version: "image".to_owned(),
        provision_generation: None, bound_at: "at".to_owned(),
    };
    let missing_generation = RuntimeBinding {
        boot_id: Some("abcdef0123456789abcdef0123456789".to_owned()), runtime_id: "runtime".to_owned(),
        runtime_version: "image".to_owned(), provision_generation: None, bound_at: "at".to_owned(),
    };
    let legacy = absent.valid_boot_id();
    let invalid = missing_generation.valid_boot_id();
    assert(legacy && !invalid);
}

} // verus!
