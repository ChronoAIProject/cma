use cma_core_store::sandbox_transactions::pause_source::can_admit_inactivity_pause;
use vstd::prelude::*;

verus! {

pub fn inactivity_admission_checks_exact_cutoff_and_keep_alive() {
    let at_cutoff = can_admit_inactivity_pause(Some(40), Some(40), None);
    let just_before = can_admit_inactivity_pause(Some(39), Some(40), Some(false));
    let kept_alive = can_admit_inactivity_pause(Some(60), Some(40), Some(true));
    let invalid_clock = can_admit_inactivity_pause(None, Some(40), None);
    let missing_cutoff = can_admit_inactivity_pause(Some(40), None, None);
    assert(at_cutoff && !just_before && !kept_alive && !invalid_clock && !missing_cutoff); // checks pause_inactivity_admission with pause_suspend_source_client::inactivity_admission_checks_exact_cutoff_and_keep_alive in pause_suspend_source::inactivity_admission_requires_an_elapsed_cutoff_and_no_keep_alive
}

}
