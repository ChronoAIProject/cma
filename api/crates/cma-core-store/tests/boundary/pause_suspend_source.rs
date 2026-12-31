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
