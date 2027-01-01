verus! {
pub open spec fn model_route_is_managed(same_origin: bool, path: &str) -> bool {
    same_origin && (path@ == "/api/v1/proxy/s/chrono-llm"@ || path@ == "/api/v1/proxy/s/chrono-llm-public"@)
}
pub open spec fn list_contains(reaches: Seq<String>, target: Seq<char>) -> bool {
    exists|i:int| 0 <= i < reaches.len() && (#[trigger] reaches[i])@ == target
}
pub open spec fn model_route_rule(same_origin: bool, path: &str, reaches: Seq<String>, route: ModelRoute) -> bool {
    let managed = model_route_is_managed(same_origin,path);
    let public = list_contains(reaches, "chrono-llm-public"@);
    let private = list_contains(reaches, "chrono-llm"@);
    &&& (route == ModelRoute::Public <==> managed && public)
    &&& (route == ModelRoute::Private <==> managed && !public && private)
    &&& (route == ModelRoute::Keep <==> !managed || (!public && !private))
}

pub open spec fn environment_reserved(already_present: bool, name: Seq<u8>) -> bool {
    already_present || b"CHRONO_"@.is_prefix_of(name) || b"NYXID_"@.is_prefix_of(name)
}
pub open spec fn environment_name_valid(name: Seq<u8>) -> bool {
    name.len() > 0 && forall|i:int| 0 <= i < name.len() ==> (#[trigger] name[i]) != 61u8 && name[i] != 0u8
}
pub open spec fn environment_value_valid(value: Seq<u8>) -> bool {
    forall|i:int| 0 <= i < value.len() ==> (#[trigger] value[i]) != 0u8
}
pub open spec fn environment_entry_rule(already_present: bool, name: Seq<u8>, value: Seq<u8>, result: EnvironmentEntry) -> bool {
    let reserved = environment_reserved(already_present,name);
    let valid = environment_name_valid(name) && environment_value_valid(value);
    &&& (result == EnvironmentEntry::Reserved <==> reserved)
    &&& (result == EnvironmentEntry::Invalid <==> !reserved && !valid)
    &&& (result == EnvironmentEntry::Allowed <==> !reserved && valid)
}

pub open spec fn deployment_image_plan_rule(
    requested: Option<&str>, default: &str, image_validated: bool, generation: u64, plan: DeploymentImagePlan<'_>,
) -> bool {
    plan == if requested is Some && !image_validated {
        DeploymentImagePlan::Validate(requested->0)
    } else if generation == 0 {
        DeploymentImagePlan::RejectGeneration
    } else {
        DeploymentImagePlan::Use(if requested is Some { requested->0 } else { default })
    }
}

pub open spec fn deployment_environment_rule(values: DeploymentEnvironment<'_>, result: [(&'static str, &str); 12]) -> bool {
    &&& result@[0] == ("HOME", values.home)
    &&& result@[1] == ("TERM", "xterm-256color")
    &&& result@[2] == ("CHRONO_RUNTIME_CONTRACT", values.contract)
    &&& result@[3] == ("CHRONO_RUNTIME_HOME", values.home)
    &&& result@[4] == ("CHRONO_SANDBOX_ID", values.sandbox)
    &&& result@[5] == ("CHRONO_RUNTIME_GENERATION", values.generation)
    &&& result@[6] == ("CHRONO_SANDBOX_REACHES", values.reaches)
    &&& result@[7] == ("CHRONO_UPSTREAM_BASE_URL", values.upstream)
    &&& result@[8] == ("CHRONO_UPSTREAM_BIND", values.upstream_bind)
    &&& result@[9] == ("CHRONO_UPSTREAM_WIRE_API", values.wire_api)
    &&& result@[10] == ("CHRONO_PLATFORM_BASE_URL", values.platform)
    &&& result@[11] == ("CHRONO_PLATFORM_PROXY_BIND", values.platform_bind)
}

pub open spec fn deployment_managed_upstream_rule(own_credential: bool, result: bool) -> bool {
    result <==> !own_credential
}

pub open spec fn deployment_timeout_rule(explicit: Option<u64>, default: Option<u64>, result: Option<u64>) -> bool {
    result == if explicit is Some { explicit } else { default }
}
}
