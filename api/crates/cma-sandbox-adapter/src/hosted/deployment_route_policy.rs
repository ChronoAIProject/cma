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
