use cma_usage::usage_export::measured_selection::{measured_window, select_measured_minute};
use vstd::prelude::*;

verus! {

fn check_measured_window(now: u64) {
    let window = measured_window(now);
    assert(window.0 <= now && window.1 <= window.0);
    let early = measured_window(119);
    let current = measured_window(2_592_061);
    assert(early == (0, 0) && current == (2_591_940, 60)); // checks measured_window_rule as export_measured_window with check_measured_window in usage_compatibility::inventory::measured_minute_selection_preserves_cutoff_and_replay
}

fn check_measured_selection() {
    let replay = select_measured_minute(180, 60, true, 60, 240, 120);
    assert(replay matches Some(work) && work.replay && work.minute == 120); // checks measured_selection_rule as export_measured_selection with check_measured_selection in usage_compatibility::inventory::measured_minute_selection_preserves_cutoff_and_replay
    let forward = select_measured_minute(180, 60, false, 60, 240, 120);
    assert(forward matches Some(work) && !work.replay && work.minute == 180);
    let at_cutoff = select_measured_minute(300, 240, false, 60, 240, 120);
    assert(at_cutoff is None);
    let caught_up = select_measured_minute(240, 180, false, 60, 240, 120);
    assert(caught_up matches Some(work) && work.replay && work.minute == 180);
}

}
