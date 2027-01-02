use cma_sandbox_domain::background_checkpoint_validation::*;

#[test]
fn background_checkpoint_keeps_owner_epoch_lease_and_generation() {
    assert!(background_capture_owner(
        "s",
        "s",
        4,
        4,
        "s-checkpoint-4",
        "s-checkpoint-4"
    ));
    assert!(!background_capture_owner(
        "other",
        "s",
        4,
        4,
        "s-checkpoint-4",
        "s-checkpoint-4"
    ));
    assert!(!background_capture_owner(
        "s",
        "s",
        5,
        4,
        "s-checkpoint-5",
        "s-checkpoint-5"
    ));
    assert!(!background_capture_owner(
        "s",
        "s",
        4,
        4,
        "s-checkpoint-3",
        "s-checkpoint-4"
    ));

    assert!(background_capture_work(Some(0), Some(0), 2, None));
    assert!(background_capture_work(
        Some(0),
        Some(0),
        2,
        Some(("worker", 1, Some(0)))
    ));
    for bad_lease in [
        (" ", 1, Some(0)),
        ("worker", 0, Some(0)),
        ("worker", 2, Some(0)),
        ("worker", 1, None),
    ] {
        assert!(!background_capture_work(
            Some(0),
            Some(0),
            2,
            Some(bad_lease)
        ));
    }
    assert!(!background_capture_work(None, Some(0), 2, None));
    assert!(!background_capture_work(Some(0), None, 2, None));
    assert!(!background_capture_work(Some(0), Some(0), 0, None));

    assert_eq!(background_capture_generation(None), None);
    assert_eq!(background_capture_generation(Some(0)), None);
    assert_eq!(background_capture_generation(Some(1)), Some(1));

    assert_eq!(
        background_export_inputs(Some("snapshot"), Some(4)),
        Some(("snapshot", 4))
    );
    assert_eq!(
        background_export_inputs(Some("snapshot"), Some(0)),
        Some(("snapshot", 0))
    );
    assert_eq!(background_export_inputs(Some("snapshot"), None), None);
    assert_eq!(background_export_inputs(None::<&str>, Some(4)), None);
}

#[test]
fn background_checkpoint_needs_exact_view_ready_job_and_upload() {
    assert!(background_capture_flags(false, false));
    assert!(background_capture_flags(false, true));
    assert!(background_capture_flags(true, false));
    assert!(!background_capture_flags(true, true));

    let view = ("digest", "volume", "version");
    assert!(background_capture_view(view, view, false, None));
    assert!(background_capture_view(view, view, true, Some("bound")));
    assert!(!background_capture_view(view, view, true, None));
    for wrong in [
        ("other", "volume", "version"),
        ("digest", "other", "version"),
        ("digest", "volume", "other"),
    ] {
        assert!(!background_capture_view(wrong, view, true, Some("bound")));
    }

    assert!(!background_capture_upload(None));
    assert!(!background_capture_upload(Some(false)));
    assert!(background_capture_upload(Some(true)));
    assert!(background_capture_publication(false, false));
    assert!(!background_capture_publication(true, false));
    assert!(background_capture_publication(true, true));
}
