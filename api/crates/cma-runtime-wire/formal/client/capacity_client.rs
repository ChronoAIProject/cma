use cma_runtime_wire::runtime_failure::capacity::{
    RuntimeCapacityFailure, RuntimeCapacityKind, RuntimeCapacityReason, RuntimeWorkloadClass,
};
use vstd::prelude::*;

verus! {

pub fn check_kind(kind: RuntimeCapacityKind) {
    let label = kind.label();
    let ghost expected = match kind {
        RuntimeCapacityKind::Stream => "stream",
        RuntimeCapacityKind::Request => "request",
    };
    assert(label@ == expected@); // checks runtime_capacity_kind_label with capacity_client::check_kind in capacity::capacity_preserves_all_labels_and_display
}

pub fn check_workload(class: RuntimeWorkloadClass) {
    let label = class.label();
    let ghost expected = match class {
        RuntimeWorkloadClass::Ordinary => "ordinary",
        RuntimeWorkloadClass::Continuity => "continuity",
        RuntimeWorkloadClass::Control => "control",
    };
    assert(label@ == expected@); // checks runtime_workload_class_label with capacity_client::check_workload in capacity::capacity_preserves_all_labels_and_display
}

pub fn check_reason(reason: RuntimeCapacityReason) {
    let label = reason.label();
    let ghost expected = match reason {
        RuntimeCapacityReason::Exhausted => "exhausted",
        RuntimeCapacityReason::QueueFull => "queue_full",
        RuntimeCapacityReason::QueueTimedOut => "queue_timed_out",
        RuntimeCapacityReason::NativeHttpSessions => "native_http_sessions",
    };
    assert(label@ == expected@); // checks runtime_capacity_reason_label with capacity_client::check_reason in capacity::capacity_preserves_all_labels_and_display
}

pub fn check_code(failure: RuntimeCapacityFailure) {
    let kind = failure.kind;
    let code = failure.code();
    let ghost expected = match kind {
        RuntimeCapacityKind::Stream => "runtime_stream_capacity_exhausted",
        RuntimeCapacityKind::Request => "runtime_request_capacity_exhausted",
    };
    assert(code@ == expected@); // checks runtime_capacity_failure_code with capacity_client::check_code in capacity::capacity_preserves_all_labels_and_display
}

}
