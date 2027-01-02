use cma_sandbox_contract::sandbox_metrics::SourceMetric;
use cma_usage::source_metric_wire::{decode_source_metric, encode_source_metric, SourceMetricWire};

#[test]
fn retains_the_exact_metric_tags() {
    for (metric, tag) in [
        (SourceMetric::CpuCounter, "\"cpu_counter\""),
        (SourceMetric::WorkingSet, "\"working_set\""),
        (SourceMetric::VolumeUsed, "\"pvc_used\""),
        (SourceMetric::VolumeCapacity, "\"pvc_capacity\""),
    ] {
        let wire = encode_source_metric(metric);
        assert_eq!(serde_json::to_string(&metric).unwrap(), tag);
        assert_eq!(serde_json::to_string(&wire).unwrap(), tag);
        assert_eq!(decode_source_metric(serde_json::from_str(tag).unwrap()), metric);
    }
    assert!(serde_json::from_str::<SourceMetricWire>("\"volume_used\"").is_err());
}
