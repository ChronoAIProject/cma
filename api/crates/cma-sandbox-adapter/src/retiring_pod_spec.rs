verus! {

pub open spec fn retiring_pod_matches_rule(
    namespace: Option<&str>,
    name: &str,
    owner: Option<NativeOwnerReference<'_>>,
    member_namespace: &str,
    member_name: &str,
    member_uid: &str,
) -> bool {
    &&& namespace.is_some() && namespace->Some_0@ == member_namespace@
    &&& name@ == member_name@
    &&& match owner {
        Some(owner) => (owner.api_version@, owner.kind@, owner.controller, owner.name@, owner.uid@)
            == ("agents.x-k8s.io/v1beta1"@, "Sandbox"@, Some(true), member_name@, member_uid@),
        None => false,
    }
}

pub open spec fn retiring_stop_advances_rule(
    deadline: i64,
    observed: i64,
    grace: Option<i64>,
) -> bool {
    deadline as int > observed as int + 15
        && grace.is_some() && grace->Some_0 > 15
}

}
