//! Retained Serde tags for the measured observation and frozen series records.

use cma_sandbox_contract::sandbox_metrics::SourceMetric;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_metric_wire_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SourceMetricWire {
    CpuCounter,
    WorkingSet,
    VolumeUsed,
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

// Serde's visitors are ordinary Rust. The verifier sees the exact enum and its mappings above.
#[derive(Serialize, Deserialize)]
#[serde(remote = "SourceMetricWire", rename = "SourceMetric", rename_all = "snake_case")]
enum SourceMetricTags {
    CpuCounter,
    WorkingSet,
    #[serde(rename = "pvc_used")]
    VolumeUsed,
    #[serde(rename = "pvc_capacity")]
    VolumeCapacity,
}

// formal: core — Give Serde the retained wire variant chosen by the exact metric mapping. | source_metric_wire::encode_source_metric
pub(crate) fn serialize<S: Serializer>(metric: &SourceMetric, serializer: S) -> Result<S::Ok, S::Error> {
    SourceMetricTags::serialize(&encode_source_metric(*metric), serializer)
}

// formal: core — Decode Serde's retained wire variant using the exact metric mapping. | source_metric_wire::decode_source_metric
pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SourceMetric, D::Error> {
    SourceMetricTags::deserialize(deserializer).map(decode_source_metric)
}

#[cfg(not(verus_keep_ghost))]
impl Serialize for SourceMetricWire {
    // formal: blocked — Emit an already selected metric tag through Serde's serializer. | source_metric_wire::retains_the_exact_metric_tags
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SourceMetricTags::serialize(self, serializer)
    }
}

#[cfg(not(verus_keep_ghost))]
impl<'de> Deserialize<'de> for SourceMetricWire {
    // formal: blocked — Decode one retained tag through Serde's generated visitor. | source_metric_wire::retains_the_exact_metric_tags
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        SourceMetricTags::deserialize(deserializer)
    }
}
