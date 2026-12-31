use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn release_uri_rule(agent: &str, machine: Option<&str>, uri: &str, admitted: bool) -> bool {
    admitted <==> agent@ == uri@ || machine.is_some() && machine.unwrap()@ == uri@
}

pub open spec fn static_release_rule(agent: String, machine: Option<String>, release: ReleasedRuntime) -> bool {
    &&& release.revision == 0
    &&& release.agent == agent
    &&& release.machine == machine
    &&& release.lane_revisions.is_none()
}

pub open spec fn current_release_rule(left: &ReleasedRuntime, right: &ReleasedRuntime, current: bool) -> bool {
    current <==> {
        &&& left.revision == right.revision
        &&& left.agent@ == right.agent@
        &&& (left.machine.is_some() <==> right.machine.is_some())
        &&& (left.machine.is_some() ==> left.machine.unwrap()@ == right.machine.unwrap()@)
        &&& left.lane_revisions == right.lane_revisions
    }
}

pub open spec fn released_image_plan_rule(
    uri: String, keys: [&str; 3], version: &str, plan: ReleasedImagePlan<'_>,
) -> bool {
    &&& plan.uri == uri
    &&& plan.labels[0] == (keys[0], version)
    &&& plan.labels[1] == (keys[1], "1")
    &&& plan.labels[2] == (keys[2], "2")
}

pub open spec fn released_snapshot_rule(release: &ReleasedRuntime, plan: ReleasedSnapshot<'_>) -> bool {
    &&& plan.revision == release.revision
    &&& plan.agent@ == release.agent@
    &&& (plan.machine.is_some() <==> release.machine.is_some())
    &&& (plan.machine.is_some() ==> plan.machine.unwrap()@ == release.machine.unwrap()@)
    &&& plan.lane_revisions == release.lane_revisions
}

}
