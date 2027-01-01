#[test]
fn capture_release_checks_exact_fence_and_revision() {
    use super::{
        capture_fence_present, capture_release_acknowledged, capture_write, fence_field,
        may_abandon_capture, valid_admitted_fence, valid_capture_operation_fence,
        valid_release_revision, CaptureWrite, FenceField, ReleaseObservations,
    };

    assert_eq!(
        fence_field::<u8>("$record.revision", None),
        FenceField::Missing {
            path: "$record.revision"
        },
    );
    assert_eq!(
        fence_field("$record.revision", Some(0u8)),
        FenceField::Equal {
            path: "$record.revision",
            value: 0
        },
    );
    assert!(valid_release_revision(9, Some(9)));
    assert!(!valid_release_revision(9, Some(8)));
    assert!(!valid_release_revision(0, Some(0)));
    assert!(valid_admitted_fence(5, None));
    assert!(valid_admitted_fence(5, Some(5)));
    assert!(!valid_admitted_fence(5, Some(6)));
    assert!(!valid_admitted_fence(0, None));
    assert!(valid_capture_operation_fence(0));
    assert!(!valid_capture_operation_fence(-1));
    assert_eq!(capture_fence_present(Some(&1u8)), Ok(()));
    assert_eq!(
        capture_fence_present::<u8>(None),
        Err("predecessor checkpoint capture fence changed during convergence"),
    );
    assert_eq!(
        capture_write(9, 11, 12),
        Some(CaptureWrite {
            revision: 10,
            epoch: 12
        })
    );
    assert_eq!(
        capture_write(9, 13, 12),
        Some(CaptureWrite {
            revision: 10,
            epoch: 13
        })
    );
    assert_eq!(capture_write(i64::MAX, 1, 0), None);
    assert!(!capture_release_acknowledged(0));
    assert!(capture_release_acknowledged(1));
    assert!(!capture_release_acknowledged(2));

    let valid = || ReleaseObservations {
        row_id: "parent",
        record_id: Some("parent"),
        row_status: "active",
        record_status: Some("active"),
        lifecycle_operation_present: false,
        capture_phase: Some("resume_writers"),
        epoch: 3,
        high_water: 0,
    };
    assert!(may_abandon_capture(valid()));
    assert!(!may_abandon_capture(ReleaseObservations {
        record_id: Some("foreign"),
        ..valid()
    }));
    assert!(!may_abandon_capture(ReleaseObservations {
        lifecycle_operation_present: true,
        ..valid()
    }));
    assert!(!may_abandon_capture(ReleaseObservations {
        epoch: 0,
        ..valid()
    }));
}

#[test]
fn capture_release_checks_work_and_authority() {
    use super::{
        attempts_fit, capture_byte, expected_release_token, nonnegative_timestamp,
        release_work_lease_valid, resume_generation_plan, valid_capture_work_step,
        valid_release_authority_generation, ResumeGeneration,
    };

    assert!(valid_release_authority_generation(4, Some(5)));
    assert!(!valid_release_authority_generation(5, Some(5)));
    assert!(!valid_release_authority_generation(4, None));
    assert!(expected_release_token("receipt", "receipt"));
    assert!(!expected_release_token("receipt", "other"));
    assert_eq!(resume_generation_plan(0), ResumeGeneration::Initial);
    assert_eq!(resume_generation_plan(2), ResumeGeneration::Continuation(2));
    assert_eq!(resume_generation_plan(-1), ResumeGeneration::Invalid);
    assert!(valid_capture_work_step(
        1,
        Some("run_lifecycle_operation"),
        1
    ));
    assert!(!valid_capture_work_step(
        2,
        Some("run_lifecycle_operation"),
        1
    ));
    assert!(!valid_capture_work_step(
        1,
        Some("run_lifecycle_operation"),
        0
    ));
    assert!(!valid_capture_work_step(1, Some("run_other"), 1));
    assert!(release_work_lease_valid(3, 1, 2));
    assert!(!release_work_lease_valid(3, 2, 2));
    assert!(!release_work_lease_valid(4, 1, 2));
    assert!(attempts_fit(4_294_967_295));
    assert!(!attempts_fit(4_294_967_296));
    assert!(!attempts_fit(-1));
    assert!(capture_byte(Some(255)));
    assert!(!capture_byte(Some(256)));
    assert!(!capture_byte(None));
    assert!(nonnegative_timestamp(Some(0)));
    assert!(!nonnegative_timestamp(Some(-1)));
    assert!(!nonnegative_timestamp(None));
}
