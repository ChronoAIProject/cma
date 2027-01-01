use cma_sandbox_adapter::deployment_route_policy::*;
use vstd::prelude::*;

verus! {

#[verifier::prophetic]
/// The same inputs have one answer.
proof fn deployment_overrides_has_one_answer<Call1: Fn(&str) -> bool>(
    entries: &[(&str, &str)], already_present: Call1, one: Result<(), DeploymentOverrideRefusal>, other: Result<(), DeploymentOverrideRefusal>,
)
    requires
        deployment_override_lookup_defined(entries@, already_present),
        deployment_overrides_rule(entries@, already_present, one),
        deployment_overrides_rule(entries@, already_present, other),
    ensures
        one == other,
{
}

}
