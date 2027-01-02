use cma_operation_runner::fenced_timeout::cold_home_marker_observation::*;
use cma_operation_runner::fenced_timeout::provision_store_rules::ColdHomeMarker;

#[test]
fn cold_marker_decoding_preserves_fields_and_refuses_malformed() {
    let exact =
        || cold_home_marker_fields::<u8>(Ok("op"), Ok(17), Ok("allocation"), Ok(3), Ok("digest"));
    let identity = exact().unwrap();
    assert_eq!(identity.operation, "op");
    assert_eq!(identity.originating_fence, 17);
    assert_eq!(identity.allocation, "allocation");
    assert_eq!(identity.runtime_generation, 3);
    assert_eq!(identity.request_digest, "digest");
    assert!(cold_home_marker_fields::<u8>(Ok("op"), Ok(17), Err(1), Ok(3), Ok("digest")).is_none());
    assert!(matches!(
        cold_home_marker_observation(exact(), exact(), 5, None),
        ColdHomeMarker::Legacy
    ));
    assert!(matches!(
        cold_home_marker_observation(exact(), exact(), 6, Some(Ok(true))),
        ColdHomeMarker::SingleSend
    ));
    assert!(matches!(
        cold_home_marker_observation(exact(), exact(), 6, Some(Err(()))),
        ColdHomeMarker::Other
    ));
    assert!(matches!(
        cold_home_marker_observation(exact(), None, 5, None),
        ColdHomeMarker::Other
    ));
}
