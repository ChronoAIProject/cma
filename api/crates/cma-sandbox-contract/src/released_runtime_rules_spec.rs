verus! {

pub open spec fn released_image_allowed_rule(
    agent: &str,
    machine: Option<&str>,
    uri: &str,
    result: bool,
) -> bool {
    result <==> (agent@ == uri@ || (machine.is_some() && machine.unwrap()@ == uri@))
}

pub open spec fn released_snapshot_matches_rule(
    pinned: ReleaseIdentity<'_>,
    requested: ReleaseIdentity<'_>,
    result: bool,
) -> bool {
    result <==> (pinned.revision == requested.revision
        && pinned.agent@ == requested.agent@
        && pinned.machine.is_some() == requested.machine.is_some()
        && (pinned.machine.is_some() ==> pinned.machine.unwrap()@ == requested.machine.unwrap()@)
        && pinned.lanes == requested.lanes)
}

}
