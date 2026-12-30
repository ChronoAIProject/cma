use cma_usage::{
    measured_position_update, measured_publish_action, MeasuredPositions, PublicationWrite,
};
use vstd::prelude::*;

verus! {

fn check_measured_publish_action(advance: bool) {
    let held = measured_publish_action(true, true, true, advance);
    assert(held matches Some(action) && action.retain_manifest && action.write is Hold); // checks measured_publish_action_rule as export_measured_publish_action with check_measured_publish_action in measured_usage::measured_publication_chooses_effects_after_predecessor
    let fact = measured_publish_action(true, false, false, true);
    let same = measured_publish_action(true, true, false, true);
    let repair = measured_publish_action(true, true, false, false);
    let foreign = measured_publish_action(false, false, false, true);
    assert(fact matches Some(action) && action.write is Fact && action.retain_manifest);
    assert(same matches Some(action) && action.write is Unchanged && !action.retain_manifest);
    assert(repair matches Some(action) && action.write is Unchanged && action.retain_manifest);
    assert(foreign.is_none());
}

fn check_measured_position_update(minute_end: u64) {
    let current = MeasuredPositions { next: 180, replay: 60, replay_turn: true };
    let next = measured_position_update(current, true, minute_end, 120);
    assert(next.next == 180 && !next.replay_turn && (minute_end < 180 ==> next.replay == minute_end)); // checks measured_position_update_rule as export_measured_position_update with check_measured_position_update in measured_usage::measured_publication_preserves_replay_progress
    let wrap = measured_position_update(current, true, 180, 120);
    assert(wrap.replay == 120 && wrap.next == 180);
    let forward = measured_position_update(current, false, 240, 120);
    assert(forward.next == 240 && forward.replay == 60 && forward.replay_turn);
    let equal = measured_position_update(current, false, 60, 120);
    assert(equal.next == equal.replay && !equal.replay_turn);
}

}
