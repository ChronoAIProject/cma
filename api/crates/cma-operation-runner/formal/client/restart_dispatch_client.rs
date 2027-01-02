use cma_operation_runner::fenced_timeout::restart_dispatch_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_dispatch_step() {
    let fresh = DispatchFacts::<u8, u8, u8> {
        fence: Some(true), owner_fenced: true, row: Some(Some(&1u8)),
        runtime: Some(true), stored: None, credit: Some(false), pin: Some(&2u8),
        matches: Some(false), written: None,
    };
    let denied = dispatch_step(&fresh);
    assert(denied is CreditRestricted); // checks restart_dispatch_step_rule with restart_dispatch_client::check_dispatch_step in fenced_timeout::restart_dispatch::restart_checks_credit_before_a_fresh_pin
    let repeated = dispatch_step(&DispatchFacts { stored: Some(&3u8), pin: None, ..fresh });
    assert(repeated == DispatchStep::<u8, u8, u8>::Decode(&3u8));
    let mismatch = dispatch_step(&DispatchFacts { credit: Some(true), ..fresh });
    assert(mismatch is Conflict);
    let stored = dispatch_step(&DispatchFacts {
        credit: Some(true), matches: Some(true), written: Some(true), ..fresh
    });
    assert(stored == DispatchStep::<u8, u8, u8>::Pinned(&2u8));
}

}
