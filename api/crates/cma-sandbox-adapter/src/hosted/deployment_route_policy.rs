#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deployment_route_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelRoute {
    Keep,
    Public,
    Private,
}

/// Preserve custom upstreams and select the admitted preferred model service
/// across the complete ordered reaches list.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures model_route_rule(same_origin, path, reaches@, route)))]
pub fn model_route(same_origin: bool, path: &str, reaches: &[String]) -> ModelRoute {
    if !same_origin || !(path == "/api/v1/proxy/s/chrono-llm" || path == "/api/v1/proxy/s/chrono-llm-public") {
        return ModelRoute::Keep;
    }
    let mut private = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= reaches.len(), model_route_is_managed(same_origin,path),
            forall|i:int| 0 <= i < index ==> (#[trigger] reaches@[i])@ != "chrono-llm-public"@,
            private <==> exists|i:int| 0 <= i < index && (#[trigger] reaches@[i])@ == "chrono-llm"@,
        decreases reaches.len() - index,
    ))]
    while index < reaches.len() {
        let service = reaches[index].as_str();
        if service == "chrono-llm-public" {
            return ModelRoute::Public;
        }
        if service == "chrono-llm" {
            private = true;
        }
        index += 1;
    }
    if private { ModelRoute::Private } else { ModelRoute::Keep }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvironmentEntry {
    Reserved,
    Invalid,
    Allowed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures environment_entry_rule(already_present, name@, value@, result)))]
pub fn environment_entry(already_present: bool, name: &[u8], value: &[u8]) -> EnvironmentEntry {
    if already_present || name.starts_with(b"CHRONO_") || name.starts_with(b"NYXID_") {
        return EnvironmentEntry::Reserved;
    }
    if name.len() == 0 {
        return EnvironmentEntry::Invalid;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= name.len(), name.len() > 0,
            !environment_reserved(already_present,name@),
            forall|i:int| 0 <= i < index ==> (#[trigger] name@[i]) != 61u8 && name@[i] != 0u8,
        decreases name.len() - index,
    ))]
    while index < name.len() {
        if name[index] == b'=' || name[index] == b'\0' {
            return EnvironmentEntry::Invalid;
        }
        index += 1;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= value.len(), environment_name_valid(name@),
            !environment_reserved(already_present,name@),
            forall|i:int| 0 <= i < index ==> (#[trigger] value@[i]) != 0u8,
        decreases value.len() - index,
    ))]
    while index < value.len() {
        if value[index] == b'\0' {
            return EnvironmentEntry::Invalid;
        }
        index += 1;
    }
    EnvironmentEntry::Allowed
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeploymentImagePlan<'a> {
    Validate(&'a str),
    Use(&'a str),
    RejectGeneration,
}

// Rule — An explicitly selected image is validated before the generation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures deployment_image_plan_rule(requested, default, image_validated, generation, plan)))]
pub fn deployment_image_plan<'a>(
    requested: Option<&'a str>, default: &'a str, image_validated: bool, generation: u64,
) -> DeploymentImagePlan<'a> {
    match requested {
        Some(image) if !image_validated => DeploymentImagePlan::Validate(image),
        _ if generation == 0 => DeploymentImagePlan::RejectGeneration,
        Some(image) => DeploymentImagePlan::Use(image),
        None => DeploymentImagePlan::Use(default),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeploymentEnvironment<'a> {
    pub home: &'a str,
    pub contract: &'a str,
    pub sandbox: &'a str,
    pub generation: &'a str,
    pub reaches: &'a str,
    pub upstream: &'a str,
    pub upstream_bind: &'a str,
    pub wire_api: &'a str,
    pub platform: &'a str,
    pub platform_bind: &'a str,
}

// Rule — Project every original reserved environment field, including the
// shared Home value and the exact chosen upstream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deployment_environment_rule(values, result)))]
pub fn deployment_environment(values: DeploymentEnvironment<'_>) -> [(&'static str, &str); 12] {
    [
        ("HOME", values.home),
        ("TERM", "xterm-256color"),
        ("CHRONO_RUNTIME_CONTRACT", values.contract),
        ("CHRONO_RUNTIME_HOME", values.home),
        ("CHRONO_SANDBOX_ID", values.sandbox),
        ("CHRONO_RUNTIME_GENERATION", values.generation),
        ("CHRONO_SANDBOX_REACHES", values.reaches),
        ("CHRONO_UPSTREAM_BASE_URL", values.upstream),
        ("CHRONO_UPSTREAM_BIND", values.upstream_bind),
        ("CHRONO_UPSTREAM_WIRE_API", values.wire_api),
        ("CHRONO_PLATFORM_BASE_URL", values.platform),
        ("CHRONO_PLATFORM_PROXY_BIND", values.platform_bind),
    ]
}

// Rule — Only an admitted managed-credential request consults its upstream.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deployment_managed_upstream_rule(own_credential, result)))]
pub fn deployment_managed_upstream(own_credential: bool) -> bool {
    !own_credential
}

// Rule — An explicit timeout overrides the configured default even at zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deployment_timeout_rule(explicit, default, result)))]
pub fn deployment_timeout(explicit: Option<u64>, default: Option<u64>) -> Option<u64> {
    match explicit {
        Some(_) => explicit,
        None => default,
    }
}


// Rule — A transfer directory is installed only for the actual Home volume.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deployment_home_directory_rule(has_home, transfer_root, result)))]
pub fn deployment_transfer_directory(has_home: bool, transfer_root: &str) -> Option<&str> {
    if has_home { Some(transfer_root) } else { None }
}

// Rule — Project the exact four provider identity fields under their original metadata keys.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deployment_metadata_fields_rule(sandbox, generation, image_identity, contract, result)))]
pub fn deployment_metadata_fields<'a>(
    sandbox: &'a str, generation: &'a str, image_identity: &'a str, contract: &'a str,
) -> [(&'static str, &'a str); 4] {
    [
        ("cma/sandbox", sandbox),
        ("cma/runtime-generation", generation),
        ("cma/image-sha256", image_identity),
        ("cma/runtime-contract", contract),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeploymentOverrideRefusal {
    Reserved(usize),
    Invalid(usize),
}

// Rule — Check the original ordered environment rows and preserve the first
// reserved-name or malformed-value refusal. The existing environment lookup
// supplies one answer per actual name.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires deployment_override_lookup_defined(entries@, already_present),
    ensures deployment_overrides_rule(entries@, already_present, result),
))]
pub fn deployment_overrides(
    entries: &[(&str, &str)], already_present: impl Fn(&str) -> bool,
) -> Result<(), DeploymentOverrideRefusal> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(), deployment_override_lookup_defined(entries@, already_present),
            forall |i: int| 0 <= i < index ==> #[trigger] deployment_override_entry_rule(entries@[i], already_present, EnvironmentEntry::Allowed),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let (name, value) = entries[index];
        match environment_entry(already_present(name), name.as_bytes(), value.as_bytes()) {
            EnvironmentEntry::Reserved => return Err(DeploymentOverrideRefusal::Reserved(index)),
            EnvironmentEntry::Invalid => return Err(DeploymentOverrideRefusal::Invalid(index)),
            EnvironmentEntry::Allowed => {},
        }
        index += 1;
    }
    Ok(())
}
