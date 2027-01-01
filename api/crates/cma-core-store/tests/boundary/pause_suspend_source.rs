use cma_core_store::retained_provider_readback::rules::{
    pause_source_authority_matches, PauseReplayTarget, RetainedPauseSource,
};
use cma_core_store::sandbox_transactions::pause_source::can_admit_inactivity_pause;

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
    let target = PauseReplayTarget {
        runtime_id: "runtime-a",
        boot_id: "boot-7",
        home_identity: "home-a",
        generation: 5,
    };
    let mut actual = RetainedPauseSource {
        runtime_id: "runtime-a",
        boot_id: Some("boot-7"),
        home_identity: "home-a",
        binding_generation: Some(5),
        generation_high_water: 5,
        runtime_image: "image-a",
        stored_image: Some("image-a"),
    };
    assert!(pause_source_authority_matches(&actual, &target));
    actual.boot_id = None;
    assert!(!pause_source_authority_matches(&actual, &target));
    actual.boot_id = Some("boot-7");
    actual.binding_generation = Some(6);
    assert!(!pause_source_authority_matches(&actual, &target));
    actual.binding_generation = Some(5);
    actual.generation_high_water = 6;
    assert!(!pause_source_authority_matches(&actual, &target));
    actual.generation_high_water = 5;
    actual.home_identity = "home-b";
    assert!(!pause_source_authority_matches(&actual, &target));
    actual.home_identity = "home-a";
    actual.runtime_id = "runtime-b";
    assert!(!pause_source_authority_matches(&actual, &target));
    actual.runtime_id = "runtime-a";
    actual.stored_image = Some("image-b");
    assert!(!pause_source_authority_matches(&actual, &target));
    actual.stored_image = None;
    assert!(!pause_source_authority_matches(&actual, &target));
}
