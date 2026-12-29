verus! {

// Each source metric retains its exact name in the provider response.
pub open spec fn metric_series_name(metric: SourceMetric, name: &str) -> bool {
    &&& (metric is CpuCounter) == (name@ == "container_cpu_usage_seconds_total"@)
    &&& (metric is WorkingSet) == (name@ == "container_memory_working_set_bytes"@)
    &&& (metric is VolumeUsed) == (name@ == "kubelet_volume_stats_used_bytes"@)
    &&& (metric is VolumeCapacity) == (name@ == "kubelet_volume_stats_capacity_bytes"@)
}

pub open spec fn volume_metric(metric: SourceMetric, answer: bool) -> bool {
    answer == (metric is VolumeUsed || metric is VolumeCapacity)
}

// The stream codes identify stored evidence and exported measurements.
pub open spec fn metric_stream_code(metric: SourceMetric, code: &str) -> bool {
    &&& (metric is CpuCounter) == (code@ == "cma.sandbox.cpu.runtime_core_seconds"@)
    &&& (metric is WorkingSet) == (code@ == "cma.sandbox.ram.working_set_gib_seconds"@)
    &&& (metric is VolumeUsed) == (code@ == "cma.sandbox.disk.pvc_used_gib_seconds"@)
    &&& (metric is VolumeCapacity) == (code@ == "cma.sandbox.disk.pvc_capacity_gib_seconds"@)
}

pub open spec fn metric_identity_label(metric: SourceMetric, label: &str) -> bool {
    if metric is VolumeCapacity || metric is VolumeUsed {
        label@ == "persistentvolumeclaim"@
    } else {
        label@ == "pod"@
    }
}

pub open spec fn metric_endpoint(metric: SourceMetric, path: &str) -> bool {
    if metric is VolumeCapacity || metric is VolumeUsed {
        path@ == "/metrics"@
    } else {
        path@ == "/metrics/resource"@
    }
}


use vstd::string::StringSliceAdditionalSpecFns;

pub open spec fn valid_metric_label_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall|index: int| 0 <= index < end ==> {
        let byte = #[trigger] bytes[index];
        (b'a' <= byte <= b'z') || (b'0' <= byte <= b'9') || byte == b'-' || byte == b'.' || byte == b'_'
    }
}

pub open spec fn valid_metric_label(value: &str, accepted: bool) -> bool {
    let bytes = value.spec_bytes();
    accepted == (1 <= bytes.len() <= 253 && valid_metric_label_prefix(bytes, bytes.len() as int))
}

}
