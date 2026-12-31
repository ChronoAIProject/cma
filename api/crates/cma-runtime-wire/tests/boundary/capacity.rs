use cma_runtime_wire::runtime_failure::capacity::{
    RuntimeCapacityFailure, RuntimeCapacityKind, RuntimeCapacityReason, RuntimeWorkloadClass,
};

#[test]
fn capacity_preserves_all_labels_and_display() {
    let kinds = [
        (
            RuntimeCapacityKind::Stream,
            "stream",
            "runtime_stream_capacity_exhausted",
        ),
        (
            RuntimeCapacityKind::Request,
            "request",
            "runtime_request_capacity_exhausted",
        ),
    ];
    let classes = [
        (RuntimeWorkloadClass::Ordinary, "ordinary"),
        (RuntimeWorkloadClass::Continuity, "continuity"),
        (RuntimeWorkloadClass::Control, "control"),
    ];
    let reasons = [
        (RuntimeCapacityReason::Exhausted, "exhausted"),
        (RuntimeCapacityReason::QueueFull, "queue_full"),
        (RuntimeCapacityReason::QueueTimedOut, "queue_timed_out"),
        (
            RuntimeCapacityReason::NativeHttpSessions,
            "native_http_sessions",
        ),
    ];
    for (kind, kind_label, code) in kinds {
        assert_eq!(kind.label(), kind_label);
        for (class, class_label) in classes {
            assert_eq!(class.label(), class_label);
            for (reason, reason_label) in reasons {
                assert_eq!(reason.label(), reason_label);
                let failure = RuntimeCapacityFailure {
                    kind,
                    class,
                    reason,
                };
                assert_eq!(failure.code(), code);
                assert_eq!(failure.to_string(), format!("{code}: {reason_label}"));
            }
        }
    }
}
