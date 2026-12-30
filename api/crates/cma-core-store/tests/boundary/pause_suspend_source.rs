use cma_core_store::sandbox_transactions::pause_source::{
    can_admit_inactivity_pause, matches_suspend_source, PauseObservation, PauseTarget,
};

#[test]
fn inactivity_admission_requires_an_elapsed_cutoff_and_no_keep_alive() {
    for setting in [None, Some(false)] {
        assert!(can_admit_inactivity_pause(Some(40), Some(40), setting));
        assert!(can_admit_inactivity_pause(Some(41), Some(40), setting));
        assert!(!can_admit_inactivity_pause(Some(39), Some(40), setting));
    }
    assert!(!can_admit_inactivity_pause(Some(60), Some(40), Some(true)));
    assert!(!can_admit_inactivity_pause(None, Some(40), None));
    assert!(!can_admit_inactivity_pause(Some(40), None, None));
}

#[test]
fn pause_replay_refuses_changed_runtime_home_or_image() {
    let target = PauseTarget {
        runtime: "runtime-a",
        boot: "boot-7",
        home: "home-a",
        generation: 5,
    };
    let mut actual = PauseObservation {
        runtime: "runtime-a",
        boot: Some("boot-7"),
        home: "home-a",
        generation: Some(5),
        generation_high_water: 5,
        bound_image: "image-a",
        stored_image: Some("image-a"),
    };
    assert!(matches_suspend_source(&target, &actual));
    actual.boot = None;
    assert!(!matches_suspend_source(&target, &actual));
    actual.boot = Some("boot-7");
    actual.generation = Some(6);
    assert!(!matches_suspend_source(&target, &actual));
    actual.generation = Some(5);
    actual.generation_high_water = 6;
    assert!(!matches_suspend_source(&target, &actual));
    actual.generation_high_water = 5;
    actual.home = "home-b";
    assert!(!matches_suspend_source(&target, &actual));
    actual.home = "home-a";
    actual.runtime = "runtime-b";
    assert!(!matches_suspend_source(&target, &actual));
    actual.runtime = "runtime-a";
    actual.stored_image = Some("image-b");
    assert!(!matches_suspend_source(&target, &actual));
    actual.stored_image = None;
    assert!(!matches_suspend_source(&target, &actual));
}
