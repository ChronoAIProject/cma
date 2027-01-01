verus! {

pub open spec fn cleanup_pod_presence_rule(
    observed: Option<&str>, captured: Option<&str>, owned: bool, result: bool,
) -> bool {
    result <==> owned || observed.is_some() && captured.is_some()
        && observed.unwrap()@ == captured.unwrap()@
}

pub open spec fn cleanup_absence_version_rule(observed: Option<&str>, result: &str) -> bool {
    if observed.is_some() && observed.unwrap()@.len() > 0 && observed.unwrap()@ != "0"@ {
        result@ == observed.unwrap()@
    } else {
        result@ == "absent-get"@
    }
}

pub open spec fn member_pod_absence_proved_rule(version: Option<&str>, result: bool) -> bool {
    result <==> version.is_some()
}

pub open spec fn cleanup_successor_rule(
    observed: Option<&str>, predecessor: &str, owned: bool, result: SuccessorPod,
) -> bool {
    let original = observed.is_some() && observed.unwrap()@ == predecessor@;
    &&& (result is Original <==> original)
    &&& (result is Unowned <==> !original && !owned)
    &&& (result is Successor <==> !original && owned)
}

pub open spec fn cleanup_retirement_volume_rule(
    name: Option<&str>, uid: Option<&str>, home: &str, generation: &str,
    native: bool, owned: bool, result: RetirementVolume,
) -> bool {
    let exact_uid = uid.is_some() && uid.unwrap()@ == generation@;
    let reused = name.is_some() && name.unwrap()@ == home@ && !exact_uid;
    let present = exact_uid && native || owned;
    &&& (result is Replaced <==> reused)
    &&& (result is Present <==> !reused && present)
    &&& (result is Absent <==> !reused && !present)
}

pub open spec fn cleanup_owner_rule(
    api: &str, expected_api: &str, kind: &str, name: &str, expected_name: &str,
    uid: &str, expected_uid: &str, controller: Option<bool>, result: bool,
) -> bool {
    result <==> api@ == expected_api@ && kind@ == "SandboxClaim"@
        && uid@ == expected_uid@ && name@ == expected_name@ && controller == Some(true)
}


pub open spec fn cleanup_member_identity_rule(
    namespace: Option<&str>, expected_namespace: &str, api: Option<&str>, kind: Option<&str>,
    uid_valid: bool, version: Option<&str>, name_valid: bool, owner_count: usize, owned: bool, result: bool,
) -> bool {
    result <==> {
        &&& namespace.is_some() && namespace.unwrap()@ == expected_namespace@
        &&& api.is_some() && api.unwrap()@ == "agents.x-k8s.io/v1beta1"@
        &&& kind.is_some() && kind.unwrap()@ == "Sandbox"@
        &&& uid_valid
        &&& version.is_some() && version.unwrap()@.len() > 0
        &&& name_valid
        &&& owner_count == 1
        &&& owned
    }
}

pub open spec fn cleanup_namespace_rule(observed: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> observed.is_some() && observed.unwrap()@ == expected@
}

}
