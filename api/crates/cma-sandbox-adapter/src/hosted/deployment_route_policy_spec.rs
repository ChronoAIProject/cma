use vstd::string::StringSliceAdditionalSpecFns;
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

pub open spec fn deployment_home_directory_rule(has_home: bool, transfer_root: &str, result: Option<&str>) -> bool {
    result == if has_home { Some(transfer_root) } else { None }
}

pub open spec fn deployment_metadata_fields_rule(
    sandbox: &str, generation: &str, image_identity: &str, contract: &str, result: [(&'static str, &str); 4],
) -> bool {
    &&& result@[0] == ("cma/sandbox", sandbox)
    &&& result@[1] == ("cma/runtime-generation", generation)
    &&& result@[2] == ("cma/image-sha256", image_identity)
    &&& result@[3] == ("cma/runtime-contract", contract)
}

#[verifier::prophetic]
pub open spec fn deployment_override_lookup_defined<F: Fn(&str) -> bool>(entries: Seq<(&str, &str)>, already_present: F) -> bool {
    forall|i: int| 0 <= i < entries.len() ==> {
        let name = (#[trigger] entries[i]).0;
        already_present.requires((name,)) && !(already_present.ensures((name,), true) && already_present.ensures((name,), false))
    }
}

#[verifier::prophetic]
pub open spec fn deployment_override_entry_rule<F: Fn(&str) -> bool>(entry: (&str, &str), already_present: F, result: EnvironmentEntry) -> bool {
    exists|present: bool| already_present.ensures((entry.0,), present)
        && environment_entry_rule(present, entry.0.spec_bytes(), entry.1.spec_bytes(), result)
}

#[verifier::prophetic]
pub open spec fn deployment_overrides_rule<F: Fn(&str) -> bool>(entries: Seq<(&str, &str)>, already_present: F, result: Result<(), DeploymentOverrideRefusal>) -> bool {
    match result {
        Ok(()) => forall|i: int| 0 <= i < entries.len() ==> #[trigger] deployment_override_entry_rule(entries[i], already_present, EnvironmentEntry::Allowed),
        Err(refusal) => {
            let (index, reason) = match refusal {
                DeploymentOverrideRefusal::Reserved(index) => (index, EnvironmentEntry::Reserved),
                DeploymentOverrideRefusal::Invalid(index) => (index, EnvironmentEntry::Invalid),
            };
            &&& index < entries.len()
            &&& deployment_override_entry_rule(entries[index as int], already_present, reason)
            &&& forall|i: int| 0 <= i < index ==> #[trigger] deployment_override_entry_rule(entries[i], already_present, EnvironmentEntry::Allowed)
        }
    }
}
}
