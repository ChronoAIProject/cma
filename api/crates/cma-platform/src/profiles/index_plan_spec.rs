verus! {

pub open spec fn profile_index_inventory_rule(
    targets: Seq<(&str, ProfileIndexKind)>,
) -> bool {
    &&& targets.len() == 6
    &&& targets[0].0@ == "agent_profiles"@
    &&& targets[2].0@ == "workspace_profiles"@
    &&& targets[4].0@ == "sandbox_profiles"@
    &&& targets[1].0@ == "agent_profile_revisions"@
    &&& targets[3].0@ == "workspace_profile_revisions"@
    &&& targets[5].0@ == "sandbox_profile_revisions"@
    &&& targets[0].1 is Aggregate && targets[2].1 is Aggregate && targets[4].1 is Aggregate
    &&& targets[1].1 is Revision && targets[3].1 is Revision && targets[5].1 is Revision
}

}
