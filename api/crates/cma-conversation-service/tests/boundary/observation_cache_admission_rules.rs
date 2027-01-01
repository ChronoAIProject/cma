use cma_conversation_service::observation_cache_admission_rules::*;

#[test]
fn observation_readiness_preserves_the_reached_second_read() {
    use ObservationReadiness::{Available, InspectSecond, Refused};
    assert_eq!(observation_readiness(false, None), Refused);
    assert_eq!(observation_readiness(true, None), InspectSecond);
    assert_eq!(observation_readiness(true, Some(true)), Available);
    assert_eq!(observation_readiness(true, Some(false)), Refused);
    assert_eq!(observation_readiness(false, Some(true)), Refused);
}

#[test]
fn observation_page_cache_applies_both_limits_and_the_lease_and_store() {
    use SourcePageAdmission::{Insert, InspectLease, InspectStore, Skip};
    let limit = 4 * 1024 * 1024;
    assert_eq!(observation_page_admission(limit, limit, 201, None, None), InspectLease);
    assert_eq!(observation_page_admission(limit, limit, 201, Some(true), None), InspectStore);
    assert_eq!(observation_page_admission(limit, limit, 201, Some(true), Some(true)), Insert);
    assert_eq!(observation_page_admission(8, limit, 1, Some(false), Some(true)), Skip);
    assert_eq!(observation_page_admission(8, limit, 1, Some(true), Some(false)), Skip);
    assert_eq!(observation_page_admission(8, limit, 202, Some(true), Some(true)), Skip);
    assert_eq!(observation_page_admission(limit + 1, limit, 1, Some(true), Some(true)), Skip);
}

#[test]
fn observation_window_cache_checks_weight_before_custody() {
    use ObservationOutputAdmission::{Insert, InspectLease, InspectStore, Skip};
    assert_eq!(observation_window_admission(4194305, 4194304, None, None), Skip);
    assert_eq!(observation_window_admission(4194304, 4194304, None, None), InspectLease);
    assert_eq!(observation_window_admission(8, 4194304, Some(false), Some(true)), Skip);
    assert_eq!(observation_window_admission(4194304, 4194304, Some(true), None), InspectStore);
    assert_eq!(observation_window_admission(8, 4194304, Some(true), Some(false)), Skip);
    assert_eq!(observation_window_admission(4194304, 4194304, Some(true), Some(true)), Insert);
}

#[test]
fn observation_memo_cache_checks_custody_before_encoding() {
    use ObservationOutputAdmission::{Encode, Insert, InspectStore, Skip};
    assert_eq!(observation_memo_admission(false, None, None, 4194304), Skip);
    assert_eq!(observation_memo_admission(true, None, None, 4194304), InspectStore);
    assert_eq!(observation_memo_admission(true, Some(false), None, 4194304), Skip);
    assert_eq!(observation_memo_admission(true, Some(true), None, 4194304), Encode);
    assert_eq!(observation_memo_admission(true, Some(true), Some(4194305), 4194304), Skip);
    assert_eq!(observation_memo_admission(true, Some(true), Some(4194304), 4194304), Insert);
}
