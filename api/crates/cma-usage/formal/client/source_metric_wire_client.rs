use cma_sandbox_contract::sandbox_metrics::SourceMetric;
use cma_usage::source_metric_wire::*;
use vstd::prelude::*;

verus! {

fn check_source_metric_wire_encode() {
    let cpu = encode_source_metric(SourceMetric::CpuCounter);
    let ram = encode_source_metric(SourceMetric::WorkingSet);
    let used = encode_source_metric(SourceMetric::VolumeUsed);
    let capacity = encode_source_metric(SourceMetric::VolumeCapacity);
    assert(used is VolumeUsed); // checks source_metric_wire_encode_rule as encode_source_metric with check_source_metric_wire_encode in source_metric_wire::retains_the_exact_metric_tags
    assert(cpu is CpuCounter);
    assert(ram is WorkingSet);
    assert(capacity is VolumeCapacity);
}

fn check_source_metric_wire_decode() {
    let cpu = decode_source_metric(SourceMetricWire::CpuCounter);
    let ram = decode_source_metric(SourceMetricWire::WorkingSet);
    let used = decode_source_metric(SourceMetricWire::VolumeUsed);
    let capacity = decode_source_metric(SourceMetricWire::VolumeCapacity);
    assert(capacity is VolumeCapacity); // checks source_metric_wire_decode_rule as decode_source_metric with check_source_metric_wire_decode in source_metric_wire::retains_the_exact_metric_tags
    assert(cpu is CpuCounter);
    assert(ram is WorkingSet);
    assert(used is VolumeUsed);
}

}
