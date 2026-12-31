use cma_usage::measured_prepare_rules::*;

#[test]
fn close_delay_precedes_the_minute_boundary() {
    assert_eq!(measured_prepare_boundary(119, 120), 0);
    assert_eq!(measured_prepare_boundary(179, 120), 0);
    assert_eq!(measured_prepare_boundary(180, 120), 60);
    let safely_elapsed = u64::MAX - 120;
    assert_eq!(
        measured_prepare_boundary(u64::MAX, 120),
        safely_elapsed - safely_elapsed % 60
    );
}

#[test]
fn automatic_replay_keeps_capture_floor_and_forward_order() {
    let now = 2_595_600;
    assert_eq!(
        measured_prepare_minute(now, 4_500, 2_595_480, 3_000, false),
        Some(MeasuredPrepareMinute {
            minute: 4_500,
            replay: true
        }),
    );
    assert_eq!(
        measured_prepare_minute(now, 60, 2_595_480, 3_000, false),
        Some(MeasuredPrepareMinute {
            minute: 3_600,
            replay: true
        }),
    );
    assert_eq!(
        measured_prepare_minute(now, 4_500, 9_000, 3_000, false),
        Some(MeasuredPrepareMinute {
            minute: 9_000,
            replay: false
        }),
    );
    assert_eq!(
        measured_prepare_minute(now, 4_500, 4_500, 3_000, true),
        Some(MeasuredPrepareMinute {
            minute: 4_500,
            replay: false
        }),
    );
    assert_eq!(
        measured_prepare_minute(now, 4_500, 2_595_480, 2_595_480, true),
        None
    );
}

#[test]
fn binding_header_requires_exact_fields_and_signed_revision() {
    let mut decoded = MeasuredDecodedBinding {
        id: "binding",
        revision: i64::MAX as u64,
        physical_key: "physical",
    };
    let mut stored = MeasuredStoredBinding {
        id: Some("binding"),
        revision: Some(i64::MAX),
        physical_key: Some("physical"),
    };
    assert!(measured_prepare_binding_header(&stored, &decoded));
    stored.physical_key = Some("foreign");
    assert!(!measured_prepare_binding_header(&stored, &decoded));
    stored.physical_key = Some("physical");
    stored.id = None;
    assert!(!measured_prepare_binding_header(&stored, &decoded));
    stored.id = Some("binding");
    stored.revision = Some(i64::MAX - 1);
    assert!(!measured_prepare_binding_header(&stored, &decoded));
    stored.revision = None;
    decoded.revision += 1;
    assert!(!measured_prepare_binding_header(&stored, &decoded));
}

#[test]
fn runtime_preserves_incarnation_and_hold_order() {
    assert_eq!(
        measured_prepare_runtime_merge((Some("runtime"), Some(4)), (None, None)),
        MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_runtime_incarnations")
        },
    );
    assert_eq!(
        measured_prepare_runtime_merge((None, None), (Some("runtime"), None)),
        MeasuredResourceMerge {
            use_incoming: true,
            hold: Some("logical_runtime_missing")
        },
    );
    assert_eq!(
        measured_prepare_runtime_merge((Some("runtime"), Some(4)), (Some("runtime"), Some(4))),
        MeasuredResourceMerge {
            use_incoming: true,
            hold: None
        },
    );
}

#[test]
fn home_requires_the_original_generation() {
    assert_eq!(
        measured_prepare_home_merge(
            (Some("home"), Some("generation-1")),
            (Some("home"), Some("generation-2")),
        ),
        MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_home_incarnations")
        },
    );
    assert_eq!(
        measured_prepare_home_merge((Some("home"), Some("generation-1")), (None, None)),
        MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_home_incarnations")
        },
    );
    assert_eq!(
        measured_prepare_home_merge((None, None), (Some("home"), None)),
        MeasuredResourceMerge {
            use_incoming: true,
            hold: Some("logical_home_missing")
        },
    );
    assert_eq!(
        measured_prepare_home_merge(
            (Some("home"), Some("generation-1")),
            (Some("home"), Some("generation-1")),
        ),
        MeasuredResourceMerge {
            use_incoming: true,
            hold: None
        },
    );
}
