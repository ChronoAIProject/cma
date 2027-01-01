verus! {

pub open spec fn home_inventory_next_route_rule(
    current: HomeInventoryRoute,
    next: Option<HomeInventoryRoute>,
) -> bool {
    &&& (next == Some(HomeInventoryRoute::Native) <==> current is Local)
    &&& (next is None <==> current is Native)
}

#[verifier::prophetic]
pub open spec fn home_inventory_has_one_answer<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    current: HomeInventoryRoute,
    recorded_native: bool,
    same_prior: F,
    insert_volume: G,
) -> bool {
    if recorded_native != (current is Native) {
        &&& same_prior.requires(())
        &&& (same_prior.ensures((), true) || same_prior.ensures((), false))
        &&& !(same_prior.ensures((), true) && same_prior.ensures((), false))
    } else {
        &&& insert_volume.requires(())
        &&& (insert_volume.ensures((), true) || insert_volume.ensures((), false))
        &&& !(insert_volume.ensures((), true) && insert_volume.ensures((), false))
    }
}

#[verifier::prophetic]
pub open spec fn home_inventory_row_rule<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    current: HomeInventoryRoute,
    recorded_native: bool,
    same_prior: F,
    insert_volume: G,
    disposition: HomeInventoryRowDisposition,
) -> bool {
    if recorded_native != (current is Native) {
        &&& (disposition is SkipOverlap || disposition is OutsideRoute)
        &&& same_prior.ensures((), disposition is SkipOverlap)
    } else {
        &&& (disposition is Accept || disposition is DuplicateVolume)
        &&& insert_volume.ensures((), disposition is Accept)
    }
}

}
