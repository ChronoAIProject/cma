verus! {

pub open spec fn connection_sweep_placement_view(
    placement: Option<(&str, &str)>,
) -> Option<(Seq<char>, Seq<char>)> {
    match placement {
        Some((agent, sandbox)) => Some((agent@, sandbox@)),
        None => None,
    }
}

pub open spec fn connection_sweep_owner_rule(
    observed: ConnectionSweepOwner<'_>, expected: (&str, &str, &str, u32), valid: bool,
) -> bool {
    let actual = connection_sweep_placement_view(observed.placement);
    let selected = Some((expected.0@, expected.1@));
    valid <==> (actual, observed.member@, observed.protocol) == (selected, expected.2@, expected.3)
}

}
