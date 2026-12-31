verus! {

pub open spec fn runtime_capacity_kind_label(kind: RuntimeCapacityKind, label: &str) -> bool {
    &&& (kind is Stream) == (label@ == "stream"@)
    &&& (kind is Request) == (label@ == "request"@)
}

pub open spec fn runtime_workload_class_label(class: RuntimeWorkloadClass, label: &str) -> bool {
    &&& (class is Ordinary) == (label@ == "ordinary"@)
    &&& (class is Continuity) == (label@ == "continuity"@)
    &&& (class is Control) == (label@ == "control"@)
}

pub open spec fn runtime_capacity_reason_label(reason: RuntimeCapacityReason, label: &str) -> bool {
    &&& (reason is Exhausted) == (label@ == "exhausted"@)
    &&& (reason is QueueFull) == (label@ == "queue_full"@)
    &&& (reason is QueueTimedOut) == (label@ == "queue_timed_out"@)
    &&& (reason is NativeHttpSessions) == (label@ == "native_http_sessions"@)
}

pub open spec fn runtime_capacity_failure_code(kind: RuntimeCapacityKind, code: &str) -> bool {
    &&& (kind is Stream) == (code@ == "runtime_stream_capacity_exhausted"@)
    &&& (kind is Request) == (code@ == "runtime_request_capacity_exhausted"@)
}

}
