#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("selector_spec.rs");
#[cfg(verus_keep_ghost)]
include!("export/proof_exports_spec.rs");
#[cfg(verus_keep_ghost)]
include!("selection_validation_spec.rs");
#[cfg(verus_keep_ghost)]
include!("raw_series_access_spec.rs");

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Included, Unbounded};

mod raw_series_label;
mod selection_validation;

pub const REPORT_SOURCE: &str = "victoriametrics:kubelet-resource-and-volume:v1";
pub const VOLUME_IDENTITY_KIND: &str = "pvc";
pub const VOLUME_UID_LABEL: &str = "pvc_uid";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SOURCE_JOB: &str = "kubelet";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SourceMetric {
    CpuCounter,
    WorkingSet,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "pvc_used"))]
    VolumeUsed,
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "pvc_capacity"))]
    VolumeCapacity,
}
impl SourceMetric {
    pub const ALL: [Self; 4] = [
        Self::CpuCounter,
        Self::WorkingSet,
        Self::VolumeUsed,
        Self::VolumeCapacity,
    ];
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_series_name(self, result)))]
    pub fn name(self) -> &'static str {
        match self {
            Self::CpuCounter => "container_cpu_usage_seconds_total",
            Self::WorkingSet => "container_memory_working_set_bytes",
            Self::VolumeUsed => "kubelet_volume_stats_used_bytes",
            Self::VolumeCapacity => "kubelet_volume_stats_capacity_bytes",
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures volume_metric(self, result)))]
    pub fn is_volume(self) -> bool {
        matches!(self, Self::VolumeUsed | Self::VolumeCapacity)
    }

    /// Stable usage stream codes retained by measured evidence and export.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_stream_code(self, result)))]
    pub fn usage_stream_code(self) -> &'static str {
        match self {
            Self::CpuCounter => "cma.sandbox.cpu.runtime_core_seconds",
            Self::WorkingSet => "cma.sandbox.ram.working_set_gib_seconds",
            Self::VolumeUsed => "cma.sandbox.disk.pvc_used_gib_seconds",
            Self::VolumeCapacity => "cma.sandbox.disk.pvc_capacity_gib_seconds",
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_identity_label(self, result)))]
    pub fn identity_label(self) -> &'static str {
        if self.is_volume() {
            "persistentvolumeclaim"
        } else {
            "pod"
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metric_endpoint(self, result)))]
    pub fn metrics_path(self) -> &'static str {
        if self.is_volume() {
            "/metrics"
        } else {
            "/metrics/resource"
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Sample {
    pub at: f64,
    /// The source can mark a series stale at this timestamp.
    pub value: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PhysicalSeries {
    pub metric: SourceMetric,
    pub name: String,
    pub labels: BTreeMap<String, String>,
    pub samples: Vec<Sample>,
}

pub struct ReportingExport {
    pub series: Vec<PhysicalSeries>,
    pub ambiguous_names: BTreeSet<String>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RawSample {
    pub timestamp_ms: u64,
    pub value: f64,
}

/// Accept the ASCII label spelling used by the metrics selectors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures valid_metric_label(value, result)))]
pub fn label(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 253 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == value.spec_bytes(),
            1 <= bytes.len() <= 253,
            index <= bytes.len(),
            valid_metric_label_prefix(bytes@, index as int),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_lowercase()
            || byte.is_ascii_digit()
            || matches!(byte, b'-' | b'.' | b'_'))
        {
            return false;
        }
        index += 1;
    }
    true
}

mod export;
pub use export::{decode_export, decode_raw_export, decode_reporting_export, selector};

/// Maximum decoded export or buffered upstream response size.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum MetricsExportError {
    #[cfg_attr(not(verus_keep_ghost), error("invalid bounded monitoring selection"))]
    InvalidSelection,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("monitoring response is incomplete, ambiguous or invalid")
    )]
    InvalidResponse,
}

/// Raw values and provenance admitted by the bounded export decoder.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq)]
pub struct RawPhysicalSeries {
    metric: SourceMetric,
    name: String,
    labels: BTreeMap<String, String>,
    samples: Vec<RawSample>,
}

impl RawPhysicalSeries {
    // formal: no decision — Return the source metric unchanged.
    pub fn metric(&self) -> SourceMetric {
        self.metric
    }

    // Rule — Borrow the full retained source name.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures raw_series_name_matches(raw_series_stored_name(self), result@)))]
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    // formal: core — Return the original exported label value only for an exact key. | ordered map boundary | A lower-bound lookup supplies the first candidate at or above the requested key. The checked rule decides equality and retains its value. | sandbox_metrics::raw_series_label::exact_label_value
    pub fn label(&self, key: &str) -> Option<&str> {
        // The first key at or above the request is its only possible match.
        let candidate = self
            .labels
            .range::<str, _>((Included(key), Unbounded))
            .next();
        raw_series_label::exact_label_value(
            key,
            candidate.map(|(name, value)| (name.as_str(), value.as_str())),
        )
    }

    // Rule — Borrow the full retained sample sequence with each sample intact.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures raw_series_samples_match(raw_series_stored_samples(self), result@)))]
    pub fn samples(&self) -> &[RawSample] {
        self.samples.as_slice()
    }
}
/// Validated input is borrowed from the caller's request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug)]
pub struct Selection<'a> {
    pub cluster: &'a str,
    pub namespace: &'a str,
    pub names: &'a [String],
    pub metric: SourceMetric,
    pub from: u64,
    pub to: u64,
}
impl Selection<'_> {
    // Rule — Accept exactly a bounded monitoring selection and return its typed refusal otherwise.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures selection_validation_result(self, result)))]
    pub fn validate(&self) -> Result<(), MetricsExportError> {
        if selection_validation::valid_selection(
            self.cluster,
            self.namespace,
            self.names,
            self.from,
            self.to,
        ) {
            Ok(())
        } else {
            Err(MetricsExportError::InvalidSelection)
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for SourceMetric { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for SourceMetric { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Sample { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Sample { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PhysicalSeries { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PhysicalSeries { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for MetricsExportError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for MetricsExportError {}
