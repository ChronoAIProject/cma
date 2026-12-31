use cma_usage::measured_prepare_rules::*;
use vstd::prelude::*;
verus! {
pub fn cutoff_is_the_last_whole_minute_after_the_close_delay() {
    let before_delay = measured_prepare_boundary(119, 120);
    let before_minute = measured_prepare_boundary(179, 120);
    let exactly = measured_prepare_boundary(180, 120);
    assert(before_delay == 0 && before_minute == 0 && exactly == 60); // checks measured_prepare_boundary_rule as measured_prepare_boundary with measured_prepare_rules::cutoff_is_the_last_whole_minute_after_the_close_delay in measured_prepare_boundary::close_delay_precedes_the_minute_boundary
}

pub fn replay_respects_both_floors_and_the_forward_cursor() {
    let caught_up = measured_prepare_minute(2_595_600, 4_500, 2_595_480, 3_000, false);
    let normal = measured_prepare_minute(2_595_600, 4_500, 9_000, 3_000, false);
    let same_replay_point = measured_prepare_minute(2_595_600, 4_500, 4_500, 3_000, true);
    let open = measured_prepare_minute(2_595_600, 4_500, 2_595_480, 2_595_480, true);
    assert((caught_up matches Some(choice) && choice.minute == 4_500 && choice.replay) // checks measured_prepare_minute_rule as measured_prepare_minute with measured_prepare_rules::replay_respects_both_floors_and_the_forward_cursor in measured_prepare_boundary::automatic_replay_keeps_capture_floor_and_forward_order
        && (normal matches Some(choice) && choice.minute == 9_000 && !choice.replay)
        && (same_replay_point matches Some(choice) && choice.minute == 4_500 && !choice.replay)
        && open.is_none());
}

}
