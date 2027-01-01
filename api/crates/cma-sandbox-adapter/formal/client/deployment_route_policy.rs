use cma_sandbox_adapter::deployment_route_policy::*;
use vstd::prelude::*;

verus! {
pub fn check_model_route(reaches: &[String])
    requires list_contains(reaches@, "chrono-llm-public"@), list_contains(reaches@, "chrono-llm"@),
{
    let managed = model_route(true, "/api/v1/proxy/s/chrono-llm", reaches);
    let foreign = model_route(false, "/api/v1/proxy/s/chrono-llm", reaches);
    assert(managed == ModelRoute::Public && foreign == ModelRoute::Keep); // checks model_route_rule with check_model_route in deployment_route_policy::managed_origin_and_reserved_environment_use_exact_inputs
}

pub fn check_environment_entry(name: &[u8], value: &[u8])
    requires name@.len() == 0,
{
    let reserved = environment_entry(true, name, value);
    let malformed = environment_entry(false, name, value);
    assert(reserved == EnvironmentEntry::Reserved && malformed == EnvironmentEntry::Invalid); // checks environment_entry_rule with check_environment_entry in deployment_route_policy::managed_origin_and_reserved_environment_use_exact_inputs
}

pub fn check_deployment_image_plan() {
    use DeploymentImagePlan::*;
    let validate = deployment_image_plan(Some("override"), "default", false, 0);
    let zero = deployment_image_plan(Some("override"), "default", true, 0);
    let chosen = deployment_image_plan(Some("override"), "default", true, 7);
    let default = deployment_image_plan(None, "default", false, 7);
    assert(validate == Validate("override") && zero == RejectGeneration && chosen == Use("override") && default == Use("default")); // checks deployment_image_plan_rule with check_deployment_image_plan in deployment_route_policy::deployment_rendering_preserves_exact_fields_and_precedence
}

pub fn check_deployment_environment(home: &str, upstream: &str, platform: &str) {
    let values = DeploymentEnvironment {
        home, contract: "4", sandbox: "sandbox", generation: "7", reaches: "a,b",
        upstream, upstream_bind: "up-bind", wire_api: "wire", platform, platform_bind: "platform-bind",
    };
    let fields = deployment_environment(values);
    let ghost exact = fields@[0].1 == home && fields@[3].1 == home
        && fields@[7].1 == upstream && fields@[10].1 == platform;
    assert(exact); // checks deployment_environment_rule with check_deployment_environment in deployment_route_policy::deployment_rendering_preserves_exact_fields_and_precedence
}

pub fn check_deployment_managed_upstream() {
    let managed = deployment_managed_upstream(false);
    let owned = deployment_managed_upstream(true);
    assert(managed && !owned); // checks deployment_managed_upstream_rule with check_deployment_managed_upstream in deployment_route_policy::deployment_rendering_preserves_exact_fields_and_precedence
}

pub fn check_deployment_timeout() {
    let explicit = deployment_timeout(Some(0), Some(30));
    let default = deployment_timeout(None, Some(30));
    assert(explicit == Some(0) && default == Some(30)); // checks deployment_timeout_rule with check_deployment_timeout in deployment_route_policy::deployment_rendering_preserves_exact_fields_and_precedence
}

pub fn check_deployment_transfer_directory(root: &str) {
    let present = deployment_transfer_directory(true, root);
    let absent = deployment_transfer_directory(false, root);
    assert(present == Some(root) && absent is None); // checks deployment_home_directory_rule with check_deployment_transfer_directory in deployment_route_policy::deployment_rendering_preserves_exact_fields_and_precedence
}

pub fn check_deployment_metadata_fields(sandbox: &str, generation: &str, image: &str, contract: &str) {
    let observed = deployment_metadata_fields(sandbox, generation, image, contract);
    assert(observed@[0].1 == sandbox && observed@[1].1 == generation && observed@[2].1 == image && observed@[3].1 == contract); // checks deployment_metadata_fields_rule with check_deployment_metadata_fields in deployment_route_policy::deployment_rendering_preserves_exact_fields_and_precedence
}

pub fn check_deployment_overrides(name: &str, value: &str) {
    let rows = [(name, value)];
    let present = |_: &str| -> (accepted: bool) ensures accepted { true };
    let result = deployment_overrides(&rows, present);
    assert(rows@[0].0 == name && rows@[0].1 == value);
    assert forall|answer: bool| #[trigger] present.ensures((name,), answer) implies answer by {};
    assert(!deployment_override_entry_rule(rows@[0], present, EnvironmentEntry::Allowed));
    assert(!deployment_override_entry_rule(rows@[0], present, EnvironmentEntry::Invalid));
    assert(result == Err(DeploymentOverrideRefusal::Reserved(0))); // checks deployment_overrides_rule with check_deployment_overrides in deployment_route_policy::deployment_rendering_preserves_exact_fields_and_precedence
}
}
