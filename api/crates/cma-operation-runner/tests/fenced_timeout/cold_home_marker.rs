use cma_operation_runner::fenced_timeout::cold_home_marker_rules::{
    cold_home_marker, ColdHomeMarkerIdentity, ObservedColdHomeMarker,
};
use cma_operation_runner::fenced_timeout::provision_store_rules::ColdHomeMarker;

#[test]
fn home_marker_observes_exact_legacy_and_single_send_records() {
    let original = || ColdHomeMarkerIdentity {
        operation: "original",
        originating_fence: 17,
        allocation: "allocation",
        runtime_generation: 3,
        request_digest: "digest",
    };
    let classify = |identity, fields, single_send| {
        cold_home_marker(
            &original(),
            &ObservedColdHomeMarker {
                identity,
                fields,
                single_send,
            },
        )
    };

    assert!(matches!(
        classify(original(), 5, None),
        ColdHomeMarker::Legacy
    ));
    assert!(matches!(
        classify(original(), 6, Some(true)),
        ColdHomeMarker::SingleSend
    ));
    assert!(matches!(
        classify(original(), 6, Some(false)),
        ColdHomeMarker::Other
    ));
    assert!(matches!(
        classify(original(), 7, Some(true)),
        ColdHomeMarker::Other
    ));
    for different in [
        ColdHomeMarkerIdentity {
            operation: "successor",
            ..original()
        },
        ColdHomeMarkerIdentity {
            originating_fence: 18,
            ..original()
        },
        ColdHomeMarkerIdentity {
            allocation: "other",
            ..original()
        },
        ColdHomeMarkerIdentity {
            runtime_generation: 4,
            ..original()
        },
        ColdHomeMarkerIdentity {
            request_digest: "different",
            ..original()
        },
    ] {
        assert!(matches!(
            classify(different, 5, None),
            ColdHomeMarker::Other
        ));
    }
}
