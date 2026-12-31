use cma_runtime::home_binding::{initial_binding_matches, plan_home_binding, HomeBindingIdentity};
use cma_runtime::home_binding::{HomeBindingObservation as Observation, HomeBindingStep as Step};
use vstd::prelude::*;

verus! {

pub fn check_home_binding_plan(binding: Option<u64>, initialized: bool) {
    let missing = plan_home_binding::<u64>(Observation::Binding(None));
    let reuse = plan_home_binding(Observation::Binding(Some(17u64)));
    let installed = plan_home_binding::<u64>(Observation::Installation { present: true });
    let blank = plan_home_binding::<u64>(Observation::Directory { uninitialized: true });
    assert(missing is InspectInstallation && reuse == Step::Reuse(17u64) && installed is Refuse && blank is Create); // checks home_binding_step_rule as home-binding-step with home_binding_client::check_home_binding_plan in home_binding_plan_contract
    let unbound = plan_home_binding::<u64>(Observation::Configuration { bound: false });
    let bound = plan_home_binding::<u64>(Observation::Configuration { bound: true });
    let no_install = plan_home_binding::<u64>(Observation::Installation { present: false });
    let dir = plan_home_binding::<u64>(Observation::Directory { uninitialized: !initialized });
    assert(unbound is Unbound && bound is ReadBinding && no_install is InspectDirectory);
    assert(dir is Create <==> !initialized);
    let row = plan_home_binding(Observation::Binding(binding));
    assert(binding matches Some(value) ==> row == Step::Reuse(value));
}

pub fn check_initial_binding_identity(expected: HomeBindingIdentity<'_>) {
    let missing = initial_binding_matches(None, expected);
    let current = initial_binding_matches(Some((expected, false)), expected);
    let restored = initial_binding_matches(Some((expected, true)), expected);
    assert(!missing && current && !restored); // checks initial_binding_matches_rule as initial-binding-matches with home_binding_client::check_initial_binding_identity in initial_binding_identity_contract
    let matching = (2u8, "sandbox", "home", 1u64);
    let advanced = initial_binding_matches(Some(((2, "sandbox", "home", 2), false)), matching);
    assert(!advanced);
}

}
