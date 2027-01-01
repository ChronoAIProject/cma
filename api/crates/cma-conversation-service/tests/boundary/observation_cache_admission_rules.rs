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
