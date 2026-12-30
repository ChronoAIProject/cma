use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use vstd::prelude::*;

verus! {

pub fn check_runtime_environment(retained: &RuntimeBinding, current: &RuntimeBinding) {
    let matches = retained.same_environment(current);
    let ghost expected = retained.runtime_id@ == current.runtime_id@
        && retained.runtime_version@ == current.runtime_version@
        && retained.provision_generation == current.provision_generation;
    assert(matches == expected); // checks runtime_environment_rule with runtime_binding_client::check_runtime_environment in runtime_binding::runtime_environment_uses_exact_handle_version_and_generation
}

} // verus!
