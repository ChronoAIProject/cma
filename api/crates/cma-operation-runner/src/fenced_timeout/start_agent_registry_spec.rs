verus! {

pub open spec fn registry_owner_for_target_result<Owner>(
    configured: bool,
    target: &str,
    observed: Option<(&str, &Owner)>,
    selected: Option<&Owner>,
) -> bool {
    let matching = configured && (observed matches Some((agent, _)) && agent@ == target@);
    &&& (selected is Some <==> matching)
    &&& (selected is Some ==> (observed matches Some((_, owner)) && selected == Some(owner)))
}

}
