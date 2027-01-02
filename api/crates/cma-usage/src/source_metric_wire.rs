//! Retained Serde tags for the measured observation and frozen series records.

use cma_sandbox_contract::sandbox_metrics::SourceMetric;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_metric_wire_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename = "SourceMetric", rename_all = "snake_case")]
pub enum SourceMetricWire {
    CpuCounter,
    WorkingSet,
    #[serde(rename = "pvc_used")]
    VolumeUsed,
    #[serde(rename = "pvc_capacity")]
    VolumeCapacity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(wire => ensures source_metric_wire_encode_rule(metric, wire)))]
pub fn encode_source_metric(metric: SourceMetric) -> SourceMetricWire {
    match metric {
        SourceMetric::CpuCounter => SourceMetricWire::CpuCounter,
        SourceMetric::WorkingSet => SourceMetricWire::WorkingSet,
        SourceMetric::VolumeUsed => SourceMetricWire::VolumeUsed,
        SourceMetric::VolumeCapacity => SourceMetricWire::VolumeCapacity,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(metric => ensures source_metric_wire_decode_rule(wire, metric)))]
pub fn decode_source_metric(wire: SourceMetricWire) -> SourceMetric {
    match wire {
        SourceMetricWire::CpuCounter => SourceMetric::CpuCounter,
        SourceMetricWire::WorkingSet => SourceMetric::WorkingSet,
        SourceMetricWire::VolumeUsed => SourceMetric::VolumeUsed,
        SourceMetricWire::VolumeCapacity => SourceMetric::VolumeCapacity,
    }
}

// formal: core — Give Serde the retained wire variant chosen by the exact metric mapping. | source_metric_wire::encode_source_metric
pub(crate) fn serialize<S: Serializer>(metric: &SourceMetric, serializer: S) -> Result<S::Ok, S::Error> {
    encode_source_metric(*metric).serialize(serializer)
}

// formal: core — Decode Serde's retained wire variant using the exact metric mapping. | source_metric_wire::decode_source_metric
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SourceMetric, D::Error> {
    SourceMetricWire::deserialize(deserializer).map(decode_source_metric)
}
