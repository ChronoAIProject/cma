use cma_sandbox_contract::home_inventory::{
    classify_home_inventory_row, home_inventory_has_one_answer, home_inventory_row_rule,
    HomeInventoryRoute, HomeInventoryRowDisposition,
};
use vstd::prelude::*;

verus! {

pub fn check_home_inventory_next_route(current: HomeInventoryRoute) {
    let actual = current.next();
    let ghost expected = match current {
        HomeInventoryRoute::Local => Some(HomeInventoryRoute::Native),
        HomeInventoryRoute::Native => None,
    };
    assert(actual == expected); // checks home_inventory_next_route_rule with check_home_inventory_next_route in boundary::decisions::home_inventory_finishes_only_after_the_native_route
}

pub fn check_home_inventory_row() {
    use HomeInventoryRoute::*;

    let legacy_overlap = classify_home_inventory_row(
        Native, false, || -> (same: bool) ensures same { true },
        || -> (inserted: bool) ensures inserted { true },
    );
    assert(legacy_overlap is SkipOverlap); // checks home_inventory_row_rule with check_home_inventory_row in boundary::decisions::home_inventory_rows_keep_exact_overlap_and_volume_uniqueness

    let outsider = classify_home_inventory_row(
        Local, true, || -> (same: bool) ensures !same { false },
        || -> (inserted: bool) ensures inserted { true },
    );
    assert(outsider is OutsideRoute);

    let duplicate = classify_home_inventory_row(
        Native, true, || -> (same: bool) ensures same { true },
        || -> (inserted: bool) ensures !inserted { false },
    );
    assert(duplicate is DuplicateVolume);

    let accepted = classify_home_inventory_row(
        Local, false, || -> (same: bool) ensures !same { false },
        || -> (inserted: bool) ensures inserted { true },
    );
    assert(accepted is Accept);
}

#[verifier::prophetic]
proof fn home_inventory_answers_agree<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    route: HomeInventoryRoute,
    recorded_native: bool,
    same_prior: F,
    insert_volume: G,
    first: HomeInventoryRowDisposition,
    second: HomeInventoryRowDisposition,
)
    requires
        home_inventory_has_one_answer(route, recorded_native, same_prior, insert_volume),
        home_inventory_row_rule(route, recorded_native, same_prior, insert_volume, first),
        home_inventory_row_rule(route, recorded_native, same_prior, insert_volume, second),
    ensures first == second,
{
    if recorded_native != (route is Native) {
        assert((first is SkipOverlap) == (second is SkipOverlap));
    } else {
        assert((first is Accept) == (second is Accept));
    }
}

}
