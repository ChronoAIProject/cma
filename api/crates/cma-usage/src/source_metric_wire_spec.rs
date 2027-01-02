verus! {

pub open spec fn source_metric_wire_encode_rule(metric: SourceMetric, wire: SourceMetricWire) -> bool {
    match metric {
        SourceMetric::CpuCounter => wire is CpuCounter,
        SourceMetric::WorkingSet => wire is WorkingSet,
        SourceMetric::VolumeUsed => wire is VolumeUsed,
        SourceMetric::VolumeCapacity => wire is VolumeCapacity,
    }
}

pub open spec fn source_metric_wire_decode_rule(wire: SourceMetricWire, metric: SourceMetric) -> bool {
    match wire {
        SourceMetricWire::CpuCounter => metric is CpuCounter,
        SourceMetricWire::WorkingSet => metric is WorkingSet,
        SourceMetricWire::VolumeUsed => metric is VolumeUsed,
        SourceMetricWire::VolumeCapacity => metric is VolumeCapacity,
    }
}

}
