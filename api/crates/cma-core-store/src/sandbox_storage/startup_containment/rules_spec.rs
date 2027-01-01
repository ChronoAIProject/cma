verus! {

pub open spec fn reservation_held_rule<E>(containment: bool, failure: ReservationFailure<'_, E>, held: bool) -> bool {
    !held <==> (!containment || failure is Unavailable || failure is Other)
}

}
