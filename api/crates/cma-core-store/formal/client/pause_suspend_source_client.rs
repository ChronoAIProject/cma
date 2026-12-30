use cma_core_store::sandbox_transactions::pause_source::{
    can_admit_inactivity_pause, matches_suspend_source, PauseObservation, PauseTarget,
};
use vstd::prelude::*;

verus! {

pub fn recovery_requires_all_pinned_source_coordinates() {
    proof { reveal_strlit("boot-7"); reveal_strlit("boot-8"); }
    let target = PauseTarget { runtime: "runtime-a", boot: "boot-7", home: "home-a", generation: 5 };
    let mut observed = PauseObservation {
        runtime: "runtime-a", boot: Some("boot-7"), home: "home-a", generation: Some(5),
        generation_high_water: 5, bound_image: "image-a", stored_image: Some("image-a"),
    };
    let exact = matches_suspend_source(&target, &observed);
    observed.boot = Some("boot-8");
    let replaced_boot = matches_suspend_source(&target, &observed);
    observed.boot = Some("boot-7");
    observed.generation_high_water = 6;
    let replaced_generation = matches_suspend_source(&target, &observed);
    assert(exact && !replaced_boot && !replaced_generation); // checks pause_suspend_source with pause_suspend_source_client::recovery_requires_all_pinned_source_coordinates in pause_suspend_source::pause_replay_refuses_changed_runtime_home_or_image
}

pub fn inactivity_admission_checks_exact_cutoff_and_keep_alive() {
    let at_cutoff = can_admit_inactivity_pause(Some(40), Some(40), None);
    let just_before = can_admit_inactivity_pause(Some(39), Some(40), Some(false));
    let kept_alive = can_admit_inactivity_pause(Some(60), Some(40), Some(true));
    let invalid_clock = can_admit_inactivity_pause(None, Some(40), None);
    let missing_cutoff = can_admit_inactivity_pause(Some(40), None, None);
    assert(at_cutoff && !just_before && !kept_alive && !invalid_clock && !missing_cutoff); // checks pause_inactivity_admission with pause_suspend_source_client::inactivity_admission_checks_exact_cutoff_and_keep_alive in pause_suspend_source::inactivity_admission_requires_an_elapsed_cutoff_and_no_keep_alive
}

}
