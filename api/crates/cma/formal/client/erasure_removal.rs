//! Verify that every remain of a retired Sandbox keeps its row by itself, and that it says why.
use cma::store::account_erasure::retirement_deferral::rules::{
    archive_is_readable, erasure_removal_rule, removal_hold, unreleased_home, Remains, RemovalHold,
};
use vstd::prelude::*;
verus! {
fn each_remain_alone_blocks_the_removal() {
    let pending = || -> (held: bool) ensures held { true };
    let done = || -> (held: bool) ensures !held { false };
    let ended = Remains { retired: true, runtime: false, suspended_runtime: false, home: false, superseded_home: false };
    let free = removal_hold(ended, done);
    let archive = removal_hold(ended, pending);
    let open = removal_hold(Remains { retired: false, runtime: true, ..ended }, done);
    let runtime = removal_hold(Remains { runtime: true, ..ended }, pending);
    let suspended = removal_hold(Remains { suspended_runtime: true, ..ended }, done);
    let home = removal_hold(Remains { home: true, ..ended }, done);
    let superseded = removal_hold(Remains { superseded_home: true, ..ended }, done);
    let ghost left = Some(RemovalHold::Remains);
    let ghost named = archive == Some(RemovalHold::Archive) && open == Some(RemovalHold::Open);
    assert(free is None && named && runtime == left && suspended == left && home == left && superseded == left); // checks erasure_removal_rule with each_remain_alone_blocks_the_removal in store::account_erasure::retirement_deferral::rules_tests::each_remain_alone_blocks_the_removal
}

/// One row has one answer.
proof fn a_removal_has_one_answer<A: FnOnce() -> bool>(
    remains: Remains, archive: A, one: Option<RemovalHold>, two: Option<RemovalHold>,
)
    requires
        archive_is_readable(remains, archive),
        erasure_removal_rule(remains, archive, one),
        erasure_removal_rule(remains, archive, two),
    ensures
        one == two,
{
}

fn any_unreleased_home_keeps_the_row_in_either_order() {
    let first: &[bool] = &[false, true];
    let last: &[bool] = &[true, false];
    let all: &[bool] = &[true, true];
    let first_holds = unreleased_home(first);
    let last_holds = unreleased_home(last);
    let released = unreleased_home(all);
    let empty = unreleased_home(&[]);
    assert forall |i: int| 0 <= i < all@.len() implies #[trigger] all@[i] by {}
    assert(!first@[0] && !last@[1]);
    assert(first_holds && last_holds && !released && !empty); // checks erasure_home_release_rule with any_unreleased_home_keeps_the_row_in_either_order in store::account_erasure::retirement_deferral::rules_tests::one_unreleased_home_is_enough_to_hold
}
}
