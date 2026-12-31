use cma_trigger::launch_home_transfer_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_launch_home_operator() {
    let refuses = LaunchHomeReservation::Reserved(41u64).checks_operator();
    assert(!refuses); // checks launch_home_operator_result with check_launch_home_operator in launch_home_rules_preserve_owner_and_transfer_order
    let requires = LaunchHomeReservation::Reused(91u64).checks_operator();
    assert(requires);
}

pub fn check_launch_home_pending() {
    let legacy = LaunchHomeReservation::<u64>::Legacy.counts_pending();
    assert(!legacy); // checks launch_home_pending_result with check_launch_home_pending in launch_home_rules_preserve_owner_and_transfer_order
    let reused = LaunchHomeReservation::Reused(91u64).counts_pending();
    assert(reused);
    let reserved = LaunchHomeReservation::Reserved(41u64).counts_pending();
    assert(reserved);
}

pub fn check_classify_launch_home(launch: u64) {
    assert("other"@ != "owner"@) by(compute);
    let foreign = classify_launch_home(41u64, "owner", Some("other"), Some("reserved"));
    assert(foreign is None); // checks classify_launch_home_result with check_classify_launch_home in launch_home_rules_preserve_owner_and_transfer_order
    let current = classify_launch_home(launch, "owner", Some("owner"), Some("reserved"));
    assert(current == Some(LaunchHomeReservation::Reserved(launch)));
    let reused = classify_launch_home(launch, "owner", Some("owner"), Some("reused"));
    assert(reused == Some(LaunchHomeReservation::Reused(launch)));
}

pub fn check_launch_home_transfer(launch: u64) {
    let reuse = LaunchHomeReservation::Reused(launch);
    let reused = launch_home_transfer(&reuse);
    assert(reused is Some && !reused->0.decrement); // checks launch_home_transfer_result with check_launch_home_transfer in launch_home_rules_preserve_owner_and_transfer_order
    assert(reused->0.state@ == "reused"@ && reused->0.launch == &launch);
    let reserved = LaunchHomeReservation::Reserved(launch);
    let consumed = launch_home_transfer(&reserved);
    assert(consumed is Some && consumed->0.decrement && consumed->0.state@ == "reserved"@);
    assert(consumed->0.launch == &launch);
    let legacy = launch_home_transfer(&LaunchHomeReservation::<u64>::Legacy);
    assert(legacy is None);
}

pub fn check_launch_home_write(matched: u64) {
    let too_many = require_launch_home_write(2, 7u8);
    assert(too_many == Err(7u8)); // checks launch_home_write_result with check_launch_home_write in launch_home_rules_preserve_owner_and_transfer_order
    let written = require_launch_home_write(1, 7u8);
    assert(written == Ok(()));
    if matched == 0 || matched > 2 {
        let refused = require_launch_home_write(matched, 7u8);
        assert(refused == Err(7u8));
    }
}

pub fn check_pending_launch_home_count(count: u64) {
    let refused = pending_launch_home_count(Err(9u8), 7u8);
    assert(refused == Err(7u8)); // checks pending_launch_home_count_result with check_pending_launch_home_count in launch_home_rules_preserve_owner_and_transfer_order
    let observed = pending_launch_home_count(Ok::<u64, u8>(count), 7u8);
    assert(observed == Ok(count));
}
}
