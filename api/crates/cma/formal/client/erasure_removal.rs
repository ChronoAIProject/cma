//! Verify that every remain of a retired Sandbox keeps its row by itself, and that it says why.
use cma::store::account_erasure::retirement_deferral::rules::{
    archive_is_readable, erasure_removal_rule, removal_hold, Remains, RemovalHold,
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
}
