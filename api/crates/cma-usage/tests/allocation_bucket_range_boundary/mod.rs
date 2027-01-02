use cma_usage::{
    allocation_bucket_read_rules::{
        bucket_cold_read, bucket_delta_request, bucket_direct_read, bucket_followup_read,
        bucket_read_admission, bucket_read_slice,
    },
    sandbox_metrics::{MetricsError, Range},
};

#[test]
fn selects_only_the_original_read_paths() {
    assert!(bucket_read_admission(true).is_ok());
    assert!(matches!(
        bucket_read_admission(false),
        Err(MetricsError::ViewDisabled)
    ));
    assert!(bucket_cold_read(0));
    assert!(!bucket_cold_read(1));
    assert!(!bucket_followup_read(0));
    assert!(bucket_followup_read(1));
}

#[test]
fn direct_slice_stops_at_midnight_and_requires_continuity() {
    let first = Range {
        from: 86_398,
        to: 86_400,
    };
    let second = Range {
        from: 86_400,
        to: 86_405,
    };
    assert_eq!(bucket_read_slice(86_398, 86_405), (0, first));
    assert_eq!(bucket_read_slice(86_400, 86_405), (86_400, second));
    assert!(bucket_direct_read(first, first, true));
    assert!(!bucket_direct_read(first, first, false));
    assert!(!bucket_direct_read(first, second, true));
    assert!(!bucket_direct_read(
        first,
        Range {
            from: 86_398,
            to: 86_405
        },
        true
    ));
}

#[test]
fn appended_read_retains_source_and_exact_revision_interval() {
    let delta = bucket_delta_request("fixture", 13, Some(11)).unwrap();
    assert_eq!(
        (
            delta.sandbox_id,
            delta.after_revision,
            delta.through_revision
        ),
        ("fixture", 11, 13)
    );
    assert!(bucket_delta_request("fixture", 13, None).is_none());
}

#[test]
fn source_refusal_wins_and_an_inexact_slice_uses_boundary_replay() {
    use cma_usage::allocation_bucket_read_rules::{
        bucket_projection_source, BucketProjectionSource,
    };

    let exact = Range { from: 10, to: 20 };
    let partial = Range { from: 10, to: 18 };
    assert!(matches!(
        bucket_projection_source(Err(MetricsError::Unavailable), exact, exact, true),
        Err(MetricsError::Unavailable)
    ));
    assert!(matches!(
        bucket_projection_source(Ok(false), exact, exact, true),
        Ok(BucketProjectionSource::Seek)
    ));
    assert!(matches!(
        bucket_projection_source(Ok(true), exact, exact, true),
        Ok(BucketProjectionSource::Direct)
    ));
    assert!(matches!(
        bucket_projection_source(Ok(true), exact, partial, true),
        Ok(BucketProjectionSource::Boundary)
    ));
    assert!(matches!(
        bucket_projection_source(Ok(true), exact, exact, false),
        Ok(BucketProjectionSource::Boundary)
    ));
}
