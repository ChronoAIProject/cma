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
    already_present || (name.len() >= 7 && name.subrange(0, 7) == b"CHRONO_"@) || (name.len() >= 6 && name.subrange(0, 6) == b"NYXID_"@)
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
}
