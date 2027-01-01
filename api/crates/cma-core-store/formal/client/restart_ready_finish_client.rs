use cma_core_store::{restart_ready_custody::RestartReadyGuards, restart_ready_finish::*};
use vstd::prelude::*;

verus! {
    fn finished() {
        let ready = RestartReadyGuards { parent: true, checkout: true };
        let moved = RestartReadyGuards { parent: false, checkout: true };
        let unready = RestartReadyGuards { parent: true, checkout: false };
        let yes = || -> (same: bool) ensures same { true };
        let no = || -> (same: bool) ensures !same { false };
        let held = restart_parents_hold(&ready, yes);
        let replaced = restart_parents_hold(&ready, no);
        let other_parent = restart_parents_hold(&moved, yes);
        let other_checkout = restart_parents_hold(&unready, yes);
        assert(held && !replaced && !other_parent && !other_checkout); // checks restart_finish_rule with restart_ready_finish_client::finished in restart_ready_finish::a_restart_finishes_only_on_its_parents_its_checkout_and_its_runtime
    }
}
