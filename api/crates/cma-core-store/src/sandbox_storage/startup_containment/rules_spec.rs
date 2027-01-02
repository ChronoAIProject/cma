verus! {

pub open spec fn reservation_held_rule<E>(containment: bool, failure: ReservationFailure<'_, E>, held: bool) -> bool {
    !held <==> (!containment || failure is Unavailable || failure is Other)
}

pub open spec fn legacy_warm_states_rule(states: [&str; 4]) -> bool {
    &&& states@[0]@ == "preparing"@
    &&& states@[1]@ == "installing"@
    &&& states@[2]@ == "ready"@
    &&& states@[3]@ == "retiring"@
}

}
