use cma_core_store::agent_observation_lease::acquisition::rules::{
    acquisition_clock, acquisition_epoch, acquisition_postimage, AcquisitionIdentity,
};
use vstd::prelude::*;

verus! {

fn the_next_epoch_requires_room_in_bson() {
    let first = acquisition_epoch(0);
    let next = acquisition_epoch(3);
    let last = acquisition_epoch(i64::MAX as u64 - 1);
    let full = acquisition_epoch(i64::MAX as u64);
    assert(first == Some(1) && next == Some(4) && last == Some(i64::MAX as u64) && full is None); // checks observation_acquisition_epoch_rule with observation_acquisition_postimage_client::the_next_epoch_requires_room_in_bson in observation_acquisition::an_ended_lease_goes_to_the_new_member
}

fn only_the_new_lease_can_confirm_the_update() {
    let expected = AcquisitionIdentity { agent: "a", created_at: "at", holder: "new", epoch: 4 };
    let other = AcquisitionIdentity { holder: "old", ..expected };
    let prior = AcquisitionIdentity { epoch: 3, ..expected };
    let accepted = acquisition_postimage(&expected, &expected, "");
    let wrong_holder = acquisition_postimage(&other, &expected, "");
    let wrong_epoch = acquisition_postimage(&prior, &expected, "");
    let old_round = acquisition_postimage(&expected, &expected, "7");
    proof { reveal_strlit(""); reveal_strlit("7"); reveal_strlit("new"); reveal_strlit("old"); }
    assert(accepted && !wrong_holder && !wrong_epoch && !old_round); // checks observation_acquisition_postimage_rule with observation_acquisition_postimage_client::only_the_new_lease_can_confirm_the_update in observation_acquisition::an_acquired_lease_names_the_exact_successor_and_member
}

fn the_returned_clock_keeps_the_later_refresh() {
    let floor = acquisition_clock(1000, 50, 16000, 2000, 15000);
    let kept = acquisition_clock(1000, 3000, 16000, 3000, 15000);
    let early = acquisition_clock(1000, 50, 15999, 2000, 15000);
    let wrong = acquisition_clock(1000, 3000, 16000, 2000, 15000);
    let late = acquisition_clock(1000, 3000, 16000, 3001, 15000);
    assert(floor && kept && !early && !wrong && !late); // checks observation_acquisition_clock_rule with observation_acquisition_postimage_client::the_returned_clock_keeps_the_later_refresh in observation_acquisition::the_acquired_lease_has_the_servers_clock_bounds
}

}
